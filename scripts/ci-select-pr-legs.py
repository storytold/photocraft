"""Which CI legs a pull request runs (.github/workflows/ci.yml's `select platforms` job).

Usage:
    ci-select-pr-legs.py BASE EVENT FULL

Writes `key=value` lines to `$GITHUB_OUTPUT` (or stdout when unset): `windows`, `windows_gpu`,
`windows_skip`, `linux_skip`, `without_heif` and `web`.

An event other than `pull_request`, or the `full-ci` label, selects every leg. Otherwise the legs
follow the files changed between `base` and HEAD:

- `web` (the browser release build with its 24 MiB size gate) runs when the web app, its packaging,
  embedded assets, any crate's sources or manifests, a build script, or a workspace pin changes.
  An ordinary source or asset edit can move the optimized bundle across the size limit, so these
  changes keep pre-merge coverage of the gate. `gate / lint` also checks `wasm32-unknown-unknown`,
  but only for the browser-reachable crates (layers 0-5, `ui-egui` and the standalone crates,
  excluding `automation`, `testkit` and `oil-round-proof`), so the selection does not rely on it.
  `main` and `full-ci` always run the full size gate.
- `windows` follows the paths the Windows legs are built from (the same rule as before, in this
  file's regexes).
- `windows_gpu`, `windows_skip` and `linux_skip` come from ci-windows-gpu-tests.py.
- `without_heif` runs unless the pull request changes nothing photocraft-io depends on (main runs
  it anyway).

When `base` is absent from a shallow checkout (`fetch-depth: 2`), a merge commit falls back to
diffing against `HEAD^1`. When neither `base` nor a merge parent is available, or if the
downstream helper fails, every leg runs: a wrongly skipped leg hides a break until merge, while a
redundant one only costs minutes.
"""

import importlib.util
import os
import re
import subprocess
import sys
from pathlib import Path

# The browser release build (wasm-release + wasm-opt + 24 MiB size gate): the web app and its
# packaging, embedded fonts, icons and dictionaries, crate sources and manifests, build scripts
# and the workspace pins.
WEB = re.compile(r'^(apps/photocraft-web(-boot)?/|packaging/web/|packaging/env\.sh$'
                 r'|assets/(fonts/[^/]+\.ttf|icons/[^/]+\.svg|dict/[^/]+\.txt\.gz)$'
                 r'|assets/app-icon/hicolor/128x128/apps/ai\.storyteller\.photocraft\.png$'
                 r'|crates/[^/]+/(src/|Cargo\.toml$|build\.rs$)'
                 r'|Cargo\.(toml|lock)$|\.cargo/|craft-i18n\.rev$|rust-toolchain(\.toml)?$'
                 r'|\.github/workflows/ci\.yml$)')
# The paths the Windows legs are built from: the apps, the crates with platform-specific code,
# the shared build inputs, and the shard wiring.
WINDOWS = re.compile(r'^(apps/|crates/(ui-egui|text|gpu|tablet|heif|format)/|Cargo\.lock$'
                     r'|craft-i18n\.rev$|(.*/)?build\.rs$|\.cargo/config\.toml$|\.config/nextest\.toml$'
                     r'|\.config/ci-test-times\.tsv$|xtask/|scripts/ci-test-shard\.sh$'
                     r'|\.github/workflows/(ci|windows-xwin-gate)\.yml$)')

IO = 'photocraft-io'


def _load_gpu_select():
    spec = importlib.util.spec_from_file_location(
        'gpu_select', Path(__file__).with_name('ci-windows-gpu-tests.py'))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def select_legs(changed, linux_skip):
    """The `web`, `windows` and `without_heif` outputs for the changed files and Linux skips."""
    return {
        'web': any(WEB.match(f) for f in changed),
        'windows': any(WINDOWS.match(f) for f in changed),
        'without_heif': IO not in linux_skip,
    }


def all_legs():
    """Every leg selected, for a non-PR event, `full-ci`, or an unreadable diff base."""
    return {'web': 'true', 'windows': 'true', 'windows_gpu': 'true',
            'windows_skip': '', 'linux_skip': '', 'without_heif': 'true'}


def emit(outputs):
    """Write `key=value` lines to `$GITHUB_OUTPUT`, or stdout when it is unset."""
    lines = ''.join(f'{k}={v}\n' for k, v in outputs.items())
    out_path = os.environ.get('GITHUB_OUTPUT')
    if out_path:
        with open(out_path, 'a', encoding='utf-8') as out:
            out.write(lines)
    else:
        sys.stdout.write(lines)


def resolve_diff_base(base, gpu_select, cwd=None):
    """Return `(diff_base, changed_files)` from `base`, falling back to `HEAD^1` on merge commits.

    `diff_base` is the commit ID Git resolved, so the helper's argument list never carries the
    command-line text."""
    try:
        commit = gpu_select.commit_id(base, cwd=cwd)
        return commit, gpu_select.changed_files(commit, cwd=cwd)
    except (subprocess.CalledProcessError, ValueError):
        pass
    is_merge = subprocess.run(
        ['git', 'rev-parse', '--verify', '-q', 'HEAD^2'],
        cwd=cwd, check=False, capture_output=True, text=True,
    )
    if is_merge.returncode == 0:
        try:
            commit = gpu_select.commit_id('HEAD^1', cwd=cwd)
            return commit, gpu_select.changed_files(commit, cwd=cwd)
        except (subprocess.CalledProcessError, ValueError):
            pass
    return None, None


def _gpu_cli(flag, base):
    if base.startswith('-'):
        raise ValueError(f"diff base {base!r} looks like an option")
    cmd = [sys.executable, str(Path(__file__).with_name('ci-windows-gpu-tests.py'))]
    if flag:
        cmd.append(flag)
    cmd.append(base)
    proc = subprocess.run(cmd, check=False, capture_output=True, text=True)
    if proc.returncode != 0:
        err = proc.stderr or proc.stdout
        if err:
            sys.stderr.write(err)
            if not err.endswith('\n'):
                sys.stderr.write('\n')
        raise subprocess.CalledProcessError(proc.returncode, cmd, output=proc.stdout, stderr=proc.stderr)
    return proc.stdout.strip()


def main(argv):
    if len(argv) != 4:
        print(__doc__, file=sys.stderr)
        return 2
    base, event, full = argv[1], argv[2], argv[3]
    if event != 'pull_request' or full == 'true':
        emit(all_legs())
        return 0
    gpu_select = _load_gpu_select()
    diff_base, changed = resolve_diff_base(base, gpu_select)
    if diff_base is None:
        print(f"::notice::cannot diff against {base} (shallow checkout without it or merge parent); "
              f"running every job (main runs them all anyway)")
        emit(all_legs())
        return 0
    try:
        windows_gpu = _gpu_cli('', diff_base)
        linux_skip = _gpu_cli('--skip-linux', diff_base).split()
        windows_skip = _gpu_cli('--skip-neutral', diff_base)
    except (subprocess.CalledProcessError, OSError, ValueError) as exc:
        print(f"::warning::ci-windows-gpu-tests.py failed ({exc}); failing open to every job")
        emit(all_legs())
        return 0
    legs = select_legs(changed, linux_skip)
    outputs = {'windows': str(legs['windows']).lower(),
               'windows_gpu': windows_gpu,
               'windows_skip': windows_skip,
               'linux_skip': ' '.join(linux_skip),
               'without_heif': str(legs['without_heif']).lower(),
               'web': str(legs['web']).lower()}
    if windows_gpu == 'false':
        print("::notice::photocraft-gpu's tests are skipped on Windows: this pull request changes "
              "nothing they are built from (the Linux gate still runs them).")
    if linux_skip:
        print(f"::notice::Tests of packages the pull request does not reach are skipped on Linux "
              f"(main runs them all): {' '.join(linux_skip)}")
    if not legs['without_heif']:
        print("::notice::test (without heif) is skipped: this pull request changes nothing "
              "photocraft-io depends on (main runs it).")
    if windows_skip:
        print(f"::notice::Tests of platform-neutral packages the pull request does not reach are "
              f"skipped on Windows (the Linux gate still runs them): {windows_skip}")
    emit(outputs)
    return 0


if __name__ == '__main__':
    raise SystemExit(main(sys.argv))
