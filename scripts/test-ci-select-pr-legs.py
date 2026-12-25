import importlib.util
import io
import os
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest import mock

spec = importlib.util.spec_from_file_location(
    'select_legs', Path(__file__).with_name('ci-select-pr-legs.py'))
legs = importlib.util.module_from_spec(spec)
spec.loader.exec_module(legs)

EVERY_LEG = {'web': 'true', 'windows': 'true', 'windows_gpu': 'true',
             'windows_skip': '', 'linux_skip': '', 'without_heif': 'true'}


def run_main(argv, github_output=None):
    """Run main() with a controlled GITHUB_OUTPUT; return (rc, captured stdout, outputs)."""
    out = io.StringIO()
    outputs_path = None
    old = os.environ.pop('GITHUB_OUTPUT', None)
    if github_output is not None:
        outputs_path = Path(github_output)
        outputs_path.write_text('', encoding='utf-8')
        os.environ['GITHUB_OUTPUT'] = str(outputs_path)
    try:
        with redirect_stdout(out):
            rc = legs.main(argv)
    finally:
        os.environ.pop('GITHUB_OUTPUT', None)
        if old is not None:
            os.environ['GITHUB_OUTPUT'] = old
    outputs = {}
    if outputs_path is not None:
        for line in outputs_path.read_text(encoding='utf-8').splitlines():
            key, _, value = line.partition('=')
            outputs[key] = value
    return rc, out.getvalue(), outputs


class Selector(unittest.TestCase):
    def test_a_crate_source_change_keeps_the_web_size_gate(self):
        # An ordinary shared Rust source change can move the optimized bundle across the 24 MiB
        # gate, so crate sources keep selecting the web leg.
        legs_out = legs.select_legs(['crates/geom/src/lib.rs'], linux_skip=[])
        self.assertTrue(legs_out['web'])
        self.assertFalse(legs_out['windows'])

    def test_the_windows_paths_keep_selecting_windows(self):
        for path in ['apps/photocraft/src/main.rs', 'crates/ui-egui/src/canvas.rs',
                     'crates/gpu/build.rs', 'Cargo.lock', 'craft-i18n.rev',
                     '.config/nextest.toml', 'xtask/src/main.rs',
                     'scripts/ci-test-shard.sh', '.github/workflows/ci.yml']:
            with self.subTest(path=path):
                self.assertTrue(legs.select_legs([path], linux_skip=['photocraft-io'])['windows'])

    def test_windows_scratch_storage_changes_run_the_windows_tests(self):
        for path in ['Cargo.toml', 'src/spill.rs', 'src/scratch_file.rs', 'src/memory/system.rs']:
            with self.subTest(path=path):
                self.assertTrue(legs.select_legs(['crates/raster/' + path], linux_skip=[])['windows'])
        self.assertFalse(legs.select_legs(['crates/raster/src/surface.rs'], linux_skip=[])['windows'])

    def test_web_selectors(self):
        for path in ['apps/photocraft-web/src/app.js', 'apps/photocraft-web-boot/src/boot.js',
                     'packaging/web/package.sh', 'packaging/env.sh',
                     'crates/text/build.rs', 'crates/geom/Cargo.toml',
                     'Cargo.toml', 'Cargo.lock', '.cargo/config.toml', 'craft-i18n.rev',
                     'rust-toolchain.toml', 'rust-toolchain', '.github/workflows/ci.yml']:
            with self.subTest(path=path):
                self.assertTrue(legs.select_legs([path], linux_skip=['photocraft-io'])['web'])

    def test_unrelated_changes_select_no_web_or_windows_leg(self):
        legs_out = legs.select_legs(['README.md', 'docs/development.md', 'log/notes.txt'],
                                    linux_skip=['photocraft-io', 'photocraft-geom'])
        self.assertFalse(legs_out['web'])
        self.assertFalse(legs_out['windows'])
        self.assertFalse(legs_out['without_heif'])

    def test_without_heif_follows_the_io_reachability(self):
        # The Linux skip list naming photocraft-io is exactly "this pull request reaches nothing
        # photocraft-io depends on", so the without-heif leg skips with it.
        self.assertFalse(legs.select_legs(['crates/geom/src/lib.rs'],
                                          linux_skip=['photocraft-algo', 'photocraft-io'])['without_heif'])
        self.assertTrue(legs.select_legs(['crates/geom/src/lib.rs'],
                                         linux_skip=['photocraft-algo'])['without_heif'])
        # Only the skip list decides: with photocraft-io off it, the leg runs whichever file changed.
        for changed in (['crates/io/src/lib.rs'], ['README.md'], []):
            with self.subTest(changed=changed):
                self.assertTrue(legs.select_legs(changed, linux_skip=[])['without_heif'])


class Entry(unittest.TestCase):
    def test_a_non_pull_request_event_selects_every_leg(self):
        with tempfile.TemporaryDirectory() as tmp:
            rc, out, outputs = run_main(['', 'BASE', 'push', 'false'],
                                        github_output=Path(tmp) / 'github_output')
            self.assertEqual(rc, 0)
            self.assertEqual(outputs, EVERY_LEG)
            self.assertEqual(out, '')

    def test_the_full_ci_label_selects_every_leg(self):
        with tempfile.TemporaryDirectory() as tmp:
            rc, _, outputs = run_main(['', 'BASE', 'pull_request', 'true'],
                                      github_output=Path(tmp) / 'github_output')
            self.assertEqual(rc, 0)
            self.assertEqual(outputs, EVERY_LEG)

    def test_without_github_output_the_legs_go_to_stdout(self):
        rc, stdout, _ = run_main(['', 'BASE', 'schedule', 'false'])
        self.assertEqual(rc, 0)
        self.assertIn('web=true', stdout)
        self.assertIn('windows_gpu=true', stdout)

    def test_an_unavailable_shallow_diff_base_selects_every_leg(self):
        # A root commit has neither the base commit nor a merge parent HEAD^2: fail open.
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp) / 'repo'
            repo.mkdir()
            git = lambda *a: subprocess.run(['git', *a], cwd=repo, check=True,
                                            capture_output=True, text=True)
            git('init', '-q', '--initial-branch', 'main')
            git('config', 'user.email', 'test@example.com')
            git('config', 'user.name', 'test')
            (repo / 'README.md').write_text('x\n', encoding='utf-8')
            git('add', '.')
            git('commit', '-q', '-m', 'root')  # a root commit: HEAD^1 does not exist
            output = Path(tmp) / 'github_output'
            env = {**os.environ, 'GITHUB_OUTPUT': str(output)}
            script = Path(__file__).with_name('ci-select-pr-legs.py')
            proc = subprocess.run([sys.executable, str(script), '0' * 40, 'pull_request', 'false'],
                                  cwd=repo, env=env, capture_output=True, text=True)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertIn('cannot diff against', proc.stdout)
            outputs = dict(line.partition('=')[::2]
                           for line in output.read_text(encoding='utf-8').splitlines())
            self.assertEqual(outputs, EVERY_LEG)

    def test_a_depth_2_merge_commit_falls_back_to_head_first_parent(self):
        gpu_select = legs._load_gpu_select()
        with tempfile.TemporaryDirectory() as tmp:
            origin = Path(tmp) / 'origin'
            origin.mkdir()
            git = lambda cwd, *a: subprocess.run(
                ['git', *a], cwd=cwd, check=True, capture_output=True, text=True).stdout.strip()
            git(origin, 'init', '-q', '--initial-branch', 'main')
            git(origin, 'config', 'user.email', 'test@example.com')
            git(origin, 'config', 'user.name', 'test')
            (origin / 'README.md').write_text('one\n', encoding='utf-8')
            git(origin, 'add', '.')
            git(origin, 'commit', '-q', '-m', 'c1')
            base_sha = git(origin, 'rev-parse', 'HEAD')
            git(origin, 'checkout', '-q', '-b', 'pr')
            (origin / 'README.md').write_text('pr\n', encoding='utf-8')
            git(origin, 'commit', '-am', 'pr-change', '-q')
            git(origin, 'checkout', '-q', 'main')
            (origin / 'OTHER.md').write_text('two\n', encoding='utf-8')
            git(origin, 'add', 'OTHER.md')
            git(origin, 'commit', '-q', '-m', 'c2')
            git(origin, 'merge', '--no-ff', '-q', '-m', 'merge pr', 'pr')
            shallow = Path(tmp) / 'shallow'
            git(Path(tmp), 'clone', '--no-local', '--depth', '2', '-q', origin.as_uri(), str(shallow))
            diff_base, changed = legs.resolve_diff_base(base_sha, gpu_select, cwd=shallow)
            self.assertEqual(diff_base, git(shallow, 'rev-parse', 'HEAD^1'))
            self.assertEqual(changed, ['README.md'])

    def test_a_failing_helper_prints_stderr_and_fails_open(self):
        with tempfile.TemporaryDirectory() as tmp:
            output = Path(tmp) / 'github_output'
            err = io.StringIO()
            failed = subprocess.CompletedProcess(['ci-windows-gpu-tests.py'], 1,
                                                 stdout='', stderr='boom: cargo metadata failed\n')
            with mock.patch.object(legs, 'resolve_diff_base', return_value=('HEAD^1', ['README.md'])), \
                 mock.patch.object(legs.subprocess, 'run', return_value=failed), \
                 redirect_stderr(err):
                rc, out, outputs = run_main(['', 'BASE', 'pull_request', 'false'],
                                            github_output=output)
            self.assertEqual(rc, 0)
            self.assertEqual(outputs, EVERY_LEG)
            self.assertIn('boom: cargo metadata failed', err.getvalue())
            self.assertIn('::warning::ci-windows-gpu-tests.py failed', out)

    def run_selected(self, changed, windows_gpu, linux_skip, windows_skip):
        helper = {'': windows_gpu, '--skip-linux': linux_skip, '--skip-neutral': windows_skip}
        with tempfile.TemporaryDirectory() as tmp, \
             mock.patch.object(legs, 'resolve_diff_base', return_value=('BASE', changed)), \
             mock.patch.object(legs, '_gpu_cli', side_effect=lambda flag, base: helper[flag]):
            return run_main(['', 'BASE', 'pull_request', 'false'],
                            github_output=Path(tmp) / 'github_output')

    def test_an_unrelated_pull_request_skips_web_windows_and_without_heif(self):
        rc, out, outputs = self.run_selected(['README.md'], 'false', 'photocraft-io photocraft-geom',
                                             'photocraft-geom')
        self.assertEqual(rc, 0)
        self.assertEqual(outputs, {'web': 'false', 'windows': 'false', 'windows_gpu': 'false',
                                   'windows_skip': 'photocraft-geom',
                                   'linux_skip': 'photocraft-io photocraft-geom',
                                   'without_heif': 'false'})
        self.assertIn('::notice::test (without heif) is skipped', out)
        self.assertIn('::notice::photocraft-gpu', out)

    def test_a_crate_source_pull_request_runs_web_and_without_heif(self):
        rc, out, outputs = self.run_selected(['crates/io/src/lib.rs'], 'true', '', '')
        self.assertEqual(rc, 0)
        self.assertEqual(outputs['web'], 'true')
        self.assertEqual(outputs['windows'], 'false')
        # The workflow compares this against the lower-case string 'false'.
        self.assertEqual(outputs['without_heif'], 'true')
        self.assertNotIn('::notice::', out)

    def test_wrong_argument_count_prints_usage(self):
        err = io.StringIO()
        with redirect_stderr(err):
            rc = legs.main(['x', 'only-base'])
        self.assertEqual(rc, 2)
        self.assertIn('Usage:', err.getvalue())


if __name__ == '__main__':
    unittest.main()
