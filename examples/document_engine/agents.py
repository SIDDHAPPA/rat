# The same steps as agents.rat, with processes in place of threads.
# Usage: python3 agents.py AGENTS PROCESSES
import json
import sys
import time
from dataclasses import dataclass
from multiprocessing import Pool

STEPS = 20
TOOLS = ["search", "calculate", "remember", "recall"]


@dataclass
class Outcome:
    done: int
    retries: int
    check: int


def next_seed(seed: int) -> int:
    return (seed * 1103515245 + 12345) % 2147483648


def calculate(text: str) -> int:
    """Works out a text such as "3 4 + 5 *"."""
    stack: list[int] = []
    for part in text.split():
        if part in ["+", "*", "-"]:
            b = stack.pop()
            a = stack.pop()
            if part == "+":
                stack.append(a + b)
            elif part == "*":
                stack.append(a * b)
            else:
                stack.append(a - b)
        else:
            stack.append(int(part))
    return stack[0]


def call_tool(name: str, argument: str, memory: dict[str, int], attempt: int) -> int:
    if name == "search":
        if attempt == 0 and len(argument) % 3 == 0:
            raise TimeoutError("search took too long")
        return sum(ord(c) for c in argument) % 1000
    if name == "calculate":
        return calculate(argument)
    if name == "remember":
        key, _, value = argument.partition("=")
        memory[key] = int(value)
        return len(memory)
    if argument not in memory:
        raise KeyError(argument)
    return memory[argument]


def run_agent(number: int) -> Outcome:
    memory: dict[str, int] = {}
    seed = next_seed(number)
    done, retries, check = 0, 0, 0
    for step in range(STEPS):
        seed = next_seed(seed)
        tool = TOOLS[seed // 1024 % 4]
        n = seed // 4096 % 50
        if tool == "calculate":
            argument = f"{n} {step} + {n % 7} *"
        elif tool == "remember":
            argument = f"k{n % 5}={n}"
        elif tool == "recall":
            argument = f"k{n % 5}"
        else:
            argument = "topic " + "x" * (n % 9)
        # A tool call goes through JSON, as between a model and its tools.
        message = json.dumps({"tool": tool, "argument": argument})
        call: dict[str, str] = json.loads(message)
        for attempt in range(2):
            try:
                result = call_tool(call["tool"], call["argument"], memory, attempt)
                check = (check * 31 + result) % 1000000007
                done += 1
                break
            except (TimeoutError, KeyError):
                retries += 1
    return Outcome(done, retries, check)


def run_many(first: int, last: int) -> Outcome:
    total = Outcome(0, 0, 0)
    for number in range(first, last):
        one = run_agent(number)
        total.done += one.done
        total.retries += one.retries
        total.check = (total.check + one.check) % 1000000007
    return total


def main() -> None:
    agents, threads = int(sys.argv[1]), int(sys.argv[2])
    begin = time.perf_counter()
    edges = [agents * i // threads for i in range(threads + 1)]
    if threads == 1:
        parts = [run_many(0, agents)]
    else:
        with Pool(threads) as pool:
            parts = pool.starmap(run_many, [(edges[i], edges[i + 1]) for i in range(threads)])
    print("agents", agents, "done", sum(p.done for p in parts), "retries", sum(p.retries for p in parts))
    print("check", sum(p.check for p in parts) % 1000000007)
    print(time.perf_counter() - begin, file=sys.stderr)


if __name__ == "__main__":
    main()
