"""Check for personal data leaks, external paths, secrets, forbidden files, and host probes."""

from __future__ import annotations

import os
import posixpath
import pwd
import re
from pathlib import Path

from common import RepoContext, rust_test_spans, strip_rust_comments

FORBIDDEN_EXTENSIONS = {".jks", ".keystore", ".pass", ".prompt", ".log"}
FORBIDDEN_EXACT_PATHS = {"TODO.md", ".privacy-denylist", ".env"}
FORBIDDEN_DIR_PREFIXES = (".config/", ".agents/")

# Explicit (file, tilde-path prefix) allowlist for standard user-facing docs/config/CI paths.
ALLOWED_TILDE_PATHS: dict[str, tuple[str, ...]] = {
    ".github/workflows/ci.yml": ("~/.cargo/",),
    "README.md": ("~/.local",),
    "ARCHITECTURE.md": ("~/.cargo",),
    "scripts/check_dependencies.py": ("~/.local",),
}

# Explicit (file, abs-home prefix) allowlist for synthetic placeholder home paths in unit tests.
ALLOWED_ABS_HOME_PATHS: dict[str, tuple[str, ...]] = {
    "src/backends/cargo.rs": ("/home/user/",),
    "src/cache.rs": ("/home/user",),
}

# Explicit (file, host-root prefix) allowlist for legitimate Linux runtime / CI / synthetic test paths.
ALLOWED_HOST_PATHS: dict[str, tuple[str, ...]] = {
    ".github/workflows/dependency-check.yml": ("/tmp/dep-report.md",),
    "scripts/boxtest.sh": ("/var/tmp/bubblegum-boxtest-target",),
    "src/ui.rs": ("/var/lib/flatpak/exports/share/icons",),
    "ARCHITECTURE.md": ("/var/lib/flatpak",),
}

# Explicit allowlist for files containing synthetic path-traversal rejection unit tests.
ALLOWED_PARENT_ESCAPE_FILES: set[str] = set()

ALLOWED_EMAIL_DOMAINS = (
    "users.noreply.github.com",
    "example.com",
    "gnu.org",
    "fsf.org",
)

GENERIC_USERNAMES = {
    "root",
    "user",
    "runner",
    "ubuntu",
    "admin",
    "vscode",
    "docker",
    "codespace",
    "circleci",
    "gitlab",
    "jenkins",
    "build",
    "nobody",
}

# Files that define or unit-test the scanner regexes themselves (still checked
# for dynamic username and .privacy-denylist entries).
SELF_SCANNER_FILES = {
    "scripts/checks/check_privacy.py",
    "scripts/checks/test_checks.py",
}

ABS_HOME_RE = re.compile(
    r"(?:"
    + r"(?<!://)(?<![A-Za-z0-9_./-])/" + r"(?:home|Users)/[^\s\"'`)\]>]*"
    + r"|[A-Za-z]:[/\\]Users[/\\][^\s\"'`)\]>]*"
    + r"|file://[^\s\"'`)\]>]*"
    + r")"
)

TILDE_PATH_RE = re.compile(r"(?<![A-Za-z0-9_~])~/[^\s\"'`)\]>]*")

HOST_ROOT_PATH_RE = re.compile(
    r"(?<!://)(?<![A-Za-z0-9_./-])(/(?:mnt|media|opt|srv|root|var|tmp)/[^\s\"'`)\]>]*)"
)

PARENT_ESCAPE_RE = re.compile(r"(?:^|[\s\"'`(\[=:])((?:\.\.[/\\])+[^\s\"'`)\]>]*)")

EMAIL_RE = re.compile(r"\b[A-Za-z0-9._%+\-\[\]]+@([A-Za-z0-9.-]+\.[A-Za-z]{2,})\b")

SECRET_PATTERNS: list[tuple[str, re.Pattern[str]]] = [
    ("private key header", re.compile(r"-----BEGIN " + r"[A-Z0-9 ]*PRIVATE KEY-----")),
    ("GitHub classic token", re.compile(r"\b" + r"gh[pousr]_[A-Za-z0-9]{30,}\b")),
    ("GitHub fine-grained token", re.compile(r"\b" + r"github_pat_[A-Za-z0-9_]{30,}\b")),
    ("Google API key", re.compile(r"\b" + r"AIza[0-9A-Za-z_\-]{30,}\b")),
    ("AWS access key", re.compile(r"\b" + r"AKIA[0-9A-Z]{16}\b")),
    ("OpenAI-style secret key", re.compile(r"\b" + r"sk-[A-Za-z0-9_\-]{32,}\b")),
    ("Slack token", re.compile(r"\b" + r"xox[baprs]-[0-9A-Za-z\-]{10,}\b")),
]

# Live host directories that must never be probed inside Rust #[cfg(test)] blocks.
FORBIDDEN_TEST_HOST_PROBES = (
    "/var/lib/flatpak",
    "/usr/share/pixmaps",
    "/usr/share/applications",
    "/usr/share/icons",
    "~/.local/share",
    "~/.cargo",
)

# Constructors that bind the real host (system dirs, real package managers); tests must inject fakes.
FORBIDDEN_TEST_HOST_CONSTRUCTORS = (
    ("DnfBackend::new(", "use DnfBackend::with_dirs with temp dirs"),
    ("AppState::new()", "use AppState::with_backends with mock backends"),
)


def load_privacy_denylist(root: Path) -> list[str]:
    denylist_file = root / ".privacy-denylist"
    if not denylist_file.is_file():
        return []
    terms: list[str] = []
    for raw in denylist_file.read_text(encoding="utf-8", errors="ignore").splitlines():
        term = raw.strip()
        if term and not term.startswith("#"):
            terms.append(term)
    return terms


def detect_local_username() -> str | None:
    if os.environ.get("CI", "").lower() in ("true", "1"):
        return None
    # Not the home directory's name: containers may have their own (distrobox).
    name = pwd.getpwuid(os.getuid()).pw_name
    if len(name) < 4 or name.lower() in GENERIC_USERNAMES:
        return None
    return name


def scan_line(rel: str, lineno: int, line: str) -> list[str]:
    """Scan a single line of a non-scanner tracked file for path/email/secret leaks."""
    violations: list[str] = []

    allowed_home = ALLOWED_ABS_HOME_PATHS.get(rel, ())
    for m in ABS_HOME_RE.finditer(line):
        found = m.group(0)
        if not any(found.startswith(pref) for pref in allowed_home):
            violations.append(f"[external-path] {rel}:{lineno}: forbidden path '{found}'")

    allowed_tilde = ALLOWED_TILDE_PATHS.get(rel, ())
    for m in TILDE_PATH_RE.finditer(line):
        found = m.group(0)
        if not any(found.startswith(pref) for pref in allowed_tilde):
            violations.append(f"[external-path] {rel}:{lineno}: forbidden tilde path '{found}'")

    if not line.lstrip().startswith("#!"):
        allowed_host = ALLOWED_HOST_PATHS.get(rel, ())
        for m in HOST_ROOT_PATH_RE.finditer(line):
            found = m.group(1)
            if not any(found.startswith(pref) for pref in allowed_host):
                violations.append(f"[external-path] {rel}:{lineno}: forbidden host path '{found}'")

    if rel not in ALLOWED_PARENT_ESCAPE_FILES:
        file_dir = posixpath.dirname(rel)
        for m in PARENT_ESCAPE_RE.finditer(line):
            candidate = m.group(1).replace("\\", "/")
            resolved = posixpath.normpath(posixpath.join(file_dir, candidate))
            if resolved == ".." or resolved.startswith("../"):
                violations.append(
                    f"[external-path] {rel}:{lineno}: relative path escapes repo root '{m.group(1)}'"
                )

    for m in EMAIL_RE.finditer(line):
        domain = m.group(1).lower()
        if not any(
            domain == allowed or domain.endswith("." + allowed)
            for allowed in ALLOWED_EMAIL_DOMAINS
        ):
            violations.append(f"[privacy] {rel}:{lineno}: non-allowlisted email '{m.group(0)}'")

    for label, regex in SECRET_PATTERNS:
        if regex.search(line):
            violations.append(f"[secret] {rel}:{lineno}: possible {label} detected")

    return violations


def scan_rust_tests_for_host_probes(rel: str, text: str) -> list[str]:
    """Ensure Rust #[cfg(test)] sections do not probe live host directories."""
    violations: list[str] = []
    code = strip_rust_comments(text)
    for start, end in rust_test_spans(text):
        start_line = text[:start].count("\n") + 1
        for offset, line in enumerate(code[start:end].splitlines()):
            for probe in FORBIDDEN_TEST_HOST_PROBES:
                if probe in line:
                    violations.append(
                        f"[hermetic-test] {rel}:{start_line + offset}: "
                        f"test code references live host path '{probe}'"
                    )
            for ctor, hint in FORBIDDEN_TEST_HOST_CONSTRUCTORS:
                if ctor in line:
                    violations.append(
                        f"[hermetic-test] {rel}:{start_line + offset}: "
                        f"test code calls host-bound {ctor.rstrip('(')}; {hint}"
                    )
    return violations


def run(ctx: RepoContext) -> list[str]:
    violations: list[str] = []
    denylist = load_privacy_denylist(ctx.root)
    local_user = detect_local_username()
    user_re = (
        re.compile(rf"(?<![A-Za-z0-9_]){re.escape(local_user)}(?![A-Za-z0-9_])", re.IGNORECASE)
        if local_user
        else None
    )

    for rel in ctx.files:
        p = Path(rel)
        if rel in FORBIDDEN_EXACT_PATHS or p.name.startswith(".env."):
            violations.append(f"[privacy] Forbidden tracked file: {rel}")
        if p.suffix.lower() in FORBIDDEN_EXTENSIONS or rel.endswith(".tar.gz"):
            violations.append(f"[privacy] Forbidden sensitive/artifact extension tracked: {rel}")
        if any(rel.startswith(prefix) for prefix in FORBIDDEN_DIR_PREFIXES):
            violations.append(f"[privacy] Forbidden directory tracked: {rel}")

        text = ctx.read_text(rel)
        if text is None:
            continue

        is_scanner_self = rel in SELF_SCANNER_FILES

        for lineno, line in enumerate(text.splitlines(), 1):
            if user_re and user_re.search(line):
                violations.append(f"[privacy] {rel}:{lineno}: contains local OS username")
            for term in denylist:
                if term.lower() in line.lower():
                    violations.append(f"[privacy] {rel}:{lineno}: matches .privacy-denylist entry")

            if not is_scanner_self:
                violations.extend(scan_line(rel, lineno, line))

        if rel.startswith("src/") and rel.endswith(".rs"):
            violations.extend(scan_rust_tests_for_host_probes(rel, text))

    return violations
