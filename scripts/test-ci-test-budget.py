import importlib.util
import io
import json
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path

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
    json.dumps({"type": "suite", "event": "started", "test_count": 2}),
    json.dumps({"type": "test", "event": "ok", "name": "photocraft-engine-paint$slow_one", "exec_time": 15.2}),
    json.dumps({"type": "test", "event": "ok", "name": "photocraft-geom$quick_one", "exec_time": 0.4}),
    json.dumps({"type": "test", "event": "ignored", "name": "photocraft-engine$ignored_one", "exec_time": 0.0}),
])


class TestCiTestBudget(unittest.TestCase):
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


if __name__ == "__main__":
    unittest.main()
