"""Runs the programs in the guide and compares their output with the output shown.

    python3 docs/check_examples.py [--update] [PAGE.md ...]

A `python` block that is followed by a `text` block has to print exactly that, errors included.
Other `python` blocks only have to pass `rat check`, unless `<!-- skip -->` is above them.
A block that starts with `# file: NAME` is saved under that name for the blocks after it.
--update writes the real output into the pages.
"""
import glob
import os
import re
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
RAT = os.path.abspath(os.environ.get("RAT", os.path.join(HERE, "..", "target", "release", "rat")))
BLOCK = re.compile(r"(<!-- skip -->\n)?```python\n(.*?)```\n(?:\n```text\n(.*?)```\n)?", re.S)


def check(page: str, update: bool) -> tuple[int, list[str]]:
    with open(page, encoding="utf-8") as f:
        text = f.read()
    count, problems, new, at = 0, [], [], 0
    with tempfile.TemporaryDirectory() as folder:
        for m in BLOCK.finditer(text):
            skip, code, want = m.groups()
            if skip:
                continue
            count += 1
            named = re.match(r"# file: (\S+)\n", code)
            name = named[1] if named else "example.rat"
            with open(os.path.join(folder, name), "w", encoding="utf-8") as f:
                f.write(code)
            done = subprocess.run([RAT, "check" if want is None else "run", name], cwd=folder, encoding="utf-8",
                                  stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
            # On a new computer, the first program that uses `requests` says this.
            done.stdout = re.sub(r"^Preparing the module .*\n", "", done.stdout, flags=re.M)
            shown = want
            if os.sep == "\\" and want is not None:
                # The pages show paths as on a Mac or Linux.
                shown, done.stdout = (re.sub(r"\\+", "/", text) for text in (want, done.stdout))
            where = f"{os.path.relpath(page, HERE)}:{text.count(chr(10), 0, m.start()) + 1}"
            if want is None:
                if done.returncode != 0:
                    problems.append(f"{where}\n{done.stdout}")
            elif done.stdout != shown:
                problems.append(f"{where}\n--- shown\n{want}--- real\n{done.stdout}")
                new += [text[at:m.start(3)], done.stdout]
                at = m.end(3)
    if update and new:
        with open(page, "w", encoding="utf-8", newline="\n") as f:
            f.write("".join(new) + text[at:])
    return count, problems


def main() -> None:
    pages = [a for a in sys.argv[1:] if not a.startswith("--")] or sorted(
        p for d in ("", "guides", "library", "site") for p in glob.glob(os.path.join(HERE, d, "*.md")))
    update = "--update" in sys.argv
    with ThreadPoolExecutor(4) as pool:
        results = list(pool.map(lambda p: check(p, update), pages))
    problems = [p for _, ps in results for p in ps]
    print("\n".join(problems))
    print(f"{sum(n for n, _ in results)} examples, {len(problems)} {'updated or wrong' if update else 'wrong'}")
    sys.exit(1 if problems and not update else 0)


main()
