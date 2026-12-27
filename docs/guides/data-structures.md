# Choose a data structure

| You need | Use | Why |
|---|---|---|
| items in order | [`list`](../library/list.md) | quick at the end, and by position |
| to find something by name or number | [`dict`](../library/dict.md) | finds it at once, however large it is |
| to know if something is there | [`set`](../library/set.md) | much faster than `in` with a list |
| a few values that belong together | a [class](../07-classes.md), or a [`tuple`](../library/tuple.md) | names, or short |
| a queue | [`deque`](../library/collections.md#deque) | quick at both ends |
| always the smallest or most urgent | [`heapq`](../library/heapq.md) | no need to sort again and again |
| to count things | [`Counter`](../library/collections.md#counter) | starts at zero |
| one of several cases | an [enum](../08-enums-and-match.md) | Rat checks that you handle all of them |

## Stack

A list is a stack: `append` puts something on top, and `pop` takes it off.

```python
def balanced(text: str) -> bool:
    pairs = {")": "(", "]": "["}
    stack: list[str] = []
    for c in text:
        if c in "([":
            stack.append(c)
        elif c in pairs:
            if not stack or stack.pop() != pairs[c]:
                return False
    return not stack


print(balanced("a[b(c)]"), balanced("(]"), balanced("(("))
```

```text
True False False
```

## Linked list

```python
class Node:
    value: int
    next: Node | None = None


class Chain:
    head: Node | None = None

    def push(self, value: int) -> None:
        self.head = Node(value, self.head)

    def values(self) -> list[int]:
        found: list[int] = []
        cur = self.head
        while cur is not None:
            found.append(cur.value)
            cur = cur.next
        return found


chain = Chain()
for n in [3, 2, 1]:
    chain.push(n)
print(chain.values())
```

```text
[1, 2, 3]
```

For most programs, a `list` or `deque` is faster and shorter.

## Tree

```python
class Tree:
    key: int
    left: Tree | None = None
    right: Tree | None = None


def insert(tree: Tree | None, key: int) -> Tree:
    if tree is None:
        return Tree(key)
    if key < tree.key:
        tree.left = insert(tree.left, key)
    elif key > tree.key:
        tree.right = insert(tree.right, key)
    return tree


def in_order(tree: Tree | None) -> list[int]:
    if tree is None:
        return []
    return in_order(tree.left) + [tree.key] + in_order(tree.right)


root: Tree | None = None
for key in [5, 2, 8, 1]:
    root = insert(root, key)
print(in_order(root))
```

```text
[1, 2, 5, 8]
```

## Graph

Store the neighbours of each place in a dict. This finds the shortest way with a queue:

```python
from collections import deque


def shortest(graph: dict[str, list[str]], start: str, goal: str) -> list[str]:
    queue = deque([[start]])
    seen = {start}
    while queue:
        path = queue.popleft()
        if path[-1] == goal:
            return path
        for place in graph[path[-1]]:
            if place not in seen:
                seen.add(place)
                queue.append(path + [place])
    return []


roads = {"home": ["shop", "park"], "shop": ["home", "work"], "park": ["home", "work"], "work": ["shop", "park"]}
print(shortest(roads, "home", "work"))
```

```text
['home', 'shop', 'work']
```

If the ways have different lengths, use [`heapq`](../library/heapq.md) for the queue.
