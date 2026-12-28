# Document engine: Rat, Python and Rust compared

A test of Rat on work from AI platforms. No model is called, so this says nothing about the speed of a model.

- **Documents** (`engine`): reads documents as JSON, checks and cleans them, drops copies, counts words, and cuts the text into chunks for embeddings. The chunks are JSON too.
- **Graph** (`graph`): distances, groups and PageRank in a graph with 300,000 nodes. Python runs the same file as Rat.
- **Agents** (`agents`): 100,000 agents with 20 steps each, with tool calls as JSON, failures, retries and a memory.
- **Together** (`pipeline.py`): Python starts the Rat engine and goes on with its chunks.

## Run it

You need Python, Rust, and Rat 1.0.3 or newer.

```bash
python3 compare.py 20000
```

`python3 compare.py 1000000` is the full test. It takes about 3 minutes and 1.5 GB of disk space.

```bash
python3 pipeline.py data/docs_20000.jsonl "vector database memory"
```

## Results

Apple M5 with 10 cores, macOS, Python 3.14.8, and Rat with the improvements after 1.0.3 (see the [changelog](../../CHANGELOG.md)). All three languages gave exactly the same output. Times are in seconds for the whole program. The documents ran once for each row, the others three times, and the best counts.

| Work | Workers | Python | Rat | Rust | Rat against Python |
|---|---|---|---|---|---|
| 1,000,000 documents | 1 | 31.7 | 22.1 | 11.0 | 1.4 times as fast |
| 1,000,000 documents | 8 | 7.3 | 5.1 | 3.1 | 1.4 times as fast |
| Graph | 1 | 1.23 | 0.13 | 0.06 | 9.4 times as fast |
| Agents | 1 | 3.91 | 0.84 | 0.74 | 4.7 times as fast |
| Agents | 8 | 0.96 | 0.23 | 0.27 | 4.2 times as fast |

Memory in MB, with all processes together:

| Work | Workers | Python | Rat | Rust |
|---|---|---|---|---|
| 1,000,000 documents | 1 | 155 | 75 | 45 |
| 1,000,000 documents | 8 | 609 | 172 | 116 |
| Graph | 1 | 158 | 71 | 35 |
| Agents | 8 | 198 | 6 | 3 |

Time for one document in µs, with 1 worker:

| | Half are faster than | 95% | 99% |
|---|---|---|---|
| Python | 30 | 44 | 68 |
| Rat | 21 | 31 | 38 |
| Rust | 10 | 16 | 17 |

The documents gain little because Python's `json`, `split` and `join` are written in C already.

`engine.py` uses `blake2b` to find copies, because `hash` differs between Python's processes. Rat and Rust use their own hashes.
