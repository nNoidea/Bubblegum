# Bubblegum Architecture & Engineering Guide

This document defines the architectural invariants, module boundaries, and development playbooks for `Bubblegum`. Future changes must follow these conventions rather than introducing parallel patterns.

---

## 1. Core Invariants

1. **GTK4 Main Thread vs. Blocking Backend Execution**
   - **GTK4 Main Thread (`glib::MainContext`):** Owns all GTK4/Libadwaita widgets, `gio::ListStore` models, `CssProvider` instances, and UI signal handlers. Never run subprocesses or blocking disk I/O directly on the GTK main thread.
   - **Tokio Blocking Pool (`tokio::task::spawn_blocking`):** Runs all backend queries (`dnf`, `flatpak`, `cargo`, `pkexec`), streaming uninstall commands, and disk cache reads/writes off the UI thread.

2. **Pure Core, Thin GTK Shell**
   - Domain models (`src/models.rs`), disk cache serialization/path resolution (`src/cache.rs`), and all package manager backends (`src/backends/`) must remain 100% GTK/GDK/Libadwaita free so they are deterministic and unit-testable without a display.
   - `src/app_state.rs` bridges backend execution and `gio::ListStore` models with atomic generation/busy guards (and receives UI icon resolution via callback rather than depending on `src/ui/`).
   - `src/ui/` renders snapshots from `AppState` and delegates package operations back to `AppState`.

3. **Race-Free State & RAII Busy Guards**
   - `AppState` uses RAII guards for `is_refreshing` and `is_operating` so busy flags always clear on completion, error, cancellation, or panic.
   - A backend that fails or panics is reported as `BackendStatus::Failed`; its already listed packages stay visible and the result is never written to the cache.
   - Work that invalidates a running refresh (an uninstall) calls `AppState::queue_refresh` so the refresh starts over instead of being dropped.
   - Startup disk cache streaming checks a monotonic refresh generation counter before every splice and state write so a live refresh is never overwritten by stale cache chunks.
   - Missing optional package managers (`BackendError::Unavailable`) are represented explicitly as `BackendStatus::Unavailable` and are not treated as refresh failures.

4. **Locale-Independent Subprocess Parsing & Atomic Cache I/O**
   - `SystemCommandRunner` sets `LC_ALL=C.UTF-8` on child commands so DNF/Flatpak/Cargo stdout parsing never breaks under non-English user locales.
   - `cache.rs` follows the XDG Base Directory specification (ignoring blank or relative `XDG_CACHE_HOME`) and writes cache updates atomically via temp-file + rename.

5. **Strict Rust & Clippy Hygiene**
   - Zero `unsafe` code (`unsafe_code = "forbid"`), zero `.unwrap()` / `panic!()` in production code (`unwrap_used = "deny"`, `panic = "deny"`), and zero Clippy warnings (`-D warnings`).
   - All `Mutex` locks in production recover gracefully from poisoning rather than panicking.

6. **100% Hermetic, Fast, Behavioral Tests**
   - Tests must never probe or mutate live host caches (`~/.cache/bubblegum`), live system repo directories, or live system application/Flatpak icon directories.
   - Use `crate::test_util::TestTempDir` for filesystem tests, `MockCommandRunner` for backend tests, and `crate::test_util::run_gtk_test` for GTK4/Libadwaita widget tests.

---

## 2. Module & File Responsibility Map

```text
src/
├── main.rs              # CLI dispatch, Tokio runtime setup, AdwApplication & CSS startup wiring
├── cli.rs               # Pure CLI argument parsing (--version, --help)
├── models.rs            # Pure domain types: PackageManager, Package, Repository
├── cache.rs             # Pure XDG cache path resolution and atomic JSON load/save
├── app_state.rs         # Gio ListStore state, generation-guarded cache streaming, RAII refresh/uninstall orchestration
├── test_util.rs         # Test-only RAII TestTempDir and persistent GTK/Adwaita test thread runner
├── ui/
│   ├── mod.rs           # Shared UI helpers, icon theme configuration/lookup, toast helper
│   ├── styling.rs       # Deterministic source badge colors and shared CSS provider
│   ├── window.rs        # GTK4/Libadwaita window, header bar, view stack, startup refresh wiring
│   ├── packages_page.rs # Package grid, typed card bindings, fuzzy search filter, floating detail island
│   ├── repositories_page.rs # Configured repositories list and copyable metadata rows
│   └── uninstall_dialog.rs  # Uninstall confirmation preview and streaming log dialog
└── backends/
    ├── mod.rs           # Backend trait, BackendData, BackendError, default backend list
    ├── runner.rs        # CommandRunner trait, locale-pinned SystemCommandRunner, test MockCommandRunner
    ├── dnf.rs           # DNF repoquery/repo/desktop/removal-impact parsers and pkexec uninstall
    ├── flatpak.rs       # Flatpak app/remote parsers and scoped uninstall
    └── cargo.rs         # Cargo install --list parser and cargo uninstall
```

---

## 3. Standard Playbooks

### Adding a New Package Manager Backend
1. Add the variant to `PackageManager` in `src/models.rs`.
2. Implement `Backend` in `src/backends/<name>.rs` using `Arc<dyn CommandRunner>` (never spawn `std::process::Command` directly inside a backend).
3. Register the backend in `get_all_backends()` in `src/backends/mod.rs` and add badge styling in `src/main.rs` and `src/ui/mod.rs`.
4. Add pure parser unit tests and `MockCommandRunner` backend tests in `src/backends/<name>.rs`.

### Adding or Updating Tests
- Use `crate::test_util::run_gtk_test(|| { ... })` for any test touching GTK4/Libadwaita widgets or CSS.
- Use `crate::test_util::TestTempDir::new("tag")` for temporary files/directories.
- Keep all repo/CI/privacy/documentation integrity checks in `scripts/checks/` and `scripts/test_*.py` rather than Rust `#[test]`s.
