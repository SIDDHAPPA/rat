# Sudoku solver: always fills the cell with the fewest choices first.
PUZZLES = [
    "530070000600195000098000060800060003400803001700020006060000280000419005000080079",
    "800000000003600000070090200050007000000045700000100030001000068008500010090000400",
    "000000907000420180000705026100904000050000040000507009920108000034059000507000000",
    "400000805030000000000700000020000060000080400000010000000603070500200000104000000",
    "100007090030020008009600500005300900010080002600004000300000010040000007007000300",
]


class Sudoku:
    def __init__(self, text: str) -> None:
        self.cells: list[int] = [int(c) for c in text]
        self.rows: list[int] = [0] * 9
        self.cols: list[int] = [0] * 9
        self.boxes: list[int] = [0] * 9
        self.steps: int = 0
        for i in range(81):
            if self.cells[i] > 0:
                self.flip(i, self.cells[i])

    def flip(self, i: int, value: int) -> None:
        bit = 1 << value
        self.rows[i // 9] ^= bit
        self.cols[i % 9] ^= bit
        self.boxes[i // 27 * 3 + i % 9 // 3] ^= bit

    def used(self, i: int) -> int:
        return self.rows[i // 9] | self.cols[i % 9] | self.boxes[i // 27 * 3 + i % 9 // 3]

    def solve(self) -> bool:
        self.steps += 1
        best = -1
        best_count = 10
        best_used = 0
        for i in range(81):
            if self.cells[i] == 0:
                used = self.used(i)
                count = 0
                for v in range(1, 10):
                    if used & (1 << v) == 0:
                        count += 1
                if count < best_count:
                    best = i
                    best_count = count
                    best_used = used
        if best == -1:
            return True
        for v in range(1, 10):
            if best_used & (1 << v) == 0:
                self.cells[best] = v
                self.flip(best, v)
                if self.solve():
                    return True
                self.flip(best, v)
                self.cells[best] = 0
        return False


def main() -> None:
    for number, text in enumerate(PUZZLES):
        s = Sudoku(text)
        solved = s.solve()
        print(f"puzzle {number + 1}: solved={solved} steps={s.steps}")
        for r in range(9):
            print("  " + " ".join([str(v) for v in s.cells[r * 9:r * 9 + 9]]))


main()
