# Bubblegum

Unified package manager GUI for DNF, Flatpak and Cargo (Rust, GTK4 + Libadwaita, Tokio).

## Build, Test & Install

- Fast compile check: `make check`
- Targeted Rust test(s): `scripts/headless.sh cargo test <test_name>` (GTK tests refuse to run on the real desktop)
- Repo-wide guards (privacy, architecture, integrity, docs + self-tests): `make guard`
- Full quality gate (`guard` + script tests + `fmt` + `clippy` + `cargo test`): `make test`
- Coverage: `make coverage` (CI fails under 35%, see `make coverage-check`)
- Build & install locally: `make build` / `make install`
- Clean Ubuntu container verification: `make boxtest`
- Enable the git hooks once per clone: `make hooks`
- Check the [Makefile](Makefile) for canonical commands before inventing your own. `make test` runs automatically on `pre-commit` and `pre-push` (plus the `CHANGELOG.md` release check on `pre-push`). Direct commits and pushes to `main` are blocked by the hooks; work on `dev` or a feature branch.

## Test-Driven Development (Mandatory)

- Write or update a test that captures the desired behavior and fails first (red), implement until it passes (green), then verify with `make test`.
- Aim for full coverage of models, backends, state and UI logic; never leave new parsers or branches untested.
- Tests must be hermetic: inject `MockCommandRunner`, use temp directories, never touch real package managers or host directories.

## Enforce Programmatically First (Mandatory)

Prefer deterministic, mechanical checks over prose rules. Whenever you fix a bug, change a convention, or solve a recurring problem, also ask: **"How can we enforce this automatically so it can never come back?"**

- Add a targeted regression test in `src/` for every bug fix and behavior change.
- Drop a new `check_<name>.py` (with matching self-tests in [test_checks.py](scripts/checks/test_checks.py)) under [scripts/checks/](scripts/checks/) — [run.py](scripts/checks/run.py) auto-discovers and runs every self-test and check with zero wiring.
- Only add prose to `AGENTS.md` when a rule genuinely cannot be enforced programmatically.

## Architecture & Conventions (Mandatory)

Read [ARCHITECTURE.md](ARCHITECTURE.md) before changing threading, backends, the cache, or module boundaries. Core invariants are enforced by [scripts/checks/](scripts/checks/) and the Cargo/Clippy lints inside `make test`.

## Workflow Rules (Non-Automatable)

- **Git**: Never stage, commit, or push unless explicitly asked in that session. Verify changes, then suggest the commit message and exact `git` commands.
- **Releases (`CHANGELOG.md`)**: Bump with `make bump NEW_VERSION=X.Y.Z` (updates `Cargo.toml` and `Cargo.lock`) and add a matching `## X.Y.Z` section at the top of [CHANGELOG.md](CHANGELOG.md) using only `### New` and/or `### Maintenance` (omit empty subsections and non-user-facing README/CI/test edits). Pushing to `main` releases a new stable version; pushing to `dev` publishes a pre-release.
