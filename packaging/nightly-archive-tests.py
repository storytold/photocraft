#!/usr/bin/env python3
"""Synthetic app-owned archive/output tests; no native build or executable launch."""
import fnmatch
import gzip
import importlib.util
import os
import re
import runpy
import sys
from unittest import mock
from pathlib import Path
import subprocess
import tarfile
import tempfile
import unittest
import zipfile

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("photo_nightly_archive", HERE / "nightly-archive.py")
ARCHIVE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(ARCHIVE)


class ArchivePolicy(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.addCleanup(self.scratch.cleanup)
        self.root = Path(self.scratch.name).resolve()
        previous = Path.cwd()
        os.chdir(self.root)
        self.addCleanup(os.chdir, previous)
        self.stage = self.root / "stage"
        self.stage.mkdir()
        self.output = self.root / "nightly.tar.gz"
        self.required = {"photocraft", "photocraft-nightly.png", "README.md", "LICENSE-MIT", "LICENSE-APACHE", "NOTICE", "ATTRIBUTION.md"}
        for name in self.required:
            (self.stage / name).write_bytes(b"generated fixture: " + name.encode())
        (self.stage / "photocraft").chmod(0o755)

    def test_flat_regular_ustar_with_all_notices(self):
        (self.stage / "OFL-Font.txt").write_text("generated fixture license", encoding="utf-8")
        ARCHIVE.linux_archive(self.stage, self.output)
        with tarfile.open(self.output) as archive:
            self.assertEqual({m.name for m in archive}, self.required | {"OFL-Font.txt"})
            self.assertTrue(all(m.isfile() and not m.pax_headers for m in archive))
            self.assertEqual(archive.extractfile("photocraft").read(), (self.stage / "photocraft").read_bytes())
        with gzip.open(self.output, "rb") as stream:
            while (header := stream.read(512)) != bytes(512):
                self.assertEqual(len(header), 512)
                self.assertIn(header[156:157], {b"0", b"\0"})
                self.assertEqual(header[257:263], b"ustar\0")
                size = int(header[124:136].rstrip(b"\0 ").lstrip(b" ") or b"0", 8)
                stream.read(((size + 511) // 512) * 512)

    def test_each_required_member_is_required_before_output(self):
        for name in self.required:
            with self.subTest(name=name):
                content = (self.stage / name).read_bytes()
                (self.stage / name).unlink()
                with self.assertRaisesRegex(ValueError, "required"):
                    ARCHIVE.linux_archive(self.stage, self.output)
                self.assertFalse(self.output.exists())
                (self.stage / name).write_bytes(content)

    def test_unexpected_cli_portable_or_installer_member_refuses(self):
        for name in ["photocraft-cli", "portable.txt", "photocraft.desktop"]:
            with self.subTest(name=name):
                bad = self.stage / name
                bad.write_bytes(b"generated fixture")
                with self.assertRaisesRegex(ValueError, "unexpected"):
                    ARCHIVE.linux_archive(self.stage, self.output)
                self.assertFalse(self.output.exists())
                bad.unlink()

    def test_symlink_refuses_before_output(self):
        icon = self.stage / "photocraft-nightly.png"
        icon.unlink()
        icon.symlink_to(self.stage / "README.md")
        with self.assertRaisesRegex(ValueError, "regular file|symlinks or aliases"):
            ARCHIVE.linux_archive(self.stage, self.output)
        self.assertFalse(self.output.exists())

    def test_directory_refuses_before_output(self):
        icon = self.stage / "photocraft-nightly.png"
        icon.unlink()
        icon.mkdir()
        with self.assertRaisesRegex(ValueError, "regular file"):
            ARCHIVE.linux_archive(self.stage, self.output)
        self.assertFalse(self.output.exists())

    def test_long_notice_refuses_before_output(self):
        (self.stage / ("OFL-" + "x" * 100 + ".txt")).write_bytes(b"fixture")
        with self.assertRaisesRegex(ValueError, "short regular"):
            ARCHIVE.linux_archive(self.stage, self.output)
        self.assertFalse(self.output.exists())

    def test_case_colliding_notices_refuse_before_output(self):
        for name in ["OFL-Font.txt", "OFL-font.txt"]:
            (self.stage / name).write_bytes(b"fixture")
        with self.assertRaisesRegex(ValueError, "case-colliding"):
            ARCHIVE.linux_archive(self.stage, self.output)
        self.assertFalse(self.output.exists())

    def test_cli_dispatches_only_the_supported_archive_kind(self):
        helper = HERE / "nightly-archive.py"
        with mock.patch.object(sys, "argv", [str(helper), "linux", str(self.stage), str(self.output)]):
            runpy.run_path(str(helper), run_name="__main__")
        with tarfile.open(self.output) as archive:
            self.assertEqual({member.name for member in archive}, self.required)
        refused = self.root / "refused.tar.gz"
        for args in ([str(helper)], [str(helper), "unknown", str(self.stage), str(refused)]):
            with self.subTest(args=args), mock.patch.object(sys, "argv", args):
                with self.assertRaises(SystemExit):
                    runpy.run_path(str(helper), run_name="__main__")
                self.assertFalse(refused.exists())

    def test_existing_archive_is_unchanged(self):
        self.output.write_bytes(b"owned earlier artifact")
        with self.assertRaises(FileExistsError):
            ARCHIVE.linux_archive(self.stage, self.output)
        self.assertEqual(self.output.read_bytes(), b"owned earlier artifact")


    def test_archive_output_outside_build_root_refuses(self):
        with tempfile.TemporaryDirectory() as external:
            output = Path(external) / "nightly.tar.gz"
            with self.assertRaises(ValueError):
                ARCHIVE.linux_archive(self.stage, output)
            self.assertFalse(output.exists())

    def test_archive_stage_outside_build_root_refuses(self):
        with tempfile.TemporaryDirectory() as external:
            stage = Path(external)
            for name in self.required:
                (stage / name).write_bytes(b"generated external fixture")
            with self.assertRaises(ValueError):
                ARCHIVE.linux_archive(stage, self.output)
            self.assertFalse(self.output.exists())

    def test_archive_stage_alias_refuses(self):
        alias = self.root / "stage-alias"
        alias.symlink_to(self.stage, target_is_directory=True)
        with self.assertRaises(ValueError):
            ARCHIVE.linux_archive(alias, self.output)
        self.assertFalse(self.output.exists())

    def test_archive_output_parent_alias_refuses(self):
        with tempfile.TemporaryDirectory() as external:
            alias = self.root / "output-alias"
            alias.symlink_to(external, target_is_directory=True)
            with self.assertRaises(ValueError):
                ARCHIVE.linux_archive(self.stage, alias / "nightly.tar.gz")
            self.assertFalse((Path(external) / "nightly.tar.gz").exists())

    def test_archive_parent_traversal_refuses(self):
        with tempfile.TemporaryDirectory(dir=self.root.parent) as external:
            output = Path("..") / Path(external).name / "nightly.tar.gz"
            with self.assertRaises(ValueError):
                ARCHIVE.linux_archive(self.stage, output)
            self.assertFalse((Path(external) / "nightly.tar.gz").exists())

    def test_nonflat_member_name_refuses(self):
        stage_root = os.path.realpath(self.stage)
        with open(self.stage / "README.md", "rb") as incoming:
            for bad in ("../escape", "/absolute", "nested/name", "x/../README.md", "", ".", ".."):
                with self.subTest(name=bad), self.assertRaises(ValueError):
                    ARCHIVE.member_info(stage_root, bad, incoming)

    def test_member_header_matches_what_gettarinfo_records(self):
        stage_root = os.path.realpath(self.stage)
        for name in sorted(self.required):
            with self.subTest(name=name), open(self.stage / name, "rb") as incoming:
                ours = ARCHIVE.member_info(stage_root, name, incoming)
                with tarfile.open(fileobj=__import__("io").BytesIO(), mode="w") as reference:
                    theirs = reference.gettarinfo(fileobj=incoming, arcname=name)
                self.assertEqual(ours.get_info(), theirs.get_info())

    def test_member_read_budget_refuses_before_output(self):
        (self.stage / "OFL-Large.txt").write_bytes(b"x" * 65)
        with mock.patch.object(ARCHIVE, "MAX_MEMBER_BYTES", 64, create=True):
            with self.assertRaises(ValueError):
                ARCHIVE.linux_archive(self.stage, self.output)
        self.assertFalse(self.output.exists())


    def test_member_growth_is_rechecked_before_copy_and_output_is_cleaned(self):
        growing = self.stage / "OFL-Growing.txt"
        growing.write_bytes(b"x" * 32)
        original = ARCHIVE.member_info

        def grow_before_stat(stage_root, name, incoming):
            if name == growing.name:
                growing.write_bytes(b"x" * 65)
            return original(stage_root, name, incoming)

        with mock.patch.object(ARCHIVE, "MAX_MEMBER_BYTES", 64), \
                mock.patch.object(ARCHIVE, "member_info", grow_before_stat):
            with self.assertRaises(ValueError):
                ARCHIVE.linux_archive(self.stage, self.output)
        self.assertFalse(self.output.exists())


class ExclusiveOutput(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.addCleanup(self.scratch.cleanup)
        self.root = Path(self.scratch.name)
        self.source = self.root / "input archive"
        self.output = self.root / "final archive"
        self.source.write_bytes(b"generated archive fixture" * 1024)

    def publish(self):
        return subprocess.run(["bash", "-c", 'set -euo pipefail; source "$1"; nightly_publish_archive "$2" "$3"', "test", str(HERE / "nightly-common.sh"), str(self.source), str(self.output)], capture_output=True, text=True, timeout=15)

    def test_success_copies_exact_bytes(self):
        result = self.publish()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.output.read_bytes(), self.source.read_bytes())

    def test_existing_output_is_never_replaced(self):
        self.output.write_bytes(b"existing artifact")
        self.assertNotEqual(self.publish().returncode, 0)
        self.assertEqual(self.output.read_bytes(), b"existing artifact")

    def test_missing_source_does_not_leave_a_fake_empty_artifact(self):
        self.source.unlink()
        self.assertNotEqual(self.publish().returncode, 0)
        self.assertFalse(self.output.exists())


class WebPackage(unittest.TestCase):
    """packaging/web/package.sh --skip-build on a synthetic Trunk output (issue #17118)."""

    SNIPPET = "snippets/eframe-0123456789abcdef/inline0.js"

    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.addCleanup(self.scratch.cleanup)
        self.root = Path(self.scratch.name).resolve()
        (self.root / "packaging/web").mkdir(parents=True)
        (self.root / "packaging/env.sh").write_bytes((HERE / "env.sh").read_bytes())
        for name in ("package.sh", "_headers", ".htaccess", "README.md"):
            (self.root / "packaging/web" / name).write_bytes((HERE / "web" / name).read_bytes())
        (self.root / "Cargo.toml").write_text('[workspace.package]\nversion = "9.9.9"\n', encoding="utf-8")
        app, boot = self.root / "dist/web", self.root / "dist/web-boot"
        app.mkdir(parents=True)
        boot.mkdir(parents=True)
        stem = "photocraft-web-00112233"
        (app / "index.html").write_text(f'<link rel="modulepreload" href="./{stem}.js">', encoding="utf-8")
        (app / f"{stem}_bg.wasm").write_bytes(b"\0asm generated fixture")
        # What wasm-bindgen writes: the glue imports its JS snippets relative to itself.
        (app / f"{stem}.js").write_text(
            f"import {{ egui_text_agent_activate }} from './{self.SNIPPET}';\n"
            f'import * as import1 from "./{self.SNIPPET}"\n', encoding="utf-8")
        (app / self.SNIPPET).parent.mkdir(parents=True)
        (app / self.SNIPPET).write_text("export function egui_text_agent_activate() {}\n", encoding="utf-8")
        (boot / "index.html").write_text('<script type="module" src="./boot.js"></script>', encoding="utf-8")
        (boot / "boot.js").write_text("import init from './app/photocraft-web.js';\n", encoding="utf-8")
        self.app = app
        self.zip = self.root / "out/photocraft-web-9.9.9.zip"

    def package(self):
        env = {k: v for k, v in os.environ.items() if k not in {"CRAFT_FONTS_DIR", "PHOTOCRAFT_WEB_FONTS_DIR", "PHOTOCRAFT_VERSION"}}
        env.update(CARGO_TARGET_DIR=str(self.root / "target"), DIST=str(self.root / "out"))
        return subprocess.run(["bash", str(self.root / "packaging/web/package.sh"), "--skip-build"],
                              capture_output=True, text=True, timeout=60, env=env, cwd=self.root)

    def test_snippets_ship_next_to_the_glue_that_imports_them(self):
        result = self.package()
        self.assertEqual(result.returncode, 0, result.stderr)
        with zipfile.ZipFile(self.zip) as archive:
            names = set(archive.namelist())
            self.assertIn("photocraft-web-9.9.9/app/photocraft-web.js", names)
            self.assertIn(f"photocraft-web-9.9.9/app/{self.SNIPPET}", names)
            self.assertEqual(archive.read(f"photocraft-web-9.9.9/app/{self.SNIPPET}"), (self.app / self.SNIPPET).read_bytes())

    def test_a_relative_import_missing_from_the_site_fails_the_package(self):
        (self.app / self.SNIPPET).unlink()
        result = self.package()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(f"app/photocraft-web.js imports ./{self.SNIPPET}, which is not in the site", result.stderr)
        self.assertFalse(self.zip.exists())


class WebHostingCacheRules(unittest.TestCase):
    """wasm-bindgen snippet directories hash crate+version, not contents, so no host config may mark them immutable."""

    SNIPPET_PATHS = (
        "/snippets/eframe-0123456789abcdef/inline0.js",
        "/app/snippets/eframe-0123456789abcdef/inline0.js",
    )
    HASHED_ASSET = "/photocraft-web-boot-0123456789abcdef.js"

    def test_cloudflare_headers_revalidate_both_snippet_trees(self):
        rules = []
        current = None
        for raw in (HERE / "web/_headers").read_text(encoding="utf-8").splitlines():
            line = raw.strip()
            if not line or line.startswith("#"):
                continue
            if not raw[0].isspace():
                current = (line, [])
                rules.append(current)
            elif current is not None:
                current[1].append(line)

        def cache_control_for(path):
            values = []
            for pattern, headers in rules:
                if fnmatch.fnmatch(path, pattern):
                    for header in headers:
                        if header == "! Cache-Control":
                            values.clear()
                        elif header.startswith("Cache-Control:"):
                            values.append(header.split(":", 1)[1].strip())
            return values

        for path in self.SNIPPET_PATHS:
            self.assertEqual(cache_control_for(path), ["no-cache"], path)
        self.assertEqual(cache_control_for(self.HASHED_ASSET), ["public, max-age=31536000, immutable"])

    def test_htaccess_revalidates_both_snippet_trees(self):
        text = (HERE / "web/.htaccess").read_text(encoding="utf-8")
        files_matches = re.findall(
            r'<FilesMatch\s+"([^"]+)">(.*?)</FilesMatch>', text, flags=re.DOTALL
        )
        if_matches = re.findall(
            r'<If\s+"%\{REQUEST_URI\}\s+=~\s+m#([^#]+)#">(.*?)</If>', text, flags=re.DOTALL
        )

        def cache_control_for(uri):
            basename = uri.rsplit("/", 1)[-1]
            value = None
            for pattern, body in files_matches:
                if re.search(pattern, basename):
                    m = re.search(r'Header\s+set\s+Cache-Control\s+"([^"]+)"', body)
                    if m:
                        value = m.group(1)
            for pattern, body in if_matches:
                if re.search(pattern, uri):
                    m = re.search(r'Header\s+set\s+Cache-Control\s+"([^"]+)"', body)
                    if m:
                        value = m.group(1)
            return value

        for prefix in ("", "/photocraft"):
            for path in self.SNIPPET_PATHS:
                self.assertEqual(cache_control_for(prefix + path), "no-cache", prefix + path)
            self.assertEqual(
                cache_control_for(prefix + self.HASHED_ASSET),
                "public, max-age=31536000, immutable",
            )

    def test_docker_nginx_revalidates_snippets_before_js_immutable(self):
        text = (HERE / "web/nginx.conf").read_text(encoding="utf-8")
        locations = []
        for match in re.finditer(r"location\s+(=|\^~|~\*|~)?\s*(\S+)\s*\{", text):
            mod = match.group(1) or ""
            pat = match.group(2)
            depth, i = 1, match.end()
            while i < len(text) and depth > 0:
                if text[i] == "{":
                    depth += 1
                elif text[i] == "}":
                    depth -= 1
                i += 1
            locations.append((mod, pat, text[match.end() : i - 1]))
        self.assertTrue(locations)

        def cache_control_for(uri):
            best_prefix = None
            for mod, pat, body in locations:
                if mod == "=" and uri == pat:
                    m = re.search(r'add_header\s+Cache-Control\s+"?([^";]+)"?', body)
                    return m.group(1).split(" always")[0].strip() if m else None
                if mod in ("", "^~") and uri.startswith(pat):
                    if best_prefix is None or len(pat) > len(best_prefix[1]):
                        best_prefix = (mod, pat, body)
            if best_prefix and best_prefix[0] == "^~":
                m = re.search(r'add_header\s+Cache-Control\s+"?([^";]+)"?', best_prefix[2])
                return m.group(1).split(" always")[0].strip() if m else None
            for mod, pat, body in locations:
                if mod in ("~", "~*"):
                    flags = re.IGNORECASE if mod == "~*" else 0
                    if re.search(pat, uri, flags=flags):
                        m = re.search(r'add_header\s+Cache-Control\s+"?([^";]+)"?', body)
                        return m.group(1).split(" always")[0].strip() if m else None
            if best_prefix:
                m = re.search(r'add_header\s+Cache-Control\s+"?([^";]+)"?', best_prefix[2])
                return m.group(1).split(" always")[0].strip() if m else None
            return None

        for path in self.SNIPPET_PATHS:
            self.assertEqual(cache_control_for(path), "no-cache", path)
        self.assertEqual(cache_control_for("/photocraft-web-0123456789abcdef.js"), "public, max-age=31536000, immutable")
        self.assertEqual(cache_control_for("/photocraft-web-0123456789abcdef_bg.wasm"), "public, max-age=31536000, immutable")

    def test_readme_nginx_example_revalidates_both_snippet_trees(self):
        readme = (HERE / "web/README.md").read_text(encoding="utf-8")
        blocks = re.findall(r"```nginx\n(.*?)```", readme, flags=re.DOTALL)
        example = next(b for b in blocks if "Cache-Control" in b)
        regex_locations = re.findall(
            r'location\s+~\*\s+(\S+)\s*\{\s*add_header\s+Cache-Control\s+"([^"]+)";\s*\}',
            example,
        )
        self.assertTrue(regex_locations)

        def cache_control_for(uri):
            for pat, value in regex_locations:
                if re.search(pat, uri, flags=re.IGNORECASE):
                    return value
            return None

        for path in self.SNIPPET_PATHS:
            self.assertEqual(cache_control_for("/photocraft" + path), "no-cache", path)
        self.assertEqual(
            cache_control_for("/photocraft" + self.HASHED_ASSET),
            "public, max-age=31536000, immutable",
        )
        self.assertEqual(
            cache_control_for("/photocraft/app/photocraft-web-0123456789abcdef.part-aa"),
            "public, max-age=31536000, immutable",
        )


if __name__ == "__main__":
    unittest.main()
