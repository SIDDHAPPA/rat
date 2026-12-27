# Reads arithmetic text: a tokenizer, a recursive descent parser and an evaluator.
class Parser:
    def __init__(self, tokens: list[str], names: dict[str, int]) -> None:
        self.tokens: list[str] = tokens
        self.names: dict[str, int] = names
        self.pos: int = 0

    def peek(self) -> str:
        return self.tokens[self.pos] if self.pos < len(self.tokens) else ""

    def take(self) -> str:
        token = self.peek()
        self.pos += 1
        return token

    def expression(self) -> int:
        value = self.term()
        while self.peek() in ("+", "-"):
            if self.take() == "+":
                value += self.term()
            else:
                value -= self.term()
        return value

    def term(self) -> int:
        value = self.factor()
        while self.peek() in ("*", "/", "%"):
            op = self.take()
            right = self.factor()
            if op == "*":
                value = value * right % 1000003
            elif right == 0:
                raise ValueError("division by zero")
            elif op == "/":
                value //= right
            else:
                value %= right
        return value

    def factor(self) -> int:
        token = self.take()
        if token == "-":
            return -self.factor()
        if token == "(":
            value = self.expression()
            if self.take() != ")":
                raise ValueError("missing )")
            return value
        if token.isdigit():
            return int(token)
        if token in self.names:
            return self.names[token]
        raise ValueError(f"unexpected '{token}'")


def tokenize(text: str) -> list[str]:
    tokens: list[str] = []
    word = ""
    for c in text:
        if c.isalnum():
            word += c
            continue
        if word != "":
            tokens.append(word)
            word = ""
        if c != " ":
            tokens.append(c)
    if word != "":
        tokens.append(word)
    return tokens


def main() -> None:
    texts = [
        "1 + 2 * 3",
        "(a + b) * (a - b) / 7",
        "((x * 31 + y) % 97 - 5) * -(3 + 4 * (2 + z))",
        "100 / (y - y)",
        "(1 + 2",
        "alpha * 2 + $",
        "x * x * x + 3 * x * x + 3 * x + 1",
    ]
    totals = [0] * len(texts)
    errors: dict[str, int] = {}
    for i in range(50000):
        names = {"a": i, "b": i % 13, "x": i * 7 % 1001, "y": i % 89, "z": i % 5, "alpha": i}
        for k, text in enumerate(texts):
            try:
                totals[k] += Parser(tokenize(text), names).expression()
            except ValueError as e:
                errors[str(e)] = errors.get(str(e), 0) + 1
    for k, text in enumerate(texts):
        print(f"{text} -> {totals[k]}")
    for message, count in errors.items():
        print(f"error '{message}': {count} times")


main()
