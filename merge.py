# -*- coding: utf-8 -*-
"""Склеивает исходники Napas Client в один текстовый файл (например, чтобы скормить ИИ).

По умолчанию берётся только то, что нужно для понимания кода:
  * .rs / .toml / .sql / .ps1 из crates/, services/, scripts/ и корня, плюс AGENTS.md;
  * без комментариев Rust (кроме строк и сырых строк — они не трогаются);
  * без тестов: папки tests/, examples/ и всё под `#[cfg(test)]`, `#[test]`, `#[tokio::test]`.
Никогда не попадают: sources/ (чужие клиенты), target/, vendor/, .git, иконки,
Cargo.lock, JSON-фикстуры и .env* (там ключи API).

  python merge.py                  -> napas_merged.txt
  python merge.py --docs --tests   -> плюс PLAN.txt, README и т.п., плюс тесты
  python merge.py --keep-comments -o full.txt
  python merge.py --only crates/napas-core services/napas-telegram   -> только эти крейты
"""

import argparse
import os
import sys
import re
from pathlib import Path

CODE_EXTS = {'.rs', '.toml', '.sql', '.ps1'}
DOC_FILES = {'AGENTS.md'}
EXTRA_DOCS = {'.md', '.txt'}
SKIP_DIRS = {'.git', '.claude', 'target', 'sources', 'vendor', 'resources', '__pycache__', '.idea', '.vscode'}
TEST_DIRS = {'tests', 'examples', 'benches'}
SKIP_FILES = {'Cargo.lock', 'merge.py'}


CHAR = re.compile(r"'(?:\\(?:u\{[0-9a-fA-F]+\}|x[0-9a-fA-F]{2}|.)|[^\\'\n])'")
RAW = re.compile(r'b?r(#*)"')


def literal_end(src: str, i: int):
    """If a string, raw string, byte string or char literal starts at `i`, the index past it.

    Lifetimes ('a, 'static) are not literals and return None, like any other code.
    """
    c = src[i]
    if c in 'br' and (i == 0 or not (src[i - 1].isalnum() or src[i - 1] == '_')):
        raw = RAW.match(src, i)
        if raw:
            end = src.find('"' + raw.group(1), raw.end())
            return len(src) if end < 0 else end + 1 + len(raw.group(1))
        if src.startswith('b"', i) or src.startswith("b'", i):
            return literal_end(src, i + 1)
    if c == '"':
        j = i + 1
        while j < len(src) and src[j] != '"':
            j += 2 if src[j] == '\\' else 1
        return j + 1
    if c == "'":
        m = CHAR.match(src, i)
        return m.end() if m else None
    return None


def comment_end(src: str, i: int):
    """If a // or /* */ (nested) comment starts at `i`, the index past it."""
    if src.startswith('//', i):
        j = src.find('\n', i)
        return len(src) if j < 0 else j
    if src.startswith('/*', i):
        depth, i = 1, i + 2
        while i < len(src) and depth:
            if src.startswith('/*', i):
                depth, i = depth + 1, i + 2
            elif src.startswith('*/', i):
                depth, i = depth - 1, i + 2
            else:
                i += 1
        return i
    return None


TEST_ATTR = re.compile(r'#\[(?:cfg\(test\)|test|tokio::test\b[^\]]*)\]')


def strip_rust(src: str, drop_tests: bool, keep_comments: bool) -> str:
    """One pass over Rust source: removes comments and `#[cfg(test)] mod … { … }`.

    A tiny lexer instead of regexes: literals are copied verbatim, so a `//` inside a
    URL or a `{` inside a string never cuts or unbalances code.
    """
    out, i, n = [], 0, len(src)
    while i < n:
        end = comment_end(src, i)
        if end is not None:
            if keep_comments:
                out.append(src[i:end])
            elif src.startswith('/*', i):
                out.append(' ')
            i = end
            continue
        end = literal_end(src, i)
        if end is not None:
            out.append(src[i:end])
            i = end
            continue
        if drop_tests and src.startswith('#[', i) and TEST_ATTR.match(src, i):
            i = skip_item(src, i)
            continue
        out.append(src[i])
        i += 1
    text = re.sub(r'[ \t]+\n', '\n', ''.join(out))
    return re.sub(r'\n\s*\n+', '\n\n', text)


def skip_item(src: str, i: int) -> int:
    """Skips a test-only item or statement: up to its first top-level `;`, or its `{ … }`."""
    n = len(src)
    while i < n:
        end = comment_end(src, i)
        if end is None:
            end = literal_end(src, i)
        if end is not None:
            i = end
        elif src[i] == ';':
            return i + 1
        elif src[i] == '{':
            return skip_block(src, i + 1)
        else:
            i += 1
    return i


def skip_block(src: str, i: int) -> int:
    """`i` is just past an opening `{`; returns the index past its matching `}`."""
    depth, n = 1, len(src)
    while i < n and depth:
        end = comment_end(src, i)
        if end is None:
            end = literal_end(src, i)
        if end is not None:
            i = end
            continue
        depth += (src[i] == '{') - (src[i] == '}')
        i += 1
    return i


def strip_hash_comments(text: str) -> str:
    """TOML / PowerShell: whole-line `#` comments only (a `#` inside a value is kept)."""
    return '\n'.join(line for line in text.splitlines() if not line.lstrip().startswith('#'))


def wanted(rel: Path, docs: bool) -> bool:
    if rel.name in SKIP_FILES or rel.name.startswith('.env'):
        return False
    if rel.name in DOC_FILES:
        return True
    if docs and rel.suffix.lower() in EXTRA_DOCS:
        return True
    return rel.suffix.lower() in CODE_EXTS


def collect(root: Path, docs: bool, tests: bool, output: Path, only: list) -> list:
    files = []
    skip = SKIP_DIRS | (set() if tests else TEST_DIRS)
    for here, dirs, names in os.walk(root):
        # Pruning here keeps os.walk out of target/ and sources/ (gigabytes) entirely.
        dirs[:] = sorted(d for d in dirs if d not in skip)
        for name in sorted(names):
            path = Path(here, name)
            rel = path.relative_to(root)
            # Whole path parts: `--only .../storage` must not also take the sibling `storage.rs`.
            posix = rel.as_posix()
            inside = not only or any(posix == prefix or posix.startswith(prefix + '/') for prefix in only)
            # Earlier exports (any name) never end up inside a new one.
            exported = name.startswith('napas_merged') or name.endswith('_merged.txt')
            if inside and not exported and path.resolve() != output and wanted(rel, docs):
                files.append(rel)
    return files


def tree(paths: list) -> str:
    lines, seen = [], set()
    for rel in paths:
        for depth, part in enumerate(rel.parts):
            key = rel.parts[:depth + 1]
            if key not in seen:
                seen.add(key)
                lines.append('  ' * depth + part + ('' if depth == len(rel.parts) - 1 else '/'))
    return '\n'.join(lines)


def main() -> None:
    parser = argparse.ArgumentParser(description='Склеить исходники Napas Client в один файл.')
    parser.add_argument('root', nargs='?', default=Path(__file__).resolve().parent, type=Path)
    parser.add_argument('-o', '--output', default='napas_merged.txt')
    parser.add_argument('--docs', action='store_true', help='добавить все .md/.txt (PLAN.txt, README…)')
    parser.add_argument('--tests', action='store_true', help='оставить тесты и examples')
    parser.add_argument('--keep-comments', action='store_true', help='не удалять комментарии')
    parser.add_argument('--only', nargs='+', default=[], metavar='ПУТЬ',
                        help='только эти папки/файлы, например: --only crates/napas-core services/napas-telegram')
    args = parser.parse_args()
    # Windows consoles default to cp1252/cp866: Russian output must not crash the run.
    sys.stdout.reconfigure(encoding='utf-8', errors='replace')

    root = args.root.resolve()
    output = Path(args.output).resolve()
    only = [prefix.replace('\\', '/').strip('/') for prefix in args.only]
    files = collect(root, args.docs, args.tests, output, only)
    parts = [f'Napas Client — {len(files)} файлов\n\n{tree(files)}\n\n' + '=' * 60 + '\n']
    before = after = 0
    for rel in files:
        text = (root / rel).read_text(encoding='utf-8', errors='replace').lstrip('\ufeff')
        before += len(text.encode())
        if rel.suffix == '.rs':
            text = strip_rust(text, not args.tests, args.keep_comments)
        elif rel.suffix in ('.toml', '.ps1') and not args.keep_comments:
            text = strip_hash_comments(text)
        text = text.strip('\n')
        after += len(text.encode())
        parts.append(f'\n--- {rel.as_posix()} ---\n{text}\n')
    output.write_text(''.join(parts), encoding='utf-8')
    print(f'{len(files)} файлов: {before / 1024:.0f} KB -> {after / 1024:.0f} KB, записано в {output}')


if __name__ == '__main__':
    main()
