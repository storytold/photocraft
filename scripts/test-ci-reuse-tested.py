"""When main may skip tests a pull request already ran (scripts/ci-reuse-tested.py)."""

import importlib.util
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location('reuse', Path(__file__).with_name('ci-reuse-tested.py'))
reuse = importlib.util.module_from_spec(spec)
spec.loader.exec_module(reuse)


class GitHub:
    """Main was at `old`. The pull request's `head` contains it and passed; `merge` is the pushed commit."""

    def __init__(self):
        self.trees = {'old': 'T0', 'head': 'T1', 'merge': 'T1'}
        self.parents = {'head': ['old'], 'merge': ['old', 'head']}
        self.ci = {'old': 'W', 'head': 'W', 'merge': 'W'}
        self.contains_old = {'head', 'merge'}
        self.pulls = []
        self.result = 'success'

    def __call__(self, path):
        path = path.split('?per_page')[0]
        if path.startswith('git/trees/'):
            return {'tree': [{'path': 'crates', 'sha': path}, {'path': '.github', 'sha': self.ci[path[10:]]}]}
        if path.startswith('git/commits/'):
            sha = path[12:]
            return {'tree': {'sha': self.trees[sha]}, 'parents': [{'sha': p} for p in self.parents.get(sha, [])]}
        if path.endswith('/pulls'):
            return [{'head': {'sha': sha}} for sha in self.pulls]
        if path.startswith('compare/old...'):
            return {'status': 'ahead' if path[14:] in self.contains_old else 'diverged'}
        if path.startswith('actions/workflows/ci.yml/runs?event=pull_request&head_sha='):
            tested = '&head_sha=head&' in path
            return {'workflow_runs': [{'id': 7, 'html_url': 'https://run/7'}] if tested else []}
        if path == 'actions/runs/7/jobs':
            return {'jobs': [{'name': reuse.PASSED, 'conclusion': self.result, 'html_url': 'https://job/1'}]}
        raise AssertionError(path)


class ReuseTested(unittest.TestCase):
    def reused(self, sha='merge', before='old', **change):
        github = GitHub()
        for name, value in change.items():
            setattr(github, name, value)
        return not isinstance(reuse.find(github, sha, before), str)

    def test_the_same_files_tested_on_top_of_main_are_not_tested_again(self):
        self.assertTrue(self.reused(), 'a merge commit')
        self.assertTrue(self.reused(sha='head'), 'a fast-forward')
        self.assertTrue(self.reused(parents={'merge': ['old']}, pulls=['head']), 'a squash')

    def test_anything_else_runs_every_test(self):
        self.assertFalse(self.reused(trees={'old': 'T0', 'head': 'T1', 'merge': 'T2'}), 'other files')
        self.assertFalse(self.reused(contains_old={'merge'}), 'tested on an older main')
        self.assertFalse(self.reused(result='failure'), 'the run failed')
        self.assertFalse(self.reused(ci={'old': 'W', 'head': 'X', 'merge': 'X'}), 'the CI changed')
        self.assertFalse(self.reused(parents={'merge': ['old']}), 'no pull request')
        self.assertFalse(self.reused(before='0' * 40), 'a new branch')


class Train:
    """Cars `h1` to `h<n>`, each built on the one before it, landed on `m0` as the merges `m1` to `m<n>`."""

    def __init__(self, cars=3):
        self.trees = {'m0': 'T0'}
        self.parents = {'m0': []}
        for car in range(1, cars + 1):
            self.trees |= {f'h{car}': f'T{car}', f'm{car}': f'T{car}'}
            self.parents[f'h{car}'] = [f'h{car - 1}' if car > 1 else 'm0']
            self.parents[f'm{car}'] = [f'm{car - 1}', f'h{car}']
        self.pulls = {}
        self.result = 'success'

    def ancestors(self, sha):
        return {sha}.union(*(self.ancestors(parent) for parent in self.parents[sha]))

    def __call__(self, path):
        path = path.split('?per_page')[0]
        if path.startswith('compare/'):
            main, head = path[8:].split('...')
            if main == head:
                return {'status': 'identical'}
            return {'status': 'ahead' if main in self.ancestors(head) else 'diverged'}
        if path.startswith('git/trees/'):
            return {'tree': [{'path': '.github', 'sha': 'W'}]}
        if path.endswith('/pulls'):
            return []
        if path.startswith('actions/workflows/ci.yml/runs?event=pull_request&head_sha='):
            head = path.split('&head_sha=')[1].split('&')[0]
            return {'workflow_runs': [{'id': 7, 'html_url': 'https://run/7'}] if head in self.pulls else []}
        if path == 'actions/runs/7/jobs':
            return {'jobs': [{'name': reuse.PASSED, 'conclusion': self.result, 'html_url': 'https://job/1'}]}
        sha = path.removeprefix('git/commits/')
        return {'tree': {'sha': self.trees[sha]}, 'parents': [{'sha': p} for p in self.parents[sha]]}


class StackedCars(unittest.TestCase):
    def test_a_car_contains_the_merges_of_the_cars_below_it(self):
        self.assertTrue(reuse.contains(Train(), 'h2', 'm1'), 'the second car')
        self.assertTrue(reuse.contains(Train(), 'h3', 'm2'), 'the third car')

    def test_a_commit_contains_itself(self):
        self.assertTrue(reuse.contains(Train(), 'h1', 'h1'), 'the same commit is identical, not ahead')

    def test_a_train_is_followed_only_up_to_the_car_limit(self):
        limit = reuse.MAX_CARS
        train = Train(limit + 2)
        self.assertTrue(reuse.contains(train, f'h{limit + 1}', f'm{limit}'), 'the limit of merges below')
        self.assertFalse(reuse.contains(train, f'h{limit + 2}', f'm{limit + 1}'), 'one merge past the limit')

    def test_a_push_of_a_stacked_car_reuses_the_run_of_its_car(self):
        train = Train()
        train.pulls = {'h3'}
        self.assertIsInstance(reuse.find(train, 'm3', 'm2'), tuple)
        train.parents['h3'] = ['m0']
        self.assertIsInstance(reuse.find(train, 'm3', 'm2'), str, 'not built on the car below')
        train = Train()
        train.pulls = {'h3'}
        train.trees['m2'] = 'T2 and more'
        self.assertIsInstance(reuse.find(train, 'm3', 'm2'), str, 'the merge below added files')

    def test_a_car_does_not_contain_files_that_landed_beside_it(self):
        train = Train()
        train.trees['m1'] = 'T1 and more'
        self.assertFalse(reuse.contains(train, 'h2', 'm1'), 'the merge below added files')
        self.assertFalse(reuse.contains(train, 'h3', 'm2'), 'a merge further down added files')
        train = Train()
        train.parents['h2'] = ['m0']
        self.assertFalse(reuse.contains(train, 'h2', 'm1'), 'not built on the car below')


if __name__ == '__main__':
    unittest.main()
