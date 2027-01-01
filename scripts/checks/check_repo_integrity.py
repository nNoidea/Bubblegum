"""Check Cargo lints, desktop assets, README, CHANGELOG, hooks, and CI workflow invariants."""

from __future__ import annotations

import os
import tomllib

from common import RepoContext


def run(ctx: RepoContext) -> list[str]:
    violations: list[str] = []

    # 1. Cargo.toml strict lints & version
    cargo_raw = ctx.read_text("Cargo.toml")
    cargo_version: str | None = None
    if cargo_raw is None:
        violations.append("[integrity] Missing Cargo.toml")
    else:
        try:
            cargo_data = tomllib.loads(cargo_raw)
        except tomllib.TOMLDecodeError as exc:
            violations.append(f"[integrity] Invalid Cargo.toml: {exc}")
            cargo_data = {}

        pkg = cargo_data.get("package", {})
        if isinstance(pkg, dict) and isinstance(pkg.get("version"), str):
            cargo_version = pkg["version"].strip()

        lints = cargo_data.get("lints", {})
        rust_lints = lints.get("rust", {}) if isinstance(lints, dict) else {}
        clippy_lints = lints.get("clippy", {}) if isinstance(lints, dict) else {}

        if rust_lints.get("unsafe_code") != "forbid":
            violations.append("[integrity] Cargo.toml must set [lints.rust] unsafe_code = \"forbid\"")
        if clippy_lints.get("unwrap_used") != "deny":
            violations.append("[integrity] Cargo.toml must set [lints.clippy] unwrap_used = \"deny\"")
        if clippy_lints.get("panic") != "deny":
            violations.append("[integrity] Cargo.toml must set [lints.clippy] panic = \"deny\"")

    # 2. rustfmt.toml exists
    if ctx.read_text("rustfmt.toml") is None:
        violations.append("[integrity] Missing rustfmt.toml")

    # 3. Desktop entry & icon assets
    desktop = ctx.read_text("data/com.github.Bubblegum.desktop")
    if desktop is None:
        violations.append("[integrity] Missing data/com.github.Bubblegum.desktop")
    else:
        if "Exec=bubblegum" not in desktop:
            violations.append("[integrity] data/com.github.Bubblegum.desktop must contain Exec=bubblegum")
        if "Icon=com.github.Bubblegum" not in desktop:
            violations.append("[integrity] data/com.github.Bubblegum.desktop must contain Icon=com.github.Bubblegum")

    if not (ctx.root / "data/com.github.Bubblegum.png").is_file():
        violations.append("[integrity] Missing data/com.github.Bubblegum.png")

    # 4. README invariants
    readme = ctx.read_text("README.md")
    if readme is None:
        violations.append("[integrity] Missing README.md")
    else:
        if "gtk3" in readme.lower():
            violations.append("[integrity] README.md must not reference gtk3")
        if "gtk4" not in readme.lower():
            violations.append("[integrity] README.md must document GTK4")
        if "libadwaita" not in readme.lower():
            violations.append("[integrity] README.md must document Libadwaita")

    # 5. CHANGELOG.md has an entry for the current Cargo.toml version
    changelog = ctx.read_text("CHANGELOG.md")
    if changelog is None:
        violations.append("[integrity] Missing CHANGELOG.md")
    elif cargo_version and f"## {cargo_version}" not in changelog:
        violations.append(
            f"[integrity] CHANGELOG.md is missing a '## {cargo_version}' section matching Cargo.toml"
        )

    # 6. Git hooks exist and are executable
    for hook in (".githooks/pre-commit", ".githooks/pre-push"):
        hook_path = ctx.root / hook
        if not hook_path.is_file():
            violations.append(f"[integrity] Missing git hook: {hook}")
        elif not os.access(hook_path, os.X_OK):
            violations.append(f"[integrity] Git hook is not executable: {hook}")

    makefile = ctx.read_text("Makefile")
    if makefile is not None and "./scripts/headless.sh cargo test" not in makefile:
        violations.append("[integrity] Makefile must run cargo test through scripts/headless.sh")

    # 7. CI workflow invariants
    for wf_name in ("ci.yml", "release.yml"):
        rel = f".github/workflows/{wf_name}"
        content = ctx.read_text(rel)
        if content is None:
            violations.append(f"[integrity] Missing CI workflow: {rel}")
            continue
        if "scripts/checks/run.py" not in content:
            violations.append(f"[integrity] {rel} must run scripts/checks/run.py")
        if "./scripts/headless.sh cargo test" not in content:
            violations.append(f"[integrity] {rel} must run cargo test through scripts/headless.sh")
        if "libgtk-4-dev libadwaita-1-dev" not in content:
            violations.append(f"[integrity] {rel} must install libgtk-4-dev libadwaita-1-dev")
        if "cargo clippy" not in content or "-D warnings" not in content:
            violations.append(f"[integrity] {rel} must run cargo clippy with -D warnings")

    # 8. No stray references to other repos
    foreign_ref = "niri" + "-bar"
    for rel in ctx.files:
        if rel == "scripts/checks/check_repo_integrity.py":
            continue
        text = ctx.read_text(rel)
        if text is not None and foreign_ref in text:
            violations.append(f"[integrity] {rel}: contains stray '{foreign_ref}' reference")

    return violations
