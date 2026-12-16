# Tools

Developer tools for the monolith. Each one documents its own usage in its header or `--help`.

| Tool | What it does |
| --- | --- |
| `book_names.py` | Warns about code names and paths the Crosslink book cites that the code no longer has; `book_names_allowed.txt` lists the ones it cites on purpose. CI runs it on every change to Rust or the book (`book-names.yml`). Run `python3 tools/book_names.py`. |
| `await_scan.py` | Finds async code that never awaits: `async fn`s in trait impls, which clippy's `unused_async` skips, and `async { }` blocks that are ready as soon as they are polled. Run `python3 tools/await_scan.py [ROOT] [--tests]`. |
