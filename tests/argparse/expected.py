"""Writes the `.out` files: what Python 3.14 prints for each line of the `.args` files.

    python3 tests/argparse/expected.py

A line is the width of the terminal, a space, and the arguments with `|` between them.
"""
import glob
import os
import subprocess
import sys

os.chdir(os.path.dirname(os.path.abspath(__file__)))
for name in sorted(glob.glob("*.args")):
    with open(name) as f:
        lines = f.read().split("\n")[:-1]
    out = ""
    for line in lines:
        width, _, words = line.partition(" ")
        done = subprocess.run([sys.executable, name.replace(".args", ".rat")] + (words.split("|") if words else []),
                              capture_output=True, text=True, env={**os.environ, "COLUMNS": width, "NO_COLOR": "1"})
        out += f"$ {line}\n{done.stdout}{done.stderr}= {done.returncode}\n"
    with open(name.replace(".args", ".out"), "w") as f:
        f.write(out)
