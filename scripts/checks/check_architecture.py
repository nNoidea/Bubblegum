"""Check architectural invariants, module boundaries, and Rust hygiene rules."""

from __future__ import annotations

import re

from common import RepoContext, strip_rust_comments, strip_rust_comments_and_strings

# Modules that must remain 100% GTK/GDK/Libadwaita free (pure core).
PURE_CORE_FILES = {
    "src/models.rs",
    "src/cache.rs",
    "src/backends/mod.rs",
    "src/backends/runner.rs",
    "src/backends/cargo.rs",
    "src/backends/dnf.rs",
    "src/backends/flatpak.rs",
}

GTK_IMPORT_RE = re.compile(
    r"\b(?:gtk|gdk|gtk4|gdk4|adw|libadwaita)\s*::",
)

TOKIO_RUNTIME_RE = re.compile(
    r"\btokio::runtime::(?:Builder::new_(?:current_thread|multi_thread)|Runtime::new)\s*\("
)
DIRECT_COMMAND_RE = re.compile(r"\b(?:std::process::)?Command::new\s*\(")
IGNORE_TEST_RE = re.compile(r"#\[ignore(?:\s*\([^\)]*\))?\]")


def _prod_section(source: str) -> str:
    """Return the portion of a Rust file before `#[cfg(test)]`."""
    marker = re.search(r"#\[cfg\(test\)\]", source)
    return source[:marker.start()] if marker else source


def run(ctx: RepoContext) -> list[str]:
    violations: list[str] = []

    # 1. Verify ARCHITECTURE.md exists and documents every top-level entry in src/.
    arch_text = ctx.read_text("ARCHITECTURE.md")
    if arch_text is None:
        violations.append("[architecture] Missing ARCHITECTURE.md at repository root")
    else:
        src_dir = ctx.root / "src"
        if src_dir.is_dir():
            for entry in sorted(src_dir.iterdir()):
                if entry.name.startswith("."):
                    continue
                expected = f"{entry.name}/" if entry.is_dir() else entry.name
                if expected not in arch_text:
                    violations.append(
                        f"[architecture] ARCHITECTURE.md must document top-level src entry '{expected}'"
                    )

    # 2. Scan all Rust source files for architectural & hygiene invariants.
    for rel in ctx.files:
        if not (rel.startswith("src/") and rel.endswith(".rs")):
            continue
        raw = ctx.read_text(rel)
        if raw is None:
            continue

        code = strip_rust_comments(raw)
        code_no_strings = strip_rust_comments_and_strings(raw)
        prod_code = strip_rust_comments_and_strings(_prod_section(raw))

        # Single Tokio runtime creation point (main.rs only in production)
        if rel != "src/main.rs" and TOKIO_RUNTIME_RE.search(prod_code):
            violations.append(
                f"[architecture] {rel}: ad-hoc Tokio runtime creation is forbidden outside src/main.rs"
            )

        # Backends must use CommandRunner instead of spawning std::process::Command directly
        if rel.startswith("src/backends/") and rel != "src/backends/runner.rs":
            if DIRECT_COMMAND_RE.search(prod_code):
                violations.append(
                    f"[architecture] {rel}: direct Command::new() is forbidden in backends; use CommandRunner"
                )

        # Pure core GTK-free boundary
        if rel in PURE_CORE_FILES and GTK_IMPORT_RE.search(code_no_strings):
            violations.append(
                f"[architecture] {rel}: pure core module must not depend on GTK/GDK/Libadwaita"
            )

        # No #[ignore] tests
        if IGNORE_TEST_RE.search(code):
            violations.append(
                f"[testing] {rel}: #[ignore] tests are forbidden; fix or remove them"
            )

    return violations
