#!/usr/bin/env python3
"""Git pre-push guard: requires a non-empty CHANGELOG.md section when Cargo.toml version changes."""

from __future__ import annotations

import re
import subprocess
import sys
import tomllib
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

from generate_changelog import extract_changelog_section  # noqa: E402

ZERO_OID = "0" * 40
MIN_NON_WHITESPACE_CHARS = 6


def get_repo_root() -> Path:
    out = subprocess.check_output(
        ["git", "rev-parse", "--show-toplevel"],
        text=True,
    )
    return Path(out.strip())


def git_show_file(repo_root: Path, oid: str, rel_path: str) -> str | None:
    result = subprocess.run(
        ["git", "show", f"{oid}:{rel_path}"],
        cwd=repo_root,
        capture_output=True,
        text=True,
        check=False,
    )
    return result.stdout if result.returncode == 0 else None


def parse_cargo_version(cargo_toml_text: str) -> str | None:
    try:
        data = tomllib.loads(cargo_toml_text)
    except tomllib.TOMLDecodeError:
        return None
    package = data.get("package")
    if not isinstance(package, dict):
        return None
    version = package.get("version")
    if isinstance(version, str) and version.strip():
        return version.strip()
    return None


def check_ref_update(
    repo_root: Path,
    local_ref: str,
    local_oid: str,
    remote_oid: str,
) -> list[str]:
    if local_oid == ZERO_OID or not local_ref.startswith("refs/heads/"):
        return []

    new_cargo = git_show_file(repo_root, local_oid, "Cargo.toml")
    if not new_cargo:
        return []
    new_version = parse_cargo_version(new_cargo)
    if not new_version:
        return [f"[pre-push] Could not parse [package].version from Cargo.toml at {local_oid[:8]}."]

    old_version = None
    if remote_oid != ZERO_OID:
        old_cargo = git_show_file(repo_root, remote_oid, "Cargo.toml")
        old_version = parse_cargo_version(old_cargo) if old_cargo else None

    if old_version == new_version:
        return []

    # For brand-new branches, skip if a release tag already exists for this version.
    if remote_oid == ZERO_OID:
        for tag in (f"v{new_version}", new_version):
            tag_check = subprocess.run(
                ["git", "rev-parse", f"refs/tags/{tag}"],
                cwd=repo_root,
                capture_output=True,
                check=False,
            )
            if tag_check.returncode == 0:
                return []

    changelog_text = git_show_file(repo_root, local_oid, "CHANGELOG.md")
    if changelog_text is None:
        return [
            f"[pre-push] Cargo.toml version changed ({old_version or 'new'} -> {new_version}), "
            "but committed CHANGELOG.md is missing."
        ]

    section = extract_changelog_section(changelog_text, new_version)
    if section is None:
        disk_changelog = repo_root / "CHANGELOG.md"
        hint = ""
        if disk_changelog.is_file() and extract_changelog_section(
            disk_changelog.read_text(encoding="utf-8", errors="ignore"), new_version
        ):
            hint = " (section exists on disk — did you forget to commit CHANGELOG.md?)"
        return [
            f"[pre-push] Cargo.toml version changed ({old_version or 'new'} -> {new_version}), "
            f"but committed CHANGELOG.md is missing a '## {new_version}' section{hint}."
        ]

    non_ws_len = len(re.sub(r"\s+", "", section))
    if non_ws_len < MIN_NON_WHITESPACE_CHARS:
        return [
            f"[pre-push] Cargo.toml version changed ({old_version or 'new'} -> {new_version}), "
            f"but CHANGELOG.md '## {new_version}' has only {non_ws_len} non-whitespace character(s) "
            f"(minimum {MIN_NON_WHITESPACE_CHARS})."
        ]

    return []


def main() -> int:
    repo_root = get_repo_root()
    errors: list[str] = []

    for line in sys.stdin:
        parts = line.strip().split()
        if len(parts) != 4:
            continue
        local_ref, local_oid, _remote_ref, remote_oid = parts
        errors.extend(check_ref_update(repo_root, local_ref, local_oid, remote_oid))

    if errors:
        for err in errors:
            print(err, file=sys.stderr)
        print(
            "[pre-push] Push aborted. Add/commit the CHANGELOG.md section (or pass --no-verify to bypass).",
            file=sys.stderr,
        )
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
