#!/usr/bin/env python3
"""Checks the action references that .github/workflows/actions.lock does not cover.

A workflow that uses a craft-common-actions step action stays out of the lockfile: org policy has
those follow `@main`, and a lock entry would pin them to a commit. Every other action in such a
workflow must carry a full commit SHA instead. This prints the remaining workflows, one path per
line, for `gh actions-lock --verify` (lockfile.yml), and fails when an uncovered reference is not
pinned.

It reads the value of each `uses` key, never the whole line, so a comment cannot pin or exempt
anything. A `uses` it cannot read is an error in every workflow rather than a reference left
unchecked.
"""

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SHARED = 'storytold/craft-common-actions/'
# A job-level call of a shared workflow does not keep its caller out of the lockfile.
SHARED_WORKFLOWS = SHARED + '.github/workflows/'

# The standard library only: the main runner's Python has no PyYAML (#25297).
NAME = r'''(?:uses|'uses'|"uses")'''
KEY = re.compile(r'^\s*(?:-\s+)*' + NAME + r'\s*:(?:\s+(.*))?$')
# A double-quoted key with a hex or Unicode escape may spell `uses` too.
ANY_NAME = r'(?:' + NAME + r'''|"[^"]*\\[xuU][0-9a-fA-F]{2}[^"]*")'''
# What may stand before a key: block indicators or a flow opening, then `?`, anchors and tags.
BEFORE = r'(?:^\s*(?:[-?:]\s+)*|[\[{,]\s*)(?:(?:\?|[&!]\S*)\s+)*'
ELSEWHERE = re.compile('|'.join((
    BEFORE + ANY_NAME + r'\s*:',
    r'^\s*(?:[-?:]\s+)*(?:[&!]\S*\s+)*' + ANY_NAME + r'\s*$',  # its `:` is on a later line
    r'&[^\s,\[\]{}]+\s+' + NAME + r'(?![\w-])',  # an alias of this anchor can be a key
)))
PLAIN = re.compile(r'''[^\s'"#&*!|>{}\[\],%@`][^\s#]*''')
COMMIT = re.compile(r'[\w.-]+/[\w.-]+(?:/[^@\s]+)?@[0-9a-f]{40}')
IMAGE = re.compile(r'docker://\S+@sha256:[0-9a-f]{64}')


def uncommented(line):
    """The line without its comment: a `#` at the start or after a blank, outside quotes."""
    quote = None
    for at, char in enumerate(line):
        if quote:
            if char == quote:
                quote = None
        elif char in '\'"':
            quote = char
        elif char == '#' and (at == 0 or line[at - 1] in ' \t'):
            return line[:at].rstrip()
    return line.rstrip()


def references(text):
    """Each `uses` value with its line number, then the lines whose `uses` this cannot read."""
    found, unread = [], []
    for number, line in enumerate(text.splitlines(), 1):
        line = uncommented(line)
        match = KEY.match(line)
        if match is None:
            if ELSEWHERE.search(line):
                unread.append(number)
            continue
        value = match[1] or ''
        if value[:1] in ('"', "'") and len(value) > 1 and value[-1] == value[0]:
            value = value[1:-1]
        if not PLAIN.fullmatch(value) or re.search(r'''[\\'"]''', value):
            unread.append(number)
            continue
        found.append((number, value))
    return found, unread


def uses_shared_action(values):
    return any(value.lower().startswith(SHARED) and not value.lower().startswith(SHARED_WORKFLOWS) for value in values)


def pinned(value):
    """Whether a reference outside the lockfile cannot move: local, shared at `@main`, or a full digest."""
    if value.startswith('./'):
        return True
    if value.lower().startswith(SHARED):
        return value.endswith('@main')
    return bool(COMMIT.fullmatch(value) or IMAGE.fullmatch(value))


def check(workflows):
    """The names the lockfile covers, and a message per reference that is unread or not pinned."""
    locked, problems = [], []
    for name, text in sorted(workflows.items()):
        found, unread = references(text)
        problems += [f'{name}:{number}: write `uses: <reference>` on a line of its own' for number in unread]
        problems += [
            f'{name}:{number}: use craft-common-actions at @main'
            for number, value in found if value.lower().startswith(SHARED) and not pinned(value)
        ]
        if not uses_shared_action(value for _, value in found):
            locked.append(name)
            continue
        problems += [
            f'{name}:{number}: pin `{value}` to a full commit SHA: this workflow is not covered by actions.lock'
            for number, value in found if not value.lower().startswith(SHARED) and not pinned(value)
        ]
    return locked, problems


def main():
    folder = ROOT / '.github/workflows'
    paths = [path for pattern in ('*.yml', '*.yaml') for path in folder.glob(pattern)]
    locked, problems = check({path.relative_to(ROOT).as_posix(): path.read_text(encoding='utf-8') for path in paths})
    for problem in problems:
        print(f'::error::{problem}', file=sys.stderr)
    if problems:
        return 1
    print('\n'.join(locked))
    return 0


if __name__ == '__main__':
    sys.exit(main())
