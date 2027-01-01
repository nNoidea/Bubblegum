"""Check architectural invariants, module boundaries, and Rust hygiene rules."""

from __future__ import annotations

import re

from common import (
    RepoContext,
    rust_production_code,
    rust_test_spans,
    strip_rust_comments,
    strip_rust_comments_and_strings,
)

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
DIRECT_COMMAND_RE = re.compile(r"\b(?:(?:std|tokio)::process::)?Command::new\s*\(")
# print!/eprintln! panic when the stream is closed; only the CLI entry points may use them.
RAW_PRINT_RE = re.compile(r"\be?print(?:ln)?!\s*[(\[{]")
PRINT_ALLOWED_FILES = {"src/main.rs", "src/cli.rs"}
# Ends a line stream at its first bad line, hiding the rest.
TRUNCATING_LINES_RE = re.compile(r"\bmap_while\s*\(\s*(?:std::result::)?Result::ok\b")
# Tests guarded by this pass without running; they belong in crate::test_util::run_gtk_test.
SILENT_GTK_SKIP_RE = re.compile(r"\bis_initialized(?:_main_thread)?\s*\(")
IGNORE_TEST_RE = re.compile(r"#\[ignore(?:\s*\([^\)]*\))?\]")
UI_REF_RE = re.compile(r"\bcrate::ui\b")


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
        prod_code = rust_production_code(raw)

        if rel not in PRINT_ALLOWED_FILES and RAW_PRINT_RE.search(prod_code):
            violations.append(f"[architecture] {rel}: print!/eprintln! is forbidden outside the CLI entry points")

        if TRUNCATING_LINES_RE.search(prod_code):
            violations.append(
                f"[architecture] {rel}: map_while(Result::ok) drops everything after the first bad line"
            )

        if rel != "src/test_util.rs" and any(
            SILENT_GTK_SKIP_RE.search(code_no_strings[start:end]) for start, end in rust_test_spans(raw)
        ):
            violations.append(f"[testing] {rel}: tests must use run_gtk_test, not skip when GTK is uninitialized")

        # Single Tokio runtime creation point (main.rs only in production)
        if rel != "src/main.rs" and TOKIO_RUNTIME_RE.search(prod_code):
            violations.append(
                f"[architecture] {rel}: ad-hoc Tokio runtime creation is forbidden outside src/main.rs"
            )

        # External commands go through CommandRunner so they stay mockable
        if rel != "src/backends/runner.rs" and DIRECT_COMMAND_RE.search(prod_code):
            violations.append(f"[architecture] {rel}: direct Command::new() is forbidden; use CommandRunner")

        # Pure core GTK-free boundary
        if rel in PURE_CORE_FILES and GTK_IMPORT_RE.search(code_no_strings):
            violations.append(
                f"[architecture] {rel}: pure core module must not depend on GTK/GDK/Libadwaita"
            )

        # State layer must not reach upward into UI widgets/helpers
        if rel == "src/app_state.rs" and UI_REF_RE.search(prod_code):
            violations.append(
                f"[architecture] {rel}: app_state must not depend on crate::ui (inject UI callbacks instead)"
            )

        # No #[ignore] tests
        if IGNORE_TEST_RE.search(code):
            violations.append(
                f"[testing] {rel}: #[ignore] tests are forbidden; fix or remove them"
            )

    return violations
