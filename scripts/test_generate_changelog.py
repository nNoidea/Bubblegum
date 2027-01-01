import os
import sys
import tempfile
import unittest
from pathlib import Path

# Add scripts directory to path
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from generate_changelog import (
    extract_changelog_section,
    format_release_notes,
    generate_markdown,
    read_cargo_version,
)


class TestGenerateChangelog(unittest.TestCase):
    def test_generate_markdown_formatting(self):
        commits = [
            ("1234567", "feat: new feature"),
            ("abcdef0", "resolved crash on suspend"),
            ("9876543", "cleaned up build"),
        ]
        md = generate_markdown(
            commits=commits,
            prev_tag="v0.1.0",
            current_tag="v0.1.1",
            repo="nNoidea/Bubblegum",
        )
        expected = "\n".join(
            [
                "### What's Changed",
                "- [1234567](https://github.com/nNoidea/Bubblegum/commit/1234567) feat: new feature",
                "- [abcdef0](https://github.com/nNoidea/Bubblegum/commit/abcdef0) resolved crash on suspend",
                "- [9876543](https://github.com/nNoidea/Bubblegum/commit/9876543) cleaned up build",
                "",
                "**Full Changelog**: https://github.com/nNoidea/Bubblegum/compare/v0.1.0...v0.1.1",
            ]
        )
        self.assertEqual(md, expected)

    def test_generate_markdown_without_repo_and_empty_commits(self):
        md_plain = generate_markdown(commits=[("1234567", "just a commit")])
        self.assertEqual(md_plain, "### What's Changed\n- 1234567 just a commit")

        md_empty = generate_markdown(
            commits=[],
            prev_tag="v0.1.0",
            current_tag="v0.1.1",
            repo="nNoidea/Bubblegum",
        )
        self.assertEqual(
            md_empty,
            "* Maintenance release with internal updates and fixes.\n\n**Full Changelog**: https://github.com/nNoidea/Bubblegum/compare/v0.1.0...v0.1.1",
        )

    def test_read_cargo_version(self):
        with tempfile.TemporaryDirectory() as tmpdir:
            manifest = Path(tmpdir) / "Cargo.toml"
            manifest.write_text(
                '[package]\nname = "example-app"\nversion = "0.5.6"\n',
                encoding="utf-8",
            )
            self.assertEqual(read_cargo_version(manifest), "0.5.6")

            no_version = Path(tmpdir) / "Cargo.no-ver.toml"
            no_version.write_text('[package]\nname = "example-app"\n', encoding="utf-8")
            self.assertIsNone(read_cargo_version(no_version))

            missing = Path(tmpdir) / "DoesNotExist.toml"
            self.assertIsNone(read_cargo_version(missing))

    def test_extract_changelog_section(self):
        changelog = """# Changelog

## 0.5.60

### New
- Should not match 0.5.6

## 0.5.6

### New
- Lower memory usage

### Maintenance
- Fix crash on resume

## 0.5.5

### Maintenance
- Older release
"""
        expected = "### New\n- Lower memory usage\n\n### Maintenance\n- Fix crash on resume"
        self.assertEqual(extract_changelog_section(changelog, "0.5.6"), expected)
        self.assertEqual(extract_changelog_section(changelog, "v0.5.6"), expected)

        variants = [
            "## v0.5.6\n\n### New\n- Item\n",
            "## [0.5.6]\n\n### New\n- Item\n",
            "## 0.5.6 - 2026-11-29\n\n### New\n- Item\n",
        ]
        for text in variants:
            self.assertEqual(extract_changelog_section(text, "0.5.6"), "### New\n- Item")

        self.assertIsNone(extract_changelog_section(changelog, "0.9.9"))
        self.assertIsNone(
            extract_changelog_section("## 0.5.6\n\n## 0.5.5\n- Older\n", "0.5.6")
        )

    def test_format_release_notes_with_section_and_fallback(self):
        section = "### New\n- Faster startup\n\n### Maintenance\n- Dependency updates"
        notes = format_release_notes(
            changelog_section=section,
            commits=[("1234567", "ignored commit")],
            prev_tag="v0.5.5",
            current_tag="HEAD",
            repo="nNoidea/Bubblegum",
        )
        self.assertEqual(
            notes,
            f"{section}\n\n**Full Changelog**: https://github.com/nNoidea/Bubblegum/compare/v0.5.5...HEAD",
        )

        notes_no_compare = format_release_notes(
            changelog_section=section,
            commits=[("1234567", "ignored commit")],
            prev_tag=None,
            current_tag="HEAD",
            repo="nNoidea/Bubblegum",
        )
        self.assertEqual(notes_no_compare, section)

        fallback = format_release_notes(
            changelog_section=None,
            commits=[("1234567", "fallback commit")],
            prev_tag="v0.5.5",
            current_tag="HEAD",
            repo="nNoidea/Bubblegum",
        )
        self.assertEqual(
            fallback,
            generate_markdown(
                commits=[("1234567", "fallback commit")],
                prev_tag="v0.5.5",
                current_tag="HEAD",
                repo="nNoidea/Bubblegum",
            ),
        )


if __name__ == "__main__":
    unittest.main()
