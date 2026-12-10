#!/usr/bin/env python3
"""Warns about code names in the Crosslink book that the code no longer has.

Every backticked span in the book's Markdown that looks like a Rust name (`Type::member`, `snake_case`,
`SCREAMING_CASE`, `CamelCase`, or any of these called as `name(...)`) must appear as a whole word in a
tracked .rs or .toml file. For `Type::member` some file naming `Type` must also define `member`. A
backticked path ending in a source extension must name a tracked file. Fenced code blocks are skipped,
and so is notation with a one-letter part, such as `prune_k` or `B_H`. Names the book cites on purpose
though the code lacks them are listed, each with its reason, in book_names_allowed.txt beside this file.
Prints one GitHub warning annotation per stale name and always exits 0.

Run from anywhere in the monolith: python3 tools/book_names.py [FILE_OR_DIR ...]
The default is crosslink_book/src.
"""
import os, re, subprocess, sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SPAN = re.compile(r'`([^`\n]+)`')
NAME = re.compile(r'[A-Za-z_][A-Za-z0-9_]*(?:::[A-Za-z_][A-Za-z0-9_]*)*')
CALL = re.compile(r'(.+?)\(.*\)')
PATH = re.compile(r'[\w./-]*/[\w.-]+\.(?:rs|toml|sh|py|md|yml)')
WORD = re.compile(rb'[A-Za-z_][A-Za-z0-9_]*')
CAMEL = re.compile(r'[A-Z][a-z0-9]+[A-Z]\w*')

def git_files(*globs):
    out = subprocess.run(['git', '-C', ROOT, 'ls-files', '-z', '--', *globs], capture_output=True, check=True).stdout
    return [f for f in out.decode().split('\0') if f]

def candidates(text):
    fenced = False
    for line_no, line in enumerate(text.splitlines(), 1):
        if line.lstrip().startswith('```'):
            fenced = not fenced
            continue
        if fenced:
            continue
        for span in SPAN.findall(line):
            span = re.sub(r':\d+(?:-\d+)?$', '', span.strip())
            if PATH.fullmatch(span):
                yield line_no, span, 'file'
                continue
            called = CALL.fullmatch(span)
            name = called.group(1) if called else span
            if not NAME.fullmatch(name) or any(len(s) == 1 for p in name.split('::') for s in p.split('_') if s):
                continue
            if called or '::' in name or '_' in name.strip('_') or CAMEL.fullmatch(name):
                yield line_no, name, 'name'

def defines(sources, owner, member):
    """Whether a file naming `owner` defines `member`: a fn, field, const, type or variant."""
    if member[0].isupper():
        pattern = re.compile(rb'\b' + member.encode() + rb'\b')
    else:
        m = member.encode()
        pattern = re.compile(rb'\bfn\s+' + m + rb'\b|^\s*(?:pub(?:\([^)]*\))?\s+)?' + m + rb'\s*:[^:]', re.M)
    word = re.compile(rb'\b' + owner.encode() + rb'\b')
    return any(word.search(s) and pattern.search(s) for s in sources)

def main():
    sources = []
    for f in git_files('*.rs', '*.toml'):
        try:
            with open(os.path.join(ROOT, f), 'rb') as fh:
                sources.append(fh.read())
        except OSError:
            pass
    words = set()
    for s in sources:
        words.update(WORD.findall(s))
    tracked = git_files()
    allowed = set()
    with open(os.path.join(ROOT, 'tools', 'book_names_allowed.txt'), encoding='utf-8') as fh:
        for line in fh:
            if line.strip() and not line.startswith('#'):
                allowed.add(line.split()[0])

    targets = sys.argv[1:] or [os.path.join(ROOT, 'crosslink_book', 'src')]
    docs = []
    for t in targets:
        if os.path.isdir(t):
            docs += sorted(os.path.join(d, f) for d, _, fs in os.walk(t) for f in fs if f.endswith('.md'))
        else:
            docs.append(t)

    stale = 0
    for doc in docs:
        with open(doc, encoding='utf-8') as fh:
            text = fh.read()
        rel = os.path.relpath(os.path.abspath(doc), ROOT).replace(os.sep, '/')
        for line_no, name, kind in candidates(text):
            if name in allowed:
                continue
            parts = name.split('::')
            if kind == 'file':
                missing = not any(f == name or f.endswith('/' + name.lstrip('./')) for f in tracked)
            else:
                missing = any(p.encode() not in words for p in parts)
                if not missing and len(parts) == 2 and CAMEL.fullmatch(parts[0]):
                    missing = not defines(sources, parts[0], parts[1])
            if missing:
                stale += 1
                print(f'::warning file={rel},line={line_no}::`{name}`: no such {kind} in the code. Fix the book, '
                      f'or list it in tools/book_names_allowed.txt if the book cites it on purpose.')
    print(f'book_names: {stale} stale in {len(docs)} files', file=sys.stderr)

main()
