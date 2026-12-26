"""Pin the draft pull-request fast path (.github/workflows/ci.yml).

Draft pull requests run the light legs only (git sources, platform selection); the
heavy legs (gate, windows, test (without heif), web) wait for the PR to be marked
ready for review — which starts the full run — or for the `full-ci` label on a
draft. This suite pins that wiring so a refactor cannot silently start (or stop)
skipping heavy work on drafts.
"""

from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[1]
CI_TEXT = (ROOT / '.github/workflows/ci.yml').read_text(encoding='utf-8')


# The standard library only, so the suite runs on every runner (the main runner's Python has no
# PyYAML, #25297). The reader knows just the shapes this suite reads: block mappings, plain,
# quoted and block scalars, and flow lists of plain words.
def children(lines, indent):
    """Map each key at `indent` spaces to its block: the rest of its line, then the deeper lines."""
    out, key = {}, None
    for line in lines:
        stripped = line.lstrip(' ')
        depth = len(line) - len(stripped)
        if key is not None and (not stripped or depth > indent):
            # Blank and `#` lines too: inside a block scalar they are part of the value.
            out[key].append(line)
            continue
        if not stripped or stripped.startswith('#'):
            continue
        if depth == indent:
            match = re.fullmatch(r'([\w-]+):(?:\s+(\S.*)|\s*)', stripped)
            if match is None:
                raise ValueError(f'ci.yml: expected a key at {indent} spaces: {line!r}')
            key = match[1]
            out[key] = [match[2] or '']
        else:
            raise ValueError(f'ci.yml: unexpected indentation: {line!r}')
    return out


def uncommented(text):
    return re.sub(r'(^|\s)#.*', '', text).strip()


def quoted(text):
    """A single- or double-quoted scalar; only a comment may follow the closing quote."""
    quote, end = text[0], 1
    while True:
        end = text.find(quote, end)
        if end < 0:
            raise ValueError(f'ci.yml: unterminated quoted value: {text!r}')
        if quote == "'" and text[end + 1:end + 2] == "'":
            end += 2
            continue
        break
    value, after = text[1:end], text[end + 1:]
    if quote == '"' and '\\' in value:
        raise ValueError(f'ci.yml: escapes in double-quoted values are not read: {text!r}')
    if uncommented(after):
        raise ValueError(f'ci.yml: text after a quoted value: {text!r}')
    return value.replace("''", "'") if quote == "'" else value


def scalar(block):
    head, body = block[0].strip(), block[1:]
    while body and not body[-1].strip():
        body = body[:-1]
    rest = [line.strip() for line in body]
    # YAML turns these into newlines the joins below do not make: refuse rather than misread.
    if '' in rest:
        raise ValueError(f'ci.yml: blank lines inside a value are not read: {head!r}')
    indicator = uncommented(head)
    if indicator in ('>', '>-', '|', '|-'):
        if len({len(line) - len(line.lstrip(' ')) for line in body}) > 1:
            raise ValueError(f'ci.yml: deeper-indented lines in a block value are not read: {head!r}')
        # `>` and `|` keep one final newline; `>-` and `|-` strip it.
        text = (' ' if indicator[0] == '>' else '\n').join(rest)
        return text + '\n' if text and not indicator.endswith('-') else text
    if head[:1] in ('"', "'"):
        return quoted(' '.join([head, *rest]))
    return ' '.join(filter(None, map(uncommented, [head, *rest])))


def flow_list(block):
    return [item.strip() for item in scalar(block).strip('[]').split(',')]


CI = children(CI_TEXT.splitlines(), 0)
TRIGGERS = children(CI['on'][1:], 2)
JOBS = {name: children(block[1:], 4) for name, block in children(CI['jobs'][1:], 2).items()}


def job_if(job):
    return scalar(JOBS[job]['if'])


def lint_command():
    return scalar(children(JOBS['gate']['with'][1:], 6)['lint-command'])


DRAFT_GUARD = "github.event.pull_request.draft != true"
FULL_CI_ESCAPE = "contains(github.event.pull_request.labels.*.name, 'full-ci')"
HEAVY = ('gate', 'windows', 'test-without-heif', 'web')
LIGHT = ('git-sources', 'platforms')


class DraftFastPath(unittest.TestCase):
    def test_a_ready_review_starts_the_full_run_a_draft_skipped(self):
        types = flow_list(children(TRIGGERS['pull_request'][1:], 4)['types'])
        self.assertIn('ready_for_review', types)
        self.assertIn('labeled', types)
        for name in ('push', 'schedule', 'workflow_dispatch'):
            self.assertIn(name, TRIGGERS, name)

    def test_every_heavy_leg_waits_for_ready_or_full_ci(self):
        for job in HEAVY:
            with self.subTest(job=job):
                condition = job_if(job)
                self.assertIn(DRAFT_GUARD, condition)
                self.assertIn(FULL_CI_ESCAPE, condition)

    def test_the_light_legs_run_on_drafts_unchanged(self):
        # The fast path is the point: only the heavy legs carry the guard.
        for job in LIGHT:
            with self.subTest(job=job):
                self.assertNotIn('draft', job_if(job))

    def test_the_guard_keeps_main_dispatch_and_nightly_running(self):
        # `github.event.pull_request` is unset for push, schedule and dispatch, so
        # `draft != true` is true there; the guard must not invert that with a bare
        # `== false`. Every heavy leg uses the same safe form.
        for job in HEAVY:
            with self.subTest(job=job):
                self.assertNotIn('draft == false', job_if(job))
                self.assertIn(DRAFT_GUARD, job_if(job))

    def test_the_lint_leg_runs_this_suite(self):
        self.assertIn('test-ci-draft-fast-path.py', lint_command())

    def test_the_reader_agrees_with_a_full_yaml_parser(self):
        # Hosted runners have PyYAML; there the reader is checked against it.
        try:
            import yaml
        except ImportError:
            self.skipTest('PyYAML is not installed')
        full = yaml.safe_load(CI_TEXT)
        triggers = full[True] if True in full else full['on']
        self.assertEqual(sorted(triggers), sorted(TRIGGERS))
        self.assertEqual(
            triggers['pull_request']['types'],
            flow_list(children(TRIGGERS['pull_request'][1:], 4)['types']),
        )
        self.assertEqual(sorted(full['jobs']), sorted(JOBS))
        for job, body in full['jobs'].items():
            with self.subTest(job=job):
                self.assertEqual(sorted(body), sorted(JOBS[job]))
                if 'if' in body:
                    self.assertEqual(str(body['if']), job_if(job))
        self.assertEqual(full['jobs']['gate']['with']['lint-command'], lint_command())


if __name__ == '__main__':
    unittest.main()
