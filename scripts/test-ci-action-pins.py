from importlib.util import module_from_spec, spec_from_file_location
from pathlib import Path
import re
import unittest

SPEC = spec_from_file_location('pins', Path(__file__).with_name('ci-action-pins.py'))
pins = module_from_spec(SPEC)
SPEC.loader.exec_module(pins)

SHA = '0123456789abcdef0123456789abcdef01234567'
SHARED = '      - uses: storytold/craft-common-actions/actions/rust-channel@main\n'
# A `uses` key however it is quoted, for a count that does not go through the parser's own patterns.
USES_KEY = re.compile(r'''\buses['"]?\s*:''')


def problems(*lines):
    """The complaints about a workflow that uses a shared step action, plus these lines."""
    return pins.check({'w.yml': SHARED + ''.join(line + '\n' for line in lines)})[1]


class ActionPins(unittest.TestCase):
    def test_a_workflow_with_a_shared_step_action_leaves_the_lockfile_and_others_stay(self):
        locked, found = pins.check({
            'steps.yml': SHARED,
            'steps.yaml': SHARED,
            'call.yml': '    uses: storytold/craft-common-actions/.github/workflows/gate.yml@main\n',
            'tags.yaml': '      - uses: actions/checkout@v7.0.1\n',
            'comment.yml': '      - uses: actions/checkout@v7.0.1 # like ' + SHARED.strip() + '\n',
        })
        self.assertEqual(found, [])
        self.assertEqual(locked, ['call.yml', 'comment.yml', 'tags.yaml'])

    def test_outside_the_lockfile_only_a_full_commit_or_the_shared_main_passes(self):
        self.assertEqual(problems(
            f'      - uses: actions/checkout@{SHA} # v7.0.1',
            f'        uses: "actions/cache/restore@{SHA}"',
            '      - uses: ./.github/actions/local',
            '    uses: storytold/craft-common-actions/.github/workflows/gate.yml@main',
            f'      - uses: docker://alpine@sha256:{SHA}{SHA[:24]}',
        ), [])
        for value in ('actions/checkout@v7.0.1', f'actions/checkout@{SHA[:12]}', 'actions/checkout@main',
                      'storytold/craft-common-actions/actions/add-swap@other', 'docker://alpine:3'):
            with self.subTest(value=value):
                self.assertEqual(len(problems(f'      - uses: {value}')), 1)

    def test_shared_actions_and_reusable_calls_track_main_even_inside_a_locked_workflow(self):
        for ref in ('actions/cache-prune', '.github/workflows/gate.yml'):
            for version in (SHA, 'v1'):
                with self.subTest(ref=ref, version=version):
                    line = f'    uses: StoryTold/craft-common-actions/{ref}@{version}\n'
                    _, errors = pins.check({'ci.yml': line})
                    self.assertEqual(len(errors), 1)
                    self.assertIn('@main', errors[0])

    def test_a_third_party_reusable_call_needs_a_full_commit_inside_a_locked_workflow(self):
        call = '    uses: other/repo/.github/workflows/x.yml'
        for version in ('v1', 'main', SHA[:12]):
            with self.subTest(version=version):
                locked, errors = pins.check({'ci.yml': f'{call}@{version}\n'})
                self.assertEqual(locked, ['ci.yml'])
                self.assertEqual(len(errors), 1)
                self.assertIn('full commit SHA', errors[0])
        for line in (f'{call}@{SHA}', '    uses: ./.github/workflows/x.yml'):
            with self.subTest(line=line):
                self.assertEqual(pins.check({'ci.yml': line + '\n'})[1], [])

    def test_a_comment_neither_pins_nor_exempts_a_reference(self):
        for comment in (f'previously {SHA}', f'@{SHA}', 'mirrors storytold/craft-common-actions/actions/x', './local'):
            with self.subTest(comment=comment):
                self.assertEqual(len(problems(f'      - uses: actions/checkout@v7.0.1 # {comment}')), 1)

    def test_every_way_to_write_the_key_is_checked_or_refused(self):
        for line in ("      - 'uses': actions/checkout@v7.0.1", '      - "uses" : actions/checkout@v7.0.1',
                     '      - { uses: actions/checkout@v7.0.1 }', '      - {name: x, "uses": actions/checkout@v7.0.1}',
                     '      - uses: >-', '        uses:', '      - uses: *checkout', '      - ? uses',
                     '    steps: [uses: actions/checkout@v7.0.1]', '      - &a uses: actions/checkout@v7.0.1',
                     '      - !!str uses: actions/checkout@v7.0.1', '      - { ? uses: actions/checkout@v7.0.1 }',
                     '      - { &a uses: actions/checkout@v7.0.1 }', '      - name: &key uses',
                     r'      - "\x75ses": actions/checkout@v7.0.1', r'      - name: &key "\x75ses"',
                     '      - ? "us\\',
                     '      - ?\n          uses', '      - ? # why\n          uses', '      - ? >-\n          uses',
                     '      - ?\n          &key\n          uses', '      - name: &key\n          uses',
                     '      - name: &key >-\n          uses'):
            with self.subTest(line=line):
                self.assertEqual(len(problems(line)), 1)

    def test_a_hash_inside_a_quoted_string_does_not_hide_the_rest_of_the_line(self):
        for line in (r'      - {name: "Check \" #1", uses: actions/checkout@v7.0.1}',
                     """      - {name: 'Check '' #1', uses: actions/checkout@v7.0.1}""",
                     """      - {name: don't, run: "' #", uses: actions/checkout@v7.0.1}""",
                     '      - {name: "Check\n          #1", uses: actions/checkout@v7.0.1}'):
            with self.subTest(line=line):
                self.assertEqual(len(problems(line)), 1)

    def test_a_value_that_says_uses_and_a_quoted_comment_are_not_references(self):
        self.assertEqual(problems(
            '        field:', '          - uses', '          - run', '        other: [uses, run]',
            f"""      - uses: actions/checkout@{SHA} # it's "v7" """, '      # uses: actions/checkout@v7.0.1',
        ), [])

    def test_an_unreadable_reference_fails_in_a_locked_workflow_too(self):
        locked, found = pins.check({'w.yml': '      - { uses: actions/checkout@v7.0.1 }\n'})
        self.assertEqual(len(found), 1)

    def test_this_repository_passes_and_reads_every_reference(self):
        folder = pins.ROOT / '.github/workflows'
        workflows = {path.name: path.read_text(encoding='utf-8') for path in folder.glob('*.y*ml')}
        locked, found = pins.check(workflows)
        self.assertEqual(found, [])
        self.assertIn('lockfile.yml', locked)
        self.assertNotIn('ci.yml', locked)
        for name, text in workflows.items():
            with self.subTest(name=name):
                keys = sum(len(USES_KEY.findall(line)) for line in text.splitlines() if not line.lstrip().startswith('#'))
                self.assertEqual(len(pins.references(text)[0]), keys)


if __name__ == '__main__':
    unittest.main()
