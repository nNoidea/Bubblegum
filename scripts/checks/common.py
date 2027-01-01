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
    files = tuple(sorted({line for line in out.splitlines() if line}))
    return RepoContext(root=root, files=files)


def strip_rust_comments(source: str) -> str:
    """Remove // line comments and /* ... */ block comments from Rust source."""
    no_block = re.sub(r"/\*.*?\*/", "", source, flags=re.DOTALL)
    return re.sub(r"//.*", "", no_block)


def strip_rust_comments_and_strings(source: str) -> str:
    """Remove Rust comments and double-quoted string literals."""
    without_comments = strip_rust_comments(source)
    return re.sub(r'"(?:\\.|[^"\\])*"', '""', without_comments)
