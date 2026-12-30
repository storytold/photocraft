import hashlib
import tempfile
import unittest
from pathlib import Path

from drive_backup import parse_checksums, verify_release_assets


class DriveBackupTests(unittest.TestCase):
    def test_checksum_parser_accepts_sha256sum_format(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "SHA256SUMS.txt"
            path.write_text("a" * 64 + "  photocraft-1.0.0-windows-x64.msi\n", encoding="utf-8")
            self.assertEqual(parse_checksums(path), {"photocraft-1.0.0-windows-x64.msi": "a" * 64})

    def test_checksum_parser_rejects_paths_duplicates_and_bad_digests(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "SHA256SUMS.txt"
            for content in (
                "a" * 64 + "  ../outside.msi\n",
                "a" * 64 + "  ..\\outside.msi\n",
                "a" * 64 + "  same.msi\n" + "b" * 64 + "  same.msi\n",
                "not-a-checksum  file.msi\n",
            ):
                path.write_text(content, encoding="utf-8")
                with self.assertRaises(ValueError):
                    parse_checksums(path)

    def test_release_assets_must_match_the_checksum_file(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            asset = directory / "app.msi"
            asset.write_bytes(b"installer")
            digest = hashlib.sha256(b"installer").hexdigest()
            (directory / "SHA256SUMS.txt").write_text(f"{digest}  app.msi\n", encoding="utf-8")
            self.assertEqual([item.name for item in verify_release_assets(directory)], ["SHA256SUMS.txt", "app.msi"])
            asset.write_bytes(b"modified")
            with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
                verify_release_assets(directory)


if __name__ == "__main__":
    unittest.main()
