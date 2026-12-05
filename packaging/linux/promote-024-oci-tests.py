import importlib.util
import io
import json
from pathlib import Path
import subprocess
import tarfile
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("promotion", Path(__file__).with_name("promote-024-oci.py"))
promotion = importlib.util.module_from_spec(spec)
spec.loader.exec_module(promotion)


def signature(data, ref=promotion.REGISTRY):
    return json.dumps({"critical": {
        "type": "atomic container signature",
        "identity": {"docker-reference": ref},
        "image": {"docker-manifest-digest": promotion.digest(data)},
    }}).encode()


class PromotionTests(unittest.TestCase):
    def test_promotion_rejects_other_draft_ids_and_nonrelease_callers(self):
        env = {
            "GITHUB_REPOSITORY": promotion.REPO,
            "GITHUB_REF": "refs/heads/release",
            "GITHUB_EVENT_NAME": "workflow_dispatch",
            "GITHUB_ACTOR": "FredApps",
            "GITHUB_TRIGGERING_ACTOR": "FredApps",
            "GITHUB_WORKFLOW_REF": promotion.REPO + "/.github/workflows/release.yml@refs/heads/release",
            "DRAFT_ID": "470496413",
        }
        with patch.dict(promotion.os.environ, env, clear=True):
            self.assertEqual(promotion.require_context(), "470496413")
            for key in env:
                with self.subTest(key=key), patch.dict(promotion.os.environ, {key: "unexpected"}):
                    with self.assertRaises(ValueError):
                        promotion.require_context()

    def test_staging_rejects_wrong_producer_before_artifact_downloads(self):
        with patch.object(promotion, "require_context"), \
             patch.object(promotion, "api", return_value={"head_sha": "wrong"}), \
             patch.object(promotion, "command") as command:
            with self.assertRaisesRegex(ValueError, "successful frozen release build"):
                promotion.stage()
            command.assert_not_called()

    def test_signed_digest_and_platform_must_match_exact_bytes(self):
        raw = b'{"schemaVersion":2}'
        config = b'{"architecture":"amd64","os":"linux"}'
        with patch.object(promotion, "command", side_effect=[raw, config]):
            self.assertEqual(promotion.verify_image("layout", signature(raw), "x86_64")[1],
                             promotion.digest(raw))
        with patch.object(promotion, "command", return_value=raw):
            with self.assertRaisesRegex(ValueError, "signature identity or digest"):
                promotion.verify_image("layout", signature(raw + b"\n"), "x86_64")
        with patch.object(promotion, "command", side_effect=[raw, config]):
            with self.assertRaisesRegex(ValueError, "incorrect image platform"):
                promotion.verify_image("layout", signature(raw), "aarch64")

    def test_archive_rejects_non_addressed_content(self):
        with tempfile.TemporaryDirectory() as work:
            work = Path(work)
            data = b"wrong blob bytes"
            with tarfile.open(work / "layout.tar", "w") as tar:
                info = tarfile.TarInfo("layout/blobs/sha256/" + "f" * 64)
                info.size = len(data)
                tar.addfile(info, io.BytesIO(data))
            with self.assertRaisesRegex(ValueError, "differs from its address"):
                promotion.unpack_layout(work / "layout.tar", work / "out", "layout")

    def test_wrong_version_tag_aborts_before_any_copy(self):
        images = {"x86_64": ("oci:one", "sha256:new"), "aarch64": ("oci:two", "sha256:newer")}
        with patch.object(promotion, "remote_digest", return_value="sha256:unrelated"):
            with patch.object(promotion, "command") as copy:
                with self.assertRaisesRegex(ValueError, "different image"):
                    promotion.promote(images, "auth", True)
                copy.assert_not_called()

    def test_copies_both_version_tags_before_stable_and_keeps_digests(self):
        images = {"x86_64": ("oci:one", "sha256:new"), "aarch64": ("oci:two", "sha256:newer")}
        tags = {f"stable-{arch}": value for arch, value in promotion.ORIGINAL.items()}
        copied = []

        def copy(*args):
            self.assertIn("--preserve-digests", args)
            tag = args[-1].rsplit(":", 1)[1]
            copied.append(tag)
            arch = tag.split("-", 1)[1]
            tags[tag] = images[arch][1]

        with patch.object(promotion, "remote_digest", side_effect=lambda tag, auth: tags.get(tag)):
            with patch.object(promotion, "command", side_effect=copy):
                promotion.promote(images, "auth", False)
                self.assertEqual(copied, [])
                promotion.promote(images, "auth", True)
                self.assertEqual(copied, ["0.24.0-x86_64", "0.24.0-aarch64", "stable-x86_64", "stable-aarch64"])
                promotion.promote(images, "auth", True)
                self.assertEqual(len(copied), 4)

    def test_registry_transport_error_does_not_count_as_absent_tag(self):
        result = subprocess.CompletedProcess([], 1, b"", b"unauthorized")
        with patch.object(promotion.subprocess, "run", return_value=result):
            with self.assertRaises(RuntimeError):
                promotion.remote_digest("stable-aarch64", "auth")



    def test_stage_relays_both_artifacts_from_the_approved_run(self):
        producer = {"id": int(promotion.RUN), "head_sha": promotion.SOURCE}
        expected_ids = [
            f"actions/artifacts/{promotion.ARTIFACT_ID[arch]}" for arch in promotion.ARCH
        ]

        def lookup(endpoint):
            if endpoint == f"actions/runs/{promotion.RUN}":
                return dict(producer, head_branch="release", path=".github/workflows/release.yml",
                            event="push", conclusion="success")
            arch = next(a for a in promotion.ARCH if endpoint.endswith(str(promotion.ARTIFACT_ID[a])))
            return {"name": f"staged-flatpak-oci-{arch}", "expired": False, "workflow_run": producer}

        def fetch(*args):
            arch = args[-3].removeprefix("staged-flatpak-oci-")
            self.assertEqual(args[:7], ("gh", "run", "download", promotion.RUN, "-R", promotion.REPO, "-n"))
            dest = Path(args[-1])
            dest.mkdir()
            (dest / f"photocraft-{promotion.VERSION}-linux-{arch}.oci-layout.tar").touch()

        with tempfile.TemporaryDirectory() as work, patch.object(promotion, "STAGED", Path(work) / "stage"):
            with patch.object(promotion, "require_context"), patch.object(promotion, "api", side_effect=lookup) as api, \
                 patch.object(promotion, "command", side_effect=fetch) as download:
                promotion.stage()
                self.assertEqual([c.args[0] for c in api.call_args_list], [f"actions/runs/{promotion.RUN}", *expected_ids])
                self.assertEqual(download.call_count, 2)

    def test_get_uploaded_asset_uses_exact_id_and_rejects_ambiguity(self):
        row = {"id": 123, "name": "signature", "state": "uploaded"}
        release = {"assets": [row, dict(row, id=456, state="new")]}
        with patch.object(promotion, "command", return_value=b"signature") as command:
            self.assertEqual(promotion.asset(release, "signature"), b"signature")
            self.assertTrue(command.call_args.args[-1].endswith("/releases/assets/123"))
            release["assets"].append(dict(row, id=789))
            with self.assertRaisesRegex(ValueError, "exactly one"):
                promotion.asset(release, "signature")

    def test_unpack_accepts_valid_layout_with_verified_blob(self):
        blob = b"fixture"
        filename = promotion.digest(blob).removeprefix("sha256:")
        with tempfile.TemporaryDirectory() as work:
            work = Path(work)
            archive = work / "layout.tar"
            with tarfile.open(archive, "w") as tar:
                directory = tarfile.TarInfo("layout/blobs")
                directory.type = tarfile.DIRTYPE
                tar.addfile(directory)
                for name, data in {"oci-layout": b"{}", "index.json": b"{}", f"blobs/sha256/{filename}": blob}.items():
                    member = tarfile.TarInfo(f"layout/{name}")
                    member.size = len(data)
                    tar.addfile(member, io.BytesIO(data))
            promotion.unpack_layout(archive, work / "out", "layout")
            self.assertEqual((work / "out" / "blobs" / "sha256" / filename).read_bytes(), blob)

    def test_main_checks_both_signatures_before_registry_and_logs_in_only_to_publish(self):
        draft = {"tag_name": "v0.24.0", "draft": True, "prerelease": False,
                 "target_commitish": promotion.SOURCE}
        key = b"fixture stable key"
        images = {a: (f"oci:{a}", d) for a, d in promotion.EXPECTED.items()}
        for publish in (False, True):
            with self.subTest(publish=publish), patch.dict(promotion.os.environ, {
                "PUBLISH": str(publish).lower(), "GITHUB_ACTOR": "FredApps", "GH_TOKEN": "test-token"
            }, clear=True):
                with patch.object(promotion, "require_context", return_value="470496413"), \
                     patch.object(promotion, "api", side_effect=[draft, {}]) as api, \
                     patch.object(promotion, "asset", side_effect=[key, b"sig1", b"sig2"]) as asset, \
                     patch.object(promotion, "PREVIOUS_KEY_DIGEST", promotion.digest(key)), \
                     patch.object(promotion, "unpack_layout") as unpack, \
                     patch.object(promotion, "command", return_value=b"keyring") as command, \
                     patch.object(promotion.subprocess, "run", return_value=subprocess.CompletedProcess(
                         [], 0, b"verified payload", b"[GNUPG:] VALIDSIG fixture"
                     )) as gpg, patch.object(promotion, "verify_image", side_effect=images.values()), \
                     patch.object(promotion, "promote") as registry:
                    promotion.main()
                    self.assertEqual([c.args[0] for c in api.call_args_list],
                                     ["releases/470496413", "releases/tags/v0.23.1"])
                    self.assertEqual(gpg.call_count, 2)
                    self.assertEqual(unpack.call_count, 2)
                    self.assertEqual(asset.call_count, 3)
                    self.assertEqual(registry.call_args.args[0], images)
                    self.assertIs(registry.call_args.args[2], publish)
                    self.assertEqual(sum(c.args[:2] == ("skopeo", "login") for c in command.call_args_list),
                                     int(publish))

    def test_main_rejects_wrong_draft_before_reading_signatures(self):
        wrong = {"tag_name": "v0.24.0", "draft": False, "prerelease": False,
                 "target_commitish": promotion.SOURCE}
        with patch.object(promotion, "require_context"), patch.object(promotion, "api", return_value=wrong), \
             patch.object(promotion, "asset") as asset:
            with self.assertRaisesRegex(ValueError, "exact signed stable draft"):
                promotion.main()
            asset.assert_not_called()

if __name__ == "__main__":
    unittest.main()
