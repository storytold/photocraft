#!/usr/bin/env python3
"""Report and optionally enforce per-test and total duration budgets from cargo-nextest output.

Supports JUnit XML (`target/nextest/<profile>/junit.xml`) and `cargo nextest run
--message-format libtest-json` output (one JSON object per line). Multiple files (for example,
across CI shards) can be passed and are aggregated together.

Usage:
    python3 scripts/ci-test-budget.py target/nextest/ci/junit.xml
    python3 scripts/ci-test-budget.py --top 25 --warn-secs 10 --fail-secs 30 --enforce junit.xml
    python3 scripts/ci-test-budget.py --max-total-secs 600 shard-*.xml
"""

import argparse
import json
import math
import os
import sys
import xml.etree.ElementTree as ET
from dataclasses import dataclass
from pathlib import Path


@dataclass(frozen=True)
class TestCase:
    suite: str
    name: str
    seconds: float
    status: str = "passed"
    # False when the report gave no usable duration for an executed test; a skipped test has no
    # meaningful duration, so its timing stays available.
    timing: bool = True

    @property
    def full_name(self) -> str:
        return f"{self.suite}::{self.name}" if self.suite else self.name


def _seconds(raw) -> tuple[float, bool]:
    """Return (duration, timing_available); missing, invalid, non-finite, or negative values measure as 0."""
    if isinstance(raw, bool):
        return 0.0, False
    try:
        val = float(raw)
    except (TypeError, ValueError):
        return 0.0, False
    if not math.isfinite(val) or val < 0.0:
        return 0.0, False
    return val, True


def parse_junit_xml(text: str) -> list[TestCase]:
    """Parse JUnit XML produced by cargo-nextest."""
    root = ET.fromstring(text)
    cases: list[TestCase] = []
    suites = [root] if root.tag == "testsuite" else list(root.findall(".//testsuite"))
    for suite_el in suites:
        suite_name = suite_el.attrib.get("name", "")
        for tc in suite_el.findall("testcase"):
            name = tc.attrib.get("name", "")
            classname = tc.attrib.get("classname", "")
            suite = classname or suite_name
            seconds, timing = _seconds(tc.attrib.get("time"))
            status = "passed"
            if tc.find("failure") is not None or tc.find("error") is not None:
                status = "failed"
            elif tc.find("skipped") is not None:
                status = "skipped"
            cases.append(TestCase(suite=suite, name=name, seconds=seconds, status=status,
                                  timing=timing or status == "skipped"))
    return cases


def parse_nextest_json(text: str) -> list[TestCase]:
    """Parse line-delimited JSON produced by `cargo nextest run --message-format libtest-json`."""
    cases: list[TestCase] = []
    for raw_line in text.splitlines():
        line = raw_line.strip()
        if not line or not line.startswith("{"):
            continue
        try:
            obj = json.loads(line)
        except json.JSONDecodeError:
            continue
        if obj.get("type") != "test":
            continue
        event = obj.get("event")
        if event not in ("ok", "failed", "ignored"):
            continue
        raw_name = str(obj.get("name", ""))
        if "$" in raw_name:
            suite, name = raw_name.split("$", 1)
        elif "::" in raw_name:
            suite, name = raw_name.rsplit("::", 1)
        else:
            suite, name = "", raw_name
        exec_time = obj.get("exec_time")
        seconds, timing = _seconds(exec_time)
        status = {"ok": "passed", "failed": "failed", "ignored": "skipped"}[event]
        cases.append(TestCase(suite=suite, name=name, seconds=seconds, status=status,
                              timing=timing or status == "skipped"))
    return cases


def parse_report(text: str, fmt: str = "auto") -> list[TestCase]:
    """Parse nextest output in JUnit XML or libtest-json format."""
    stripped = text.lstrip()
    if fmt == "junit" or (fmt == "auto" and stripped.startswith("<")):
        return parse_junit_xml(text)
    if fmt == "json" or (fmt == "auto" and stripped.startswith("{")):
        return parse_nextest_json(text)
    raise ValueError("unrecognized report format (expected JUnit XML or nextest libtest-json)")


def evaluate_budget(
    cases: list[TestCase],
    *,
    top: int = 20,
    warn_secs: float = 10.0,
    fail_secs: float = 30.0,
    max_total_secs: float | None = None,
    enforce: bool = False,
) -> dict:
    """Summarize slowest tests and check warning/failure thresholds."""
    ordered = sorted(cases, key=lambda c: (-c.seconds, c.full_name))
    total_secs = sum(c.seconds for c in cases)
    warnings = [c for c in ordered if c.seconds > warn_secs]
    over_fail = [c for c in ordered if c.seconds > fail_secs]
    unmeasured = [c for c in ordered if not c.timing]
    total_exceeded = max_total_secs is not None and total_secs > max_total_secs
    per_test_failed = enforce and bool(over_fail)
    # An enforced budget (per-test or --max-total-secs) that cannot be measured must not read as a pass.
    incomplete = (enforce or max_total_secs is not None) and bool(unmeasured)
    failed = per_test_failed or total_exceeded or incomplete
    return {
        "count": len(cases),
        "total_secs": total_secs,
        "top": ordered[: max(0, top)],
        "warnings": warnings,
        "over_fail": over_fail,
        "unmeasured": unmeasured,
        "enforce": enforce,
        "per_test_failed": per_test_failed,
        "total_exceeded": total_exceeded,
        "incomplete": incomplete,
        "failed": failed,
    }


def format_summary(
    result: dict,
    *,
    warn_secs: float,
    fail_secs: float,
    max_total_secs: float | None,
    github_actions: bool = False,
) -> tuple[str, list[str]]:
    """Return (stdout_report, stderr_annotations)."""
    lines = [
        f"Tests: {result['count']}, total time: {result['total_secs']:.2f}s",
        f"Top {len(result['top'])} slowest tests:",
    ]
    for idx, tc in enumerate(result["top"], start=1):
        lines.append(f"  {idx:>2}. {tc.seconds:7.2f}s  {tc.full_name}")

    annotations: list[str] = []
    prefix_warn = "::warning::" if github_actions else "warning: "
    prefix_err = "::error::" if github_actions else "error: "

    enforced_tests = result["over_fail"] if result.get("per_test_failed") else []
    for tc in enforced_tests:
        annotations.append(
            f"{prefix_err}test {tc.full_name} took {tc.seconds:.2f}s (exceeds --fail-secs {fail_secs:.2f}s)"
        )

    for tc in result["warnings"]:
        if result.get("per_test_failed") and tc.seconds > fail_secs:
            continue
        annotations.append(
            f"{prefix_warn}slow test {tc.full_name} took {tc.seconds:.2f}s (> {warn_secs:.2f}s)"
        )

    if result["total_exceeded"] and max_total_secs is not None:
        annotations.append(
            f"{prefix_err}total test time {result['total_secs']:.2f}s exceeds --max-total-secs {max_total_secs:.2f}s"
        )

    if result["unmeasured"]:
        names = ", ".join(tc.full_name for tc in result["unmeasured"])
        lines.insert(1, f"Executed tests without a reported duration: {len(result['unmeasured'])}")
        if result["incomplete"]:
            annotations.append(
                f"{prefix_err}no duration reported for {len(result['unmeasured'])} executed test(s): {names}; "
                f"the enforced budget cannot be measured for them"
            )
        else:
            annotations.append(
                f"{prefix_warn}no duration reported for {len(result['unmeasured'])} executed test(s): {names}"
            )

    return "\n".join(lines) + "\n", annotations


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("inputs", nargs="+", help="JUnit XML or nextest libtest-json files (or '-' for stdin)")
    parser.add_argument("--format", choices=("auto", "junit", "json"), default="auto")
    parser.add_argument("--top", type=int, default=20, help="number of slowest tests to list (default: 20)")
    parser.add_argument("--warn-secs", type=float, default=10.0, help="warn for tests slower than this (default: 10s)")
    parser.add_argument("--fail-secs", type=float, default=30.0, help="per-test failure threshold when --enforce is set (default: 30s)")
    parser.add_argument("--max-total-secs", type=float, default=None, help="fail if sum of test durations exceeds this")
    parser.add_argument("--enforce", action="store_true",
                        help="exit non-zero if any test exceeds --fail-secs, or an executed test reports no duration")
    parser.add_argument("--github-actions", action="store_true", default=os.environ.get("GITHUB_ACTIONS") == "true")
    args = parser.parse_args(argv)

    cases: list[TestCase] = []
    for raw_path in args.inputs:
        text = sys.stdin.read() if raw_path == "-" else Path(raw_path).read_text(encoding="utf-8")
        cases.extend(parse_report(text, fmt=args.format))

    result = evaluate_budget(
        cases,
        top=args.top,
        warn_secs=args.warn_secs,
        fail_secs=args.fail_secs,
        max_total_secs=args.max_total_secs,
        enforce=args.enforce,
    )
    out, annotations = format_summary(
        result,
        warn_secs=args.warn_secs,
        fail_secs=args.fail_secs,
        max_total_secs=args.max_total_secs,
        github_actions=args.github_actions,
    )
    sys.stdout.write(out)
    for note in annotations:
        print(note, file=sys.stderr)
    return 1 if result["failed"] else 0


if __name__ == "__main__":
    raise SystemExit(main())
