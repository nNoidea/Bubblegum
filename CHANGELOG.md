# Changelog

User-facing release notes for Bubblegum. Each `## X.Y.Z` section matches the `version` in `Cargo.toml` and is automatically used by `scripts/generate_changelog.py` when creating GitHub releases.

Sections use two categories (omitting whichever has no entries, and omitting internal-only README/CI/test edits):
- **New**: new features and noticeable user-facing improvements.
- **Maintenance**: bug fixes, dependency updates, and internal hardening.

## 0.1.6

### Maintenance
- Hardened the app against crashes: removed every `unwrap()` and `panic!` from production code, recover from poisoned locks, and exit cleanly if the async runtime or display cannot start.
- Fixed the uninstall preview hiding packages whose name is a prefix of the one being removed (e.g. `python3` when removing `python3-foo`), and picking up words from DNF's summary lines as package names.
- Package icons for DNF apps are now chosen consistently instead of varying between refreshes.
- Launching Bubblegum while it is already open now brings the existing window forward instead of opening a second one.
- A crashing backend is now reported as failed instead of the partial package list being cached as complete; the cache is written atomically.
- After an uninstall, the package list now refreshes once the removal has finished, even if the log window is closed early.
- Searching is faster on systems with thousands of packages.
- Fixed the window title ("Bubblegum") and the doubled `vv` in the uninstall dialog for Cargo packages.
- Removed the unused `anyhow` dependency.

## 0.1.5

### New
- Instant startup: the last package list is loaded from a disk cache and streamed in while a fresh scan runs.
- Custom application icon and desktop entry.
