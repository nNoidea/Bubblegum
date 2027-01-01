"""Check that documentation links and Makefile targets referenced in docs exist."""

from __future__ import annotations

import re

from common import RepoContext


def run(ctx: RepoContext) -> list[str]:
    violations: list[str] = []
    makefile = ctx.root / "Makefile"
    make_targets: set[str] = set()
    if makefile.is_file():
        for line in makefile.read_text(encoding="utf-8").splitlines():
            m = re.match(r"^([A-Za-z0-9_.\- ]+?)\s*:(?!=)", line)
            if m and not line.startswith("."):
                for target in m.group(1).split():
                    make_targets.add(target)

    link_re = re.compile(r"\[[^\]]+\]\(([^)]+)\)")
    make_cmd_re = re.compile(r"`make\s+([A-Za-z0-9_\-]+)")

    for doc_name in ("AGENTS.md", "ARCHITECTURE.md"):
        doc_path = ctx.root / doc_name
        if not doc_path.is_file():
            violations.append(f"[docs] Missing required doc: {doc_name}")
            continue
        text = doc_path.read_text(encoding="utf-8")
        for lineno, line in enumerate(text.splitlines(), 1):
            for m in link_re.finditer(line):
                target = m.group(1).split("#", 1)[0].strip()
                if not target or target.startswith(("http://", "https://", "mailto:")):
                    continue
                if not (ctx.root / target).exists():
                    violations.append(f"[docs] {doc_name}:{lineno}: broken link target '{target}'")
            for m in make_cmd_re.finditer(line):
                target = m.group(1)
                if target not in make_targets:
                    violations.append(
                        f"[docs] {doc_name}:{lineno}: references unknown Makefile target 'make {target}'"
                    )

    return violations
