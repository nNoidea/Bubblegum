#!/usr/bin/env python3
"""Git hook guard: blocks accidental direct commits and pushes to protected branches (main)."""

from __future__ import annotations

import subprocess
import sys
from pathlib import Path

PROTECTED_BRANCHES = frozenset({"main"})


def get_repo_root() -> Path:
    out = subprocess.check_output(
        ["git", "rev-parse", "--show-toplevel"],
        text=True,
    )
    return Path(out.strip())


def current_branch(repo_root: Path) -> str | None:
    """Return the active branch name, or None when HEAD is detached."""
    result = subprocess.run(
        ["git", "symbolic-ref", "--quiet", "--short", "HEAD"],
        cwd=repo_root,
        capture_output=True,
        text=True,
        check=False,
    )
    if result.returncode != 0:
        return None
    branch = result.stdout.strip()
    return branch or None


def check_commit(repo_root: Path) -> list[str]:
    branch = current_branch(repo_root)
    if branch in PROTECTED_BRANCHES:
        return [
            f"[pre-commit] Direct commits to protected branch '{branch}' are blocked. "
            "Switch to a feature/dev branch (or pass --no-verify to intentionally bypass)."
        ]
    return []


def check_push_refs(lines: list[str]) -> list[str]:
    errors: list[str] = []
    for line in lines:
        parts = line.strip().split()
        if len(parts) != 4:
            continue
        local_ref, _local_oid, remote_ref, _remote_oid = parts
        for ref in (remote_ref, local_ref):
            if ref.startswith("refs/heads/"):
                branch = ref.removeprefix("refs/heads/")
                if branch in PROTECTED_BRANCHES:
                    errors.append(
                        f"[pre-push] Direct pushes to protected branch '{branch}' ({ref}) are blocked. "
                        "Use a feature/dev branch and PR (or pass --no-verify to intentionally bypass)."
                    )
                    break
    return errors


def main(argv: list[str] | None = None) -> int:
    args = sys.argv[1:] if argv is None else argv
    if args == ["--commit"]:
        errors = check_commit(get_repo_root())
    elif args == ["--push"]:
        errors = check_push_refs(sys.stdin.read().splitlines())
    else:
        print("Usage: check_protected_branch.py [--commit | --push]", file=sys.stderr)
        return 2

    if errors:
        for err in errors:
            print(err, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
