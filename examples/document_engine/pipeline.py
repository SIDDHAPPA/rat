"""Python and Rat together: Rat prepares the documents, Python goes on with the chunks.

    python3 pipeline.py INPUT "a question"

`embed` only counts words, so that this runs without a model or a key. In a real pipeline, put the
call to your embedding model there, and a vector database in place of the list.
"""
import json
import math
import os
import subprocess
import sys
import tempfile
from collections import Counter

HERE = os.path.dirname(os.path.abspath(__file__))
SIZE = 256


def embed(text: str) -> list[float]:
    vector = [0.0] * SIZE
    for word, n in Counter(text.lower().replace(".", "").replace(",", "").split()).items():
        vector[sum(ord(c) * 31 ** i for i, c in enumerate(word)) % SIZE] += n
    length = math.sqrt(sum(x * x for x in vector)) or 1.0
    return [x / length for x in vector]


def main() -> None:
    source, question = sys.argv[1], sys.argv[2]
    with tempfile.TemporaryDirectory() as folder:
        chunks, summary = os.path.join(folder, "chunks.jsonl"), os.path.join(folder, "summary.json")
        subprocess.run([os.path.join(HERE, "build", "engine_rat"), source, chunks, summary, "8"], check=True)
        with open(summary, encoding="utf-8") as f:
            info = json.load(f)
        print(f"{info['read']} documents read, {info['kept']} kept, {info['chunks']} chunks")
        store = []
        with open(chunks, encoding="utf-8") as f:
            for line, _ in zip(f, range(5000)):
                chunk = json.loads(line)
                store.append((embed(chunk["text"]), chunk))
    wanted = embed(question)
    best = sorted(store, key=lambda item: -sum(a * b for a, b in zip(item[0], wanted)))[:3]
    for vector, chunk in best:
        score = sum(a * b for a, b in zip(vector, wanted))
        print(f"{score:.2f}  document {chunk['doc']}, chunk {chunk['chunk']}: {chunk['text'][:70]}...")


main()
