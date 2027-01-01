#!/usr/bin/env python3
"""Generate release notes from CHANGELOG.md with a git commit log fallback."""

import os
from pathlib import Path
import re
import subprocess
import sys
import tomllib


def get_git_repo() -> str | None:
    """Attempt to detect github 'owner/repo' string."""
    env_repo = os.environ.get("GITHUB_REPOSITORY")
    if env_repo:
        return env_repo.strip()

    try:
        remote = subprocess.check_output(
            ["git", "remote", "get-url", "origin"],
            stderr=subprocess.DEVNULL,
        ).decode("utf-8").strip()
        match = re.search(r"github\.com[:/]([^/]+/[^/.]+?)(?:\.git)?$", remote)
        if match:
            return match.group(1)
    except Exception:
        pass
    return None


def read_cargo_version(cargo_toml_path: Path = Path("Cargo.toml")) -> str | None:
    """Read `[package].version` from Cargo.toml, returning None if missing."""
    try:
        with cargo_toml_path.open("rb") as f:
            data = tomllib.load(f)
    except OSError:
        return None
    except tomllib.TOMLDecodeError:
        return None

    package = data.get("package")
    if not isinstance(package, dict):
        return None
    version = package.get("version")
    if isinstance(version, str) and version.strip():
        return version.strip()
    return None


def extract_changelog_section(changelog_text: str, version: str) -> str | None:
    """Extract the `## <version>` section body from CHANGELOG.md text."""
    normalized = version.strip()
    if normalized.lower().startswith("v"):
        normalized = normalized[1:].strip()
    if not normalized:
        return None

    header_re = re.compile(
        rf"^##\s+\[?(?:[vV])?{re.escape(normalized)}\]?(?:\s|$|[-–—(])"
    )
    next_section_re = re.compile(r"^##\s+")

    in_section = False
    collected: list[str] = []

    for line in changelog_text.splitlines():
        if not in_section:
            if header_re.match(line):
                in_section = True
            continue

        if next_section_re.match(line):
            break
        collected.append(line)

    if not in_section:
        return None

    body = "\n".join(collected).strip()
    return body if body else None


def get_commits(prev_tag: str | None, current_ref: str = "HEAD") -> list[tuple[str, str]]:
    """Fetch list of non-merge (short_hash, subject) commits between prev_tag and current_ref."""
    if prev_tag:
        git_range = f"{prev_tag}..{current_ref}"
    else:
        git_range = current_ref

    try:
        out = subprocess.check_output(
            ["git", "log", git_range, "--no-merges", "--pretty=format:%h|%s"],
            stderr=subprocess.DEVNULL,
        ).decode("utf-8")
    except subprocess.CalledProcessError:
        return []

    commits = []
    for line in out.splitlines():
        line = line.strip()
        if not line or "|" not in line:
            continue
        h, s = line.split("|", 1)
        commits.append((h.strip(), s.strip()))
    return commits


def generate_markdown(
    commits: list[tuple[str, str]],
    prev_tag: str | None = None,
    current_tag: str | None = None,
    repo: str | None = None,
) -> str:
    """Format commit subjects into a flat markdown list."""
    if not commits:
        body = "* Maintenance release with internal updates and fixes."
        if prev_tag and current_tag and repo:
            body += f"\n\n**Full Changelog**: https://github.com/{repo}/compare/{prev_tag}...{current_tag}"
        return body

    lines = ["### What's Changed"]
    for h, subject in commits:
        if repo:
            lines.append(f"- [{h}](https://github.com/{repo}/commit/{h}) {subject}")
        else:
            lines.append(f"- {h} {subject}")

    output = "\n".join(lines)

    if prev_tag and current_tag and repo:
        compare_link = f"\n\n**Full Changelog**: https://github.com/{repo}/compare/{prev_tag}...{current_tag}"
        output += compare_link

    return output.strip()


def format_release_notes(
    changelog_section: str | None,
    commits: list[tuple[str, str]],
    prev_tag: str | None = None,
    current_tag: str | None = None,
    repo: str | None = None,
) -> str:
    """Format release notes from CHANGELOG.md section, falling back to git commits."""
    if changelog_section is not None:
        output = changelog_section.strip()
        if prev_tag and current_tag and repo:
            output += f"\n\n**Full Changelog**: https://github.com/{repo}/compare/{prev_tag}...{current_tag}"
        return output

    return generate_markdown(commits, prev_tag, current_tag, repo)


def main():
    prev_tag = sys.argv[1].strip() if len(sys.argv) > 1 and sys.argv[1].strip() else None
    current_tag = sys.argv[2].strip() if len(sys.argv) > 2 and sys.argv[2].strip() else "HEAD"
    version_override = sys.argv[3].strip() if len(sys.argv) > 3 and sys.argv[3].strip() else None

    # If prev_tag not specified, try to find latest git tag before current_tag
    if not prev_tag:
        try:
            prev_tag = subprocess.check_output(
                ["git", "describe", "--tags", "--abbrev=0", f"{current_tag}^"],
                stderr=subprocess.DEVNULL,
            ).decode("utf-8").strip()
        except Exception:
            prev_tag = None

    version = version_override or read_cargo_version(Path("Cargo.toml"))
    changelog_path = Path("CHANGELOG.md")
    changelog_section: str | None = None
    if version and changelog_path.is_file():
        changelog_section = extract_changelog_section(
            changelog_path.read_text(encoding="utf-8"),
            version,
        )

    commits = [] if changelog_section is not None else get_commits(prev_tag, current_tag)
    repo = get_git_repo()
    markdown = format_release_notes(
        changelog_section=changelog_section,
        commits=commits,
        prev_tag=prev_tag,
        current_tag=current_tag,
        repo=repo,
    )
    print(markdown)


if __name__ == "__main__":
    main()
