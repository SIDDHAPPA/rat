import array, builtins, collections, copy, gc, importlib, operator, os, signal, socket, struct, sys

port, token, folder, known = os.environ.pop("RAT_PYTHON_LINK").split("|", 3)
known = set(known.split(","))
signal.signal(signal.SIGINT, signal.SIG_DFL)
sys.argv = [""]
if sys.path and sys.path[0] == "":
    sys.path[0] = folder
link = socket.create_connection(("127.0.0.1", int(port)))
link.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
link.sendall(token.encode())
from_rat = link.makefile("rb", 1 << 16)


def read(size):
    """The next bytes from the Rat program. Fewer means that it has ended: Windows then cuts the
    connection, which is an error here and not an empty answer."""
    try:
        return from_rat.read(size)
    except ConnectionError:
        return b""


held, count = {}, 0  # the objects that Rat has, by number
MIN, MAX = -(1 << 63), (1 << 63) - 1
NOTHING = object()
# What Rat knows about the lists that it copies (`Typed::python_watch`).
GIVEN_CHANGED, GIVEN_USED, GOT_CHANGED, GOT_USED = 1, 2, 4, 8
watched = {}  # numbers of objects, with the marks, the object that they come from, and the call
kept = {}  # lists that Python and Rat both have, with what was in them, by the number of the call
SLICE, DOTS, TYPE = "\0slice", "\0...", "\0type"


def write(v, out):
    """Plain values go as they are, all others as a number that stands for them."""
    global count
    t = type(v)
    if v is None:
        out.append(b"N")
    elif t is bool:
        out.append(b"T" if v else b"F")
    elif t is int and MIN <= v <= MAX:
        out.append(b"i" + v.to_bytes(8, "little", signed=True))
    elif t is float:
        out.append(b"f" + struct.pack("<d", v))
    elif t is str:
        text(v, b"s", out)
    elif t is bytes:
        out.append(b"b" + struct.pack("<Q", len(v)) + v)
    elif t is tuple:
        out.append(b"t" + struct.pack("<Q", len(v)))
        for x in v:
            write(x, out)
    elif v is NOTHING:
        out.append(b"X")
    elif t is Items:
        items(v.items, b"l", out)
    elif t is Pairs:
        out.append(b"d" + struct.pack("<Q", len(v.of)))
        for k, x in v.of.items():
            write(k, out)
            write(x, out)
    elif t is Unique:
        items(v.items, b"e", out)
    else:
        count += 1
        held[count] = v
        out.append(b"h" + struct.pack("<Q", count))


def text(s, tag, out):
    b = s.encode("utf-8", "replace")
    out.append(tag + struct.pack("<Q", len(b)) + b)


class Items:
    def __init__(self, items):
        self.items = items


class Unique(Items):
    pass


class Pairs:
    def __init__(self, of):
        self.of = of


def items(xs, tag, out):
    kinds = set(map(type, xs))
    if tag == b"l" and kinds == {float}:
        out.append(b"D" + struct.pack("<Q", len(xs)) + numbers("d", xs))
        return
    if tag == b"l" and kinds == {int} and min(xs) >= MIN and max(xs) <= MAX:
        out.append(b"Q" + struct.pack("<Q", len(xs)) + numbers("q", xs))
        return
    out.append(tag + struct.pack("<Q", len(xs)))
    for x in xs:
        write(x, out)


def numbers(kind, xs):
    a = array.array(kind, xs)
    if sys.byteorder == "big":
        a.byteswap()
    return a.tobytes()


class Message:
    def __init__(self, data):
        self.data, self.at, self.given, self.numbers = data, 0, [], []

    def take(self, n):
        self.at += n
        return self.data[self.at - n : self.at]

    def size(self):
        return struct.unpack("<Q", self.take(8))[0]

    def value(self):
        tag = self.take(1)
        if tag == b"N":
            return None
        if tag in b"TF":
            return tag == b"T"
        if tag == b"i":
            return int.from_bytes(self.take(8), "little", signed=True)
        if tag == b"f":
            return struct.unpack("<d", self.take(8))[0]
        if tag == b"h":
            self.numbers.append(self.size())
            return held[self.numbers[-1]]
        n = self.size()
        if tag == b"s":
            return self.take(n).decode("utf-8")
        if tag == b"b":
            return self.take(n)
        if tag in b"DQ":
            a = array.array("d" if tag == b"D" else "q")
            a.frombytes(self.take(8 * n))
            if sys.byteorder == "big":
                a.byteswap()
            v = a.tolist()
        elif tag == b"d":
            v = {}
            for _ in range(n):
                k = self.value()
                v[k] = self.value()
        else:
            v = [self.value() for _ in range(n)]
            if tag == b"t":
                if n == 4 and type(v[0]) is str and v[0] == SLICE:
                    return slice(*v[1:])
                if n == 1 and type(v[0]) is str and v[0] == DOTS:
                    return ...
                if n == 2 and type(v[0]) is str and v[0] == TYPE:
                    return getattr(builtins, v[1])
                return tuple(v)
            if tag == b"e":
                v = set(v)
        self.given.append((v, v.copy()))
        return v

    def check(self):
        """Rat's own lists don't see what Python does with its copies."""
        for v, before in self.given:
            if not is_same(v, before):
                kind = type(v).__name__
                raise RuntimeError(
                    f"Python changed a {kind} of the Rat program, but it only gets a copy, so the change would be lost. "
                    f"Use a {kind} that Python made"
                )


def is_same(v, before):
    if type(v) is dict:
        return len(v) == len(before) and all(map(operator.is_, v, before)) and all(map(operator.is_, v.values(), before.values()))
    if type(v) is set:
        return v == before
    return len(v) == len(before) and all(map(operator.is_, v, before))


def lost(v):
    kind = type(v).__name__
    return RuntimeError(
        f"Python and the Rat program both have this {kind}, but Rat has a copy, so a change would be lost. "
        f"Write `copy.deepcopy(...)` for a copy, or leave the {kind} in Python: use it without a type of its own"
    )


def refs(all, i):
    return sys.getrefcount(all[i])


ONE = refs([[]], 0)  # for an object that nothing else has


def watch_given(lists, marks, own):
    """Looks for lists of Rat that Python still has after it did its work."""
    for again in (False, True):
        inner = collections.Counter(id(x) for v in lists for x in (v.values() if type(v) is dict else v) if type(x) in (list, dict, set))
        found = [i for i in range(len(lists)) if refs(lists, i) > ONE + inner[id(lists[i])]]
        if not found:
            return
        if not again:
            gc.collect()
    for i in found:
        both_have(lists[i], marks & GIVEN_CHANGED, own + 1)


def both_have(v, is_changed, own):
    if is_changed:
        raise lost(v)
    kept.setdefault(own, []).append((v, v.copy()))


def is_shared(n):
    """Does Python have the object n, too? The list that it comes from doesn't count."""
    outer = watched[n][1]
    return refs(held, n) > ONE + (outer in held)


def check_kept(numbers):
    for n in numbers:
        for v, before in kept.get(n, ()):
            if not is_same(v, before):
                raise lost(v)


def import_(module, name):
    if name == "":
        return __import__(module)
    m = importlib.import_module(module)
    if name == ".":
        return m
    try:
        return getattr(m, name)
    except AttributeError:
        try:
            return importlib.import_module(f"{module}.{name}")
        except ModuleNotFoundError:
            raise ImportError(f"cannot import name '{name}' from '{module}'") from None


def as_(v, kind):
    """The value of `v` as a value of Rat, where the program says that it has this type."""
    if getattr(v, "shape", None) == () and hasattr(v, "item"):
        v = v.item()
    if kind == "bool":
        return v if type(v) is bool else NOTHING
    if kind == "int":
        if isinstance(v, bool) or not hasattr(v, "__index__"):
            return NOTHING
        v = operator.index(v)
        if not MIN <= v <= MAX:
            raise OverflowError("this Python int needs more than 64 bits")
        return int(v)
    if kind == "float":
        return float(v) if isinstance(v, (float, int)) and not isinstance(v, bool) else NOTHING
    if kind == "str":
        return str.__str__(v) if isinstance(v, str) else NOTHING
    if kind == "bytes":
        return bytes(v) if isinstance(v, bytes) else NOTHING
    if kind == "list":
        return Items(list(v)) if isinstance(v, list) else NOTHING
    if kind == "tuple":
        return tuple(v) if isinstance(v, tuple) else NOTHING
    if kind == "set":
        return Unique(list(v)) if isinstance(v, (set, frozenset)) else NOTHING
    return Pairs(dict(v)) if isinstance(v, dict) else NOTHING


def is_a(v, name):
    return isinstance(v, getattr(builtins, name, ()))


def exit_(v, kind, message):
    if kind is None:
        return bool(type(v).__exit__(v, None, None, None))
    kind = getattr(builtins, kind, Exception)
    try:
        raise kind(message)
    except BaseException as e:
        return bool(type(v).__exit__(v, kind, e, e.__traceback__))


RUN = {
    "enter": lambda v: type(v).__enter__(v),
    "exit": exit_,
    "import": import_,
    "as": as_,
    "call": lambda f, args, named: f(*args, **named),
    "method": lambda v, name, args, named: getattr(v, name)(*args, **named),
    "attr": getattr,
    "setattr": setattr,
    "index": operator.getitem,
    "set": operator.setitem,
    "del": operator.delitem,
    "slice": lambda v, a, b, c: v[a:b:c],
    "len": len,
    "items": lambda v: Items(list(v)),
    "contains": operator.contains,
    "truth": bool,
    "str": str,
    "repr": repr,
    "format": format,
    "hash": hash,
    "class": lambda v: type(v).__name__,
    "is_a": is_a,
    "isa": isinstance,
    "copy": copy.deepcopy,
    "int": int,
    "float": float,
    "abs": abs,
    "round": round,
    "neg": operator.neg,
    "pos": operator.pos,
    "~": operator.invert,
}
for sign, name in {
    "+": "add", "-": "sub", "*": "mul", "/": "truediv", "//": "floordiv", "%": "mod", "**": "pow", "@": "matmul",
    "&": "and_", "|": "or_", "^": "xor", "<<": "lshift", ">>": "rshift",
}.items():
    RUN[sign] = getattr(operator, name)
    RUN[sign + "="] = getattr(operator, "i" + name.strip("_"), None) or getattr(operator, "i" + name)
for sign, name in {"<": "lt", "<=": "le", ">": "gt", ">=": "ge", "==": "eq", "!=": "ne"}.items():
    RUN[sign] = getattr(operator, name)


def run(data):
    m = Message(data)
    for _ in range(m.size()):
        n = m.size()
        held.pop(n, None)
        watched.pop(n, None)
    marks = m.take(1)[0]
    own, n = struct.unpack("<II", m.take(8))
    lists_to_check = struct.unpack(f"<{n}I", m.take(4 * n)) if n else ()
    if marks:
        # The call runs again: the lists from the last time are gone.
        kept.pop(own, None)
        kept.pop(own + 1, None)
    name = m.value()
    shared = False
    if watched and name in ("as", "items", "index", "slice", "method"):
        # The number of the first argument, before anything else here has the object.
        at = m.at + 8
        first_number = struct.unpack("<Q", data[at + 1 : at + 9])[0] if data[at : at + 1] == b"h" else 0
        if first_number in watched and not marks:
            marks, _, own = watched[first_number]
            shared = name == "as" and is_shared(first_number)
    args = [m.value() for _ in range(m.size())]
    m.given = [g for g in m.given if not any(g[0] is a for a in args)] if name in ("call", "method") else m.given
    result = RUN[name](*args)
    if m.given:
        m.check()
    if marks & (GIVEN_CHANGED | GIVEN_USED) and m.given:
        lists, m.given = [g[0] for g in m.given], None
        args = None
        watch_given(lists, marks, own)
        lists = None
    if lists_to_check:
        check_kept(lists_to_check)
    if shared and type(held[first_number]) in (list, dict, set):
        both_have(held[first_number], marks & GOT_CHANGED, own)
    first = count + 1
    out = [b"\0"]
    write(result, out)
    if marks & (GOT_CHANGED | GOT_USED):
        outer = m.numbers[0] if m.numbers and name in ("as", "items", "index", "slice") else 0
        for new in range(first, count + 1):
            watched[new] = (marks & (GOT_CHANGED | GOT_USED), outer, own)
    return out


def failed(e):
    kind = type(e)
    name = next((c.__name__ for c in kind.__mro__ if c.__name__ in known and c.__module__ in ("builtins", "numpy.linalg")), "Exception")
    message = str(e)
    if isinstance(e, ModuleNotFoundError) and e.name:
        message += f". If it isn't installed: {sys.executable} -m pip install {e.name.split('.')[0]}"
    out = [b"\1"]
    text(name, b"s", out)
    text(message, b"s", out)
    return out


while True:
    head = read(8)
    if len(head) < 8:
        break
    size = struct.unpack("<Q", head)[0]
    data = read(size)
    if len(data) < size:
        break
    try:
        out = run(data)
    except SystemExit as e:
        code = e.code if isinstance(e.code, int) else 0 if e.code is None else 1
        if code == 1 and e.code != 1:
            print(e.code, file=sys.stderr)
        out = [b"\2" + (code & 255).to_bytes(1, "little")]
    except BaseException as e:
        out = failed(e)
    data = None
    for f in (sys.stdout, sys.stderr):
        try:
            f.flush()
        except (OSError, ValueError, AttributeError):
            pass
    out = b"".join(out)
    try:
        link.sendall(struct.pack("<Q", len(out)) + out)
    except ConnectionError:
        break
