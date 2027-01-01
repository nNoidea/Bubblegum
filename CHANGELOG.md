# Changelog

## 0.1.10

### Maintenance
- Fixed DNF uninstall previews hiding dependent packages whose names start with `Package` (such as `PackageKit-*`).
- Reused a single text mark while streaming uninstall logs instead of accumulating a mark per line.
- Disabled the refresh button while the startup refresh is running, decoupled application state from UI icon lookup, and reorganized the UI into submodules.

## 0.1.9

### Maintenance
- Kept a package manager's packages listed when its refresh fails, and reported backends that crash instead of silently dropping them.
- Refreshed the package list after an uninstall even when another refresh was already running.
- Showed the complete uninstall log when a package manager prints text that is not valid UTF-8.
- Changed the uninstall dialog title once the uninstall finishes or fails, and showed a message when the startup refresh has problems.
- Fixed wrong or missing application icons for desktop files that define extra actions.

## 0.1.8

### Maintenance
- Fixed DNF uninstall preview parsing so transaction summary lines are ignored and prefix-named dependent packages are no longer hidden.
- Made DNF desktop icon selection deterministic across refreshes.
- Added `--` option terminators before package names/IDs in DNF, Flatpak, and Cargo commands.
- Reused the existing window on relaunch, fixed doubled `vv` in Cargo uninstall dialogs, refreshed packages only after uninstall completes, cached the fuzzy search matcher, and hardened toast dismissal.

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
