"""Check desktop entry, install targets, boxtest script, README, and CI workflow invariants."""

from __future__ import annotations

import re

from common import RepoContext

APP_ID = "com.github.Bubblegum"
DESKTOP_FILE = f"data/{APP_ID}.desktop"
APP_ICON = f"data/{APP_ID}.png"
BUILD_DEPS = "libgtk-4-dev libadwaita-1-dev"


def run(ctx: RepoContext) -> list[str]:
    violations: list[str] = []

    desktop = ctx.read_text(DESKTOP_FILE)
    if desktop is None:
        violations.append(f"[integrity] Missing desktop entry: {DESKTOP_FILE}")
    else:
        for line in ("[Desktop Entry]", "Exec=bubblegum", f"Icon={APP_ID}"):
            if not re.search(rf"^{re.escape(line)}\s*$", desktop, re.MULTILINE):
                violations.append(f"[integrity] {DESKTOP_FILE} must contain the line: {line}")
    if not (ctx.root / APP_ICON).is_file():
        violations.append(f"[integrity] Missing app icon: {APP_ICON}")

    makefile = ctx.read_text("Makefile")
    if makefile is None:
        violations.append("[integrity] Missing Makefile")
    else:
        for path in (DESKTOP_FILE, APP_ICON):
            if makefile.count(path) < 1:
                violations.append(f"[integrity] Makefile install must install {path}")
        if makefile.count(f"{APP_ID}.desktop") < 2 or makefile.count(f"{APP_ID}.png") < 2:
            violations.append("[integrity] Makefile uninstall must remove the desktop entry and icon it installs")

    boxtest = ctx.read_text("scripts/boxtest.sh")
    if boxtest is not None:
        if BUILD_DEPS not in boxtest:
            violations.append(f"[integrity] scripts/boxtest.sh must install {BUILD_DEPS}")
        if "libgtk-3-dev" in boxtest:
            violations.append("[integrity] scripts/boxtest.sh must not reference libgtk-3-dev")
        if 'IMAGE="${IMAGE:-ubuntu:26.04}"' not in boxtest:
            violations.append("[integrity] scripts/boxtest.sh must default to ubuntu:26.04")
        if "sudo -E" in boxtest:
            violations.append("[integrity] scripts/boxtest.sh must not use sudo -E")
        if "sudo mkdir -p /usr/local/cargo /usr/local/rustup" not in boxtest:
            violations.append(
                "[integrity] scripts/boxtest.sh must create /usr/local/cargo and /usr/local/rustup"
            )
        if "xvfb" not in boxtest:
            violations.append("[integrity] scripts/boxtest.sh must install xvfb (headless GTK tests)")
        if "CARGO_TARGET_DIR=" not in boxtest:
            violations.append(
                "[integrity] scripts/boxtest.sh must set CARGO_TARGET_DIR so it never reuses the host target/"
            )

    readme = ctx.read_text("README.md")
    if readme is not None:
        lower = readme.lower()
        if "gtk3" in lower:
            violations.append("[integrity] README.md must not reference gtk3")
        if "gtk4" not in lower:
            violations.append("[integrity] README.md must document GTK4")
        if "libadwaita" not in lower:
            violations.append("[integrity] README.md must document Libadwaita")
        if "niri-bar" in lower:
            violations.append("[integrity] README.md must not mention niri-bar (copy/paste leftover)")

    if makefile is not None and "./scripts/headless.sh cargo test" not in makefile:
        violations.append("[integrity] Makefile test must run cargo test through scripts/headless.sh")

    violations.extend(_check_ci(ctx))
    return violations


SETUP_ACTION = ".github/actions/setup/action.yml"
WORKFLOW_DIR = ".github/workflows"

# Text every file must contain, because some past CI breakage depended on it.
CI_REQUIRED = {
    f"{WORKFLOW_DIR}/ci.yml": (
        "scripts/checks/run.py",
        'unittest discover -s scripts -p "test_*.py"',
        "cargo fmt --all -- --check",
        "cargo clippy --all-targets --locked -- -D warnings",
        # GTK tests must run for real on a private display, never skip or touch a desktop.
        "./scripts/headless.sh cargo test --all-targets --locked",
        "./scripts/headless.sh cargo tarpaulin --fail-under",
        "packages: xvfb",
        # Pinned download: never run an unverified coverage binary.
        "sha256sum -c",
    ),
    f"{WORKFLOW_DIR}/release.yml": ("workflow_call:", "scripts/generate_changelog.py"),
    # Only these two may release, each only from its own branch.
    f"{WORKFLOW_DIR}/main.yml": (
        "branches: [ main ]",
        "uses: ./.github/workflows/ci.yml",
        "channel: stable",
    ),
    f"{WORKFLOW_DIR}/dev.yml": (
        "branches: [ dev ]",
        "uses: ./.github/workflows/ci.yml",
        "channel: dev",
    ),
    f"{WORKFLOW_DIR}/other.yml": (
        "pull_request:",
        "branches-ignore: [ main, dev ]",
        "uses: ./.github/workflows/ci.yml",
    ),
    SETUP_ACTION: (
        BUILD_DEPS,
        # The azure mirror regularly times out.
        r"azure\.archive\.ubuntu\.com",
        "Acquire::http::Timeout",
    ),
}


def _job(workflow: str, name: str) -> str:
    """The text of one top-level job, without its header line."""
    match = re.search(rf"^  {re.escape(name)}:\n((?:(?:    .*)?\n)*)", workflow, re.MULTILINE)
    return match.group(1) if match else ""


def _check_ci(ctx: RepoContext) -> list[str]:
    violations: list[str] = []
    for rel, required in CI_REQUIRED.items():
        content = ctx.read_text(rel)
        if content is None:
            violations.append(f"[integrity] Missing CI file: {rel}")
            continue
        for text in required:
            if text not in content:
                violations.append(f"[integrity] {rel} must contain: {text}")
        for runner in re.findall(r"runs-on:\s*(\S+)", content):
            if runner != "ubuntu-26.04":
                violations.append(f"[integrity] {rel} must run on ubuntu-26.04, not {runner}")
        if rel.endswith(("main.yml", "dev.yml")):
            if "branches-ignore" in content:
                violations.append(f"[integrity] {rel} releases, so it must name its one branch")
        elif rel != f"{WORKFLOW_DIR}/release.yml" and "release.yml" in content:
            violations.append(f"[integrity] {rel} must not release")

    # Every workflow file must be one of the known ones, so nothing releases on the side.
    known = {rel for rel in CI_REQUIRED if rel.startswith(WORKFLOW_DIR)} | {
        f"{WORKFLOW_DIR}/ci.yml",
        f"{WORKFLOW_DIR}/dependency-check.yml",
    }
    for rel in ctx.files:
        if rel.startswith(f"{WORKFLOW_DIR}/") and rel not in known:
            violations.append(f"[integrity] Unknown workflow {rel}; wire it through ci.yml or add it to CI_REQUIRED")

    ci = ctx.read_text(f"{WORKFLOW_DIR}/ci.yml") or ""
    if re.search(r"^    (?:if|needs):", _job(ci, "test"), re.MULTILINE):
        violations.append("[integrity] ci.yml: the test job must run on every push, unconditionally")
    return violations
