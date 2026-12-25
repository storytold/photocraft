#!/usr/bin/env python3
"""Report and optionally enforce per-test and total duration budgets from cargo-nextest output.

Supports JUnit XML and `cargo nextest run --message-format libtest-json` output (one JSON object
per line). Multiple files (for example, across CI shards) can be passed and are aggregated together.

Nextest writes JUnit XML only when a profile enables it (`[profile.<name>.junit]` with a `path` in
`.config/nextest.toml`); this repository's config does not yet, so enable it first. The file then
lands at `target/nextest/<profile>/<path>`. Report files must lie under the current directory.

Usage:
    python3 scripts/ci-test-budget.py target/nextest/<profile>/junit.xml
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
    accounted = 0  # testcases reported plus tests already flagged as missing by their own suite
    for suite_el in suites:
        suite_name = suite_el.attrib.get("name", "")
        suite_cases = suite_el.findall("testcase")
        try:
            declared = int(suite_el.attrib.get("tests", ""))
        except ValueError:
            declared = None
        accounted += max(len(suite_cases), declared or 0)
        if declared is not None and declared > len(suite_cases):
            # The suite promised more tests than it reported: they started or were expected, but
            # have no result, so their timing cannot be measured.
            cases.append(TestCase(suite=suite_name,
                                  name=f"<{declared - len(suite_cases)} test(s) declared by the suite but not reported>",
                                  seconds=0.0, status="missing", timing=False))
        for tc in suite_cases:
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
    if root.tag != "testsuite":
        try:
            declared_total = int(root.attrib.get("tests", ""))
        except ValueError:
            declared_total = None
        if declared_total is not None and declared_total > accounted:
            # The root promised more tests than its suites account for (for example a suite cut off
            # or dropped from the report).
            cases.append(TestCase(suite="",
                                  name=f"<{declared_total - accounted} test(s) declared by the report but not reported>",
                                  seconds=0.0, status="missing", timing=False))
    return cases


def parse_nextest_json(text: str) -> list[TestCase]:
    """Parse line-delimited JSON produced by `cargo nextest run --message-format libtest-json`."""
    cases: list[TestCase] = []
    started: dict[str, None] = {}
    finished: set[str] = set()
    suites_started = suites_closed = announced = summarized = 0

    def split_name(raw_name: str) -> tuple[str, str]:
        if "$" in raw_name:
            suite, name = raw_name.split("$", 1)
            return suite, name
        if "::" in raw_name:
            suite, name = raw_name.rsplit("::", 1)
            return suite, name
        return "", raw_name

    for line_no, raw_line in enumerate(text.splitlines(), start=1):
        line = raw_line.strip()
        if not line or not line.startswith("{"):
            continue
        try:
            obj = json.loads(line)
        except json.JSONDecodeError:
            # A cut-off or corrupt line may have been a test result: surface it as unmeasured.
            cases.append(TestCase(suite="", name=f"<malformed libtest-json on line {line_no}>",
                                  seconds=0.0, status="malformed", timing=False))
            continue
        if isinstance(obj, dict) and obj.get("type") == "suite":
            if obj.get("event") == "started":
                suites_started += 1
                try:
                    announced += max(0, int(obj.get("test_count", 0)))
                except (TypeError, ValueError):
                    pass
            elif obj.get("event") in ("ok", "failed"):
                suites_closed += 1
                # Filtered-out tests have no result event.
                for field in ("passed", "failed", "ignored"):
                    count = obj.get(field)
                    if type(count) is int and count > 0:
                        summarized += count
            continue
        if not isinstance(obj, dict) or obj.get("type") != "test":
            continue
        event = obj.get("event")
        if event == "started":
            started[str(obj.get("name", ""))] = None
            continue
        raw_name = str(obj.get("name", ""))
        finished.add(raw_name)
        suite, name = split_name(raw_name)
        if event not in ("ok", "failed", "ignored"):
            # A final event this script does not know (for example a timeout or crash outcome) still
            # means the test ran; keep it visible as unmeasured rather than dropping it.
            cases.append(TestCase(suite=suite, name=name, seconds=0.0, status="unknown", timing=False))
            continue
        exec_time = obj.get("exec_time")
        seconds, timing = _seconds(exec_time)
        status = {"ok": "passed", "failed": "failed", "ignored": "skipped"}[event]
        cases.append(TestCase(suite=suite, name=name, seconds=seconds, status=status,
                              timing=timing or status == "skipped"))
    # A test that started but never reported a result (a killed or cancelled shard) was executed
    # without a measurable duration.
    for raw_name in started:
        if raw_name not in finished:
            suite, name = split_name(raw_name)
            cases.append(TestCase(suite=suite, name=name, seconds=0.0, status="unfinished", timing=False))
    # A truncated report can lose a suite's start or its summary. Both count the same tests,
    # so the larger total is a lower bound on the number of results we should have received.
    expected = max(announced, summarized)
    missing = expected - len(cases_with_result(cases)) - sum(1 for c in cases if c.status == "unfinished")
    if missing > 0:
        cases.append(TestCase(suite="", name=f"<{missing} test(s) announced by the report but not reported>",
                              seconds=0.0, status="missing", timing=False))
    if suites_closed < suites_started:
        cases.append(TestCase(suite="",
                              name=f"<{suites_started - suites_closed} suite(s) started but never finished>",
                              seconds=0.0, status="truncated", timing=False))
    return cases


def cases_with_result(cases: list[TestCase]) -> list[TestCase]:
    """The cases that came from a test result event or a testcase element (not synthetic markers)."""
    return [c for c in cases if c.status in ("passed", "failed", "skipped", "unknown")]


def parse_report(text: str, fmt: str = "auto") -> list[TestCase]:
    """Parse nextest output in JUnit XML or libtest-json format."""
    text = text.lstrip("﻿")
    if fmt == "junit":
        return parse_junit_xml(text)
    if fmt == "json":
        return parse_nextest_json(text)
    # Sniff the format from the first line that starts like either one, so a leading log line
    # does not hide the report.
    offset = 0
    for line in text.splitlines(keepends=True):
        stripped = line.lstrip()
        if stripped.startswith("<"):
            return parse_junit_xml(text[offset + len(line) - len(stripped):])
        if stripped.startswith("{"):
            return parse_nextest_json(text)
        offset += len(line)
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
    empty = not cases
    # An enforced budget (per-test or --max-total-secs) that cannot be measured must not read as a
    # pass: that covers executed tests without a duration and a report with no test cases at all.
    incomplete = (enforce or max_total_secs is not None) and (bool(unmeasured) or empty)
    failed = per_test_failed or total_exceeded or incomplete
    return {
        "count": len(cases),
        "total_secs": total_secs,
        "top": ordered[: max(0, top)],
        "warnings": warnings,
        "over_fail": over_fail,
        "unmeasured": unmeasured,
        "empty": empty,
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

    if result.get("empty"):
        if result["incomplete"]:
            annotations.append(
                f"{prefix_err}no test cases were found in the report; the enforced budget cannot be measured"
            )
        else:
            annotations.append(f"{prefix_warn}no test cases were found in the report")

    return "\n".join(lines) + "\n", annotations


def _threshold(raw: str) -> float:
    """argparse type for a seconds threshold: finite and not negative."""
    try:
        val = float(raw)
    except ValueError:
        raise argparse.ArgumentTypeError(f"invalid number: {raw!r}") from None
    if not math.isfinite(val) or val < 0.0:
        raise argparse.ArgumentTypeError(f"must be a finite, non-negative number of seconds, got {raw!r}")
    return val


def _report_path(raw: str) -> Path:
    """The report file `raw` names, refused unless it lies under the current directory."""
    root = Path.cwd().resolve()
    try:
        path = (root / raw).resolve()
    except RuntimeError as err:  # a symlink loop, before Python 3.13
        raise ValueError(f"cannot resolve the path: {err}") from err
    if not path.is_relative_to(root):
        raise ValueError("the file is outside the current directory")
    return path


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("inputs", nargs="+", help="JUnit XML or nextest libtest-json files (or '-' for stdin)")
    parser.add_argument("--format", choices=("auto", "junit", "json"), default="auto")
    parser.add_argument("--top", type=int, default=20, help="number of slowest tests to list (default: 20)")
    parser.add_argument("--warn-secs", type=_threshold, default=10.0, help="warn for tests slower than this (default: 10s)")
    parser.add_argument("--fail-secs", type=_threshold, default=30.0, help="per-test failure threshold when --enforce is set (default: 30s)")
    parser.add_argument("--max-total-secs", type=_threshold, default=None,
                        help="fail if the sum of test durations exceeds this, or if an executed test reports no "
                             "duration, or if the report has no test cases")
    parser.add_argument("--enforce", action="store_true",
                        help="exit non-zero if any test exceeds --fail-secs, an executed test reports no duration, "
                             "or the report has no test cases")
    parser.add_argument("--github-actions", action="store_true", default=os.environ.get("GITHUB_ACTIONS") == "true")
    args = parser.parse_args(argv)

    cases: list[TestCase] = []
    for raw_path in args.inputs:
        label = "<stdin>" if raw_path == "-" else raw_path
        try:
            text = sys.stdin.read() if raw_path == "-" else _report_path(raw_path).read_text(encoding="utf-8-sig")
            parsed = parse_report(text, fmt=args.format)
            if not parsed and len(args.inputs) > 1:
                # With several shards an empty one would hide behind the others' tests.
                parsed = [TestCase(suite="", name=f"<no test cases in {label}>", seconds=0.0,
                                   status="empty", timing=False)]
            cases.extend(parsed)
        except (OSError, ValueError, ET.ParseError) as err:
            print(f"error: cannot read test report {label}: {err}", file=sys.stderr)
            return 2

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
