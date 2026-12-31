import sys
class Box:
    count = 0
    def __init__(self, items, name="box"):
        self.items = items
        self.name = name
        Box.count += 1
    def add(self, x):
        self.items.append(x)
        return self
    def __len__(self): return len(self.items)
    def __call__(self, a, *, times=1): return (self.name + str(a)) * times
    def __enter__(self): return self
    def __exit__(self, *a): print("exit", a[0])
def gen(n):
    for i in range(n):
        yield i * i
def grow(xs):
    xs.append(1)
def keys(d): return sorted(d)
def talk(s):
    print("python says", s)
def quit(n): sys.exit(n)
def big(): return 2 ** 80
def mixed(): return [1, "a", None, 2.5, (1, [2]), {"k": [1, 2]}, {3}, b"ab"]
class Odd(Exception): pass
def odd(): raise Odd("very odd")
def larger(a, b): return max(a, b)
