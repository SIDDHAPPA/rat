# Edit distance and longest common subsequence of two texts, by dynamic programming.
def make_text(n: int, seed: int) -> str:
    letters = "ACGT"
    out: list[str] = []
    for _ in range(n):
        seed = (seed * 48271) % 2147483647
        out.append(letters[seed // 11 % 4])
    return "".join(out)


def edit_distance(a: str, b: str) -> int:
    before = list(range(len(b) + 1))
    for i, x in enumerate(a):
        row = [i + 1]
        for j, y in enumerate(b):
            cost = 0 if x == y else 1
            row.append(min(before[j + 1] + 1, row[j] + 1, before[j] + cost))
        before = row
    return before[-1]


def common(a: str, b: str) -> str:
    table = [[0] * (len(b) + 1) for _ in range(len(a) + 1)]
    for i, x in enumerate(a):
        for j, y in enumerate(b):
            if x == y:
                table[i + 1][j + 1] = table[i][j] + 1
            else:
                table[i + 1][j + 1] = max(table[i][j + 1], table[i + 1][j])
    out: list[str] = []
    i = len(a)
    j = len(b)
    while i > 0 and j > 0:
        if a[i - 1] == b[j - 1]:
            out.append(a[i - 1])
            i -= 1
            j -= 1
        elif table[i - 1][j] >= table[i][j - 1]:
            i -= 1
        else:
            j -= 1
    out.reverse()
    return "".join(out)


def main() -> None:
    a = make_text(3000, 1)
    b = make_text(2900, 2)
    print("kitten/sitting:", edit_distance("kitten", "sitting"))
    print("distance:", edit_distance(a, b))
    c = common(a, b)
    print("common length:", len(c), "starts with", c[:40])


main()
