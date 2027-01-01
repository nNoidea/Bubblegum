"""Check architectural invariants, module boundaries, and Rust hygiene rules."""

from __future__ import annotations

import re

from common import (
    RepoContext,
    rust_test_spans,
    rust_production_code,
    strip_rust_comments,
    strip_rust_comments_and_strings,
)

# Modules that must remain 100% GTK/GDK/Libadwaita free (pure core, testable without a display).
PURE_CORE_FILES = {
    "src/models.rs",
    "src/cache.rs",
    "src/backends/mod.rs",
    "src/backends/runner.rs",
    "src/backends/cargo.rs",
    "src/backends/flatpak.rs",
    "src/backends/dnf.rs",
}

# Widget code: runs on the GTK main thread for every redraw and signal.
GTK_WIDGET_FILES = re.compile(r"src/ui\.rs|src/ui/.*\.rs")
FILE_ACCESS_RE = re.compile(
    r"\b(?:std::)?fs::|\bFile::(?:open|create)\b|\bPixbuf::from_(?:file|stream|resource)|\bTexture::from_file"
)

GTK_IMPORT_RE = re.compile(
    r"\b(?:gtk|gdk|gtk4|gdk4|adw|libadwaita)\s*::",
)

# Every external command goes through the CommandRunner trait so backends stay mockable.
PROCESS_SPAWN_RE = re.compile(r"\b(?:std::process::|tokio::process::)?Command::new\s*\(")
PROCESS_SPAWN_FILE = "src/backends/runner.rs"

TOKIO_RUNTIME_RE = re.compile(
    r"\btokio::runtime::(?:Builder::new_(?:current_thread|multi_thread)|Runtime::new)\s*\("
)
TOKIO_RUNTIME_FILE = "src/main.rs"

# `print!`-family macros panic when their stream is closed; only the CLI entry points may use them.
RAW_PRINT_RE = re.compile(r"\be?print(?:ln)?!\s*[(\[{]")
PRINT_ALLOWED_FILES = {"src/main.rs", "src/cli.rs"}

# Tests guarded by this silently pass without running; use crate::test_util::run_gtk_test instead.
SILENT_GTK_SKIP_RE = re.compile(r"\bis_initialized(?:_main_thread)?\s*\(")
IGNORE_TEST_RE = re.compile(r"#\[ignore(?:\s*\([^\)]*\))?\]")
INCLUDE_CONFIG_RE = re.compile(r'include_str!\s*\(\s*"(?:\.\./)*\.config')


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

        # Panicking print macros stay in the CLI entry points
        if rel not in PRINT_ALLOWED_FILES and RAW_PRINT_RE.search(prod_code):
            violations.append(
                f"[architecture] {rel}: print!/eprintln! panic when the stream is closed; use glib::g_message!/g_warning!"
            )

        # Single Tokio runtime, created at startup
        if rel != TOKIO_RUNTIME_FILE and TOKIO_RUNTIME_RE.search(prod_code):
            violations.append(
                f"[architecture] {rel}: ad-hoc Tokio runtime creation is forbidden outside {TOKIO_RUNTIME_FILE}"
            )

        # External commands only through CommandRunner
        if rel != PROCESS_SPAWN_FILE and PROCESS_SPAWN_RE.search(prod_code):
            violations.append(
                f"[architecture] {rel}: spawn external commands through backends::CommandRunner, not Command::new"
            )

        # Pure core GTK-free boundary
        if rel in PURE_CORE_FILES and GTK_IMPORT_RE.search(code_no_strings):
            violations.append(
                f"[architecture] {rel}: pure core module must not depend on GTK/GDK/Libadwaita"
            )

        # Disk access stays off the GTK thread
        if GTK_WIDGET_FILES.fullmatch(rel) and FILE_ACCESS_RE.search(prod_code):
            violations.append(
                f"[architecture] {rel}: widget code must not touch the disk; do it in app_state/cache off the GTK thread"
            )

        # GTK tests must run, not skip when GTK happens to be uninitialized
        for start, end in rust_test_spans(raw):
            if SILENT_GTK_SKIP_RE.search(code_no_strings[start:end]):
                violations.append(
                    f"[testing] {rel}: tests must not branch on gtk::is_initialized*(); wrap them in run_gtk_test"
                )
                break

        # No #[ignore] tests
        if IGNORE_TEST_RE.search(code):
            violations.append(
                f"[testing] {rel}: #[ignore] tests are forbidden; fix or remove them"
            )

        # No include_str! on gitignored .config/
        if INCLUDE_CONFIG_RE.search(code):
            violations.append(
                f"[architecture] {rel}: must not include_str! gitignored .config/ paths"
            )

    return violations
