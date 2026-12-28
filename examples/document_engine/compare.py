"""Builds all versions, checks that they give the same output, and measures them.

    python3 compare.py [DOCUMENTS] [WORKERS]

Set RAT to use another `rat` program. It needs Rust and, the first time, a network connection for serde_json.
"""
import json
import os
import platform
import shutil
import subprocess
import sys
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
OWN = os.path.join(HERE, "../../target/release/rat")
RAT = os.environ.get("RAT") or (OWN if os.path.exists(OWN) else shutil.which("rat") or "rat")


def build() -> dict[str, float]:
    took = {}
    os.makedirs("build", exist_ok=True)
    for name in ["engine", "graph", "agents"]:
        start = time.perf_counter()
        subprocess.run([RAT, "build", f"{name}.rat", "-o", f"build/{name}_rat"], check=True, stdout=subprocess.DEVNULL)
        took[name] = time.perf_counter() - start
    subprocess.run(["cargo", "build", "--release", "--quiet"], cwd="rust", check=True)
    for name in ["engine", "graph", "agents"]:
        shutil.copy(f"rust/target/release/{name}", f"build/{name}_rust")
    return took


def tree_memory(pid: int) -> int:
    """Memory in KB of a process and the processes it started."""
    rows = [line.split() for line in subprocess.run(["ps", "-axo", "pid=,ppid=,rss="], capture_output=True, text=True).stdout.splitlines()]
    family = {pid}
    while True:
        more = {int(p) for p, parent, _ in rows if int(parent) in family} - family
        if not more:
            return sum(int(rss) for p, _, rss in rows if int(p) in family)
        family |= more


def run(command: list[str], watch_memory: bool = False) -> dict:
    start = time.perf_counter()
    process = subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    peak = 0
    running = True
    if watch_memory:
        def watch() -> None:
            nonlocal peak
            while running:
                peak = max(peak, tree_memory(process.pid))
                time.sleep(0.03)
        watcher = threading.Thread(target=watch)
        watcher.start()
    # The programs write little, so nothing blocks when both are read one after the other.
    out, err = process.stdout.read(), process.stderr.read()
    _, status, usage = os.wait4(process.pid, 0)
    wall = time.perf_counter() - start
    process.returncode = os.waitstatus_to_exitcode(status)
    running = False
    if watch_memory:
        watcher.join()
    if process.returncode != 0:
        sys.exit(f"{command} failed:\n{err}")
    # Short runs can end between two looks, so take the system's own number for the process too.
    own = usage.ru_maxrss / (1024 if platform.system() == "Darwin" else 1)
    return {"out": out, "wall": wall, "cpu": usage.ru_utime + usage.ru_stime, "mb": max(peak, own) / 1024}


def same_files(a: str, b: str) -> bool:
    return subprocess.run(["cmp", "-s", a, b]).returncode == 0


def measure(title: str, commands: dict[str, list[str]], check, rounds: int = 3) -> None:
    print(f"\n{title}")
    runs: dict[str, list[dict]] = {name: [] for name in commands}
    for _ in range(rounds):
        for name, command in commands.items():
            runs[name].append(run(command))
    check({name: r[0]["out"] for name, r in runs.items()})
    print(f"  {'':8}{'seconds':>9}{'cores':>7}{'MB':>7}{'speed':>8}")
    slowest = None
    for name, command in commands.items():
        best = min(runs[name], key=lambda r: r["wall"])
        memory = run(command, watch_memory=True)["mb"]
        slowest = slowest or best["wall"]
        line = f"  {name:8}{best['wall']:9.3f}{best['cpu'] / best['wall']:7.1f}{memory:7.0f}{slowest / best['wall']:7.1f}x"
        if best["out"].startswith("{"):
            t = json.loads(best["out"])
            line += f"   per document: p50 {t['p50_us']:.0f}, p95 {t['p95_us']:.0f}, p99 {t['p99_us']:.0f} µs"
        print(line, flush=True)


def main() -> None:
    os.chdir(HERE)
    count = int(sys.argv[1]) if len(sys.argv) > 1 else 100_000
    workers = sys.argv[2] if len(sys.argv) > 2 else str(min(8, os.cpu_count() or 1))
    print(platform.platform(), "| Python", platform.python_version(), "|", subprocess.run([RAT, "--version"], capture_output=True, text=True).stdout.strip())
    print("Rat build times:", {k: round(v, 2) for k, v in build().items()})
    data = f"data/docs_{count}.jsonl"
    if not os.path.exists(data):
        subprocess.run([sys.executable, "make_data.py", str(count)], check=True)

    def same_text(outs: dict[str, str]) -> None:
        if len(set(outs.values())) != 1:
            sys.exit(f"DIFFERENT OUTPUT: {outs}")
        print("  same output: yes")

    for n in ["1", workers]:
        def files(name: str) -> list[str]:
            return [data, f"build/{name}_chunks.jsonl", f"build/{name}_summary.json", n]

        def same_results(outs: dict[str, str]) -> None:
            for name in ["rat", "rust"]:
                for kind in ["chunks.jsonl", "summary.json"]:
                    if not same_files(f"build/python_{kind}", f"build/{name}_{kind}"):
                        sys.exit(f"DIFFERENT OUTPUT: {name} {kind}")
            print("  same output: yes")

        measure(f"Documents: {count}, workers: {n}",
                {"python": [sys.executable, "engine.py", *files("python")], "rat": ["build/engine_rat", *files("rat")],
                 "rust": ["build/engine_rust", *files("rust")]}, same_results, 3 if count <= 200_000 else 1)
    measure("Graph: 300000 nodes, 1500000 links", {"python": [sys.executable, "graph.rat", "300000"],
            "rat": ["build/graph_rat", "300000"], "rust": ["build/graph_rust", "300000"]}, same_text)
    for n in ["1", workers]:
        measure(f"Agents: 100000, workers: {n}", {"python": [sys.executable, "agents.py", "100000", n],
                "rat": ["build/agents_rat", "100000", n], "rust": ["build/agents_rust", "100000", n]}, same_text)


main()
