# N-Queens: counts all solutions by backtracking.
class Board:
    def __init__(self, n: int) -> None:
        self.n: int = n
        self.cols: list[bool] = [False] * n
        self.down: list[bool] = [False] * (2 * n)
        self.up: list[bool] = [False] * (2 * n)
        self.place: list[int] = [0] * n
        self.first: list[int] = []
        self.tried: int = 0

    def solve(self, row: int) -> int:
        if row == self.n:
            if len(self.first) == 0:
                self.first = self.place[:]
            return 1
        found = 0
        for col in range(self.n):
            self.tried += 1
            d = row - col + self.n
            u = row + col
            if self.cols[col] or self.down[d] or self.up[u]:
                continue
            self.cols[col] = True
            self.down[d] = True
            self.up[u] = True
            self.place[row] = col
            found += self.solve(row + 1)
            self.cols[col] = False
            self.down[d] = False
            self.up[u] = False
        return found


def main() -> None:
    for n in range(4, 12):
        board = Board(n)
        count = board.solve(0)
        print(f"n={n} solutions={count} tried={board.tried} first={board.first}")


main()
