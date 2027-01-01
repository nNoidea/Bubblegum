# Bubblegum

Unified package manager GUI for **DNF**, **Flatpak**, and **Cargo** (Rust, GTK4 + Libadwaita, Tokio).

## Build, Test & Install

- Fast compile check: `make check`
- Targeted Rust test(s): `./scripts/headless.sh cargo test <test_name>` (GTK tests refuse to run on the real desktop)
- Repo-wide guards (privacy, architecture, integrity, docs + self-tests): `make guard`
- Full quality gate (`guard` + script tests + `fmt` + `clippy` + `cargo test`): `make test`
- Build & install locally: `make build` / `make install`
- Check [Makefile](Makefile) for canonical commands before inventing your own. `make test` runs automatically on `pre-commit` and `pre-push` (plus the `CHANGELOG.md` release check on `pre-push`).

## Enforce Programmatically First (Mandatory)

Prefer deterministic, mechanical checks over prose rules. Whenever you fix a bug, change a convention, or solve a recurring problem, also think: **"How can we enforce this automatically so regressions can never reintroduce it?"**

- Add a targeted hermetic regression test in `src/` (red -> green -> verify) for every bug fix and behavior change.
- Drop a new `check_<name>.py` (with matching self-tests in [test_checks.py](scripts/checks/test_checks.py)) under [scripts/checks/](scripts/checks/) — [run.py](scripts/checks/run.py) auto-discovers and runs every self-test and check with zero wiring.
- Only add prose to `AGENTS.md` when a rule genuinely cannot be enforced programmatically.

## Verification Protocol

Never assume code compiles or passes — **always confirm your change works before finishing** (`make test`, and `make run` or `make install` when verifying live desktop behavior).

## Architecture & Conventions (Mandatory)

Read [ARCHITECTURE.md](ARCHITECTURE.md) before modifying concurrency, cache behavior, backend command execution, GTK lifecycles, or adding new package manager backends. Core invariants are mechanically enforced by [scripts/checks/](scripts/checks/) and Cargo/Clippy lints inside `make test`.

## Workflow Rules (Non-Automatable)

- **Git**: Never stage, commit, or push unless explicitly asked in that session. Verify changes, then suggest the commit message and exact `git` commands.
- **Releases (`CHANGELOG.md`)**: When bumping `[package].version` in [Cargo.toml](Cargo.toml), sync `Cargo.lock` (`cargo check --all-targets`) and add a matching `## X.Y.Z` section at the top of [CHANGELOG.md](CHANGELOG.md) using only `### New` and/or `### Maintenance` (omit empty subsections and non-user-facing README/CI/test edits).
