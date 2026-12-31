"""Check the PhotoCraft CLI shipped inside an original v0.25.0 package."""

import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys


def artifact_digest(path):
    digest = hashlib.sha256()
    with path.open("rb") as src:
        for block in iter(lambda: src.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def run_probe(host, expected_version, fixture_path, package, work):
    source = json.loads(fixture_path.read_text())
    artifact = next(item for item in source["artifacts"] if item["file"] == package.name)
    if artifact_digest(package) != artifact["sha256"]:
        raise ValueError("The staged package does not match the original published bytes.")

    if host == "macos":
        bundle = Path(os.environ["CRAFT_REGRESSION_BUNDLE"])
        command = [bundle / "Contents/MacOS/photocraft-cli", "--version"]
    else:
        subprocess.run([package, "--appimage-extract"], cwd=work, stdout=subprocess.DEVNULL,
                       check=True, timeout=110)
        command = [work / "squashfs-root/AppRun", "--cli", "--version"]
    version = subprocess.run(command, cwd=work, capture_output=True, text=True,
                             timeout=20, check=True).stdout.strip()
    print(f"Origin {source['release']} ({source['revision']}); bundled CLI reports {version}", flush=True)
    match = re.fullmatch(r"photocraft-cli (\S+)(?: .*)?", version)
    actual = match[1] if match else version
    if actual != expected_version:
        return "failed", f"Expected packaged PhotoCraft version {expected_version}; got {actual}."
    return "passed", f"Bundled PhotoCraft CLI reported {actual} from the verified {host} package."


def main():
    host, expected_version, fixture, package, work = sys.argv[1:]
    try:
        status, message = run_probe(host, expected_version, Path(fixture), Path(package), Path(work))
    except (KeyError, OSError, StopIteration, ValueError, subprocess.SubprocessError) as error:
        status, message = "failed", f"Package could not be checked: {error}"
        if isinstance(error, subprocess.CalledProcessError) and error.stderr:
            message += f" {error.stderr.strip()}"
    result = Path(os.environ["CRAFT_REGRESSION_RESULT"])
    result.write_text(json.dumps({"version": 1, "status": status, "message": message}) + "\n", encoding="utf-8")
    print(message, flush=True)
    return int(status != "passed")


if __name__ == "__main__":
    sys.exit(main())
