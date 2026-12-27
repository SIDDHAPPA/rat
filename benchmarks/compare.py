"""Runs every program here in Rat and in Python, and compares output and time.

    python3 benchmarks/compare.py [RUNS] [--show]

Each program first runs once untimed, because macOS checks a new binary when it first starts.
Times are the best of RUNS (default 5) runs of the whole program, start included. Rat's compile
time is listed apart. --show prints the outputs too.
"""
import glob
import os
import platform
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
RAT = os.environ.get("RAT", os.path.join(HERE, "..", "target", "release", "rat"))


def run(cmd: list[str]) -> tuple[float, str]:
    start = time.perf_counter()
    done = subprocess.run(cmd, capture_output=True, text=True)
    took = time.perf_counter() - start
    if done.returncode != 0:
        sys.exit(f"{' '.join(cmd)} failed:\n{done.stderr}")
    return took, done.stdout


def main() -> None:
    show = "--show" in sys.argv
    numbers = [a for a in sys.argv[1:] if a.isdigit()]
    runs = int(numbers[0]) if numbers else 5
    print(f"Python {platform.python_version()}, best of {runs} runs\n")
    print(f"{'program':<22}{'output':>10}{'Python ms':>12}{'Rat ms':>10}{'faster':>9}{'compile ms':>12}")
    with tempfile.TemporaryDirectory() as tmp:
        for source in sorted(glob.glob(os.path.join(HERE, "*.rat"))):
            name = os.path.basename(source)[:-4]
            binary = os.path.join(tmp, name)
            compiled, _ = run([RAT, "build", source, "-o", binary])
            run([binary])
            run([sys.executable, source[:-4] + ".py"])
            rat = [run([binary]) for _ in range(runs)]
            py = [run([sys.executable, source[:-4] + ".py"]) for _ in range(runs)]
            same = len({out for _, out in rat + py}) == 1
            r, p = min(t for t, _ in rat) * 1000, min(t for t, _ in py) * 1000
            print(f"{name:<22}{'same' if same else 'DIFFERENT':>10}{p:>12.1f}{r:>10.1f}{p / r:>8.1f}x{compiled * 1000:>12.0f}")
            if show or not same:
                print("--- Rat\n" + rat[0][1] + "--- Python\n" + py[0][1])


main()
