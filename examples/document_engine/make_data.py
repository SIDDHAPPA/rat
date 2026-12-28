"""Makes the test documents, always the same ones: python3 make_data.py [COUNT]

About 10% are copies of earlier documents, and about 2% have a mistake that the engine must find.
"""
import json
import os
import random
import sys

WORDS = """agent agents answer api batch cache chunk cloud cluster code context cost data database deploy document
embedding error event evidence feature filter function graph history index inference input job knowledge language latency
layer learning library limit memory message metric model network neural node output parallel parser pipeline plan policy
process prompt protocol query queue rank reason record request response result retrieval retry review rule sample schema
score search section sequence service session signal source state storage stream system table task template text token tool
trace training transform update user value vector version window workflow the a of and to in is for with on that by as
Zürich café naïve señal größe données 東京 模型 данные""".split()
LANGS = ["en", "en", "en", "de", "fr", "es"]
GAPS = [" "] * 12 + ["  ", "\n", "\t", " \n "]


def make_text(rng: random.Random) -> str:
    parts = []
    for i in range(rng.randint(30, 130)):
        word = rng.choice(WORDS)
        if rng.random() < 0.08:
            word += "."
        elif rng.random() < 0.05:
            word = word.capitalize() + ","
        parts.append(word)
        parts.append(rng.choice(GAPS))
    return "".join(parts)


def main() -> None:
    count = int(sys.argv[1]) if len(sys.argv) > 1 else 100_000
    folder = os.path.join(os.path.dirname(os.path.abspath(__file__)), "data")
    os.makedirs(folder, exist_ok=True)
    rng = random.Random(42)
    recent: list[str] = []
    with open(os.path.join(folder, f"docs_{count}.jsonl"), "w", encoding="utf-8") as f:
        for n in range(1, count + 1):
            if recent and rng.random() < 0.1:
                # A copy with other spaces and capitals is still a copy.
                text = "  " + rng.choice(recent).upper() + "\n"
            else:
                text = make_text(rng)
                if len(recent) < 5000:
                    recent.append(text)
                else:
                    recent[rng.randrange(5000)] = text
            doc = {"id": n, "title": f"Report {n} \"{rng.choice(WORDS)}\"", "lang": rng.choice(LANGS), "text": text,
                   "tags": rng.sample(WORDS[:40], rng.randint(0, 3)), "score": round(rng.random(), 3)}
            wrong = rng.random()
            if wrong < 0.005:
                doc["title"] = "  "
            elif wrong < 0.01:
                doc["lang"] = "xx"
            elif wrong < 0.015:
                doc["text"] = "too short"
            line = json.dumps(doc, ensure_ascii=False)
            if wrong > 0.995:
                line = line[:len(line) // 2]
            f.write(line + "\n")


main()
