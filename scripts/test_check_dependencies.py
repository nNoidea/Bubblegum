import os
import sys
import tempfile
import unittest
from pathlib import Path

# Add scripts directory to path
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from check_dependencies import (
    BlockedEntry,
    UpdateEntry,
    build_title,
    generate_report,
    parse_cargo_update_output,
    parse_direct_dependencies,
)


class TestCheckDependencies(unittest.TestCase):
    def test_parse_direct_dependencies(self):
        cargo_toml = """
[package]
name = "example-app"
version = "0.1.0"
edition = "2021"
rust-version = "1.89"

[dependencies]
example-core = "1.0"
ui = { package = "example-ui", version = "0.11", features = ["wayland"] }
example-local = { path = "../local" }

[dev-dependencies]
example-test = { version = "0.4" }

[build-dependencies]
example-build = "0.2"
"""
        with tempfile.TemporaryDirectory() as tmpdir:
            manifest = Path(tmpdir) / "Cargo.toml"
            manifest.write_text(cargo_toml, encoding="utf-8")

            rust_version, deps = parse_direct_dependencies(manifest)

        self.assertEqual(rust_version, "1.89")
        self.assertEqual(
            deps,
            {
                "example-core": "1.0",
                "example-ui": "0.11",
                "example-local": "path",
                "example-test": "0.4",
                "example-build": "0.2",
            },
        )

    def test_parse_cargo_update_output(self):
        sample_output = """
    Updating crates.io index
     Locking 5 packages to highest compatible versions
    Updating example-core v1.2.1+spec-1.1.0 -> v1.2.3+spec-1.1.0
    Updating example-helper v0.1.15 -> v0.1.16
    Updating example-helper v0.1.15 -> v0.1.16
   Unchanged example-ui v0.8.1 (available: v0.9.0)
   Unchanged example-ui v0.8.1 (available: v0.9.0)
   Unchanged example-transitive v0.13.5 (available: v0.13.6)
note: to see how you depend on a package, run `cargo tree --invert <dep>@<ver>`
warning: not updating lockfile due to dry run
"""
        compatible, blocked = parse_cargo_update_output(sample_output)

        self.assertEqual(
            compatible,
            [
                UpdateEntry("example-core", "1.2.1+spec-1.1.0", "1.2.3+spec-1.1.0"),
                UpdateEntry("example-helper", "0.1.15", "0.1.16"),
            ],
        )
        self.assertEqual(
            blocked,
            [
                BlockedEntry("example-transitive", "0.13.5", "0.13.6"),
                BlockedEntry("example-ui", "0.8.1", "0.9.0"),
            ],
        )

    def test_build_title(self):
        self.assertEqual(
            build_title(2, 0),
            "[Deps] Outdated Rust crates (2 direct)",
        )
        self.assertEqual(
            build_title(0, 3),
            "[Deps] Outdated Rust crates (3 transitive)",
        )
        self.assertEqual(
            build_title(2, 3),
            "[Deps] Outdated Rust crates (2 direct, 3 transitive)",
        )

    def test_generate_report_full(self):
        direct_deps = {
            "example-core": "1.0",
            "example-ui": "0.8",
        }
        compatible = [
            UpdateEntry("example-core", "1.2.1", "1.2.3"),
            UpdateEntry("example-helper", "0.1.15", "0.1.16"),
        ]
        blocked = [
            BlockedEntry("example-ui", "0.8.1", "0.9.0"),
            BlockedEntry("example-transitive", "0.13.5", "0.13.6"),
        ]

        result = generate_report(
            direct_deps=direct_deps,
            compatible_updates=compatible,
            blocked_updates=blocked,
            branch="dev",
            rust_version="1.89",
        )
        self.assertIsNotNone(result)
        title, body = result

        self.assertEqual(title, "[Deps] Outdated Rust crates (2 direct, 1 transitive)")
        self.assertIn("`dev`", body)
        self.assertIn("`1.89`", body)
        self.assertIn("### Direct dependencies (version bump in `Cargo.toml` needed)", body)
        self.assertIn("[`example-ui`](https://crates.io/crates/example-ui)", body)
        self.assertIn("`0.8`", body)
        self.assertIn("`0.8.1` → `0.9.0`", body)
        self.assertIn("### Direct dependencies (compatible `Cargo.lock` updates)", body)
        self.assertIn("[`example-core`](https://crates.io/crates/example-core)", body)
        self.assertIn("`1.0`", body)
        self.assertIn("`1.2.1` → `1.2.3`", body)
        self.assertIn("<details>", body)
        self.assertIn("Transitive dependencies (1 compatible update)", body)
        self.assertIn("`example-helper`: `0.1.15` → `0.1.16`", body)
        self.assertNotIn("example-transitive", body)
        self.assertIn("cargo update", body)
        self.assertIn("make test", body)
        self.assertIn("make install", body)
        self.assertIn("Close this issue", body)

    def test_generate_report_none_when_empty(self):
        result = generate_report(
            direct_deps={"example-core": "1.0"},
            compatible_updates=[],
            blocked_updates=[],
        )
        self.assertIsNone(result)

    def test_generate_report_none_when_only_transitive_blocked(self):
        result = generate_report(
            direct_deps={"example-core": "1.0"},
            compatible_updates=[],
            blocked_updates=[BlockedEntry("example-transitive", "0.13.5", "0.13.6")],
        )
        self.assertIsNone(result)

    def test_generate_report_transitive_compatible_only(self):
        result = generate_report(
            direct_deps={"example-core": "1.0"},
            compatible_updates=[UpdateEntry("example-helper", "0.1.15", "0.1.16")],
            blocked_updates=[],
            branch="dev",
            rust_version=None,
        )
        self.assertIsNotNone(result)
        title, body = result
        self.assertEqual(title, "[Deps] Outdated Rust crates (1 transitive)")
        self.assertIn("`example-helper`: `0.1.15` → `0.1.16`", body)


if __name__ == "__main__":
    unittest.main()
