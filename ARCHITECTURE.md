# Bubblegum Architecture & Engineering Guide

This document defines the architectural invariants and module boundaries for Bubblegum, a GTK4 + Libadwaita GUI that lists and uninstalls packages from DNF, Flatpak and Cargo. Changes must follow these conventions rather than introduce parallel patterns. The invariants marked *(enforced)* are checked by [scripts/checks/check_architecture.py](scripts/checks/check_architecture.py) and the Cargo/Clippy lints in [Cargo.toml](Cargo.toml) inside `make test`.

---

## 1. Core Invariants

1. **Threading**
   - **GTK main thread** owns every widget, `gio::ListStore` and `RefCell` UI state. It never reads the disk *(enforced: no `std::fs`/`File::open`/`Pixbuf::from_file` in `ui.rs`)* and never blocks on external commands.
   - **One Tokio runtime**, created once in `main.rs` *(enforced)*. Backend work (running `dnf`, `flatpak`, `cargo`) runs off the GTK thread and results are streamed back into the list stores.

2. **Pure core, thin GTK shell**
   - `models.rs`, `cache.rs` and everything in `backends/` are GTK/GDK/Libadwaita free *(enforced)*, so parsers and backend logic are unit-testable without a display.
   - `ui.rs` renders state; it does not own parsing or I/O.

3. **All external commands go through `CommandRunner`**
   - `std::process::Command` / `tokio::process::Command` appear only in `backends/runner.rs` *(enforced)*. Backends take an `Arc<dyn CommandRunner>`, so tests inject `MockCommandRunner` and never run real package managers.

4. **Single source of truth**
   - `AppState` holds the package/repository stores and per-backend status. The disk cache (`cache.rs`) is a startup snapshot only; a live fetch always replaces it.
   - The version in `Cargo.toml` is the only version; `CHANGELOG.md` has a matching `## X.Y.Z` section for each release.

5. **Consistent hygiene**
   - Zero `unsafe` (`unsafe_code = "forbid"`), zero `.unwrap()` / `panic!()` in production code (`unwrap_used = "deny"`, `panic = "deny"`), zero Clippy warnings. Tests may unwrap (see [clippy.toml](clippy.toml)).
   - `print!`/`eprintln!` only in `main.rs` and `cli.rs` *(enforced)*; elsewhere log with `glib::g_message!` / `g_warning!`.
   - Lock poisoning is recovered with `.lock().unwrap_or_else(PoisonError::into_inner)`.

6. **Hermetic tests**
   - Tests never probe live host directories (`/var/lib/flatpak`, `/usr/share/applications`, `/usr/share/icons`, `~/.cargo`, …) *(enforced by `check_privacy.py`)* and never run real package managers. Use `MockCommandRunner` and temp directories.
   - Under `cfg(test)`, `cache::default_cache_dir()` points at a per-thread temp directory, so tests can never overwrite the user's real cache.
   - `#[ignore]` tests are forbidden *(enforced)*.
   - GTK tests run for real through `crate::test_util::run_gtk_test` on a private headless display started by `scripts/headless.sh` (Xvfb in CI, `gtk4-broadwayd` locally), never on the desktop session. Branching on `gtk::is_initialized*()` in tests is forbidden *(enforced)*, and GTK critical warnings fail the run (`G_DEBUG=fatal-criticals`).

---

## 2. Module & File Responsibility Map

```text
src/
├── main.rs          # Entry point: CLI dispatch, Tokio runtime, adw::Application, global CSS
├── cli.rs           # --help / --version handling (the only other place allowed to print)
├── app_state.rs     # AppState: list stores, backend statuses, fetch/uninstall orchestration, cache streaming
├── cache.rs         # JSON disk cache at $XDG_CACHE_HOME/bubblegum/cache.json
├── models.rs        # Package, Repository, PackageManager data types
├── ui.rs            # GTK4/Libadwaita window, package grid, detail panel, repositories page, uninstall dialogs
├── test_util.rs     # Test-only: run_gtk_test (single persistent GTK thread, headless only)
└── backends/        # Package-manager backends behind the Backend trait
    ├── mod.rs       # Backend trait, BackendData, BackendError, get_all_backends()
    ├── runner.rs    # CommandRunner trait, SystemCommandRunner, MockCommandRunner (tests)
    ├── dnf.rs       # DNF repoquery parsing, .repo files, desktop-file icon mapping, remove simulation
    ├── flatpak.rs   # Flatpak list/remotes parsing and uninstall
    └── cargo.rs     # cargo install --list parsing and uninstall
```

Other top-level paths:

- `data/` — desktop entry and app icon installed by `make install`.
- `assets/` — README screenshots, icon sources.
- `scripts/` — repository guards (`scripts/checks/`), changelog/release helpers, dependency checker, `boxtest.sh`.
- `.github/` — CI (`ci.yml`, shared by `main.yml`, `dev.yml`, `other.yml`), releases (`release.yml`), weekly dependency check.

---

## 3. Playbooks

- **Adding a backend:** implement `Backend` in a new `backends/<name>.rs` using only the injected `CommandRunner`, add a `PackageManager` variant, register it in `get_all_backends()`, add it to `PURE_CORE_FILES` in `check_architecture.py`, and cover its parsers with tests driven by `MockCommandRunner`.
- **Adding a new rule:** prefer a check in `scripts/checks/check_<name>.py` with a self-test in `scripts/checks/test_checks.py`; `run.py` discovers both automatically.
