"""TRIAL for C4 of photocraft#15711 - not for merge.

Breaks a restored rust-cache workspace entry down by kind of file and writes one file list per kind
(absolute paths, hard links counted once) so the caller can measure each kind compressed.
"""
import collections
import os
import stat
import sys
from pathlib import Path

target = Path(sys.argv[1]).resolve()
lists = Path(sys.argv[2])
lists.mkdir(parents=True, exist_ok=True)

WORKSPACE_PREFIXES = ('photocraft', 'xtask')


def unit_parts(rel):
    """(profile path, package, hash, rest) for a path inside <profile>/build/<pkg>/<hash>/..."""
    parts = rel.parts
    for i, part in enumerate(parts):
        if part == 'build' and i + 2 < len(parts) and len(parts[i + 2]) == 16:
            return '/'.join(parts[:i]), parts[i + 1], parts[i + 2], parts[i + 3:]
    return None


def kind(path, rel, st):
    name = path.name
    parts = rel.parts
    if 'incremental' in parts:
        return 'incremental'
    unit = unit_parts(rel)
    if unit is None:
        return 'outside-units:' + (parts[0] if len(parts) > 1 else '(root)')
    _, package, _, rest = unit
    ws = 'ws' if package.startswith(WORKSPACE_PREFIXES) else 'ext'
    sub = rest[0] if rest else ''
    if sub == 'fingerprint':
        return 'fingerprint'
    if sub == 'run':
        return f'{ws}:build-script-run'
    if name.endswith('.d'):
        return 'dep-info .d'
    for ext in ('.rlib', '.rmeta', '.so', '.a', '.o', '.rcgu.o', '.dwo', '.dwp'):
        if name.endswith(ext):
            return f'{ws}:{ext}'
    if name.startswith(('build_script_', 'build-script-')) and st.st_mode & stat.S_IXUSR:
        return f'{ws}:build-script exe'
    if st.st_mode & stat.S_IXUSR and '.' not in name.split('-')[-1]:
        return f'{ws}:executable'
    if sub == 'out' and len(rest) > 2:
        # A build script's OUT_DIR holds generated sources and native objects below out/.
        return f'{ws}:out-dir files'
    return f'{ws}:other ' + (Path(name).suffix or '(none)')


bytes_by = collections.Counter()
count_by = collections.Counter()
unit_bytes = collections.Counter()
seen = set()
files_by = collections.defaultdict(list)
for root, dirs, names in os.walk(target):
    for name in names:
        path = Path(root, name)
        try:
            st = path.lstat()
        except OSError:
            continue
        rel = path.relative_to(target)
        k = kind(path, rel, st)
        files_by[k].append(str(path))
        ident = (st.st_dev, st.st_ino)
        if ident in seen:
            count_by['(hard link to a counted file)'] += 1
            continue
        seen.add(ident)
        bytes_by[k] += st.st_size
        count_by[k] += 1
        unit = unit_parts(rel)
        if unit:
            unit_bytes[(unit[0], unit[1], unit[2])] += st.st_size

total = sum(bytes_by.values())
print(f'total {total / 1e9:.2f} GB in {sum(count_by.values())} files')
print(f'{"kind":40} {"GB":>8} {"share":>6} {"files":>8}')
for k, amount in bytes_by.most_common():
    print(f'{k:40} {amount / 1e9:8.3f} {100 * amount / total:5.1f}% {count_by[k]:8}')
print(f'hard links to counted files: {count_by["(hard link to a counted file)"]}')
print()
print('largest units:')
for (profile, package, unit), amount in unit_bytes.most_common(40):
    print(f'  {amount / 1e9:7.3f} GB  {profile}/build/{package}/{unit}')
print()
by_package = collections.Counter()
units_per_package = collections.Counter()
for (profile, package, unit), amount in unit_bytes.items():
    by_package[package] += amount
    units_per_package[package] += 1
print('packages with more than 2 units:')
for package, n in sorted(units_per_package.items(), key=lambda item: -item[1]):
    if n > 2:
        print(f'  {n:3} units {by_package[package] / 1e9:7.3f} GB  {package}')
for k, paths in files_by.items():
    safe = ''.join(c if c.isalnum() else '_' for c in k)
    (lists / f'{safe}.txt').write_text('\n'.join(paths) + '\n', encoding='utf-8')
