# Rat for VS Code

Support for [Rat](https://github.com/SIDDHAPPA/rat), a compiled language with Python's syntax.

- Colours for `.rat` files
- Errors while you type
- The types of variables, shown in the code and when you point at a name
- Completion, go to definition (also in other files) and the outline
- Formatting with `rat fmt`: use **Format Document**
- A run button ▷ at the top right of the editor

## Before you start

The extension uses the `rat` program, so [install Rat](https://siddhappa.github.io/rat/01-getting-started.html) first. Without it, you only get colours.

If `rat` isn't in your `PATH` or in `~/.cargo/bin`, set `rat.path` in the settings.

## Commands

| Command | What it does |
|---|---|
| **Rat: Run File** | saves the file and runs it in the terminal |
| **Rat: Restart Language Server** | starts the error checking again, for example after you update Rat |

## Working on the extension

It is plain JavaScript without other packages, so there is nothing to build.

```bash
python3 package.py             # makes rat-language-VERSION.vsix
python3 test/run.py            # tests it in VS Code, with separate settings
```
