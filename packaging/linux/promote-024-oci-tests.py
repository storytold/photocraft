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


if __name__ == "__main__":
    unittest.main()
