"""Comprehensive self-tests verifying that all repo checks catch real regressions."""

from __future__ import annotations

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

SCRIPTS_DIR = Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import check_architecture
import check_docs
import check_privacy
import check_protected_branch
import check_release_changelog
import check_repo_integrity
from common import RepoContext, rust_production_code, strip_rust_comments_and_strings


def make_temp_repo(files: dict[str, str | bytes]) -> tuple[tempfile.TemporaryDirectory[str], RepoContext]:
    tmp = tempfile.TemporaryDirectory()
    root = Path(tmp.name)
    rel_paths: list[str] = []
    for rel, content in files.items():
        target = root / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        if isinstance(content, bytes):
            target.write_bytes(content)
        else:
            target.write_text(content, encoding="utf-8")
        rel_paths.append(rel)
    return tmp, RepoContext(root=root, files=tuple(sorted(rel_paths)))


class PrivacyCheckTest(unittest.TestCase):
    def test_catches_absolute_home_windows_and_file_urls(self) -> None:
        self.assertTrue(check_privacy.scan_line("README.md", 1, "path = /home/alice/secret"))
        self.assertTrue(check_privacy.scan_line("README.md", 1, "/home/"))
        self.assertTrue(check_privacy.scan_line("README.md", 1, "path = /Users/alice/secret"))
        self.assertTrue(check_privacy.scan_line("README.md", 1, r"C:\Users\alice\Desktop"))
        self.assertTrue(check_privacy.scan_line("README.md", 1, "C:/Users/alice/Desktop"))
        self.assertTrue(check_privacy.scan_line("README.md", 1, "[doc](file:///Users/alice/a.md)"))
        self.assertEqual([], check_privacy.scan_line("README.md", 1, "https://example.com/home/page"))

    def test_local_username_is_the_account_not_the_home_directory(self) -> None:
        account = SimpleNamespace(pw_name="examplename")
        environment = {"HOME": "/srv/bubblegum-ci-test", "CI": ""}
        with (
            mock.patch.object(check_privacy.pwd, "getpwuid", return_value=account),
            mock.patch.dict(check_privacy.os.environ, environment),
        ):
            self.assertEqual("examplename", check_privacy.detect_local_username())

    def test_catches_unallowlisted_tilde_paths_and_allows_explicit_ones(self) -> None:
        self.assertTrue(check_privacy.scan_line("Makefile", 1, "cp a.bin ~/Private/a.bin"))
        self.assertTrue(check_privacy.scan_line("src/ui.rs", 1, "~/"))
        self.assertEqual([], check_privacy.scan_line("README.md", 1, "approx ~1 MB RAM"))
        self.assertEqual([], check_privacy.scan_line("README.md", 1, "install to ~/.local/bin"))
        self.assertEqual([], check_privacy.scan_line(".github/workflows/ci.yml", 1, "export PATH=~/.cargo/bin:$PATH"))

    def test_catches_parent_directory_escapes_only_when_leaving_repo(self) -> None:
        self.assertTrue(check_privacy.scan_line("Makefile", 1, "cat ../outside.txt"))
        self.assertTrue(check_privacy.scan_line("Makefile", 1, r"type ..\outside.txt"))
        self.assertTrue(check_privacy.scan_line("scripts/checks/a.sh", 1, "cd ../../../outside"))
        self.assertEqual(
            [],
            check_privacy.scan_line("scripts/checks/a.sh", 1, 'ROOT="$(cd "$(dirname "$0")/../.." && pwd)"'),
        )

    def test_catches_host_paths_but_allows_shebangs_and_urls(self) -> None:
        self.assertTrue(check_privacy.scan_line("Makefile", 1, "cat /opt/private/key"))
        self.assertTrue(check_privacy.scan_line("Makefile", 1, "echo /tmp/leak"))
        self.assertEqual([], check_privacy.scan_line("scripts/boxtest.sh", 1, "#!/usr/bin/env bash"))
        self.assertEqual([], check_privacy.scan_line("README.md", 1, "https://example.com/opt/page"))

    def test_catches_emails_and_secrets_with_allowlist(self) -> None:
        self.assertTrue(check_privacy.scan_line("README.md", 1, "mail alice@personal.dev"))
        self.assertTrue(check_privacy.scan_line("README.md", 1, "mailto:user+tag@proton.me"))
        self.assertEqual(
            [],
            check_privacy.scan_line(".github/workflows/main.yml", 1, "41898282+github-actions[bot]@users.noreply.github.com"),
        )
        self.assertTrue(check_privacy.scan_line("foo.txt", 1, "-----BEGIN OPENSSH PRIVATE KEY-----"))
        self.assertTrue(check_privacy.scan_line("foo.txt", 1, "token = ghp_" + "A" * 36))
        self.assertTrue(check_privacy.scan_line("foo.txt", 1, "key = sk-proj-" + "aB1_" * 10))
        self.assertTrue(check_privacy.scan_line("foo.txt", 1, "slack = xoxb-1234567890-abcdef"))

    def test_catches_forbidden_files_denylist_and_hermetic_test_probes(self) -> None:
        tmp, ctx = make_temp_repo({
            ".config/bubblegum/settings.toml": "x = 1\n",
            "TODO.md": "notes\n",
            "debug.log": "hello\n",
            "notes.txt": "SuperSecretPersonalHandle\n",
            "binary.png": b"\x89PNG\x00/home/alice",
            "src/sample.rs": (
                "fn prod() {}\n"
                "#[cfg(test)]\n"
                "mod tests {\n"
                "    fn bad() { let _ = \"/var/lib/flatpak/exports\"; }\n"
                "    // comment mentioning /usr/share/pixmaps is ignored\n"
                "}\n"
            ),
        })
        try:
            (ctx.root / ".privacy-denylist").write_text("# comment\nSuperSecretPersonalHandle\n", encoding="utf-8")
            violations = check_privacy.run(ctx)
            joined = "\n".join(violations)
            self.assertIn(".config/bubblegum/settings.toml", joined)
            self.assertIn("TODO.md", joined)
            self.assertIn("debug.log", joined)
            self.assertIn("notes.txt", joined)
            self.assertIn("hermetic-test", joined)
            self.assertNotIn("binary.png", joined)
            self.assertNotIn("/usr/share/pixmaps", joined)
        finally:
            tmp.cleanup()


class HermeticConstructorTest(unittest.TestCase):
    def test_tests_must_not_build_host_bound_backends(self) -> None:
        source = (
            "fn prod() { let _ = DnfBackend::new(runner); let _ = AppState::new(); }\n"
            "#[cfg(test)]\n"
            "mod tests {\n"
            "    fn a() { let _ = DnfBackend::new(runner); }\n"
            "    fn b() { let _ = AppState::new(); }\n"
            "    fn ok() { let _ = DnfBackend::with_dirs(r, a, b); let _ = AppState::with_backends(v); }\n"
            "}\n"
        )
        violations = check_privacy.scan_rust_tests_for_host_probes("src/x.rs", source)
        self.assertEqual(2, len(violations), violations)
        self.assertIn("src/x.rs:4", violations[0])
        self.assertIn("DnfBackend::with_dirs", violations[0])
        self.assertIn("src/x.rs:5", violations[1])


class ArchitectureCheckTest(unittest.TestCase):
    def test_enforces_boundaries_singletons_and_hygiene(self) -> None:
        tmp, ctx = make_temp_repo({
            "ARCHITECTURE.md": "src/\n├── main.rs\n├── models.rs\n├── app_state.rs\n",
            "src/main.rs": "fn main() { let _ = tokio::runtime::Runtime::new(); }\n",
            "src/app_state.rs": (
                "fn run() {\n"
                "    let _ = tokio::runtime::Builder::new_current_thread();\n"
                "    let _ = std::process::Command::new(\"dnf\");\n"
                "    let _ = include_str!(\"../.config/bubblegum/x.toml\");\n"
                "}\n"
                "#[cfg(test)]\n"
                "mod tests {\n"
                "    #[ignore]\n"
                "    #[test]\n"
                "    fn skipped() {}\n"
                "}\n"
            ),
            "src/models.rs": "use gtk::prelude::*;\n",
            "src/undocumented.rs": "fn ok() {}\n",
        })
        try:
            violations = check_architecture.run(ctx)
            joined = "\n".join(violations)
            self.assertIn("undocumented.rs", joined)
            self.assertIn("src/app_state.rs: ad-hoc Tokio runtime", joined)
            self.assertNotIn("src/main.rs: ad-hoc Tokio runtime", joined)
            self.assertIn("CommandRunner", joined)
            self.assertIn("pure core module must not depend on GTK", joined)
            self.assertIn("#[ignore]", joined)
            self.assertIn("include_str!", joined)
        finally:
            tmp.cleanup()

    def test_pure_core_rejects_libadwaita(self) -> None:
        tmp, ctx = make_temp_repo({
            "ARCHITECTURE.md": "backends/\n",
            "src/backends/flatpak.rs": "use libadwaita as adw;\nfn f() { adw::Toast::new(\"x\"); }\n",
        })
        try:
            violations = check_architecture.run(ctx)
            self.assertEqual(1, len(violations), violations)
            self.assertIn("src/backends/flatpak.rs", violations[0])
        finally:
            tmp.cleanup()

    def test_commands_only_through_runner(self) -> None:
        tmp, ctx = make_temp_repo({
            "ARCHITECTURE.md": "backends/\n",
            "src/backends/runner.rs": "fn r() { Command::new(p).output(); }\n",
            "src/backends/cargo.rs": (
                "fn ok() { let s = \"Command::new(\"; }\n"
                "#[cfg(test)]\nmod tests { fn t() { std::process::Command::new(\"true\"); } }\n"
            ),
            "src/backends/dnf.rs": "fn bad() { tokio::process::Command::new(\"dnf\"); }\n",
        })
        try:
            violations = check_architecture.run(ctx)
            self.assertEqual(1, len(violations), violations)
            self.assertIn("src/backends/dnf.rs", violations[0])
        finally:
            tmp.cleanup()

    def test_inline_test_items_do_not_hide_production_code(self) -> None:
        source = (
            "#[cfg(test)]\n"
            "use std::sync::atomic::Ordering;\n"
            "struct S {\n"
            "    #[cfg(test)]\n"
            "    calls: usize,\n"
            "    real: u8,\n"
            "}\n"
            "impl S {\n"
            "    #[cfg(test)]\n"
            "    #[allow(dead_code)]\n"
            "    pub(crate) fn helper(&self) { test_only(\"}\"); }\n"
            "    fn prod(&self) { let _ = std::process::Command::new(\"dnf\"); }\n"
            "}\n"
            "#[cfg(test)]\n"
            "mod tests { fn t() { let _ = tokio::runtime::Runtime::new(); } }\n"
        )
        code = rust_production_code(source)
        self.assertEqual(len(source), len(code))
        self.assertIn("real: u8", code)
        self.assertIn("Command::new(", code)
        for hidden in ("Ordering", "calls", "helper", "test_only", "Runtime::new"):
            self.assertNotIn(hidden, code)

        tmp, ctx = make_temp_repo({"ARCHITECTURE.md": "service.rs\n", "src/service.rs": source})
        try:
            violations = check_architecture.run(ctx)
            self.assertEqual(1, len(violations), violations)
            self.assertIn("Command::new", violations[0])
        finally:
            tmp.cleanup()

    def test_masking_handles_urls_raw_strings_chars_and_lifetimes(self) -> None:
        source = (
            'let a = "https://example.com/{"; keep_one();\n'
            'let b = r#"quote " and // slashes"#; keep_two();\n'
            "let c = '\"'; let d = '{'; keep_three::<'static>();\n"
            "/* outer /* nested */ hidden() */ keep_four(); // hidden()\n"
        )
        code = strip_rust_comments_and_strings(source)
        self.assertEqual(len(source), len(code))
        for kept in ("keep_one", "keep_two", "keep_three::<'static>", "keep_four"):
            self.assertIn(kept, code)
        for hidden in ("example.com", "slashes", "hidden", "{"):
            self.assertNotIn(hidden, code)

    def test_forbids_panicking_print_macros_outside_cli(self) -> None:
        tmp, ctx = make_temp_repo({
            "ARCHITECTURE.md": "main.rs cli.rs ui.rs\n",
            "src/main.rs": 'fn main() { eprintln!("no runtime"); }\n',
            "src/cli.rs": 'fn help() { println!("usage"); }\n',
            "src/ui.rs": (
                'fn draw() { println!("loaded"); }\n'
                '#[cfg(test)]\nmod tests { fn t() { println!("fine in tests"); } }\n'
            ),
        })
        try:
            violations = check_architecture.run(ctx)
            self.assertEqual(1, len(violations), violations)
            self.assertIn("src/ui.rs: print!/eprintln!", violations[0])
        finally:
            tmp.cleanup()


class SilentGtkSkipTest(unittest.TestCase):
    def test_gtk_tests_must_not_skip_silently(self) -> None:
        tmp, ctx = make_temp_repo({
            "ARCHITECTURE.md": "ui.rs\n",
            "src/ui.rs": (
                "fn prod() { if gtk::is_initialized_main_thread() {} }\n"
                "#[cfg(test)]\nmod tests {\n"
                "    fn t() { if gtk::is_initialized_main_thread() { build(); } }\n"
                "    fn ok() { run_gtk_test(|| build()); }\n"
                "}\n"
            ),
        })
        try:
            violations = check_architecture.run(ctx)
            self.assertEqual(1, len(violations), violations)
            self.assertIn("run_gtk_test", violations[0])
        finally:
            tmp.cleanup()


class GtkThreadFileAccessTest(unittest.TestCase):
    def test_widget_files_must_not_touch_the_disk(self) -> None:
        tmp, ctx = make_temp_repo({
            "ARCHITECTURE.md": "ui.rs cache.rs\n",
            "src/ui.rs": (
                "fn a() { let x = std::fs::read(p); }\n"
                "#[cfg(test)]\nmod tests { fn t() { std::fs::write(p, b); } }\n"
            ),
            "src/cache.rs": "fn a() { let x = std::fs::read(p); }\n",
        })
        try:
            violations = check_architecture.run(ctx)
            self.assertEqual(1, len(violations), violations)
            self.assertIn("src/ui.rs", violations[0])
        finally:
            tmp.cleanup()


class RepoIntegrityCheckTest(unittest.TestCase):
    def test_catches_packaging_regressions_and_missing_ci(self) -> None:
        tmp, ctx = make_temp_repo({
            "data/com.github.Bubblegum.desktop": "[Desktop Entry]\nExec=niri-bar\nIcon=bubblegum\n",
            "Makefile": "install:\n\tinstall data/com.github.Bubblegum.desktop x\n",
            "scripts/boxtest.sh": 'IMAGE="${IMAGE:-ubuntu:24.04}"\napt install libgtk-3-dev\n',
            "README.md": "Requires gtk3. Fork of niri-bar.\n",
            ".github/workflows/dev.yml": "runs-on: ubuntu-latest\n",
            "scripts/headless.sh": "",
            ".github/workflows/main.yml": "runs-on: ubuntu-26.04\n",
            ".github/workflows/other.yml": "runs-on: ubuntu-26.04\n",
            ".github/workflows/test-and-release.yml": "runs-on: ubuntu-26.04\n",
        })
        try:
            violations = check_repo_integrity.run(ctx)
            joined = "\n".join(violations)
            self.assertIn("must contain the line: Exec=bubblegum", joined)
            self.assertIn("must contain the line: Icon=com.github.Bubblegum", joined)
            self.assertIn("Missing app icon", joined)
            self.assertIn("Makefile install must install data/com.github.Bubblegum.png", joined)
            self.assertIn("boxtest.sh must default to ubuntu:26.04", joined)
            self.assertIn("boxtest.sh must install libgtk-4-dev libadwaita-1-dev", joined)
            self.assertIn("README.md must not reference gtk3", joined)
            self.assertIn("README.md must document Libadwaita", joined)
            self.assertIn("README.md must not mention niri-bar", joined)
            self.assertIn("dev.yml must run on ubuntu-26.04, not ubuntu-latest", joined)
            self.assertIn("Missing CI file: .github/workflows/ci.yml", joined)
            self.assertIn("Unknown workflow .github/workflows/test-and-release.yml", joined)
            self.assertIn("Makefile test must run cargo test through scripts/headless.sh", joined)
            self.assertIn("boxtest.sh must install xvfb", joined)
        finally:
            tmp.cleanup()

    def test_ci_always_tests_and_releases_only_from_named_branches(self) -> None:
        paths = list(check_repo_integrity.CI_REQUIRED)
        real = {rel: (SCRIPTS_DIR.parent / rel).read_text(encoding="utf-8") for rel in paths}
        ci, dev, other = (f".github/workflows/{name}.yml" for name in ("ci", "dev", "other"))

        def violations(**changed: tuple[str, str, str]) -> str:
            files = dict(real)
            for rel, old, new in changed.values():
                self.assertIn(old, files[rel])
                files[rel] = files[rel].replace(old, new)
            tmp, ctx = make_temp_repo(files)
            try:
                return "\n".join(check_repo_integrity._check_ci(ctx))
            finally:
                tmp.cleanup()

        self.assertEqual("", violations())
        # Feature branches used to publish dev releases.
        self.assertIn(
            "dev.yml releases, so it must name its one branch",
            violations(a=(dev, "branches: [ dev ]", "branches-ignore: [ main ]")),
        )
        self.assertIn(
            "other.yml must not release",
            violations(a=(other, "workflows/ci.yml", "workflows/ci.yml\n  r:\n    uses: ./.github/workflows/release.yml")),
        )
        # Pushes used to skip all tests once their version was released.
        self.assertIn(
            "test job must run on every push",
            violations(a=(ci, "  test:\n    name: test\n", "  test:\n    name: test\n    if: inputs.channel == ''\n")),
        )
        self.assertIn(
            "must contain: unittest discover",
            violations(a=(ci, "unittest discover", "unittest skip")),
        )
        # Coverage gate must not silently disappear.
        self.assertIn(
            "must contain: ./scripts/headless.sh cargo tarpaulin --fail-under",
            violations(a=(ci, "cargo tarpaulin --fail-under", "cargo tarpaulin")),
        )


class DocsCheckTest(unittest.TestCase):
    def test_catches_broken_links_and_unknown_make_targets(self) -> None:
        tmp, ctx = make_temp_repo({
            "Makefile": "test:\n\t@echo ok\n",
            "AGENTS.md": "See [missing](no/such/file.md) and run `make nonexistent` and `make test`.\n",
            "ARCHITECTURE.md": "See [site](https://example.com) and [makefile](Makefile).\n",
        })
        try:
            violations = check_docs.run(ctx)
            joined = "\n".join(violations)
            self.assertIn("no/such/file.md", joined)
            self.assertIn("make nonexistent", joined)
            self.assertNotIn("make test", joined)
            self.assertNotIn("https://example.com", joined)
        finally:
            tmp.cleanup()


class ReleaseChangelogCheckTest(unittest.TestCase):
    def test_requires_changelog_section_when_cargo_version_changes(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)

            def git(*args: str) -> str:
                return subprocess.check_output(["git", *args], cwd=root, text=True).strip()

            git("init", "-q")
            git("config", "user.name", "Test")
            git("config", "user.email", "test@example.com")

            (root / "Cargo.toml").write_text('[package]\nname = "demo"\nversion = "0.1.0"\n', encoding="utf-8")
            (root / "CHANGELOG.md").write_text("# Changelog\n\n## 0.1.0\n\n### New\n- Initial release.\n", encoding="utf-8")
            git("add", ".")
            git("commit", "-q", "-m", "initial")
            base = git("rev-parse", "HEAD")

            # 1. No version change -> allowed
            (root / "README.md").write_text("hello\n", encoding="utf-8")
            git("add", ".")
            git("commit", "-q", "-m", "docs")
            no_bump = git("rev-parse", "HEAD")
            self.assertEqual([], check_release_changelog.check_ref_update(root, "refs/heads/main", no_bump, base))

            # 2. Version bumped without CHANGELOG section -> blocked
            (root / "Cargo.toml").write_text('[package]\nname = "demo"\nversion = "0.1.1"\n', encoding="utf-8")
            git("add", ".")
            git("commit", "-q", "-m", "bump without changelog")
            bump_missing = git("rev-parse", "HEAD")
            errors = check_release_changelog.check_ref_update(root, "refs/heads/main", bump_missing, base)
            self.assertEqual(1, len(errors))
            self.assertIn("0.1.1", errors[0])

            # 3. Version bumped WITH matching CHANGELOG section -> allowed
            (root / "CHANGELOG.md").write_text(
                "# Changelog\n\n## 0.1.1\n\n### Maintenance\n- Fixed a bug.\n\n## 0.1.0\n\n### New\n- Initial release.\n",
                encoding="utf-8",
            )
            git("add", ".")
            git("commit", "-q", "-m", "add changelog")
            bump_with_changelog = git("rev-parse", "HEAD")
            self.assertEqual(
                [],
                check_release_changelog.check_ref_update(root, "refs/heads/main", bump_with_changelog, base),
            )


class ProtectedBranchCheckTest(unittest.TestCase):
    def test_blocks_commit_on_main_and_allows_dev_and_detached_head(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)

            def git(*args: str) -> str:
                return subprocess.check_output(["git", *args], cwd=root, text=True).strip()

            git("init", "-q", "-b", "main")
            git("config", "user.name", "Test")
            git("config", "user.email", "test@example.com")
            (root / "README.md").write_text("hi\n", encoding="utf-8")
            git("add", ".")
            git("commit", "-q", "-m", "initial")

            # On main -> blocked
            errors = check_protected_branch.check_commit(root)
            self.assertEqual(1, len(errors))
            self.assertIn("main", errors[0])

            # On dev -> allowed
            git("checkout", "-q", "-b", "dev")
            self.assertEqual([], check_protected_branch.check_commit(root))

            # Detached HEAD -> allowed
            head_sha = git("rev-parse", "HEAD")
            git("checkout", "-q", "--detach", head_sha)
            self.assertEqual([], check_protected_branch.check_commit(root))

    def test_blocks_push_to_main_and_allows_dev_and_tags(self) -> None:
        oid_a = "a" * 40
        oid_b = "b" * 40

        self.assertEqual(
            [],
            check_protected_branch.check_push_refs([f"refs/heads/dev {oid_a} refs/heads/dev {oid_b}"]),
        )
        self.assertEqual(
            [],
            check_protected_branch.check_push_refs([f"refs/tags/v0.1.5 {oid_a} refs/tags/v0.1.5 {'0' * 40}"]),
        )
        self.assertEqual(
            1,
            len(check_protected_branch.check_push_refs([f"refs/heads/main {oid_a} refs/heads/main {oid_b}"])),
        )
        self.assertEqual(
            1,
            len(check_protected_branch.check_push_refs([f"refs/heads/dev {oid_a} refs/heads/main {oid_b}"])),
        )


if __name__ == "__main__":
    unittest.main()
