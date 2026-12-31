"""Record the draft and prove the pilot's expected gate result."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

REPO = "storytold/photocraft"
TAGS = {"v0.25.0-pr572-qa.20261231", "v0.25.0-pr572-empty.20261231"}
CASE = os.environ["PILOT_CASE"]
TAG = os.environ["PILOT_TAG"]


def read_api(endpoint):
    reply = subprocess.check_output(
        ["gh", "api", "--paginate", "--slurp", f"repos/{REPO}/{endpoint}"], text=True, timeout=110,
    )
    return [row for page in json.loads(reply) for row in page]


def draft():
    matches = [release for release in read_api("releases?per_page=100") if release.get("tag_name") == TAG]
    if len(matches) > 1:
        raise RuntimeError("The pilot tag identifies more than one release.")
    refs = read_api(f"git/matching-refs/tags/{TAG}")
    if any(item["ref"] == f"refs/tags/{TAG}" for item in refs):
        raise RuntimeError("The pilot tag already exists as a Git ref.")
    if not matches:
        return None
    result = matches[0]
    if not result["draft"] or result["published_at"] is not None:
        raise RuntimeError("The pilot release is not an unpublished draft.")
    keys = ("id", "html_url", "draft", "published_at", "target_commitish", "tag_name", "created_at", "name")
    fields = ("id", "name", "digest", "size", "updated_at")
    return {**{key: result[key] for key in keys},
            "assets": sorted(({key: asset[key] for key in fields} for asset in result["assets"]),
                             key=lambda asset: asset["name"])}


def check_assets(after, source):
    expected = {item["file"]: item["sha256"] for item in source["artifacts"]}
    assets = {item["name"]: item["digest"] for item in after["assets"]}
    if assets.keys() != (expected.keys() | {"SHA256SUMS.txt"}):
        raise RuntimeError(f"Unexpected draft assets: {sorted(assets)}")

    with tempfile.TemporaryDirectory() as directory:
        subprocess.run(["gh", "release", "download", TAG, "--repo", REPO, "--pattern", "SHA256SUMS.txt",
                        "--dir", directory], check=True, timeout=60)
        manifest = (Path(directory) / "SHA256SUMS.txt").read_bytes()
    rows = dict((line.split()[1], line.split()[0]) for line in manifest.decode().splitlines())
    if (rows != expected or any(assets[name] != "sha256:" + digest for name, digest in expected.items())
            or assets["SHA256SUMS.txt"] != "sha256:" + hashlib.sha256(manifest).hexdigest()):
        raise RuntimeError("The draft asset digests and SHA256SUMS.txt differ from the source packages.")


def main():
    if os.environ["GITHUB_REPOSITORY"] != REPO or TAG not in TAGS or CASE not in {"pass", "fail", "empty"}:
        raise RuntimeError("This verification is only for the reserved PhotoCraft pilot tags.")
    after = draft()
    action = sys.argv[1]
    if action == "snapshot":
        if (after is not None) != (CASE == "fail"):
            raise RuntimeError("The initial draft state did not match the selected pilot case.")
        with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="utf-8") as output:
            output.write("state=" + json.dumps(after, separators=(",", ":")) + "\n")
        return

    before = json.loads(os.environ["DRAFT_BEFORE"])
    jobs = {name: os.environ[name + "_JOB"] for name in ("SNAPSHOT", "STAGE", "GATE", "DRAFT")}
    expected_gate, expected_draft = {"pass": ("success", "success"), "fail": ("failure", "skipped"),
                                     "empty": ("skipped", "success")}[CASE]
    if jobs != {"SNAPSHOT": "success", "STAGE": "success", "GATE": expected_gate, "DRAFT": expected_draft}:
        raise RuntimeError(f"Unexpected job results for {CASE}: {jobs}.")
    if after is None or (CASE == "fail" and after != before):
        raise RuntimeError("The expected draft was missing or the failed gate changed its assets or metadata.")
    if CASE != "fail" and after["target_commitish"] != os.environ["GITHUB_SHA"]:
        raise RuntimeError("The draft was not linked to the candidate workflow run's source.")
    source = json.loads(Path(".github/pr572-pilot/source.json").read_text())
    check_assets(after, source)
    receipt = {"case": CASE, "run_id": os.environ["GITHUB_RUN_ID"], "run_sha": os.environ["GITHUB_SHA"],
               "jobs": jobs, "source": source, "before": before, "after": after, "tag_ref_exists": False}
    Path("pilot-receipt.json").write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(receipt, indent=2))


if __name__ == "__main__":
    main()
