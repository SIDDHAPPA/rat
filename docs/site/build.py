"""Builds the website from the Markdown pages in docs/. Needs only Python.

    python3 docs/site/build.py [OUTPUT_FOLDER]     (default: docs/_site)
"""
import html
import json
import os
import posixpath
import re
import shutil
import sys

SITE = os.path.dirname(os.path.abspath(__file__))
DOCS = os.path.dirname(SITE)
ROOT = os.path.dirname(DOCS)
REPO = "https://github.com/SIDDHAPPA/rat"
URL = "https://ratlang.github.io/"

# The menu: (section, first page, [(group, [pages])])
MENU = [
    ("Tutorial", "01-getting-started", [
        ("First steps", ["01-getting-started", "02-basics", "03-control-flow", "04-functions", "05-collections", "06-text"]),
        ("Building programs", ["07-classes", "08-enums-and-match", "09-types", "10-errors", "11-modules-and-files",
                               "12-concurrency"]),
    ]),
    ("How-to guides", "guides/README", [
        ("Start here", ["guides/README", "guides/from-python"]),
        ("Everyday tasks", ["guides/command-line", "guides/files", "guides/json", "guides/csv", "guides/database", "guides/text",
                            "guides/dates", "guides/logging", "guides/internet", "guides/web"]),
        ("Better programs", ["guides/data-structures", "guides/testing", "guides/debugging", "guides/packages", "guides/python-packages", "guides/speed", "guides/parallel"]),
    ]),
    ("Library", "14-standard-library", [
        ("Overview", ["14-standard-library"]),
        ("Built in, no import", ["library/functions", "library/numbers", "library/str", "library/bytes", "library/list", "library/tuple",
                                 "library/dict", "library/set", "library/file", "library/threads", "library/exceptions"]),
        ("Numbers", ["library/math", "library/random", "library/statistics", "library/fractions", "library/numpy"]),
        ("Text", ["library/re", "library/string", "library/textwrap"]),
        ("Data", ["library/collections", "library/heapq", "library/queue", "library/bisect", "library/copy", "library/dataclasses",
                  "library/datetime"]),
        ("Functions and loops", ["library/itertools", "library/functools", "library/operator"]),
        ("Files and formats", ["library/pathlib", "library/os", "library/os-path", "library/glob", "library/json",
                               "library/csv", "library/sqlite3", "library/base64", "library/hashlib", "library/hmac"]),
        ("Programs", ["library/sys", "library/argparse", "library/subprocess", "library/time", "library/logging", "library/asyncio", "library/requests",
                      "library/web"]),
    ]),
    ("Reference", "16-reference", [
        ("The language", ["16-reference", "15-differences-from-python", "compile-errors"]),
        ("Tools", ["13-tools-and-rust"]),
        ("Help", ["faq", "glossary", "changelog"]),
    ]),
]
MENU_NAMES = {"14-standard-library": "All modules", "guides/README": "All guides", "15-differences-from-python": "Differences from Python",
              "13-tools-and-rust": "The rat command and Rust", "16-reference": "Syntax and operators"}

# ---------------------------------------------------------------- code colours

KEYWORDS = set("""and as assert async await break class continue def del elif else except extern finally for from global if
import in is lambda nonlocal not or pass raise return try use while with yield match case type""".split())
CONSTANTS = {"True", "False", "None", "self"}
TYPES = set("""int float str bytes bool list dict set tuple Callable Iterator Iterable Optional Union Protocol Enum Mutex Task
File Exception""".split())
RAT_TOKEN = re.compile(r'''(?P<c>\#[^\n]*)|(?P<s>[rfbRFB]{0,2}(?:"""[\s\S]*?"""|\'\'\'[\s\S]*?\'\'\'|"(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*'))
|(?P<d>^[ ]*@[\w.]+)|(?P<n>\b(?:0[xob][\da-fA-F_]+|\d[\d_]*(?:\.\d+)?(?:e[+-]?\d+)?)\b)|(?P<w>[^\W\d]\w*)|(?P<x>[\s\S])''', re.X | re.M)
RUST_KEYWORDS = set("fn let mut pub use struct enum impl for while loop if else match return as in const static ref move where".split())


def esc(s: str) -> str:
    return html.escape(s, quote=False)


def span(kind: str, text: str) -> str:
    return f'<span class="{kind}">{esc(text)}</span>'


def fstring(text: str) -> str:
    """An f-string, with the values in braces shown as code."""
    out, at = [], 0
    for m in re.finditer(r"\{\{|\}\}|\{([^{}]*(?:\{[^{}]*\}[^{}]*)*)\}", text):
        if m[1] is None:
            continue
        out.append(span("s", text[at:m.start()]) + '<span class="e">{' + colour(m[1]) + "}</span>")
        at = m.end()
    return "".join(out) + span("s", text[at:])


def colour(code: str, keywords: set[str] = KEYWORDS) -> str:
    out, before = [], ""
    for m in RAT_TOKEN.finditer(code):
        kind, text = m.lastgroup, m[0]
        if kind == "x":
            out.append(esc(text))
        elif kind == "s" and "f" in re.match(r"\w*", text)[0].lower():
            out.append(fstring(text))
        elif kind != "w":
            out.append(span(kind, text))
        elif before in ("def", "class", "fn") and text not in keywords:
            out.append(span("f", text))
        elif text in ("match", "case", "type") and (code[:m.start()].rsplit("\n", 1)[-1].strip() or code[m.end():m.end() + 1] != " "):
            out.append(esc(text))
        elif text in keywords:
            out.append(span("k", text))
        elif text in CONSTANTS:
            out.append(span("b", text))
        elif text in TYPES or (text[0].isupper() and text[1:2].islower()):
            out.append(span("t", text))
        elif code[m.end():m.end() + 1] == "(":
            out.append(span("f", text))
        else:
            out.append(esc(text))
        if text.strip():
            before = text
    return "".join(out)


def colour_shell(code: str) -> str:
    lines = []
    for line in code.split("\n"):
        code_part, hash_, note = line.partition(" #") if " #" in line else (line, "", "")
        m = re.match(r"(\s*)(\S+)(.*)", code_part, re.S)
        shown = m[1] + span("f", m[2]) + esc(m[3]) if m else esc(code_part)
        lines.append(shown + (span("c", hash_ + note) if hash_ else ""))
    return "\n".join(lines)


def code_block(lang: str, code: str, output: str | None = None) -> str:
    code = code.rstrip("\n")
    title = ""
    if m := re.match(r"# file: (\S+)\n", code):
        title, code = m[1], code[m.end():]
    names = {"python": "Rat", "bash": "Terminal", "text": "Text", "toml": "TOML", "rust": "Rust", "json": "JSON"}
    if lang == "python":
        shown = colour(code)
    elif lang == "bash":
        shown = colour_shell(code)
    elif lang == "rust":
        shown = colour(code, RUST_KEYWORDS)
    else:
        shown = esc(code)
    kind = "code" + (" plain" if lang not in ("python", "bash", "rust") else "")
    head = f'<figcaption>{esc(title or names.get(lang, lang))}</figcaption>' if title or lang != "text" else ""
    body = f'<div class="{kind}">{head}<pre tabindex="0"><code>{shown}</code></pre></div>'
    if output is not None:
        output = output.rstrip("\n")
        bad = output.startswith("error:") or "RatError" in output
        label = "Rat refuses to compile this" if output.startswith("error:") else "Stops with an error" if bad else "Output"
        body += f'<div class="output{" bad" if bad else ""}"><span class="label">{label}</span><pre tabindex="0"><samp>{esc(output)}</samp></pre></div>'
    return f'<figure class="example">{body}</figure>'


# ---------------------------------------------------------------- Markdown

def slug(text: str) -> str:
    text = re.sub(r"[^\w\- ]", "", text.lower().replace("`", ""))
    return text.strip().replace(" ", "-")


class Page:
    def __init__(self, name: str) -> None:
        self.name = name
        self.source = f"docs/{name}.md"
        path = os.path.join(DOCS, name + ".md")
        if name == "changelog":
            self.source, path = "CHANGELOG.md", os.path.join(ROOT, "CHANGELOG.md")
        with open(path, encoding="utf-8") as f:
            self.text = f.read()
        self.out = "guides/index.html" if name == "guides/README" else name + ".html"
        self.headings: list[tuple[int, str, str]] = []
        self.records: list[dict[str, str]] = []
        title = re.search(r"^# (?:\d+\. )?(.*)$", self.text, re.M)
        self.title = title[1] if title else name
        self.body = self.render(re.sub(r"^Next: \[.*\]\(.*\)\n?", "", self.text, flags=re.M))
        first = re.search(r"^(?![#<`|\-\s]).+", self.text[title.end():] if title else self.text, re.M)
        self.summary = plain(first[0]) if first else ""

    def root(self) -> str:
        return "../" * self.out.count("/")

    # A link to another page of the guide, or to a file of the repository.
    def href(self, target: str) -> str:
        if re.match(r"[a-z]+:", target) or target.startswith("#"):
            return target
        path, _, part = target.partition("#")
        full = posixpath.normpath(posixpath.join(posixpath.dirname(self.source), path))
        part = "#" + part if part else ""
        if full in SOURCES:
            return self.root() + SOURCES[full] + part
        return f"{REPO}/blob/main/{full}{part}"

    def inline(self, text: str) -> str:
        kept: list[str] = []

        def keep(shown: str) -> str:
            kept.append(shown)
            return f"\0{len(kept) - 1}\0"

        def code(m: re.Match[str]) -> str:
            inner = m[2].strip() if len(m[1]) > 1 else m[2]
            return keep(f"<code>{esc(inner)}</code>")

        text = re.sub(r"(`+)(.+?)\1", code, text)
        text = re.sub(r"\\([|*_`\\])", lambda m: keep(m[1]), text)
        text = esc(text)
        text = re.sub(r"\[([^\]]+)\]\(([^)\s]+)\)", lambda m: f'<a href="{html.escape(self.href(html.unescape(m[2])))}">{m[1]}</a>', text)
        text = re.sub(r"(?<![\"=>])(https?://[^\s<)]+[^\s<).,])(?![^<]*</a>)", r'<a href="\1">\1</a>', text)
        text = re.sub(r"\*\*(.+?)\*\*", r"<strong>\1</strong>", text)
        text = re.sub(r"(?<![\w*])\*([^*\s][^*]*)\*", r"<em>\1</em>", text)
        while "\0" in text:
            text = re.sub(r"\0(\d+)\0", lambda m: kept[int(m[1])], text)
        return text

    def heading(self, level: int, text: str) -> str:
        text = re.sub(r"^\d+\. ", "", text) if level == 1 else text
        if level == 1:
            return f"<h1>{self.inline(text)}</h1>"
        sig = re.fullmatch(r"`([\w.]+)(.*)`", text)
        is_sig = level == 3 and sig and (sig[2][:1] in ("(", "[", ":") or sig[2] == "")
        ident = sig[1] if is_sig else slug(text)
        while any(ident == h[1] for h in self.headings):
            ident += "-1"
        self.headings.append((level, ident, sig[1] + ("()" if "(" in sig[2] else "") if is_sig else plain(text)))
        self.records.append({"t": self.headings[-1][2], "u": f"{self.out}#{ident}", "b": "", "k": "f" if is_sig else "h"})
        link = f'<a class="anchor" href="#{ident}" aria-label="Link to this section">#</a>'
        if is_sig:
            head, dot, last = sig[1].rpartition(".")
            shown = f'<span class="owner">{head}{dot}</span><span class="name">{last}</span>' + colour(sig[2])
            return f'<h3 class="sig" id="{ident}"><code>{shown}</code>{link}</h3>'
        return f'<h{level} id="{ident}">{self.inline(text)}{link}</h{level}>'

    def note(self, text: str) -> None:
        if not self.records:
            self.records.append({"t": self.title, "u": self.out, "b": "", "k": "p"})
        self.records[-1]["b"] += " " + plain(text)

    def render(self, text: str) -> str:
        text = re.sub(r"<!--.*?-->\n?", "", text, flags=re.S)
        lines, out, i = text.split("\n"), [], 0
        while i < len(lines):
            line = lines[i]
            if not line.strip():
                i += 1
            elif m := re.match(r"```(\w*)", line):
                end = lines.index("```", i + 1)
                code, i, output = "\n".join(lines[i + 1:end]), end + 1, None
                if m[1] == "python" and lines[i:i + 2] == ["", "```text"]:
                    end = lines.index("```", i + 2)
                    output, i = "\n".join(lines[i + 2:end]), end + 1
                out.append(code_block(m[1] or "text", code, output))
                self.note(re.sub(r"[^\w.]+", " ", code) if m[1] == "python" else "")
            elif m := re.match(r"(#+) (.*)", line):
                out.append(self.heading(len(m[1]), m[2]))
                i += 1
            elif line.startswith("|"):
                rows = []
                while i < len(lines) and lines[i].startswith("|"):
                    rows.append([c.strip() for c in re.split(r"(?<!\\)\|", lines[i].strip()[1:-1])])
                    i += 1
                out.append(self.table(rows))
            elif line.startswith(">"):
                quote = []
                while i < len(lines) and lines[i].startswith(">"):
                    quote.append(lines[i].lstrip("> "))
                    i += 1
                self.note(" ".join(quote))
                kind = "warning" if quote[0].startswith("**Careful") else "tip"
                out.append(f'<aside class="{kind}">{self.inline(" ".join(quote))}</aside>')
            elif re.match(r"(-|\d+\.) ", line):
                items, tag = [], "ul" if line[0] == "-" else "ol"
                while i < len(lines) and (re.match(r"(-|\d+\.) ", lines[i]) or lines[i].startswith("  ")):
                    if lines[i].startswith("  "):
                        items[-1] += "\n" + lines[i].strip()
                    else:
                        items.append(re.sub(r"^(-|\d+\.) ", "", lines[i]))
                    i += 1
                self.note(" ".join(items))
                shown = []
                for item in items:
                    head, *nested = re.split(r"\n- ", item)
                    inner = "".join(f"<li>{self.inline(n)}</li>" for n in nested)
                    shown.append(f"<li>{self.inline(head)}{f'<ul>{inner}</ul>' if inner else ''}</li>")
                out.append(f"<{tag}>{''.join(shown)}</{tag}>")
            else:
                paragraph = []
                while i < len(lines) and lines[i].strip() and not re.match(r"```|#+ |\||>|(-|\d+\.) ", lines[i]):
                    paragraph.append(lines[i])
                    i += 1
                self.note(" ".join(paragraph))
                out.append(f"<p>{self.inline(' '.join(paragraph))}</p>")
        return "\n".join(out)

    def table(self, rows: list[list[str]]) -> str:
        head, align, body = rows[0], rows[1], rows[2:]
        right = [a.endswith(":") for a in align]
        cell = lambda tag, c, k: f'<{tag}{" class=right" if right[k] else ""}>{self.inline(c)}</{tag}>'
        for row in body:
            self.note(" ".join(row))
        top = "<thead><tr>" + "".join(cell("th", c, k) for k, c in enumerate(head)) + "</tr></thead>" if any(head) else ""
        rest = "".join("<tr>" + "".join(cell("td", c, k) for k, c in enumerate(r)) + "</tr>" for r in body)
        return f'<div class="table" tabindex="0"><table>{top}<tbody>{rest}</tbody></table></div>'


def plain(text: str) -> str:
    text = re.sub(r"\[([^\]]+)\]\([^)]+\)", r"\1", text)
    return re.sub(r"\s+", " ", re.sub(r"\*\*|`|\\(?=\|)", "", text)).strip()


# ---------------------------------------------------------------- pages

ALL = [p for _, _, groups in MENU for _, pages in groups for p in pages]
SOURCES = {f"docs/{p}.md": ("guides/index.html" if p == "guides/README" else p + ".html") for p in ALL}
SOURCES["CHANGELOG.md"] = SOURCES.pop("docs/changelog.md")
SOURCES["docs/README.md"] = "index.html"


def shell(title: str, description: str, root: str, path: str, main: str, section: str = "", side: str = "", kind: str = "") -> str:
    top = "".join(f'<a href="{root}{SOURCES.get(f"docs/{first}.md")}"{" aria-current=true" if name == section else ""}>{name}</a>'
                  for name, first, _ in MENU)
    with open(os.path.join(SITE, "template.html"), encoding="utf-8") as f:
        page = f.read()
    values = {"title": esc(title), "description": html.escape(description[:200]), "root": root, "url": URL + path, "top": top,
              "side": side, "main": main, "kind": kind, "repo": REPO, "version": VERSION}
    return re.sub(r"\{\{(\w+)\}\}", lambda m: values[m[1]], page)


def side_menu(page: Page | None, pages: dict[str, Page], root: str) -> str:
    out = []
    for name, _, groups in MENU:
        here = page is not None and any(page.name in ps for _, ps in groups)
        inner = ""
        for group, names in groups:
            items = "".join(
                f'<li><a href="{root}{pages[n].out}"{" aria-current=page" if page and n == page.name else ""}>'
                f'{esc(MENU_NAMES.get(n, plain(pages[n].title)))}</a></li>' for n in names)
            inner += f"<h3>{group}</h3><ul>{items}</ul>"
        out.append(f'<details class="section{" here" if here else ""}"{" open" if here else ""}><summary>{name}</summary>{inner}</details>')
    return "".join(out)


def article(page: Page, pages: dict[str, Page]) -> str:
    root, order = page.root(), ALL
    section = next(name for name, _, groups in MENU for _, ps in groups if page.name in ps)
    at = order.index(page.name)
    near = []
    for step, label in ((-1, "Previous"), (1, "Next")):
        if 0 <= at + step < len(order):
            other = pages[order[at + step]]
            near.append(f'<a class="{label.lower()}" href="{root}{other.out}"><span>{label}</span>{esc(plain(other.title))}</a>')
    toc = "".join(f'<li class="l{level}"><a href="#{ident}">{esc(text)}</a></li>' for level, ident, text in page.headings if level < 4)
    toc = f'<nav class="toc" aria-label="On this page"><h2>On this page</h2><ul>{toc}</ul></nav>' if len(page.headings) > 1 else ""
    main = (f'<article>{page.body}<footer><nav class="near" aria-label="Pages">{"".join(near)}</nav>'
            f'<p class="edit"><a href="{REPO}/edit/main/{page.source}">Improve this page on GitHub</a></p></footer></article>{toc}')
    title = plain(page.title)
    return shell(f"{title} | Rat", page.summary, root, page.out, main, section, side_menu(page, pages, root), "reading")


def home(pages: dict[str, Page]) -> str:
    with open(os.path.join(SITE, "home.md"), encoding="utf-8") as f:
        blocks = re.findall(r"## (.*?)\n.*?```python\n(.*?)```\n\n```text\n(.*?)```", f.read(), re.S)
    tabs = panels = ""
    for k, (name, code, output) in enumerate(blocks):
        chosen = k == 0
        tabs += (f'<button role="tab" id="tab{k}" aria-controls="panel{k}" aria-selected="{str(chosen).lower()}"'
                 f'{"" if chosen else " tabindex=-1"}>{esc(name)}</button>')
        bad = output.startswith("error:")
        panels += (f'<div role="tabpanel" id="panel{k}" aria-labelledby="tab{k}"{"" if chosen else " hidden"}>'
                   f'<pre tabindex="0"><code>{colour(code.rstrip())}</code></pre>'
                   f'<pre class="{"said bad" if bad else "said"}" tabindex="0"><samp>{esc(output.rstrip())}</samp></pre></div>')
    with open(os.path.join(ROOT, "README.md"), encoding="utf-8") as f:
        rows = re.findall(r"^\| ([^|]+) \| ([\d.]+) ms \| ([\d.]+) ms \| \*\*([\d.]+)x\*\* \|$", f.read(), re.M)
    most = max(float(r[3]) for r in rows)
    bars = "".join(
        f'<tr><th scope="row">{esc(re.sub(r" [(].*", "", n))}</th><td class="right">{p} ms</td><td class="right">{r} ms</td>'
        f'<td class="bar"><span style="--w:{float(x) / most:.3f}"><i></i>{x}×</span></td></tr>'
        for n, p, r, x in sorted(rows, key=lambda r: -float(r[3])))
    with open(os.path.join(SITE, "home.html"), encoding="utf-8") as f:
        main = f.read()
    for key, value in {"tabs": tabs, "panels": panels, "bars": bars, "repo": REPO,
                       "modules": str(sum(p.startswith("library/") for p in ALL))}.items():
        main = main.replace("{{" + key + "}}", value)
    return shell("Rat programming language", "Rat is a compiled programming language with Python's syntax. Tutorial, how-to guides, "
                 "library and language reference.", "", "", main, side=side_menu(None, pages, ""), kind="home")


def main() -> None:
    out = os.path.abspath(sys.argv[1]) if len(sys.argv) > 1 else os.path.join(DOCS, "_site")
    pages = {name: Page(name) for name in ALL}
    for page in pages.values():
        write(out, page.out, article(page, pages))
    write(out, "index.html", home(pages))
    lost = '<article><h1>There is no page here</h1><p>The address may have changed. Search for what you need, or start from the <a href="/">home page</a>.</p></article>'
    write(out, "404.html", shell("Page not found | Rat", "", "/", "404.html", lost, side=side_menu(None, pages, "/"), kind="reading"))
    index = []
    for page in pages.values():
        section = next(name for name, _, groups in MENU for _, ps in groups if page.name in ps)
        if not page.records or page.records[0]["k"] != "p":
            page.records.insert(0, {"t": "", "u": page.out, "b": "", "k": "p"})
        page.records[0]["t"] = plain(page.title)
        for r in page.records:
            index.append([r["t"], r["u"], r["b"].strip()[:600], r["k"], plain(page.title), section])
    write(out, "search.js", "ratSearch=" + json.dumps(index, ensure_ascii=False, separators=(",", ":")))
    for name in ("style.css", "site.js", "icon.svg"):
        shutil.copy(os.path.join(SITE, name), os.path.join(out, name))
    shutil.copy(os.path.join(DOCS, "check_examples.py"), os.path.join(out, "check_examples.py"))
    write(out, "sitemap.xml", '<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">'
          + "".join(f"<url><loc>{URL}{p}</loc></url>" for p in ["", *(q.out for q in pages.values())]) + "</urlset>\n")
    write(out, ".nojekyll", "")
    print(f"{len(pages) + 2} pages in {out}")


def write(out: str, name: str, text: str) -> None:
    path = os.path.join(out, name)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as f:
        f.write(text)


with open(os.path.join(ROOT, "Cargo.toml"), encoding="utf-8") as cargo:
    VERSION = re.search(r'^version = "(.*)"', cargo.read(), re.M)[1]
if __name__ == "__main__":
    main()
