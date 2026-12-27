# AVL tree: a search tree that keeps itself balanced.
class Node:
    def __init__(self, key: int) -> None:
        self.key: int = key
        self.height: int = 1
        self.left: Node | None = None
        self.right: Node | None = None


def height(n: Node | None) -> int:
    return 0 if n is None else n.height


def update(n: Node) -> None:
    n.height = 1 + max(height(n.left), height(n.right))


def rotate_right(n: Node) -> Node:
    top = n.left
    if top is None:
        return n
    n.left = top.right
    top.right = n
    update(n)
    update(top)
    return top


def rotate_left(n: Node) -> Node:
    top = n.right
    if top is None:
        return n
    n.right = top.left
    top.left = n
    update(n)
    update(top)
    return top


def balance(n: Node) -> Node:
    update(n)
    diff = height(n.left) - height(n.right)
    if diff > 1:
        left = n.left
        if left is not None and height(left.left) < height(left.right):
            n.left = rotate_left(left)
        return rotate_right(n)
    if diff < -1:
        right = n.right
        if right is not None and height(right.right) < height(right.left):
            n.right = rotate_right(right)
        return rotate_left(n)
    return n


def insert(n: Node | None, key: int) -> Node:
    if n is None:
        return Node(key)
    if key < n.key:
        n.left = insert(n.left, key)
    elif key > n.key:
        n.right = insert(n.right, key)
    else:
        return n
    return balance(n)


def contains(root: Node | None, key: int) -> bool:
    cur = root
    while cur is not None:
        if key == cur.key:
            return True
        cur = cur.left if key < cur.key else cur.right
    return False


def in_order(n: Node | None, out: list[int]) -> None:
    if n is not None:
        in_order(n.left, out)
        out.append(n.key)
        in_order(n.right, out)


def main() -> None:
    root: Node | None = None
    seed = 2024
    for _ in range(150000):
        seed = (seed * 48271) % 2147483647
        root = insert(root, seed % 1000000)
    for key in range(20000):
        root = insert(root, key)
    keys: list[int] = []
    in_order(root, keys)
    print("nodes:", len(keys), "height:", height(root))
    print("sorted:", keys == sorted(keys), "sum:", sum(keys))
    hits = 0
    for key in range(0, 1000000, 5):
        if contains(root, key):
            hits += 1
    print("found:", hits)


main()
