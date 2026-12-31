#!/usr/bin/env bash
# Exercise web packaging, Linux staging and both Flatpak manifests without building Rust or an AppImage.
# Needs the normal Linux packaging tools, zip, Python 3 and PyYAML (packaging-lint installs them).
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
python3 - "$ROOT" <<'PY'
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import sys
import tempfile
import zipfile

import yaml

root = Path(sys.argv[1])
docs = ("mcp.md", "control-protocol.md")


def run(command, cwd, env):
    result = subprocess.run(command, cwd=cwd, env=env, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    if result.returncode:
        raise AssertionError(f"{command!r} failed ({result.returncode}):\n{result.stdout}")


def assert_docs(directory):
    for name in docs:
        path = directory / name
        assert path.is_file(), f"missing packaged document: {path}"
        assert path.read_bytes() == (root / "docs" / name).read_bytes(), f"changed packaged document: {path}"


with tempfile.TemporaryDirectory(prefix="photocraft-package-docs-") as temporary:
    temp = Path(temporary)
    fixture = temp / "source with spaces"
    fixture.mkdir()
    # Keep the real scripts, metadata, icons and document bytes. Only replace the binary
    # build and AppImage download/tool boundary; no real tool or runtime is downloaded.
    for name in ("packaging", "assets/app-icon/hicolor", "assets/app-icon/photocraft-nightly.png", "docs/mcp.md", "docs/control-protocol.md", "Cargo.toml", "README.md", "LICENSE", "LICENSE-MIT", "LICENSE-APACHE", "COPYRIGHT", "NOTICE", "ATTRIBUTION.md"):
        source, destination = root / name, fixture / name
        if not source.exists():
            continue
        destination.parent.mkdir(parents=True, exist_ok=True)
        if source.is_dir():
            shutil.copytree(source, destination)
        else:
            shutil.copy2(source, destination)

    binary = "#!/usr/bin/env bash\nprintf 'PhotoCraft packaging fixture\\n'\n"
    target = fixture / "target"
    for name in ("photocraft", "photocraft-cli"):
        path = target / "release" / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(binary)
        path.chmod(0o755)
    (fixture / "packaging/linux/verified-download.sh").write_text('''
download_verified() {
  if [ "${4:-false}" = true ]; then
    cat >"$2" <<'TOOL'
#!/usr/bin/env bash
set -euo pipefail
# Stand in for appimagetool's output, leaving the real AppDir for assertions below.
touch "${@: -1}"
TOOL
    chmod 755 "$2"
  else
    printf 'fixture runtime\\n' >"$2"
  fi
}
verify_appimagetool_override() { return 1; }
''')
    env = os.environ.copy()
    for key in ("CROSS_TARGET", "CROSS_COMPILE", "EMULATOR", "APPIMAGETOOL", "CRAFT_FONTS_DIR"):
        env.pop(key, None)
    env.update(CARGO_TARGET_DIR=str(target), DIST=str(temp / "dist"), CROSS_ARCH="x86_64", PHOTOCRAFT_BUILD_DATE="2026-01-01")
    # #15664: the last field is a font in short rows and a licence in long rows.
    for path in ("web/index.html", "web/app_bg.wasm", "web/app.js", "web-boot/index.html"):
        output = fixture / "dist" / path
        output.parent.mkdir(parents=True, exist_ok=True)
        output.touch()
    fonts = fixture / "fonts"
    fonts.mkdir()
    for name in ("short.ttf", "long.ttf", "license.txt"):
        (fonts / name).write_text(name)
    rows = ("Short | Regular | fonts/short.ttf", "Long | Regular | fonts/long.ttf | OFL | Example | fonts/license.txt")
    for ending in ("\n", "\r\n"):
        (fonts / "manifest.txt").write_bytes((ending.join(rows) + ending).encode())
        run(["bash", "packaging/web/package.sh", "--skip-build"], fixture, dict(env, PHOTOCRAFT_WEB_FONTS_DIR=str(fixture)))
        archive, = (temp / "dist").glob("photocraft-web-*.zip")
        with zipfile.ZipFile(archive) as site:
            for path in fonts.iterdir():
                assert site.read(f"{archive.stem}/fonts/{path.name}") == path.read_bytes(), path
    print("PASS: web package includes served fonts and licences with LF and CRLF (#15664)")

    package = ["bash", "packaging/linux/package.sh", "--skip-build", "--formats"]
    run([*package, "tar appimage"], fixture, env)
    assert_docs(target / "linux-package/root/usr/share/doc/photocraft")
    assert_docs(target / "linux-package/PhotoCraft.AppDir/usr/share/doc/photocraft")
    archives = list((temp / "dist").glob("*.tar.gz"))
    assert len(archives) == 1, f"expected one tarball, found {archives}"
    unpacked = temp / "unpacked"
    unpacked.mkdir()
    run(["tar", "-xzf", str(archives[0]), "-C", str(unpacked)], fixture, env)
    bundle = next(unpacked.iterdir())
    assert_docs(bundle / "share/doc/photocraft")
    assert (bundle / "bin/photocraft-cli").read_text() == binary
    print("PASS: FHS stage, tarball and AppDir retain both protocol documents")

    # Exercise the launcher actually installed by Nightly staging. Give the CLI a distinct
    # response so forwarding --cli to the GUI cannot satisfy this test.
    (target / "release/photocraft-cli").write_text('#!/bin/sh\nprintf "%s:%s\\n" "$PHOTOCRAFT_CONFIG_DIR" "$1"\n')
    env.pop("PHOTOCRAFT_CONFIG_DIR", None)
    env["XDG_DATA_HOME"] = str(temp / "nightly settings")
    run([*package, "appimage"], fixture, dict(env, PHOTOCRAFT_BUILD_CHANNEL="nightly-v1"))
    launcher = target / "linux-package/PhotoCraft.AppDir/AppRun"
    sibling = launcher.parent / "usr/bin/photocraft"
    assert sibling.is_symlink() and sibling.resolve() == launcher.resolve(), sibling
    assert sibling.with_name("photocraft-nightly-bin").read_text() == binary
    result = subprocess.run([str(launcher), "--cli", "--version"], env=env, text=True, capture_output=True, check=True)
    assert result.stdout.strip() == f'{env["XDG_DATA_HOME"]}/photocraft-nightly:--version', result
    assert not result.stderr, result.stderr
    print("PASS: nightly AppImage routes --cli through the isolated settings path")

    # The source manifest must request both packages; a missing -p photocraft-cli leaves
    # no CLI for its real install command to copy. Do not seed its build with staged bins.
    shutil.rmtree(target)
    tools = temp / "tools"
    tools.mkdir()
    cargo = tools / "cargo"
    cargo.write_text('''#!/usr/bin/env python3
from pathlib import Path
import sys
args = sys.argv[1:]
for index, arg in enumerate(args[:-1]):
    if arg == "-p":
        path = Path("target/release") / args[index + 1]
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("#!/usr/bin/env bash\\nprintf 'PhotoCraft packaging fixture\\\\n'\\n")
        path.chmod(0o755)
''')
    cargo.chmod(0o755)
    env["PATH"] = str(tools) + os.pathsep + env["PATH"]
    for suffix, directory in ((".yml", fixture), (".bundle.yml", bundle)):
        manifest = yaml.safe_load((root / f"packaging/linux/flatpak/ai.storyteller.photocraft{suffix}").read_text())
        app = temp / ("flatpak-source" if suffix == ".yml" else "flatpak-bundle")
        # Other modules, such as cups-client, build their own sources; only photocraft is checked here.
        module = next(m for m in manifest["modules"] if isinstance(m, dict) and m.get("name") == "photocraft")
        for command in module["build-commands"]:
            # Redirect only the sandbox output root, preserving the manifest's commands.
            command = command.replace("/app/", shlex.quote(str(app)) + "/")
            run(["bash", "-euo", "pipefail", "-c", command], directory, env)
        cli = app / "bin/photocraft-cli"
        assert cli.is_file() and os.access(cli, os.X_OK), f"missing executable CLI in {suffix}"
        assert cli.read_text() == binary, f"changed CLI bytes in {suffix}"
        assert_docs(app / "share/doc/photocraft")
        print(f"PASS: Flatpak {suffix} build commands install the CLI and both protocol documents")

    # Nightly mode (PHOTOCRAFT_BUILD_CHANNEL=nightly-v1) must namespace AppImage desktop/icon IDs
    # to ai.storyteller.photocraft.nightly-v1 (matching LaunchIdentity::NightlyV1) and route launches
    # through the --launch-profile nightly-v1 bootstrap while preserving protocol documents.
    nightly_dist = temp / "dist-nightly"
    arg_dump_binary = (
        "#!/usr/bin/env bash\n"
        "printf '%s\\n' \"$@\"\n"
    )
    for name in ("photocraft", "photocraft-cli"):
        path = target / "release" / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(arg_dump_binary if name == "photocraft" else binary)
        path.chmod(0o755)
    nightly_env = {
        **env,
        "DIST": str(nightly_dist),
        "PHOTOCRAFT_BUILD_CHANNEL": "nightly-v1",
        "PHOTOCRAFT_VERSION": "0.24.0-nightly.20260101.1.1.gaaaaaaaaaaaa",
    }
    run(["bash", "packaging/linux/package.sh", "--skip-build", "--formats", "tar appimage"], fixture, nightly_env)
    nightly_appdir = target / "linux-package/PhotoCraft.AppDir"
    assert (nightly_appdir / "ai.storyteller.photocraft.nightly-v1.desktop").is_file()
    assert not (nightly_appdir / "ai.storyteller.photocraft.desktop").exists()
    assert "StartupWMClass=ai.storyteller.photocraft.nightly-v1\n" in (nightly_appdir / "ai.storyteller.photocraft.nightly-v1.desktop").read_text()
    launch_out = subprocess.run(
        [str(nightly_appdir / "AppRun"), "sample.psd"],
        env={**nightly_env, "HOME": str(temp), "XDG_DATA_HOME": str(temp / "xdg-data"), "PHOTOCRAFT_NO_DESKTOP_INTEGRATION": "1"},
        text=True, capture_output=True, check=True,
    ).stdout.splitlines()
    assert launch_out == ["--launch-profile", "nightly-v1", "--profile-root", str(temp / "xdg-data/photocraft-nightly"), "--", "sample.psd"], launch_out
    assert_docs(nightly_appdir / "usr/share/doc/photocraft")
    print("PASS: Nightly package.sh namespaces AppImage to ai.storyteller.photocraft.nightly-v1 and bootstraps nightly-v1 profile")
    # Inspect the real native package staging without invoking the packager.
    nfpm = tools / "nfpm"
    nfpm.write_text("#!/bin/sh\nexit 0\n")
    nfpm.chmod(0o755)
    run(["bash", "packaging/linux/package.sh", "--skip-build", "--formats", "deb"], fixture, nightly_env)
    native = target / "linux-package/nfpm-root/usr"
    desktop = native / "share/applications/ai.storyteller.photocraft.nightly-v1.desktop"
    entry = desktop.read_text().splitlines()
    assert "Exec=photocraft-nightly %F" in entry, entry
    assert "TryExec=photocraft-nightly" in entry, entry
    assert "StartupWMClass=ai.storyteller.photocraft.nightly-v1" in entry, entry
    assert not (native / "share/applications/ai.storyteller.photocraft.desktop").exists()
    assert (native / "bin/photocraft-nightly").is_file()
    print("PASS: Nightly native package desktop launches the isolated nightly executable")
PY
