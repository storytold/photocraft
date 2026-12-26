import importlib.util
import io
import json
import os
import re
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest import mock

spec = importlib.util.spec_from_file_location("test_budget", Path(__file__).with_name("ci-test-budget.py"))
budget = importlib.util.module_from_spec(spec)
assert spec.loader is not None
spec.loader.exec_module(budget)

JUNIT_SAMPLE = """\
<?xml version="1.0" encoding="UTF-8"?>
<testsuites name="nextest-run" tests="3" failures="0" errors="0" time="47.50">
  <testsuite name="photocraft-engine-paint" tests="2" failures="0" errors="0" time="46.00">
    <testcase name="color_ten_on_green" classname="photocraft-engine-paint::cmd::retouch" time="34.50"/>
    <testcase name="fast_unit" classname="photocraft-engine-paint::cmd::retouch" time="0.25"/>
  </testsuite>
  <testsuite name="photocraft-geom" tests="1" failures="0" errors="0" time="12.75">
    <testcase name="rect_intersect" classname="photocraft-geom::tests" time="12.75"/>
  </testsuite>
</testsuites>
"""

JSON_SAMPLE = "\n".join([
    json.dumps({"type": "suite", "event": "started", "test_count": 3}),
    json.dumps({"type": "test", "event": "ok", "name": "photocraft-engine-paint$slow_one", "exec_time": 15.2}),
    json.dumps({"type": "test", "event": "ok", "name": "photocraft-geom$quick_one", "exec_time": 0.4}),
    json.dumps({"type": "test", "event": "ignored", "name": "photocraft-engine$ignored_one", "exec_time": 0.0}),
    json.dumps({"type": "suite", "event": "ok", "passed": 2, "failed": 0, "ignored": 1}),
])


def _without_github_actions() -> dict[str, str]:
    return {k: v for k, v in os.environ.items() if k != "GITHUB_ACTIONS"}


class TestCiTestBudget(unittest.TestCase):
    def setUp(self):
        # Reports must lie under the current directory; the tests write theirs to temp folders.
        self.addCleanup(os.chdir, os.getcwd())
        os.chdir(tempfile.gettempdir())

    def test_parses_junit_xml_and_orders_slowest_first(self):
        cases = budget.parse_report(JUNIT_SAMPLE)
        res = budget.evaluate_budget(cases, top=2, warn_secs=10.0, fail_secs=30.0)
        self.assertEqual(res["count"], 3)
        self.assertAlmostEqual(res["total_secs"], 47.50)
        self.assertEqual([c.name for c in res["top"]], ["color_ten_on_green", "rect_intersect"])
        self.assertEqual([c.name for c in res["warnings"]], ["color_ten_on_green", "rect_intersect"])
        self.assertFalse(res["failed"])

    def test_parses_nextest_libtest_json(self):
        cases = budget.parse_report(JSON_SAMPLE)
        self.assertEqual(len(cases), 3)
        self.assertEqual(cases[0].suite, "photocraft-engine-paint")
        self.assertEqual(cases[0].name, "slow_one")
        self.assertAlmostEqual(cases[0].seconds, 15.2)

    def test_enforce_fails_above_fail_secs(self):
        cases = budget.parse_report(JUNIT_SAMPLE)
        res = budget.evaluate_budget(cases, warn_secs=10.0, fail_secs=30.0, enforce=True)
        self.assertTrue(res["failed"])
        self.assertEqual([c.name for c in res["over_fail"]], ["color_ten_on_green"])

    def test_max_total_secs_fails_when_exceeded(self):
        cases = budget.parse_report(JUNIT_SAMPLE)
        res = budget.evaluate_budget(cases, max_total_secs=40.0)
        self.assertTrue(res["total_exceeded"])
        self.assertTrue(res["failed"])

    def test_cli_reads_file_and_emits_annotations(self):
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp) / "junit.xml"
            p.write_text(JUNIT_SAMPLE, encoding="utf-8")
            out, err = io.StringIO(), io.StringIO()
            with redirect_stdout(out), redirect_stderr(err):
                rc = budget.main(["--enforce", "--github-actions", str(p)])
            self.assertEqual(rc, 1)
            self.assertIn("Top 3 slowest tests:", out.getvalue())
            self.assertIn("::error::test photocraft-engine-paint::cmd::retouch::color_ten_on_green", err.getvalue())
            self.assertIn("::warning::slow test photocraft-geom::tests::rect_intersect", err.getvalue())

    def test_enforce_emits_error_when_warn_secs_exceeds_fail_secs(self):
        took, warn_limit, fail_limit = 45, 60, 30
        xml = f"""\
<?xml version="1.0" encoding="UTF-8"?>
<testsuites>
  <testsuite name="suite" tests="1" failures="0" errors="0" time="{took}.00">
    <testcase name="slow_test" classname="suite" time="{took}.00"/>
  </testsuite>
</testsuites>
"""
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp) / "junit.xml"
            p.write_text(xml, encoding="utf-8")
            out, err = io.StringIO(), io.StringIO()
            with mock.patch.dict(os.environ, _without_github_actions(), clear=True):
                with redirect_stdout(out), redirect_stderr(err):
                    rc = budget.main(["--warn-secs", str(warn_limit), "--fail-secs", str(fail_limit), "--enforce",
                                      "--top", "0", str(p)])
            self.assertEqual(rc, 1)
            # The error reports a measured duration that is above the limit the run was given.
            stderr = err.getvalue()
            self.assertIn("error: test suite::slow_test took ", stderr)
            self.assertIn("exceeds --fail-secs", stderr)
            match = re.search(r"took (\d+\.\d+)s \(exceeds --fail-secs (\d+\.\d+)s\)", stderr)
            self.assertIsNotNone(match)
            self.assertGreater(float(match.group(1)), float(match.group(2)))
            self.assertNotIn("warning:", stderr)

    def test_max_total_secs_without_enforce_does_not_emit_per_test_error(self):
        took, warn_limit, total_limit = 35, 10, 20
        xml = f"""\
<?xml version="1.0" encoding="UTF-8"?>
<testsuites>
  <testsuite name="suite" tests="1" failures="0" errors="0" time="{took}.00">
    <testcase name="slow_test" classname="suite" time="{took}.00"/>
  </testsuite>
</testsuites>
"""
        cases = budget.parse_report(xml)
        res = budget.evaluate_budget(cases, max_total_secs=float(total_limit))
        self.assertFalse(res["per_test_failed"])
        self.assertTrue(res["total_exceeded"])
        self.assertTrue(res["failed"])

        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp) / "junit.xml"
            p.write_text(xml, encoding="utf-8")
            out, err = io.StringIO(), io.StringIO()
            with mock.patch.dict(os.environ, _without_github_actions(), clear=True):
                with redirect_stdout(out), redirect_stderr(err):
                    rc = budget.main(["--warn-secs", str(warn_limit), "--max-total-secs", str(total_limit), str(p)])
            self.assertEqual(rc, 1)
            stderr = err.getvalue()
            self.assertIn("warning: slow test suite::slow_test took ", stderr)
            self.assertIn("error: total test time ", stderr)
            self.assertIn("exceeds --max-total-secs", stderr)
            self.assertNotIn("exceeds --fail-secs", stderr)
            total = re.search(r"total test time (\d+\.\d+)s exceeds", stderr)
            self.assertIsNotNone(total)
            self.assertGreater(float(total.group(1)), float(total_limit))

    def test_junit_missing_durations_fail_an_enforced_run(self):
        xml = """\
<?xml version="1.0" encoding="UTF-8"?>
<testsuites>
  <testsuite name="suite" tests="3" failures="0" errors="0">
    <testcase name="no_time_attr" classname="suite"/>
    <testcase name="bad_time_attr" classname="suite" time="not-a-number"/>
    <testcase name="skipped_no_time" classname="suite">
      <skipped/>
    </testcase>
  </testsuite>
</testsuites>
"""
        cases = budget.parse_report(xml)
        # Skipped tests have no meaningful duration; only the executed ones count as unmeasured.
        res = budget.evaluate_budget(cases, enforce=True)
        self.assertEqual([c.name for c in res["unmeasured"]], ["bad_time_attr", "no_time_attr"])
        self.assertTrue(res["incomplete"])
        self.assertTrue(res["failed"])

        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp) / "junit.xml"
            p.write_text(xml, encoding="utf-8")
            out, err = io.StringIO(), io.StringIO()
            with mock.patch.dict(os.environ, _without_github_actions(), clear=True):
                with redirect_stdout(out), redirect_stderr(err):
                    rc = budget.main(["--enforce", str(p)])
            self.assertEqual(rc, 1)
            stderr = err.getvalue()
            # The two executed tests without a usable time are named; the skipped one is not.
            self.assertIn("no duration reported for ", stderr)
            self.assertIn("suite::bad_time_attr", stderr)
            self.assertIn("suite::no_time_attr", stderr)
            self.assertNotIn("skipped_no_time", stderr)
            self.assertIn("the enforced budget cannot be measured", stderr)

    def test_json_missing_durations_fail_an_enforced_run(self):
        lines = [
            json.dumps({"type": "test", "event": "ok", "name": "suite$a"}),
            json.dumps({"type": "test", "event": "failed", "name": "suite$b", "exec_time": "oops"}),
            json.dumps({"type": "test", "event": "ok", "name": "suite$c", "exec_time": 1.5}),
            json.dumps({"type": "test", "event": "ignored", "name": "suite$d"}),
        ]
        cases = budget.parse_report("\n".join(lines))
        res = budget.evaluate_budget(cases, enforce=True)
        self.assertEqual([c.name for c in res["unmeasured"]], ["a", "b"])
        self.assertTrue(res["incomplete"])
        self.assertTrue(res["failed"])

    def test_skipped_tests_without_durations_keep_the_run_complete(self):
        cases = budget.parse_report(json.dumps({"type": "test", "event": "ignored", "name": "suite$only"}))
        res = budget.evaluate_budget(cases, enforce=True)
        self.assertTrue(all(c.timing for c in cases))
        self.assertFalse(res["unmeasured"])
        self.assertFalse(res["incomplete"])
        self.assertFalse(res["failed"])

    def test_non_finite_and_negative_durations_count_as_unmeasured(self):
        xml = """\
<?xml version="1.0" encoding="UTF-8"?>
<testsuites>
  <testsuite name="suite" tests="4" failures="0" errors="0">
    <testcase name="nan_time" classname="suite" time="NaN"/>
    <testcase name="inf_time" classname="suite" time="inf"/>
    <testcase name="neg_time" classname="suite" time="-1.5"/>
    <testcase name="ok_time" classname="suite" time="2.0"/>
  </testsuite>
</testsuites>
"""
        cases = budget.parse_report(xml)
        res = budget.evaluate_budget(cases, enforce=True)
        self.assertEqual([c.name for c in res["unmeasured"]], ["inf_time", "nan_time", "neg_time"])
        self.assertAlmostEqual(res["total_secs"], 2.0)
        self.assertTrue(res["incomplete"])
        self.assertTrue(res["failed"])

        # Reporting-only runs stay nonblocking even when durations are invalid.
        report_only = budget.evaluate_budget(cases)
        self.assertFalse(report_only["incomplete"])
        self.assertFalse(report_only["failed"])

    def test_max_total_secs_fails_on_incomplete_durations_without_enforce(self):
        xml = """\
<?xml version="1.0" encoding="UTF-8"?>
<testsuites>
  <testsuite name="suite" tests="2" failures="0" errors="0">
    <testcase name="missing_time" classname="suite"/>
    <testcase name="ok_time" classname="suite" time="1.0"/>
  </testsuite>
</testsuites>
"""
        cases = budget.parse_report(xml)
        res = budget.evaluate_budget(cases, max_total_secs=60.0, enforce=False)
        self.assertEqual([c.name for c in res["unmeasured"]], ["missing_time"])
        self.assertTrue(res["incomplete"])
        self.assertFalse(res["total_exceeded"])
        self.assertTrue(res["failed"])

    def _run_main(self, argv, filename="report.txt", content=None, raw=None):
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp) / filename
            if raw is not None:
                p.write_bytes(raw)
            else:
                p.write_text(content, encoding="utf-8")
            out, err = io.StringIO(), io.StringIO()
            with mock.patch.dict(os.environ, _without_github_actions(), clear=True):
                with redirect_stdout(out), redirect_stderr(err):
                    rc = budget.main([*argv, str(p)])
            return rc, out.getvalue(), err.getvalue(), p.name

    def test_empty_reports_fail_an_enforced_budget(self):
        empty_inputs = [
            ("junit", "<testsuites/>"),
            ("json", "\n".join([json.dumps({"type": "suite", "event": "started", "test_count": 0}),
                                json.dumps({"type": "suite", "event": "ok", "passed": 0, "failed": 0})])),
            ("json", JUNIT_SAMPLE),  # wrong --format: nothing parses
        ]
        for fmt, content in empty_inputs:
            for flag in (["--enforce"], ["--max-total-secs", "100"]):
                with self.subTest(fmt=fmt, flag=flag):
                    rc, _, err, _ = self._run_main(["--format", fmt, *flag], content=content)
                    self.assertEqual(rc, 1)
                    self.assertIn("no test cases", err)
            rc, _, _, _ = self._run_main(["--format", fmt], content=content)
            self.assertEqual(rc, 0)

    def test_started_test_without_a_result_is_unmeasured(self):
        lines = [
            json.dumps({"type": "test", "event": "started", "name": "s$hung"}),
            json.dumps({"type": "test", "event": "started", "name": "s$fine"}),
            json.dumps({"type": "test", "event": "ok", "name": "s$fine", "exec_time": 0.2}),
        ]
        cases = budget.parse_report("\n".join(lines))
        res = budget.evaluate_budget(cases, enforce=True)
        self.assertEqual([c.name for c in res["unmeasured"]], ["hung"])
        self.assertTrue(res["failed"])
        self.assertFalse(budget.evaluate_budget(cases)["failed"])

    def test_unknown_final_test_event_is_unmeasured_not_dropped(self):
        lines = [
            json.dumps({"type": "test", "event": "ok", "name": "s$fine", "exec_time": 0.2}),
            json.dumps({"type": "test", "event": "timeout", "name": "s$slow", "exec_time": 90.0}),
        ]
        cases = budget.parse_report("\n".join(lines))
        self.assertEqual(sorted(c.name for c in cases), ["fine", "slow"])
        res = budget.evaluate_budget(cases, enforce=True)
        self.assertEqual([c.name for c in res["unmeasured"]], ["slow"])
        self.assertTrue(res["failed"])
        self.assertFalse(budget.evaluate_budget(cases)["failed"])

    def test_junit_suite_with_fewer_cases_than_declared_is_unmeasured(self):
        xml = """\
<testsuites>
  <testsuite name="suite" tests="3">
    <testcase name="only_one" classname="suite" time="0.5"/>
  </testsuite>
</testsuites>
"""
        res = budget.evaluate_budget(budget.parse_report(xml), max_total_secs=100.0)
        self.assertTrue(res["unmeasured"])
        self.assertTrue(res["incomplete"])
        self.assertTrue(res["failed"])

    def test_malformed_json_line_makes_an_enforced_run_incomplete(self):
        good = json.dumps({"type": "test", "event": "ok", "name": "s$a", "exec_time": 1.0})
        cut = json.dumps({"type": "test", "event": "failed", "name": "s$b", "exec_time": 2.0})[:-8]
        rc, out, err, _ = self._run_main(["--enforce"], content=good + "\n" + cut + "\n")
        self.assertEqual(rc, 1)
        self.assertIn("malformed", err)
        rc, _, err, _ = self._run_main([], content=good + "\n" + cut + "\n")
        self.assertEqual(rc, 0)
        self.assertIn("malformed", err)

    def test_report_outside_the_current_directory_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            inside = Path(tmp) / "inside"
            inside.mkdir()
            (Path(tmp) / "junit.xml").write_text(JUNIT_SAMPLE, encoding="utf-8")
            os.chdir(inside)
            err = io.StringIO()
            with redirect_stdout(io.StringIO()), redirect_stderr(err):
                rc = budget.main([str(Path("..") / "junit.xml")])
            os.chdir(tempfile.gettempdir())
        self.assertEqual(rc, 2)
        self.assertIn("outside the current directory", err.getvalue())

    def test_invalid_thresholds_are_rejected(self):
        for opt in ("--fail-secs", "--warn-secs", "--max-total-secs"):
            for bad in ("nan", "inf", "-1"):
                with self.subTest(opt=opt, bad=bad):
                    with redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as ctx:
                        budget.main([opt, bad, "report.xml"])
                    self.assertNotEqual(ctx.exception.code, 0)

    def test_bom_and_leading_log_line_are_accepted(self):
        for prefix in ("", "compiling...\n"):
            with self.subTest(prefix=prefix):
                raw = b"\xef\xbb\xbf" + (prefix + JUNIT_SAMPLE.split("?>\n", 1)[1]).encode("utf-8")
                rc, out, _, _ = self._run_main([], raw=raw)
                self.assertEqual(rc, 0)
                self.assertIn("Tests: 3", out)

    def test_json_report_cut_short_fails_an_enforced_run(self):
        lines = [
            json.dumps({"type": "suite", "event": "started", "test_count": 3}),
            json.dumps({"type": "test", "event": "ok", "name": "s$a", "exec_time": 0.1}),
        ]
        content = "\n".join(lines) + "\n"
        for flag in (["--enforce"], ["--max-total-secs", "100"]):
            with self.subTest(flag=flag):
                rc, _, err, _ = self._run_main(flag, content=content)
                self.assertEqual(rc, 1)
                self.assertIn("announced", err)
                self.assertIn("never finished", err)
        rc, _, _, _ = self._run_main([], content=content)
        self.assertEqual(rc, 0)

        complete = content + json.dumps({"type": "test", "event": "ok", "name": "s$b", "exec_time": 0.1}) + "\n"
        complete += json.dumps({"type": "test", "event": "ok", "name": "s$c", "exec_time": 0.1}) + "\n"
        complete += json.dumps({"type": "suite", "event": "ok", "passed": 3, "failed": 0}) + "\n"
        rc, _, _, _ = self._run_main(["--enforce"], content=complete)
        self.assertEqual(rc, 0)

    def test_json_suite_totals_reveal_a_missing_report_prefix(self):
        # The first suite lost its start and one result. A complete second suite follows.
        tail = "\n".join([
            json.dumps({"type": "test", "event": "ok", "name": "s$fast", "exec_time": 0.1}),
            json.dumps({"type": "suite", "event": "failed", "passed": 1, "failed": 1, "ignored": 0, "filtered_out": 3}),
            JSON_SAMPLE,
        ])
        for flag in (["--enforce"], ["--max-total-secs", "100"]):
            with self.subTest(flag=flag):
                rc, _, err, _ = self._run_main(flag, content=tail)
                self.assertEqual(rc, 1)
                self.assertIn("1 test(s) announced", err)
        self.assertEqual(self._run_main([], content=tail)[0], 0)

        # Once all results have timings, filtered-out tests do not count towards the budget.
        first = json.dumps({"type": "test", "event": "failed", "name": "s$first", "exec_time": 0.2})
        self.assertEqual(self._run_main(["--enforce"], content=first + "\n" + tail)[0], 0)

    def test_junit_root_declaring_more_tests_than_reported_fails_an_enforced_run(self):
        xml = """\
<testsuites tests="5">
  <testsuite name="suite">
    <testcase name="only_one" classname="suite" time="0.5"/>
  </testsuite>
</testsuites>
"""
        for flag in (["--enforce"], ["--max-total-secs", "100"]):
            with self.subTest(flag=flag):
                rc, _, err, _ = self._run_main(flag, content=xml)
                self.assertEqual(rc, 1)
                self.assertIn("declared by the report", err)
        rc, _, _, _ = self._run_main([], content=xml)
        self.assertEqual(rc, 0)

    def test_an_empty_shard_cannot_hide_behind_other_shards(self):
        with tempfile.TemporaryDirectory() as tmp:
            good, empty = Path(tmp) / "good.xml", Path(tmp) / "empty.xml"
            good.write_text(JUNIT_SAMPLE, encoding="utf-8")
            empty.write_text("<testsuites/>", encoding="utf-8")
            for flag in (["--enforce", "--fail-secs", "1000"], ["--max-total-secs", "1000"]):
                with self.subTest(flag=flag):
                    out, err = io.StringIO(), io.StringIO()
                    with mock.patch.dict(os.environ, _without_github_actions(), clear=True):
                        with redirect_stdout(out), redirect_stderr(err):
                            rc = budget.main([*flag, str(good), str(empty)])
                    self.assertEqual(rc, 1)
                    self.assertIn("empty.xml", err.getvalue())
            with mock.patch.dict(os.environ, _without_github_actions(), clear=True):
                with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
                    self.assertEqual(budget.main(["--enforce", "--fail-secs", "1000", str(good), str(good)]), 0)

    def test_unreadable_reports_name_the_file_instead_of_a_traceback(self):
        for raw in (b"", b"not a report\n", b"<testsuites>"):
            with self.subTest(raw=raw):
                rc, _, err, name = self._run_main([], filename="broken.xml", raw=raw)
                self.assertNotEqual(rc, 0)
                self.assertIn("broken.xml", err)
                self.assertNotIn("Traceback", err)


if __name__ == "__main__":
    unittest.main()
