"""Whether a push to main was already tested on its pull request (.github/workflows/ci.yml's `reuse` job).

Writes `run=<URL of the pull request's CI run>` to `$GITHUB_OUTPUT` when that run passed on exactly
the files now on main, and its job results to the run's summary. Main's own tests are then skipped.
Otherwise `run` is empty and main runs everything. That is the answer whenever something is unclear.

A run counts when all of this holds:

- its commit has the same tree as the pushed commit, so every file is the same;
- its commit contains main as it was before the push. A pull request's CI tests the merge of its
  commit with main; when main is already contained, that merge is the commit itself. A car of the
  merge train is built on the car before it, not on the merge commit that landed that car, so
  containing a car counts as containing its merge commit when both have the same files;
- its `tested / CI passed` check succeeded;
- the push changes nothing under `.github/` or `scripts/`: such a change could change what the run
  tested, and main's run takes paths no pull request takes.

Environment: GITHUB_REPOSITORY, GITHUB_SHA, BEFORE (main before the push), GH_TOKEN.
"""

import json
import os
import subprocess

PASSED = 'tested / CI passed'
CI_FILES = ('.github', 'scripts')
# How many landed cars below a car are followed; a longer train runs main's tests.
MAX_CARS = 10


def gh(path):
    """GitHub's answer for `path` below the repository."""
    url = f"repos/{os.environ['GITHUB_REPOSITORY']}/{path}"
    done = subprocess.run(['gh', 'api', url], check=True, capture_output=True, text=True, encoding='utf-8')
    return json.loads(done.stdout)


def ci_files(api, sha):
    tree = api(f'git/trees/{sha}')['tree']
    return {entry['path']: entry['sha'] for entry in tree if entry['path'] in CI_FILES}


def contains(api, head, main, cars=MAX_CARS):
    """Whether merging `main` into `head` changes nothing because `head` is already built on it."""
    if api(f'compare/{main}...{head}?per_page=1')['status'] in ('ahead', 'identical'):
        return True
    commit = api(f'git/commits/{main}')
    if cars == 0 or len(commit['parents']) != 2:
        return False
    older, car = (parent['sha'] for parent in commit['parents'])
    return (api(f'git/commits/{car}')['tree']['sha'] == commit['tree']['sha']
            and contains(api, head, car, 0) and contains(api, car, older, cars - 1))


def find(api, sha, before):
    """The `(run, jobs)` that tested `sha`, or a sentence that says why there is none."""
    if not before.strip('0'):
        return 'main has no commit before this push'
    if ci_files(api, sha) != ci_files(api, before):
        return 'the push changes .github/ or scripts/'
    commit = api(f'git/commits/{sha}')
    tree = commit['tree']['sha']
    # A fast-forward pushes the tested commit itself, a merge commit has it as second parent, and a
    # squash or rebase leaves only the pull request to find it by.
    heads = [sha, *(parent['sha'] for parent in commit['parents'][1:])]
    heads += [pull['head']['sha'] for pull in api(f'commits/{sha}/pulls')]
    for head in dict.fromkeys(heads):
        if head != sha and api(f'git/commits/{head}')['tree']['sha'] != tree:
            continue
        if not contains(api, head, before):
            continue
        runs = api(f'actions/workflows/ci.yml/runs?event=pull_request&head_sha={head}&per_page=50')
        for run in runs['workflow_runs']:
            jobs = api(f"actions/runs/{run['id']}/jobs?per_page=100")['jobs']
            if any(job['name'] == PASSED and job['conclusion'] == 'success' for job in jobs):
                return run, jobs
    return 'no pull request run passed on these files with main contained'


def summary(run, jobs):
    rows = [f"| [{job['name']}]({job['html_url']}) | {job['conclusion']} |"
            for job in sorted(jobs, key=lambda job: job['name']) if job['conclusion'] != 'skipped']
    return '\n'.join(['### Tested before the merge', '',
                      f"[This pull request run]({run['html_url']}) passed on exactly these files, "
                      'so main does not test them again. Its results:', '',
                      '| Job | Result |', '| --- | --- |', *rows, ''])


def main():
    try:
        found = find(gh, os.environ['GITHUB_SHA'], os.environ['BEFORE'])
    except (subprocess.CalledProcessError, ValueError, KeyError, TypeError) as error:
        found = f"GitHub could not be read ({getattr(error, 'stderr', None) or error})".replace('\n', ' ')
    if isinstance(found, str):
        print(f'::notice::Main runs every test: {found}.')
        return
    run, jobs = found
    print(f"::notice::Tested before the merge: {run['html_url']}")
    with open(os.environ['GITHUB_STEP_SUMMARY'], 'a', encoding='utf-8') as out:
        out.write(summary(run, jobs))
    with open(os.environ['GITHUB_OUTPUT'], 'a', encoding='utf-8') as out:
        out.write(f"run={run['html_url']}\n")


if __name__ == '__main__':
    main()
