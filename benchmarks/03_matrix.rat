# Matrix power, and a determinant by Gaussian elimination, modulo a prime.
MOD = 1000000007


def make(n: int, seed: int) -> list[list[int]]:
    rows: list[list[int]] = []
    for _ in range(n):
        row: list[int] = []
        for _ in range(n):
            seed = (seed * 48271) % 2147483647
            row.append(seed % 1000)
        rows.append(row)
    return rows


def multiply(a: list[list[int]], b: list[list[int]]) -> list[list[int]]:
    n = len(a)
    out = [[0] * n for _ in range(n)]
    for i in range(n):
        for j in range(n):
            total = 0
            for k in range(n):
                total = (total + a[i][k] * b[k][j]) % MOD
            out[i][j] = total
    return out


def power(m: list[list[int]], e: int) -> list[list[int]]:
    n = len(m)
    result = [[1 if i == j else 0 for j in range(n)] for i in range(n)]
    base = m
    while e > 0:
        if e % 2 == 1:
            result = multiply(result, base)
        base = multiply(base, base)
        e //= 2
    return result


def determinant(source: list[list[int]]) -> int:
    m = [row[:] for row in source]
    n = len(m)
    det = 1
    for c in range(n):
        pivot = c
        while pivot < n and m[pivot][c] == 0:
            pivot += 1
        if pivot == n:
            return 0
        if pivot != c:
            m[c], m[pivot] = m[pivot], m[c]
            det = MOD - det
        det = det * m[c][c] % MOD
        inverse = pow(m[c][c], MOD - 2, MOD)
        for r in range(c + 1, n):
            factor = m[r][c] * inverse % MOD
            for k in range(c, n):
                m[r][k] = (m[r][k] - factor * m[c][k]) % MOD
    return det


def main() -> None:
    m = make(100, 7)
    p = power(m, 1000)
    print("trace of m^1000:", sum([p[i][i] for i in range(len(p))]) % MOD)
    print("corner:", p[0][:4])
    print("det(m):", determinant(m))
    print("det(m^1000) == det(m)^1000:", determinant(p) == pow(determinant(m), 1000, MOD))
    print("det of 200x200:", determinant(make(200, 99)))


main()
