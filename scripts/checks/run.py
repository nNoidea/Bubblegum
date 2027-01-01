#!/usr/bin/env python3
"""
Auto-discovering runner for all programmatic checks under scripts/checks/.

To add a new repo-wide guard, simply drop a `check_<name>.py` file in this directory
exposing `def run(ctx: RepoContext) -> list[str]:` — no wiring required.
Any `test_*.py` unittest modules in this directory are also discovered and run automatically.
"""

from __future__ import annotations

import importlib
import io
import os
import sys
import unittest
from pathlib import Path

CHECKS_DIR = Path(__file__).resolve().parent
if str(CHECKS_DIR) not in sys.path:
    sys.path.insert(0, str(CHECKS_DIR))

from common import build_context  # noqa: E402

USE_COLOR = (
    os.environ.get("NO_COLOR") is None
    and (os.environ.get("FORCE_COLOR") == "1" or sys.stdout.isatty())
)

RESET = "\033[0m" if USE_COLOR else ""
BOLD = "\033[1m" if USE_COLOR else ""
DIM = "\033[2m" if USE_COLOR else ""
GREEN = "\033[32m" if USE_COLOR else ""
RED = "\033[31m" if USE_COLOR else ""
YELLOW = "\033[33m" if USE_COLOR else ""
CYAN = "\033[36m" if USE_COLOR else ""


def tag_pass() -> str:
    return f"{GREEN}{BOLD}[PASS]{RESET}"


def tag_fail() -> str:
    return f"{RED}{BOLD}[FAIL]{RESET}"


def run_self_tests() -> tuple[int, int, list[str]]:
    suite = unittest.defaultTestLoader.discover(
        start_dir=str(CHECKS_DIR),
        pattern="test_*.py",
    )
    total = suite.countTestCases()
    if total == 0:
        return 0, 0, []

    buf = io.StringIO()
    result = unittest.TextTestRunner(stream=buf, verbosity=0).run(suite)
    failures: list[str] = []
    for test, tb in result.failures + result.errors:
        last_line = tb.strip().splitlines()[-1] if tb.strip() else "failed"
        failures.append(f"{test.id()}: {last_line}")
    passed = total - len(failures)
    return passed, total, failures


def main() -> int:
    ctx = build_context()
    check_files = sorted(CHECKS_DIR.glob("check_*.py"))
    if not check_files:
        print(f"{RED}No check_*.py modules found in scripts/checks/.{RESET}", file=sys.stderr)
        return 1

    self_passed, self_total, self_failures = run_self_tests()
    print(
        f"{CYAN}{BOLD}Running {self_total} self-tests and {len(check_files)} checks{RESET} "
        f"{DIM}({len(ctx.files)} files){RESET}..."
    )

    if self_total > 0:
        if self_failures:
            print(f"  {tag_fail()} self-tests {RED}({self_passed}/{self_total}){RESET}", file=sys.stderr)
            for msg in self_failures:
                print(f"         {YELLOW}{msg}{RESET}", file=sys.stderr)
            return 1
        print(f"  {tag_pass()} self-tests {DIM}({self_passed}/{self_total}){RESET}")

    passed_checks = 0
    total_violations = 0
    for path in check_files:
        name = path.stem
        module = importlib.import_module(name)
        run_fn = getattr(module, "run", None)
        if not callable(run_fn):
            violations = [f"{path.name} must define a callable run(ctx) -> list[str]"]
        else:
            violations = run_fn(ctx)

        if violations:
            total_violations += len(violations)
            plural = "violation" if len(violations) == 1 else "violations"
            print(f"  {tag_fail()} {name} {RED}({len(violations)} {plural}){RESET}", file=sys.stderr)
            for v in violations:
                print(f"         {YELLOW}{v}{RESET}", file=sys.stderr)
        else:
            passed_checks += 1
            print(f"  {tag_pass()} {name}")

    failed_checks = len(check_files) - passed_checks
    if failed_checks > 0:
        plural = "violation" if total_violations == 1 else "violations"
        print(
            f"\n{RED}{BOLD}Summary:{RESET} {passed_checks}/{len(check_files)} checks passed, "
            f"{RED}{failed_checks} failed ({total_violations} {plural}){RESET}.",
            file=sys.stderr,
        )
        return 1

    print(f"\n{GREEN}{BOLD}Summary:{RESET} {GREEN}{passed_checks}/{len(check_files)} checks passed.{RESET}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
