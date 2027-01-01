PREFIX ?= $(HOME)/.local
BINDIR ?= $(PREFIX)/bin
DATADIR ?= $(PREFIX)/share
APPLICATIONS ?= $(DATADIR)/applications
ICONDIR ?= $(DATADIR)/icons/hicolor/512x512/apps

.PHONY: all build devbuild run devrun test check fmt fmt-check coverage coverage-check coverage-html hooks guard boxtest install uninstall bump

all: build

# Bump the release version ([package] version is the SSOT) and refresh Cargo.lock.
bump:
	@if [ -z "$(NEW_VERSION)" ]; then echo "Usage: make bump NEW_VERSION=x.y.z" >&2; exit 1; fi
	@echo "$(NEW_VERSION)" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$$' || { echo "Invalid version '$(NEW_VERSION)' (expected X.Y.Z)" >&2; exit 1; }
	sed -i "0,/^version = \".*\"$$/s//version = \"$(NEW_VERSION)\"/" Cargo.toml
	@cargo check > /dev/null
	@echo "Bumped to $(NEW_VERSION) — commit Cargo.toml and Cargo.lock together"

build:
	cargo build --release

devbuild:
	cargo build

run:
	cargo run --release

devrun:
	cargo run

fmt:
	cargo fmt

fmt-check:
	cargo fmt --check

# Repo-wide programmatic guardrails (auto-discovers scripts/checks/check_*.py & test_*.py)
guard:
	@python3 -B ./scripts/checks/run.py

# Full verification suite: repo guards + script unit tests + fmt + clippy + cargo tests
test:
	@printf "\n\033[1;36m━━ 1/3 Repository Guards ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━\033[0m\n"
	@python3 -B ./scripts/checks/run.py
	@printf "\n\033[1;36m━━ 2/3 Script Unit Tests ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━\033[0m\n"
	@python3 -B -m unittest discover -s scripts -p "test_*.py"
	@printf "\n\033[1;36m━━ 3/3 Rust Verification (fmt · clippy · tests) ━━━━━━━━━━━━━━━\033[0m\n"
	@cargo fmt --all -- --check
	@cargo clippy --all-targets --locked -- -D warnings
	@./scripts/headless.sh cargo test --all-targets --locked
	@printf "\n\033[1;32m✓ All quality gates passed.\033[0m\n"

# Run `make test` in a throwaway Ubuntu container (needs distrobox)
boxtest:
	./scripts/boxtest.sh

check:
	cargo fmt --check
	cargo clippy --all-targets --locked -- -D warnings

coverage:
	./scripts/headless.sh cargo tarpaulin --out Stdout --out Html --output-dir target/tarpaulin

coverage-check:
	./scripts/headless.sh cargo tarpaulin --fail-under 35 --out Stdout

coverage-html:
	./scripts/headless.sh cargo tarpaulin --out Html --output-dir target/tarpaulin
	@echo "Coverage report generated at: target/tarpaulin/tarpaulin-report.html"

install: build
	install -d $(BINDIR)
	install -m 755 target/release/bubblegum $(BINDIR)/bubblegum
	install -d $(APPLICATIONS)
	install -m 644 data/com.github.Bubblegum.desktop $(APPLICATIONS)/com.github.Bubblegum.desktop
	install -d $(ICONDIR)
	install -m 644 data/com.github.Bubblegum.png $(ICONDIR)/com.github.Bubblegum.png
	@if command -v update-desktop-database > /dev/null 2>&1; then \
		update-desktop-database $(APPLICATIONS); \
	fi
	@if command -v gtk-update-icon-cache > /dev/null 2>&1; then \
		gtk-update-icon-cache -f -t $(DATADIR)/icons/hicolor 2>/dev/null || true; \
	fi
	@echo "Bubblegum successfully installed to $(BINDIR)/bubblegum"

uninstall:
	rm -f $(BINDIR)/bubblegum
	rm -f $(APPLICATIONS)/com.github.Bubblegum.desktop
	rm -f $(ICONDIR)/com.github.Bubblegum.png
	@if command -v update-desktop-database > /dev/null 2>&1; then \
		update-desktop-database $(APPLICATIONS); \
	fi
	@if command -v gtk-update-icon-cache > /dev/null 2>&1; then \
		gtk-update-icon-cache -f -t $(DATADIR)/icons/hicolor 2>/dev/null || true; \
	fi
	@echo "Bubblegum uninstalled"

# Use the repo's git hooks (protected-branch guard, `make test`, CHANGELOG check)
hooks:
	git config core.hooksPath .githooks
