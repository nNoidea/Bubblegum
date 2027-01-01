# Changelog

## 0.1.7

### Maintenance
- Enforced strict Rust/Clippy lints, formatting rules, and automated repository guardrails (privacy, architecture, integrity, docs, and git hooks).
- Fixed startup cache streaming race against live refreshes, atomic XDG cache writes, and RAII busy guards for refresh/uninstall operations.
- Treated unavailable package managers as non-fatal so systems without all three backends still persist cache and avoid false refresh error toasts.
- Pinned `LC_ALL=C.UTF-8` for backend subprocesses and improved DNF uninstall impact error handling so failed previews warn instead of silently showing zero affected packages.
- Made unit tests hermetic (no host cache or system directory mutations) and enabled real headless GTK4/Libadwaita widget test execution.

## 0.1.6

### Maintenance
- Initial quality automation, lint hardening, and backend/UI fixes.

## 0.1.5

### New
- Added instant startup with real-time streaming disk cache.

## 0.1.4

### New
- Added custom application icon and desktop entry assets.
