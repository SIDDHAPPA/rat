# Huffman codes. Packs a text into bits and unpacks it again.
import heapq


class Tree:
    def __init__(self, letter: str, left: int, right: int) -> None:
        self.letter: str = letter
        self.left: int = left
        self.right: int = right


def make_text(n: int) -> str:
    words = ["the", "rat", "runs", "over", "a", "sleeping", "python", "and", "eats", "rusty", "cheese"]
    out: list[str] = []
    seed = 5
    for _ in range(n):
        seed = (seed * 48271) % 2147483647
        out.append(words[seed % 101 % len(words)])
    return " ".join(out)


def build(text: str) -> list[Tree]:
    counts: dict[str, int] = {}
    for c in text:
        counts[c] = counts.get(c, 0) + 1
    trees: list[Tree] = []
    heap: list[tuple[int, int]] = []
    for letter in sorted(counts.keys()):
        heapq.heappush(heap, (counts[letter], len(trees)))
        trees.append(Tree(letter, -1, -1))
    while len(heap) > 1:
        count_a, a = heapq.heappop(heap)
        count_b, b = heapq.heappop(heap)
        heapq.heappush(heap, (count_a + count_b, len(trees)))
        trees.append(Tree("", a, b))
    return trees


def fill_codes(trees: list[Tree], at: int, code: str, codes: dict[str, str]) -> None:
    if trees[at].left == -1:
        codes[trees[at].letter] = code
        return
    fill_codes(trees, trees[at].left, code + "0", codes)
    fill_codes(trees, trees[at].right, code + "1", codes)


def decode(trees: list[Tree], bits: str) -> str:
    out: list[str] = []
    root = len(trees) - 1
    at = root
    for bit in bits:
        at = trees[at].left if bit == "0" else trees[at].right
        if trees[at].left == -1:
            out.append(trees[at].letter)
            at = root
    return "".join(out)


def main() -> None:
    text = make_text(1000000)
    trees = build(text)
    codes: dict[str, str] = {}
    fill_codes(trees, len(trees) - 1, "", codes)
    bits = "".join([codes[c] for c in text])
    print("letters:", len(text), "bits:", len(bits))
    print(f"size: {len(bits) / (8 * len(text)) * 100:.2f}% of the text")
    for letter in sorted(codes.keys()):
        print(f"  '{letter}' {codes[letter]}")
    print("same after unpacking:", decode(trees, bits) == text)


main()
