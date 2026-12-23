"""Verify that a packaged PhotoCraft restores a real unsaved edit after a forced stop."""

import hashlib
import json
import stat
import sys
import time
from pathlib import Path

from craft_regression.manifest import Invalid, require

from document_smoke import (
    check, desktop, expect_marker, main, observe, prepare_workspace, wait_for_document,
    write_json, write_marker_png,
)


# Five minutes is the shortest interval PhotoCraft exposes in File Handling.
AUTOSAVE_MINUTES = 5


def wait_for_snapshot(recovery, name):
    deadline = time.monotonic() + AUTOSAVE_MINUTES * 60 + 40
    while time.monotonic() < deadline:
        for sidecar in recovery.glob("*.json"):
            entry = json.loads(sidecar.read_bytes())
            bundle = sidecar.with_suffix(".pcraft")
            if entry.get("document_name") == name and (bundle / "manifest.json").is_file():
                return entry, bundle, sidecar
        time.sleep(0.5)
    raise Invalid("PhotoCraft did not publish an autosave for the unsaved document")


def file_hash(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def exercise(executable, fixture, work, evidence, verdict):
    documents = prepare_workspace(work, (
        "\n[fileHandling]\nautosave = true\n"
        f"autosaveMinutes = {AUTOSAVE_MINUTES}\nrecoverOnLaunch = true\n"
    ))
    recovery = work / "settings" / "Recovery"
    source = documents / "recovery-marker.png"
    write_marker_png(source, fixture)
    original_hash = file_hash(source)
    left, top, right, bottom = fixture["marker"]
    x, y = (left + right) // 2, (top + bottom) // 2
    offset = fixture["horizontal_offset"]
    centers = [(x, y), (x + offset, y)]

    with check(verdict, "unsaved-edit-autosaved-before-forced-stop"):
        with desktop(executable, work, documents, evidence / "desktop.log", crash_on_exit=True) as control:
            require(control.engine("prefs.get", path="fileHandling.autosaveMinutes") == AUTOSAVE_MINUTES,
                    "PhotoCraft did not load the test autosave interval")
            control.call("app.open", path=source.name)
            state = wait_for_document(control, source.name)
            expect_marker(*observe(control, state, fixture, centers, evidence / "opened.json"))

            control.engine("layer.translate", dx=offset, dy=0)
            state = wait_for_document(control, source.name)
            old, new = observe(control, state, fixture, centers, evidence / "edited.json")
            expect_marker(new, old)

            entry, bundle, sidecar = wait_for_snapshot(recovery, source.name)
            write_json(evidence / "snapshot.json", {
                "document_name": entry["document_name"],
                "revision": entry["revision"],
                "permissions": {
                    "directory": oct(stat.S_IMODE(recovery.stat().st_mode)),
                    "bundle": oct(stat.S_IMODE(bundle.stat().st_mode)),
                    "sidecar": oct(stat.S_IMODE(sidecar.stat().st_mode)),
                },
            })
            require(file_hash(source) == original_hash, "autosave modified the original PNG")

    with check(verdict, "fresh-process-recovers-unsaved-pixels"):
        with desktop(executable, work, documents, evidence / "recovery.log") as control:
            # Start with the same profile and no file arguments. Only startup recovery can open it.
            state = wait_for_document(control, source.name)
            old, new = observe(control, state, fixture, centers, evidence / "recovered.json")
            expect_marker(new, old)
            require(file_hash(source) == original_hash, "recovery modified the original PNG")


if __name__ == "__main__":
    sys.exit(main(Path(sys.argv[1]).resolve(strict=True), exercise))
