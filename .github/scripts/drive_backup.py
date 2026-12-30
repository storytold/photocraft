"""Back up one published Photo Solver GitHub release to a shared Drive folder."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
from pathlib import Path
from typing import Any

DRIVE_SCOPE = "https://www.googleapis.com/auth/drive"
FOLDER_MIME = "application/vnd.google-apps.folder"


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def parse_checksums(path: Path) -> dict[str, str]:
    checksums: dict[str, str] = {}
    for line_number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), start=1):
        if not line.strip():
            continue
        match = re.fullmatch(r"([0-9a-fA-F]{64})\s+[* ]?(.+)", line)
        if match is None:
            raise ValueError(f"invalid SHA256SUMS.txt line {line_number}")
        name = match.group(2).strip()
        if not name or "/" in name or "\\" in name or Path(name).name != name or name in checksums:
            raise ValueError(f"invalid or repeated checksum filename on line {line_number}")
        checksums[name] = match.group(1).lower()
    if not checksums:
        raise ValueError("SHA256SUMS.txt contains no checksums")
    return checksums


def verify_release_assets(directory: Path) -> list[Path]:
    checksum_path = directory / "SHA256SUMS.txt"
    if not checksum_path.is_file():
        raise ValueError("GitHub release did not include SHA256SUMS.txt")
    expected = parse_checksums(checksum_path)
    assets = sorted(path for path in directory.iterdir() if path.is_file())
    for path in assets:
        if path.name == checksum_path.name:
            continue
        digest = expected.get(path.name)
        if digest is None:
            raise ValueError(f"no SHA-256 entry for release asset {path.name}")
        if sha256_file(path) != digest:
            raise ValueError(f"SHA-256 mismatch for release asset {path.name}")
    extra = set(expected) - {path.name for path in assets}
    if extra:
        raise ValueError(f"release assets are missing checksum entries: {', '.join(sorted(extra))}")
    return assets


def escape_query(value: str) -> str:
    return value.replace("\\", "\\\\").replace("'", "\\'")


def list_children(drive: Any, parent_id: str) -> list[dict[str, Any]]:
    files: list[dict[str, Any]] = []
    page_token = None
    while True:
        response = drive.files().list(
            q=f"'{escape_query(parent_id)}' in parents and trashed = false",
            pageSize=1000,
            pageToken=page_token,
            fields="nextPageToken,files(id,name,mimeType,size,appProperties,webViewLink)",
            supportsAllDrives=True,
            includeItemsFromAllDrives=True,
        ).execute(num_retries=3)
        files.extend(response.get("files", []))
        page_token = response.get("nextPageToken")
        if not page_token:
            return files


def ensure_folder(drive: Any, parent_id: str, name: str) -> str:
    for item in list_children(drive, parent_id):
        if item["name"] == name:
            if item["mimeType"] == FOLDER_MIME:
                return item["id"]
            raise ValueError(f"Drive already has a non-folder item named {name}")
    result = drive.files().create(
        body={"name": name, "mimeType": FOLDER_MIME, "parents": [parent_id]},
        fields="id",
        supportsAllDrives=True,
    ).execute(num_retries=3)
    return result["id"]


def verified_download(drive: Any, file_id: str, expected_sha256: str, destination: Path) -> None:
    from googleapiclient.http import MediaIoBaseDownload

    request = drive.files().get_media(fileId=file_id, supportsAllDrives=True)
    with destination.open("wb") as stream:
        downloader = MediaIoBaseDownload(stream, request, chunksize=8 * 1024 * 1024)
        done = False
        while not done:
            _, done = downloader.next_chunk(num_retries=3)
    if sha256_file(destination) != expected_sha256:
        destination.unlink(missing_ok=True)
        raise ValueError(f"Drive read-back SHA-256 mismatch for {destination.name}")


def upload_verified(drive: Any, parent_id: str, path: Path, name: str, tag: str, temp_dir: Path) -> dict[str, Any]:
    from googleapiclient.http import MediaFileUpload

    digest = sha256_file(path)
    result = drive.files().create(
        body={
            "name": name,
            "parents": [parent_id],
            "appProperties": {"photocraftManaged": "true", "photocraftReleaseTag": tag},
        },
        media_body=MediaFileUpload(str(path), resumable=True, chunksize=8 * 1024 * 1024),
        fields="id,name,size,webViewLink,appProperties",
        supportsAllDrives=True,
    ).execute(num_retries=3)
    readback = temp_dir / f"drive-verify-{result['id']}"
    try:
        verified_download(drive, result["id"], digest, readback)
    finally:
        readback.unlink(missing_ok=True)
    result["sha256"] = digest
    return result


def upload_immutable(drive: Any, parent_id: str, path: Path, temp_dir: Path) -> dict[str, Any]:
    digest = sha256_file(path)
    existing = [item for item in list_children(drive, parent_id) if item["name"] == path.name]
    if existing:
        if len(existing) != 1:
            raise ValueError(f"Drive archive contains duplicate {path.name}; refusing to overwrite")
        if existing[0]["mimeType"] == FOLDER_MIME:
            raise ValueError(f"Drive archive has a folder where {path.name} should be")
        readback = temp_dir / f"drive-existing-{existing[0]['id']}"
        try:
            verified_download(drive, existing[0]["id"], digest, readback)
        except ValueError as error:
            raise ValueError(f"version archive already contains different {path.name}") from error
        finally:
            readback.unlink(missing_ok=True)
        return existing[0]
    return upload_verified(drive, parent_id, path, path.name, "", temp_dir)


def run(root_id: str, tag: str, release_url: str, event_path: Path, download_dir: Path) -> None:
    if not re.fullmatch(r"v?[0-9A-Za-z.+-]+", tag) or tag in {".", ".."}:
        raise ValueError("release tag contains unsupported characters")
    if not root_id:
        raise ValueError("Google Drive root folder ID is empty")
    assets = verify_release_assets(download_dir)
    event = json.loads(event_path.read_text(encoding="utf-8"))
    release_url = release_url or event.get("url", "")
    if not release_url:
        raise ValueError("GitHub release URL is missing from release metadata")
    notes_path = download_dir / "Release_Notes.txt"
    notes_path.write_text(event.get("body") or event.get("release", {}).get("body") or "No release notes were provided.\n", encoding="utf-8")
    oauth_credentials_json = os.environ.get("GOOGLE_DRIVE_OAUTH_CREDENTIALS_JSON", "")
    if not oauth_credentials_json:
        raise ValueError("GOOGLE_DRIVE_OAUTH_CREDENTIALS_JSON secret is not configured")
    from google.oauth2.credentials import Credentials as UserCredentials
    from googleapiclient.discovery import build

    credential_info = json.loads(oauth_credentials_json)
    if credential_info.get("type") != "authorized_user":
        raise ValueError("Drive OAuth secret must be authorized-user credentials, not a service-account key")
    credentials = UserCredentials.from_authorized_user_info(credential_info, scopes=[DRIVE_SCOPE])
    drive = build("drive", "v3", credentials=credentials, cache_discovery=False)
    distribution = ensure_folder(drive, root_id, "Application Distribution")
    latest_folder = ensure_folder(drive, distribution, "Latest Release")
    previous_root = ensure_folder(drive, distribution, "Previous Versions")
    packages_root = ensure_folder(drive, distribution, "Update Packages")
    docs_root = ensure_folder(drive, distribution, "Documentation")
    version_folder = ensure_folder(drive, previous_root, tag)
    package_folder = ensure_folder(drive, packages_root, tag)
    docs_folder = ensure_folder(drive, docs_root, tag)
    temp_dir = download_dir

    archive_results = [upload_immutable(drive, version_folder, path, temp_dir) for path in assets]
    package_assets = [path for path in assets if path.suffix.lower() in {".msi", ".zip", ".exe"}]
    for path in package_assets:
        upload_immutable(drive, package_folder, path, temp_dir)
    docs_assets = [download_dir / "SHA256SUMS.txt", notes_path]
    for path in docs_assets:
        upload_immutable(drive, docs_folder, path, temp_dir)

    latest_assets = assets + [notes_path]
    old_latest = [item for item in list_children(drive, latest_folder) if item.get("appProperties", {}).get("photocraftManaged") == "true"]
    latest_results = [upload_verified(drive, latest_folder, path, path.name, tag, temp_dir) for path in latest_assets]
    msi_links = [
        f"{item['name']}: {item.get('webViewLink') or 'https://drive.google.com/file/d/' + item['id'] + '/view'}"
        for item in latest_results
        if item["name"].lower().endswith(".msi")
    ]
    manifest = download_dir / "Latest_Release.txt"
    manifest.write_text(
        f"Photo Solver release {tag}\n{release_url}\n\n" + "\n".join(msi_links) + "\n",
        encoding="utf-8",
    )
    latest_results.append(upload_verified(drive, latest_folder, manifest, manifest.name, tag, temp_dir))
    for item in old_latest:
        drive.files().delete(fileId=item["id"], supportsAllDrives=True).execute(num_retries=3)
    print(f"Verified and archived {len(archive_results)} release assets for {tag}.")
    print(f"Drive version folder: {version_folder}")
    for link in msi_links:
        print(link)


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--root-folder-id", required=True)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--release-url", required=True)
    parser.add_argument("--event", type=Path, required=True)
    parser.add_argument("--download-dir", type=Path, required=True)
    args = parser.parse_args()
    run(args.root_folder_id, args.tag, args.release_url, args.event, args.download_dir)


if __name__ == "__main__":
    main()
