import importlib.util
import io
import os
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path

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
        self.assertTrue(legs.select_legs(['crates/heif/src/lib.rs'], linux_skip=[])['without_heif'])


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
        # A pull request whose checkout has neither HEAD^1 nor the base commit: fail open.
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

    def test_wrong_argument_count_prints_usage(self):
        err = io.StringIO()
        with redirect_stderr(err):
            rc = legs.main(['x', 'only-base'])
        self.assertEqual(rc, 2)
        self.assertIn('Usage:', err.getvalue())


if __name__ == '__main__':
    unittest.main()
