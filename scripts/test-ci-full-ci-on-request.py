"""Pin when a pull request starts CI (.github/workflows/).

No job of any workflow runs by itself on a pull request: it waits for the `run-ci` or `full-ci`
label, except on AutoCraft's merge batches, which always run. This suite evaluates the jobs' conditions, so neither a
new workflow nor a refactor can start work on every push, or let a merge batch through untested.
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


CI_JOBS = ('git-sources', 'platforms', 'gate', 'windows', 'test-without-heif', 'web')
# These skip on main when the pull request already tested the pushed files.
TESTS = ('gate', 'windows', 'test-without-heif', 'web')
# Only `full-ci` starts these.
LABEL_ONLY = ('nightly-macos.yml',)
REPO = 'storytold/photocraft'


def on_pull_requests():
    """The jobs of each workflow that pull requests start, by file name."""
    out = {}
    for path in sorted((ROOT / '.github/workflows').glob('*.yml')):
        top = children(path.read_text(encoding='utf-8').splitlines(), 0)
        triggers = children(top['on'][1:], 2)
        if 'pull_request' in triggers:
            types = flow_list(children(triggers['pull_request'][1:], 4).get('types', ['']))
            out[path.name] = types, {n: children(b[1:], 4) for n, b in children(top['jobs'][1:], 2).items()}
    return out


def condition_of(job):
    """The job's `if:` on one line, whatever its layout: line breaks mean nothing in an expression."""
    if 'if' not in job:
        return 'true'
    return scalar(['>-', *('  ' + line.strip() for line in job['if'][1:])]) if job['if'][0].startswith('>-') else scalar(job['if'])


def runs(condition, event='pull_request', branch='fix', repo=REPO, labels=(), action='synchronize', label=None, base='main',
         reused='', attempt=1):
    """Whether a job's `if:` holds for this event, with every job it needs successful and selected."""
    text = condition.removeprefix('${{').removesuffix('}}').strip()
    pr = event == 'pull_request'
    values = {
        'github.event.pull_request.head.repo.full_name': repo if pr else '',
        'github.event.pull_request.labels.*.name': list(labels) if pr else [],
        'github.event.label.name': label or '',
        'github.event.action': action if pr else '',
        'github.event_name': event,
        'github.base_ref': base if pr else '',
        'github.run_attempt': attempt,
        'needs.reuse.outputs.run': reused,
        'github.repository': REPO,
        'github.ref': 'refs/heads/main' if event == 'push' else 'refs/pull/1/merge',
        'github.head_ref': branch if pr else '',
    }
    for name, value in values.items():
        text = re.sub(re.escape(name) + r'(?![\w.])', lambda _: repr(value), text)
    text = re.sub(r"needs\.[\w-]+\.(?:outputs\.\w+|result)", "'true'", text)
    text = re.sub(r"(?<!')\btrue\b(?!')", 'True', text)
    text = re.sub(r'\binputs\.\w+', 'False', text)
    text = text.replace('&&', ' and ').replace('||', ' or ')
    text = re.sub(r'!(?!=)', ' not ', text)
    return bool(eval(text, {'__builtins__': {}}, {  # the repository's own workflow text
        'contains': lambda items, item: item in items,
        'startsWith': lambda value, start: value.startswith(start),
        'cancelled': lambda: False,
    }))


class FullCiOnRequest(unittest.TestCase):
    def started(self, **event):
        """Every job of every workflow that this event starts. A called workflow's `turn` skips itself off main."""
        return {
            (file, name)
            for file, (_, jobs) in on_pull_requests().items()
            for name, job in jobs.items()
            if name != 'turn' and runs(condition_of(job), **event)
        }

    def test_nothing_starts_by_itself_on_a_pull_request(self):
        for action in ('opened', 'synchronize', 'reopened'):
            for repo in (REPO, 'someone/photocraft'):
                with self.subTest(action=action, repo=repo):
                    self.assertEqual(self.started(action=action, repo=repo), set())
        self.assertEqual(self.started(action='labeled', label='bug', labels=('bug', 'full-ci')), set())

    def test_the_label_starts_every_workflow_and_keeps_it_on_later_pushes(self):
        for file, (types, _) in on_pull_requests().items():
            self.assertIn('labeled', types, file)
        added = self.started(action='labeled', label='full-ci', labels=('full-ci',))
        self.assertEqual({file for file, _ in added}, set(on_pull_requests()))
        self.assertLessEqual({('ci.yml', job) for job in CI_JOBS}, added)
        self.assertEqual(self.started(labels=('bug', 'full-ci')), added)

    def test_run_ci_starts_one_run_of_all_but_the_label_only_workflows(self):
        full = self.started(labels=('full-ci',))
        added = self.started(action='labeled', label='run-ci', labels=('run-ci',))
        self.assertEqual(added, {job for job in full if job[0] not in LABEL_ONLY})
        self.assertEqual(self.started(labels=('run-ci',)), set(), 'a later push')
        self.assertEqual(self.started(action='labeled', label='bug', labels=('run-ci', 'bug')), set())

    def test_a_merge_batch_of_this_repository_runs_without_the_label(self):
        labelled = {job for job in self.started(labels=('full-ci',)) if job[0] not in LABEL_ONLY}
        for branch in ('autocraft-train/0123abcd', 'integration-photocraft-1'):
            with self.subTest(branch=branch):
                self.assertEqual(self.started(branch=branch), labelled)
                self.assertEqual(self.started(branch=branch, repo='someone/photocraft'), set())

    def test_only_a_run_against_main_reports_the_required_check(self):
        self.assertTrue(runs(job_if('tested'), labels=('full-ci',)))
        self.assertFalse(runs(job_if('tested'), labels=('full-ci',), base='release'))

    def test_main_skips_its_tests_only_when_the_pull_request_ran_them(self):
        for job in TESTS:
            with self.subTest(job=job):
                self.assertFalse(runs(job_if(job), event='push', reused='https://github.com/run'))
                self.assertTrue(runs(job_if(job), event='push'))
        self.assertTrue(runs(job_if('reuse'), event='push'))
        self.assertFalse(runs(job_if('reuse'), event='push', attempt=2), 'a second attempt tests everything')

    def test_main_manual_and_nightly_runs_are_complete(self):
        for event in ('push', 'workflow_dispatch'):
            for job in CI_JOBS:
                with self.subTest(event=event, job=job):
                    self.assertTrue(runs(job_if(job), event=event))
        self.assertTrue(runs(job_if('gate'), event='schedule'))

    def test_the_lint_leg_runs_this_suite(self):
        self.assertIn('test-ci-full-ci-on-request.py', lint_command())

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
