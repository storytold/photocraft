"""Pin the draft pull-request fast path (.github/workflows/ci.yml).

Draft pull requests run the light legs only (git sources, platform selection); the
heavy legs (gate, windows, test (without heif), web) wait for the PR to be marked
ready for review — which starts the full run — or for the `full-ci` label on a
draft. This suite pins that wiring so a refactor cannot silently start (or stop)
skipping heavy work on drafts.
"""

from pathlib import Path
import unittest

import yaml

ROOT = Path(__file__).resolve().parents[1]
CI = yaml.safe_load((ROOT / '.github/workflows/ci.yml').read_text(encoding='utf-8'))
# PyYAML parses the `on:` key as boolean True.
TRIGGERS = CI[True] if True in CI else CI['on']
JOBS = CI['jobs']
DRAFT_GUARD = "github.event.pull_request.draft != true"
FULL_CI_ESCAPE = "contains(github.event.pull_request.labels.*.name, 'full-ci')"
HEAVY = ('gate', 'windows', 'test-without-heif', 'web')
LIGHT = ('git-sources', 'platforms')


class DraftFastPath(unittest.TestCase):
    def test_a_ready_review_starts_the_full_run_a_draft_skipped(self):
        types = TRIGGERS['pull_request']['types']
        self.assertIn('ready_for_review', types)
        self.assertIn('labeled', types)
        for name in ('push', 'schedule', 'workflow_dispatch'):
            self.assertIn(name, TRIGGERS, name)

    def test_every_heavy_leg_waits_for_ready_or_full_ci(self):
        for job in HEAVY:
            with self.subTest(job=job):
                condition = JOBS[job]['if']
                self.assertIn(DRAFT_GUARD, condition)
                self.assertIn(FULL_CI_ESCAPE, condition)

    def test_the_light_legs_run_on_drafts_unchanged(self):
        # The fast path is the point: only the heavy legs carry the guard.
        for job in LIGHT:
            with self.subTest(job=job):
                self.assertNotIn('draft', JOBS[job]['if'])

    def test_the_guard_keeps_main_dispatch_and_nightly_running(self):
        # `github.event.pull_request` is unset for push, schedule and dispatch, so
        # `draft != true` is true there; the guard must not invert that with a bare
        # `== false`. Every heavy leg uses the same safe form.
        for job in HEAVY:
            with self.subTest(job=job):
                self.assertNotIn('draft == false', JOBS[job]['if'])
                self.assertIn(DRAFT_GUARD, JOBS[job]['if'])

    def test_the_lint_leg_runs_this_suite(self):
        with_inputs = CI['jobs']['gate']['with']
        self.assertIn('test-ci-draft-fast-path.py', with_inputs['lint-command'])


if __name__ == '__main__':
    unittest.main()
