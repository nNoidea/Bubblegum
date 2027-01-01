"""Shared context and helpers for auto-discovered checks under scripts/checks/."""

from __future__ import annotations

import re
import subprocess
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent


@dataclass(frozen=True)
class RepoContext:
    root: Path
    files: tuple[str, ...]

    def read_text(self, rel_path: str) -> str | None:
        """Read UTF-8 text if the file exists and is not binary."""
        path = self.root / rel_path
        if not path.is_file():
            return None
        raw = path.read_bytes()
        if b"\x00" in raw[:8192]:
            return None
        return raw.decode("utf-8", errors="ignore")


def build_context(root: Path = ROOT) -> RepoContext:
    out = subprocess.check_output(
        ["git", "ls-files", "--cached", "--others", "--exclude-standard"],
        cwd=root,
        text=True,
    )
    # Deleted-but-unstaged files are still listed by --cached; skip them.
    files = tuple(sorted({line for line in out.splitlines() if line and (root / line).exists()}))
    return RepoContext(root=root, files=files)


_RUST_TOKEN_RE = re.compile(
    r"""
    (?P<line>//[^\n]*)
  | (?P<block>/\*)
  | (?P<raw>\b(?:b|c)?r(?P<hashes>\#*)"(?:.|\n)*?"(?P=hashes))
  | (?P<string>"(?:\\(?:.|\n)|[^"\\])*")
  | (?P<char>'(?:\\(?:u\{[0-9a-fA-F_]+\}|x[0-9a-fA-F]{2}|.)|[^'\\\n])')
    """,
    re.VERBOSE,
)


def _blank(text: str) -> str:
    """Replace everything except newlines with spaces, keeping offsets intact."""
    return re.sub(r"[^\n]", " ", text)


def _mask_rust(source: str, *, literals: bool) -> str:
    """Blank comments (and optionally string/char contents) without moving any offset."""
    out: list[str] = []
    pos = 0
    while match := _RUST_TOKEN_RE.search(source, pos):
        start, end = match.span()
        out.append(source[pos:start])
        if match["block"] is not None:
            depth = 1
            while depth and (nested := re.compile(r"/\*|\*/").search(source, end)):
                depth += 1 if nested[0] == "/*" else -1
                end = nested.end()
            if depth:
                end = len(source)
            out.append(_blank(source[start:end]))
        elif match["line"] is not None:
            out.append(_blank(match[0]))
        elif literals:
            token = match[0]
            quote = '"' if '"' in token and match["char"] is None else "'"
            first, last = token.index(quote), token.rindex(quote)
            out.append(token[: first + 1] + _blank(token[first + 1 : last]) + token[last:])
        else:
            out.append(match[0])
        pos = end
    out.append(source[pos:])
    return "".join(out)


def strip_rust_comments(source: str) -> str:
    """Blank // line comments and (nested) /* ... */ block comments in Rust source."""
    return _mask_rust(source, literals=False)


def strip_rust_comments_and_strings(source: str) -> str:
    """Blank Rust comments and the contents of string and char literals."""
    return _mask_rust(source, literals=True)


_CFG_TEST_RE = re.compile(r"#\[cfg\(test\)\]")
_BLOCK_ITEM_RE = re.compile(
    r"(?:pub(?:\s*\([^)]*\))?\s+)?(?:(?:default|const|async|unsafe|extern(?:\s*\"[^\"]*\")?)\s+)*"
    r"(?:fn|mod|impl|struct|enum|union|trait|macro_rules!)\b|\{|extern\b"
)


def _item_end(masked: str, start: int) -> int:
    """End offset of the item, statement or field that begins at `start`."""
    is_block_item = _BLOCK_ITEM_RE.match(masked, start) is not None
    depth = 0
    for i in range(start, len(masked)):
        ch = masked[i]
        if ch in "([{":
            depth += 1
        elif ch in ")]}":
            depth -= 1
            if depth < 0:  # last field/statement of the enclosing block
                return i
            if depth == 0 and ch == "}" and is_block_item:
                return i + 1
        elif depth == 0 and (ch == ";" or (ch == "," and not is_block_item)):
            return i + 1
    return len(masked)


def rust_test_spans(source: str) -> list[tuple[int, int]]:
    """Offsets of every item annotated `#[cfg(test)]`, wherever it sits in the file."""
    masked = strip_rust_comments_and_strings(source)
    spans: list[tuple[int, int]] = []
    pos = 0
    while marker := _CFG_TEST_RE.search(masked, pos):
        start = marker.end()
        # Skip whitespace and any further attributes on the same item.
        while True:
            start += len(masked[start:]) - len(masked[start:].lstrip())
            if not masked.startswith("#[", start):
                break
            depth = 0
            for i in range(start + 1, len(masked)):
                depth += {"[": 1, "]": -1}.get(masked[i], 0)
                if depth == 0:
                    start = i + 1
                    break
            else:
                start = len(masked)
        pos = _item_end(masked, start)
        spans.append((marker.start(), pos))
    return spans


def rust_production_code(source: str) -> str:
    """Rust source with comments, literals and `#[cfg(test)]` items blanked, offsets kept."""
    code = strip_rust_comments_and_strings(source)
    for start, end in rust_test_spans(source):
        code = code[:start] + _blank(code[start:end]) + code[end:]
    return code
