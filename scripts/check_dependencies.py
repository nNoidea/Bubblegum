#!/usr/bin/env python3
"""Check outdated Rust dependencies via `cargo update --dry-run --verbose`."""

from __future__ import annotations

import argparse
from dataclasses import dataclass
import os
from pathlib import Path
import re
import subprocess
import sys
import tomllib


@dataclass(frozen=True)
class UpdateEntry:
    """A semver-compatible dependency update reported by Cargo."""

    name: str
    old_version: str
    new_version: str


@dataclass(frozen=True)
class BlockedEntry:
    """An update blocked by the current Cargo.toml version requirement."""

    name: str
    current_version: str
    available_version: str


_UPDATING_RE = re.compile(
    r"^\s*Updating\s+(?P<name>\S+)\s+v(?P<old>\S+)\s+->\s+v(?P<new>\S+)\s*$"
)
_UNCHANGED_RE = re.compile(
    r"^\s*Unchanged\s+(?P<name>\S+)\s+v(?P<current>\S+)\s+\(available:\s+v(?P<available>[^)]+)\)\s*$"
)


def _extract_dep_table(table: dict[str, object], deps: dict[str, str]) -> None:
    """Extract package names and version requirements from a Cargo dep table."""
    for alias, spec in table.items():
        if isinstance(spec, str):
            deps[alias] = spec
        elif isinstance(spec, dict):
            pkg_name = spec.get("package")
            name = pkg_name if isinstance(pkg_name, str) and pkg_name else alias
            version = spec.get("version")
            if isinstance(version, str):
                deps[name] = version
            elif "path" in spec:
                deps[name] = "path"
            elif "git" in spec:
                deps[name] = "git"
            else:
                deps[name] = "*"


def parse_direct_dependencies(
    cargo_toml_path: Path,
) -> tuple[str | None, dict[str, str]]:
    """Parse MSRV and direct dependencies from Cargo.toml."""
    with cargo_toml_path.open("rb") as f:
        data = tomllib.load(f)

    package = data.get("package", {})
    raw_rust_version = package.get("rust-version") if isinstance(package, dict) else None
    rust_version = str(raw_rust_version) if raw_rust_version else None

    deps: dict[str, str] = {}
    for section in ("dependencies", "dev-dependencies", "build-dependencies"):
        table = data.get(section)
        if isinstance(table, dict):
            _extract_dep_table(table, deps)

    target_table = data.get("target")
    if isinstance(target_table, dict):
        for cfg_table in target_table.values():
            if not isinstance(cfg_table, dict):
                continue
            for section in ("dependencies", "dev-dependencies", "build-dependencies"):
                table = cfg_table.get(section)
                if isinstance(table, dict):
                    _extract_dep_table(table, deps)

    return rust_version, deps


def parse_cargo_update_output(
    output: str,
) -> tuple[list[UpdateEntry], list[BlockedEntry]]:
    """Parse `cargo update --dry-run --verbose` lines into compatible and blocked lists."""
    compatible: set[UpdateEntry] = set()
    blocked: set[BlockedEntry] = set()

    for line in output.splitlines():
        if match := _UPDATING_RE.match(line):
            compatible.add(
                UpdateEntry(
                    name=match.group("name"),
                    old_version=match.group("old"),
                    new_version=match.group("new"),
                )
            )
        elif match := _UNCHANGED_RE.match(line):
            blocked.add(
                BlockedEntry(
                    name=match.group("name"),
                    current_version=match.group("current"),
                    available_version=match.group("available").strip(),
                )
            )

    return (
        sorted(compatible, key=lambda e: (e.name, e.old_version, e.new_version)),
        sorted(blocked, key=lambda e: (e.name, e.current_version, e.available_version)),
    )


def build_title(direct_count: int, transitive_count: int) -> str:
    """Format the GitHub issue title summarizing direct and transitive counts."""
    parts: list[str] = []
    if direct_count:
        parts.append(f"{direct_count} direct")
    if transitive_count:
        parts.append(f"{transitive_count} transitive")
    summary = ", ".join(parts) if parts else "no updates"
    return f"[Deps] Outdated Rust crates ({summary})"


def _crate_link(name: str) -> str:
    return f"[`{name}`](https://crates.io/crates/{name})"


def generate_report(
    direct_deps: dict[str, str],
    compatible_updates: list[UpdateEntry],
    blocked_updates: list[BlockedEntry],
    branch: str = "dev",
    rust_version: str | None = None,
) -> tuple[str, str] | None:
    """Build `(title, markdown_body)` for actionable updates, or None if none exist."""
    direct_blocked = [e for e in blocked_updates if e.name in direct_deps]
    direct_compatible = [e for e in compatible_updates if e.name in direct_deps]
    transitive_compatible = [e for e in compatible_updates if e.name not in direct_deps]

    direct_count = len(direct_blocked) + len(direct_compatible)
    transitive_count = len(transitive_compatible)
    if direct_count == 0 and transitive_count == 0:
        return None

    title = build_title(direct_count, transitive_count)

    lines: list[str] = [
        f"Checked against branch `{branch}` via `cargo update --dry-run --verbose`.",
    ]
    if rust_version:
        lines.append(f"Minimum supported Rust version (MSRV) in `Cargo.toml`: `{rust_version}`.")

    if direct_blocked:
        lines.extend(
            [
                "",
                "### Direct dependencies (version bump in `Cargo.toml` needed)",
                "",
                "| Crate | `Cargo.toml` | Lockfile → Latest |",
                "| :--- | :--- | :--- |",
            ]
        )
        for entry in direct_blocked:
            req = direct_deps[entry.name]
            lines.append(
                f"| {_crate_link(entry.name)} | `{req}` | `{entry.current_version}` → `{entry.available_version}` |"
            )

    if direct_compatible:
        lines.extend(
            [
                "",
                "### Direct dependencies (compatible `Cargo.lock` updates)",
                "",
                "| Crate | `Cargo.toml` | Lockfile → Compatible |",
                "| :--- | :--- | :--- |",
            ]
        )
        for entry in direct_compatible:
            req = direct_deps[entry.name]
            lines.append(
                f"| {_crate_link(entry.name)} | `{req}` | `{entry.old_version}` → `{entry.new_version}` |"
            )

    if transitive_compatible:
        noun = "update" if transitive_count == 1 else "updates"
        lines.extend(
            [
                "",
                "<details>",
                f"<summary>Transitive dependencies ({transitive_count} compatible {noun})</summary>",
                "",
            ]
        )
        for entry in transitive_compatible:
            lines.append(
                f"- `{entry.name}`: `{entry.old_version}` → `{entry.new_version}`"
            )
        lines.extend(["", "</details>"])

    lines.extend(
        [
            "",
            "### How to update & verify locally",
            "",
            "```bash",
            "cargo update        # updates Cargo.lock for compatible versions",
            "make test           # guards, script tests, fmt, clippy, and unit tests",
            "make install        # build and install Bubblegum locally",
            "```",
            "",
            "> **Note:** Close this issue once you've reviewed, updated, or decided to ignore these updates.",
        ]
    )

    return title, "\n".join(lines) + "\n"


def run_cargo_dry_run(manifest_path: Path) -> str:
    """Run `cargo update --dry-run --verbose` and return combined output."""
    proc = subprocess.run(
        [
            "cargo",
            "update",
            "--dry-run",
            "--verbose",
            "--manifest-path",
            str(manifest_path),
        ],
        capture_output=True,
        text=True,
        check=False,
    )
    combined = f"{proc.stdout}\n{proc.stderr}".strip()
    if proc.returncode != 0:
        raise RuntimeError(
            f"cargo update --dry-run exited with {proc.returncode}:\n{combined}"
        )
    return combined


def _write_github_output(output_path: Path, has_updates: bool, title: str | None) -> None:
    with output_path.open("a", encoding="utf-8") as f:
        f.write(f"has_updates={'true' if has_updates else 'false'}\n")
        if has_updates and title is not None:
            f.write(f"title={title}\n")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Report outdated Rust crates from Cargo.toml / Cargo.lock."
    )
    parser.add_argument(
        "--manifest-path",
        type=Path,
        default=Path("Cargo.toml"),
        help="Path to Cargo.toml (default: Cargo.toml)",
    )
    parser.add_argument(
        "--branch",
        default="dev",
        help="Branch name shown in the report (default: dev)",
    )
    parser.add_argument(
        "--body-out",
        type=Path,
        default=None,
        help="Optional path to write markdown report body",
    )
    parser.add_argument(
        "--github-output",
        type=Path,
        default=None,
        help="Optional path to GitHub Actions output file (defaults to $GITHUB_OUTPUT)",
    )
    args = parser.parse_args(argv)

    rust_version, direct_deps = parse_direct_dependencies(args.manifest_path)
    cargo_output = run_cargo_dry_run(args.manifest_path)
    compatible, blocked = parse_cargo_update_output(cargo_output)
    report = generate_report(
        direct_deps=direct_deps,
        compatible_updates=compatible,
        blocked_updates=blocked,
        branch=args.branch,
        rust_version=rust_version,
    )

    gh_output_path = args.github_output
    if gh_output_path is None:
        env_path = os.environ.get("GITHUB_OUTPUT")
        if env_path:
            gh_output_path = Path(env_path)

    if report is None:
        if gh_output_path is not None:
            _write_github_output(gh_output_path, has_updates=False, title=None)
        if args.body_out is None:
            print("All Rust dependencies are up to date.")
        return 0

    title, body = report
    if gh_output_path is not None:
        _write_github_output(gh_output_path, has_updates=True, title=title)

    if args.body_out is not None:
        args.body_out.write_text(body, encoding="utf-8")
    else:
        print(title)
        print()
        print(body, end="")

    return 0


if __name__ == "__main__":
    sys.exit(main())
