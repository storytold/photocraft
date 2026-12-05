"""Promote only the exact PhotoCraft 0.24.0 signed Flatpak images, never rebuild."""
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile

REPO = "storytold/photocraft"
REGISTRY = f"ghcr.io/{REPO}"
VERSION = "0.24.0"
RUN = "47528703633"
SOURCE = "f5957d6ba1d83a3e340bc9696df325e22876cf2d"
ORIGINAL = {
    "x86_64": "sha256:2f3c5c19f988bbc78e910e1904eb1b537bd3092a54dc2a0e12513710923ec8c9",
    "aarch64": "sha256:b6e98ea0be894bbd2c9a35acbed1a6aa2cbc87294f9f9cc1010efad4bdbda93c",
}
ARCH = {"x86_64": "amd64", "aarch64": "arm64"}
EXPECTED = {
    "x86_64": "sha256:30ec0f133b19708a5ea45831c970180dd7342e69d4db86fe36e227d7480b6329",
    "aarch64": "sha256:b1f5aebb19e1c92603d20691b16abca4b3d4f85f104f4866cf8bdc586fe3bc6f",
}
ARTIFACT_ID = {"x86_64": 15938786849, "aarch64": 15937864387}
STAGED = Path("frozen-oci")
BLOB = re.compile(r"blobs/sha256/[0-9a-f]{64}")
PREVIOUS_KEY_DIGEST = "sha256:8e6925a173d6a7134118da099948de4d9eeec7c1c0770998aec33c9d3f484740"


def digest(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def command(*args, **kwargs):
    return subprocess.run(args, check=True, stdout=subprocess.PIPE, **kwargs).stdout


def api(endpoint):
    return json.loads(command("gh", "api", f"repos/{REPO}/{endpoint}"))


def asset(release, name):
    assets = [x for x in release["assets"] if x["name"] == name and x["state"] == "uploaded"]
    require(len(assets) == 1, f"Expected exactly one uploaded {name}")
    ident = str(assets[0]["id"])
    require(ident.isdecimal(), "Invalid release asset ID")
    return command("gh", "api", "-H", "Accept: application/octet-stream", f"repos/{REPO}/releases/assets/{ident}")


def unpack_layout(archive, dest, root):
    """Extract only the standard OCI files and regular digest-addressed blobs."""
    dest.mkdir()
    seen = set()
    total = 0
    with tarfile.open(archive, mode="r:") as tar:
        for member in tar:
            path = PurePosixPath(member.name)
            require(path.parts and path.parts[0] == root and ".." not in path.parts,
                    "Unexpected OCI archive root/path")
            relative = PurePosixPath(*path.parts[1:]).as_posix()
            require(relative not in seen, "Duplicate OCI member")
            seen.add(relative)
            require(len(seen) <= 4096, "Too many OCI archive members")
            if member.isdir():
                require(relative in {".", "blobs", "blobs/sha256"}, "Unexpected OCI directory")
                continue
            blob = BLOB.fullmatch(relative)
            require(member.isfile() and (relative in {"oci-layout", "index.json"} or blob),
                    "Unexpected OCI file type or path")
            require(member.size <= (4 * 1024**3 if blob else 1024**2), "Oversized OCI member")
            total += member.size
            require(total <= 8 * 1024**3, "Oversized OCI layout")
            target = dest / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            with tar.extractfile(member) as source, target.open("xb") as output:
                shutil.copyfileobj(source, output)
            if blob:
                with target.open("rb") as stream:
                    require(hashlib.file_digest(stream, "sha256").hexdigest() == target.name,
                            "OCI blob differs from its address")
    require({"oci-layout", "index.json"}.issubset(seen), "OCI layout has no index/header")


def verify_image(layout, signature_payload, arch):
    ref = f"oci:{layout}"
    raw = command("skopeo", "inspect", "--raw", ref)
    signed = json.loads(signature_payload)["critical"]
    require(signed["type"] == "atomic container signature"
            and signed["identity"]["docker-reference"] == REGISTRY
            and signed["image"]["docker-manifest-digest"] == digest(raw),
            f"{arch}: signature identity or digest mismatch")
    config = json.loads(command("skopeo", "inspect", "--config", ref))
    require(config.get("architecture") == ARCH[arch] and config.get("os") == "linux",
            f"{arch}: incorrect image platform")
    return ref, digest(raw)


def remote_digest(ref, auth):
    args = ("skopeo", "inspect", "--raw", "--authfile", str(auth), f"docker://{REGISTRY}:{ref}")
    result = subprocess.run(args, capture_output=True)
    if result.returncode:
        # Never mistake an auth, TLS, or network error for an available tag.
        if b"manifest unknown" in result.stderr.lower():
            return None
        raise RuntimeError(f"Unable to read registry tag {ref}")
    return digest(result.stdout)


def promote(images, auth, publish):
    version_tags = {a: f"{VERSION}-{a}" for a in images}
    for arch, (_, want) in images.items():
        require(remote_digest(version_tags[arch], auth) in (None, want),
                f"{arch}: version tag already contains a different image")
        require(remote_digest(f"stable-{arch}", auth) in (ORIGINAL[arch], want),
                f"{arch}: stable changed since the approved release baseline")
    if not publish:
        return
    for stable in (False, True):
        for arch, (source, want) in images.items():
            tag = f"stable-{arch}" if stable else version_tags[arch]
            before = remote_digest(tag, auth)
            if before != want:
                require(before == (ORIGINAL[arch] if stable else None),
                        f"{arch}: {tag} changed during promotion")
                command("skopeo", "copy", "--preserve-digests", "--authfile", str(auth),
                        source, f"docker://{REGISTRY}:{tag}")
            require(remote_digest(tag, auth) == want, f"{arch}: read-back digest mismatch")


def require_context():
    require(os.environ.get("GITHUB_REPOSITORY") == REPO
            and os.environ.get("GITHUB_REF") == "refs/heads/release"
            and os.environ.get("GITHUB_EVENT_NAME") == "workflow_dispatch"
            and os.environ.get("GITHUB_ACTOR") == "FredApps"
            and os.environ.get("GITHUB_TRIGGERING_ACTOR") == "FredApps"
            and os.environ.get("GITHUB_WORKFLOW_REF")
            == f"{REPO}/.github/workflows/release.yml@refs/heads/release",
            "Promotion is restricted to the approved protected release caller")
    ident = os.environ.get("DRAFT_ID", "")
    require(ident == "470496413", "Expected the reviewed signed draft ID")
    return ident


def stage():
    require_context()
    original = api(f"actions/runs/{RUN}")
    require(original["head_sha"] == SOURCE and original["head_branch"] == "release"
            and original["path"] == ".github/workflows/release.yml"
            and original["event"] == "push" and original["conclusion"] == "success",
            "Expected the successful frozen release build")
    STAGED.mkdir(exist_ok=False)
    for arch in ARCH:
        label = f"staged-flatpak-oci-{arch}"
        row = api(f"actions/artifacts/{ARTIFACT_ID[arch]}")
        producer = row["workflow_run"]
        require(row["name"] == label and not row["expired"]
                and str(producer["id"]) == RUN and producer["head_sha"] == SOURCE,
                f"{arch}: expected the exact frozen producer artifact")
        incoming = STAGED / label
        command("gh", "run", "download", RUN, "-R", REPO, "-n", label, "-D", str(incoming))
        base = f"photocraft-{VERSION}-linux-{arch}"
        require((incoming / f"{base}.oci-layout.tar").is_file(), f"{arch}: staged layout missing")


def main():
    ident = require_context()
    draft = api(f"releases/{ident}")
    require(draft["tag_name"] == f"v{VERSION}" and draft["draft"] and not draft["prerelease"]
            and draft["target_commitish"] == SOURCE, "Expected the exact signed stable draft")
    previous = api("releases/tags/v0.23.1")
    key = asset(previous, "release-signing-key.asc")
    require(digest(key) == PREVIOUS_KEY_DIGEST, "Previous stable signing key pin changed")
    publish = os.environ.get("PUBLISH") == "true"
    with tempfile.TemporaryDirectory() as work:
        work = Path(work)
        homedir = work / "gpg"
        homedir.mkdir(mode=0o700)
        gpg = ("gpg", "--no-options", "--homedir", str(homedir), "--batch", "--no-autostart",
               "--no-auto-key-retrieve")
        keyring = homedir / "stable.gpg"
        keyring.write_bytes(command(*gpg, "--dearmor", input=key))
        gpg += ("--no-default-keyring", "--keyring", str(keyring))
        images = {}
        for arch in ARCH:
            base = f"photocraft-{VERSION}-linux-{arch}"
            label = f"staged-flatpak-oci-{arch}"
            incoming = STAGED / label
            unpack_layout(incoming / f"{base}.oci-layout.tar", work / arch, f"{base}-oci")
            sig = work / f"{arch}.sig"
            sig.write_bytes(asset(draft, f"{base}.oci.sig"))
            verified = subprocess.run((*gpg, "--status-fd", "2", "--decrypt", str(sig)),
                                      check=True, capture_output=True)
            require(any(line.startswith(b"[GNUPG:] VALIDSIG ")
                        for line in verified.stderr.splitlines()), "No valid signature from stable key")
            signed = verified.stdout
            images[arch] = verify_image(work / arch, signed, arch)
            require(images[arch][1] == EXPECTED[arch], f"{arch}: manifest differs from approved digest")
            print(f"{arch}: verified {images[arch][1]}")
        auth = work / "registry-auth.json"
        if publish:
            command("skopeo", "login", "--authfile", str(auth), "--username",
                    os.environ["GITHUB_ACTOR"], "--password-stdin", "ghcr.io",
                    input=os.environ["GH_TOKEN"].encode())
        else:
            auth.write_text('{"auths":{}}', encoding="utf-8")
        promote(images, auth, publish)


if __name__ == "__main__":
    if sys.argv[1:] == ["--stage-only"]:
        stage()
    elif not sys.argv[1:]:
        main()
    else:
        raise SystemExit("Usage: promote-024-oci.py [--stage-only]")
