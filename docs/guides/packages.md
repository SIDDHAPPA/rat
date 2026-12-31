# Share code with packages

A package is a folder or a git repository with `.rat` files. Rat has no central place for packages: you name the address of the repository.

> **Note:** this needs Rat 1.1.0 or newer. `rat --version` shows yours.

## Start a program

```bash
rat new shop
cd shop
rat run main.rat
```

This makes a folder with a first program and a `rat.toml`, the file that names the packages.

## Add a package

```bash
rat add https://github.com/someone/textkit --tag v1.2.0
rat add ../helpers
```

The first line gets a git repository, the second one uses a folder on your computer. Then import it like a file of your own:

<!-- skip -->
```python
import textkit
from helpers import greet

print(textkit.title("hello"), greet("Ann"))
```

`rat.toml` now says:

```toml
[packages]
textkit = { git = "https://github.com/someone/textkit", tag = "v1.2.0" }
helpers = { path = "../helpers" }
```

| Command | What it does |
|---|---|
| `rat add <git-url or folder>` | adds a package; `--name n` gives it another name |
| `rat add <git-url> --tag t` | a certain version; also `--branch b` or `--commit c` |
| `rat remove <name>` | takes a package out |
| `rat install` | gets all packages that `rat.toml` names |
| `rat install --locked` | the same, but fails if `rat.lock` doesn't fit `rat.toml`; for CI |
| `rat update [name]` | gets newer versions of all packages, or of one |

## Work in a team

`rat add` and `rat install` write the exact commit of every package to `rat.lock`. Put `rat.toml` and `rat.lock` into your repository, and leave out the folder `rat_packages`, where the code of the packages is. Everybody else runs `rat install` once and gets exactly the same code.

Installing only copies files. Nothing of a package runs until your program calls it.

## Make a package

Any repository with a `.rat` file can be one. If the package is called `textkit`, `import textkit` reads `textkit.rat` in it, and `import textkit.words` reads `words.rat`. A package can need other packages: name them in its own `rat.toml`, and they are installed too.

For packages of Python, such as pandas, see [Use Python packages](python-packages.md).
