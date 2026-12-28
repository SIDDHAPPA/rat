"""The document engine in Python, with the same steps as engine.rat.

Usage: python3 engine.py INPUT CHUNKS_OUT SUMMARY_OUT PROCESSES
"""
import json
import sys
import time
from collections import deque
from dataclasses import dataclass
from hashlib import blake2b
from multiprocessing import Pool
from typing import TextIO

LANGS = ["en", "de", "fr", "es"]
BATCH = 2000
CHUNK_WORDS = 40
STEP = 32
STOP = " .,;:!?"


@dataclass(slots=True)
class Doc:
    problem: str
    key: bytes
    lang: str
    words: int
    tokens: int
    keywords: list[str]
    chunks: list[str]


def rejected(problem: str) -> Doc:
    return Doc(problem, b"", "", 0, 0, [], [])


def token_count(words: list[str]) -> int:
    return sum((len(w) + 3) // 4 for w in words)


def top_words(words: list[str]) -> list[str]:
    counts: dict[str, int] = {}
    for w in words:
        w = w.strip(STOP)
        if len(w) > 4:
            counts[w] = counts.get(w, 0) + 1
    ranked = sorted(counts.items(), key=lambda pair: (-pair[1], pair[0]))
    return [w for w, _ in ranked[:3]]


def process(line: str) -> Doc:
    try:
        doc = json.loads(line)
    except json.JSONDecodeError:
        return rejected("bad json")
    number, title, lang, text = doc.get("id"), doc.get("title"), doc.get("lang"), doc.get("text")
    if not isinstance(number, int) or number < 1:
        return rejected("bad id")
    if not isinstance(title, str) or title.strip() == "":
        return rejected("no title")
    if not isinstance(lang, str) or lang not in LANGS:
        return rejected("unknown language")
    if not isinstance(text, str) or len(text) < 20:
        return rejected("too short")
    words = text.split()
    lower = " ".join(words).lower()
    chunks: list[str] = []
    start = 0
    while start == 0 or start + CHUNK_WORDS - STEP < len(words):
        part = words[start:start + CHUNK_WORDS]
        chunks.append(json.dumps({"doc": number, "chunk": len(chunks), "lang": lang, "tokens": token_count(part),
                                  "text": " ".join(part)}))
        start += STEP
    # `hash` gives other numbers in each process.
    key = blake2b(lower.encode(), digest_size=8).digest()
    return Doc("", key, lang, len(words), token_count(words), top_words(lower.split()), chunks)


def process_batch(lines: list[str]) -> tuple[list[Doc], list[int]]:
    docs: list[Doc] = []
    times: list[int] = []
    for line in lines:
        start = time.perf_counter_ns()
        docs.append(process(line))
        times.append(time.perf_counter_ns() - start)
    return docs, times


class Totals:
    def __init__(self) -> None:
        self.read = self.kept = self.copies = self.words = self.tokens = self.chunks = 0
        self.problems: dict[str, int] = {}
        self.langs: dict[str, int] = {}
        self.keywords: dict[str, int] = {}
        self.seen: set[bytes] = set()
        self.times: list[int] = []

    def add(self, batch: tuple[list[Doc], list[int]], out: TextIO) -> None:
        docs, times = batch
        self.times.extend(times)
        for doc in docs:
            self.read += 1
            if doc.problem:
                self.problems[doc.problem] = self.problems.get(doc.problem, 0) + 1
                continue
            if doc.key in self.seen:
                self.copies += 1
                continue
            self.seen.add(doc.key)
            self.kept += 1
            self.words += doc.words
            self.tokens += doc.tokens
            self.chunks += len(doc.chunks)
            self.langs[doc.lang] = self.langs.get(doc.lang, 0) + 1
            for w in doc.keywords:
                self.keywords[w] = self.keywords.get(w, 0) + 1
            for chunk in doc.chunks:
                out.write(chunk)
                out.write("\n")

    def summary(self) -> str:
        top = sorted(self.keywords.items(), key=lambda pair: (-pair[1], pair[0]))[:10]
        return json.dumps({"read": self.read, "kept": self.kept, "copies": self.copies, "words": self.words,
                           "tokens": self.tokens, "chunks": self.chunks, "problems": self.problems,
                           "languages": self.langs, "keywords": dict(top)}, indent=2, sort_keys=True)


def main() -> None:
    if len(sys.argv) != 5:
        sys.exit("usage: engine INPUT CHUNKS_OUT SUMMARY_OUT PROCESSES")
    workers = int(sys.argv[4])
    begin = time.perf_counter()
    totals = Totals()
    pool = Pool(workers) if workers > 1 else None
    with open(sys.argv[1], encoding="utf-8") as source, open(sys.argv[2], "w", encoding="utf-8") as out:
        running: deque = deque()
        lines: list[str] = []
        for line in source:
            lines.append(line)
            if len(lines) == BATCH:
                if pool is None:
                    totals.add(process_batch(lines), out)
                else:
                    running.append(pool.apply_async(process_batch, (lines,)))
                    if len(running) > workers:
                        totals.add(running.popleft().get(), out)
                lines = []
        while running:
            totals.add(running.popleft().get(), out)
        totals.add(process_batch(lines), out)
    if pool is not None:
        pool.close()
        pool.join()
    with open(sys.argv[3], "w", encoding="utf-8") as f:
        f.write(totals.summary() + "\n")
    took = time.perf_counter() - begin
    times = sorted(totals.times)
    p50, p95, p99 = [times[len(times) * p // 100] / 1000 for p in [50, 95, 99]]
    print(json.dumps({"seconds": took, "p50_us": p50, "p95_us": p95, "p99_us": p99}))


if __name__ == "__main__":
    main()
