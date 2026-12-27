# Glossary

| Word | Meaning |
|---|---|
| annotation | A type written after a name, such as `n: int`. |
| argument | A value that you give to a function when you call it. |
| async function | A function made with `async def`. It can wait while other tasks go on. |
| class | A type of your own, with fields and methods. |
| compile | To turn a program into one that the computer runs directly. Rat does this through Rust. |
| comprehension | A short way to build a list, set or dict: `[n * n for n in xs]`. |
| crate | A package of Rust code. |
| decorator | A function that changes another one; written with `@` above it. |
| dict | A collection that finds a value by its key. |
| enum | A type with a fixed number of cases, such as the lights red and green. |
| exception | A signal that something went wrong. It goes up until an `except` catches it. |
| field | A value that belongs to an object, such as `person.name`. |
| frozen | Can't be changed after it was made. |
| generator | A function with `yield`, which gives its values one at a time. |
| generic | Works with several types, such as `def first[T](xs: list[T]) -> T`. |
| iterator | Something that gives one item after the other. |
| key | What you use to find a value in a dict. |
| lambda | A small function without a name: `lambda x: x + 1`. |
| list | Items in order. |
| method | A function that belongs to a type, called with a point: `text.upper()`. |
| module | A file with code that others can import. |
| mutex | A holder for a value that several threads share, one at a time. |
| native program | A program that runs without another one, such as an interpreter. |
| object | A value made from a class. |
| parameter | A name in the first line of a function, for a value it gets. |
| protocol | A list of methods that a type must have to be used in some place. |
| set | A collection that has each value once. |
| slice | A part of a list or text: `xs[1:3]`. |
| standard library | The modules that come with Rat, such as `math` and `json`. |
| task | Work that runs next to the rest of the program; what `spawn` gives. |
| thread | A part of a program that runs at the same time as others. |
| tuple | A fixed number of values, which can have different types. |
| type | What kind of value something is, such as `int` or `list[str]`. |
| union | A type that allows several others: `int \| None`. |
