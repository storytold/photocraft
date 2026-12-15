# PhotoCraft release regression

The Rust integration test drives one CPU-only headless session from the CLI inside the staged macOS DMG. It repeats the same low- and high-pressure strokes on a fresh transparent canvas. After two warm-up pairs, it records 40 stroke round trips. Each timer starts when the prepared JSON request is written and stops when the reply has been read.

The final measured pair also supplies the behavior checks. Both strokes must have continuous cross-sections through their centers, the low-pressure stroke must be narrower, and both measured widths must survive saving, closing, and reopening the document. The fixture contains two synthetic pressure samples authored for this test.

On Apple Silicon, put Python 3.9+ and Cargo on your PATH and run from the PhotoCraft checkout that matches the DMG's build commit. Use PhotoCraft's pinned Rust toolchain. The Python runner mounts the DMG and invokes Cargo for the small, standalone test crate. Cargo reuses the checkout's target directory and dependency cache. The application binary comes from the staged DMG.

```sh
python3 -B ../craft-common-actions/scripts/craft-regression.py check-release \
  --manifest tests/regression/brush-pressure.json --target macos-arm64 \
  --artifacts-dir /path/to/staged --artifact macos-universal-dmg PhotoCraft.dmg \
  --output /path/to/new-evidence-directory
```

The command writes the package inventory, JSON and JUnit results, a release decision, the measured widths, and the saved document. To rehearse a failure, make a scratch copy of the pressure fixture with both samples set to the same value and update the fixture path and SHA-256 in a scratch copy of the catalog. Keep the catalog beside the adapter and pass it with `--manifest`. The same check should report equal widths and exit 1.

The release evidence includes the sample count, median, p95, and maximum for `paint-stroke-round-trip`. This is headless CLI latency, including stdio transport. The timing is observation-only while comparable hosted-runner data accumulates. After calibrating on the configured runner class, use a reviewed known-good report as the baseline for an advisory budget.

## Release rollout

1. Land the reusable workflow and Python runner on `craft-common-actions@main`.
2. Land PhotoCraft's catalog, Rust test, and `macos-regression-manifest` setting together. The scheduled dry run validates the catalog. The next normal release runs the test on the universal macOS packaging worker after signing and verification.
3. On the first release run, confirm the macOS job summary accepts one required case, `brush-pressure`, and the draft job verifies the checksum of the tested DMG before creating the draft.

The macOS summary measures the release check through its decision. Actions lists the tooling checkout and evidence upload step times separately.

The `macos-regression-results-<attempt>` archive contains `candidate.json`, `scenarios/brush-pressure/pressure.json`, `report.json`, and `release-decision.json`. These identify the DMG and preserve the widths, named checks, raw timings, and release decision. If the run stops before the test starts, check the version job log or `preflight-error.json` in the archive.

## Desktop document smoke

Run this opt-in suite on Apple Silicon with a logged-in desktop session and a trusted PhotoCraft release DMG that supports the desktop control protocol. It uses a disposable PhotoCraft profile and reopens the saved PSD in a fresh app process.

| [David's December 15 test plan](https://photocraft-testplan.vercel.app/r/nightly-20261215/area/smoke.md) | Automated slice |
| --- | --- |
| `SMK-PLT-01` | Launch the packaged desktop app, open a generated PNG, and check the canvas and composite pixels. Relaunch to reopen the saved PSD. |
| `SMK-FIO-01` | Save a PSD with a live rectangle, reopen it, and verify its geometry and fill. Resize the reopened rectangle and check that the pixels outside its new bounds clear. |
| `SMK-FIO-02` | Translate a marker with the Free Transform menu and canvas gesture. Commit and immediately save in place through the desktop control protocol. Check that the marker moved in the live document and remains in its new position after reopening the PSD. |
| `SMK-FIO-03` | Wait for PhotoCraft's scheduled autosave of an unsaved edit, force-stop the isolated app, and relaunch with the same profile. Check that the editor opens the recovery document with its edited pixels and leaves the original PNG intact. |

The catalog is advisory and opt-in. The published December 15 Nightly disables the desktop control server, so run this catalog with a control-enabled release package. Gatekeeper, workspace restoration, OS-level input, the native File Save background job, and Windows folder permissions remain outside this slice.

The suite generates its PNG from the authored [marker fixture](fixtures/transform-marker.json) using `write_marker_png` in [document_smoke.py](document_smoke.py). The fixture describes one red rectangle on a transparent background. The PSD test adds a second rectangle with an authored solid fill. The fixtures are original to PhotoCraft and use the repository's license. The tests need no external assets or Python dependencies.

Run from a checkout at the DMG's build commit with the merged shared runner available locally. For an older package, copy the test catalog and adapters into a disposable worktree at that commit.

```sh
runner=/path/to/craft-common-actions/scripts/craft-regression.py
staged=/path/to/staged
catalog=tests/regression/document-smoke.json
inventory=/path/to/document-smoke-candidate.json

python3 -B "$runner" inventory --manifest "$catalog" --artifacts-dir "$staged" \
  --artifact macos-universal-dmg PhotoCraft.dmg > "$inventory"

python3 -B "$runner" run --manifest "$catalog" --profile quick --target macos-arm64 \
  --candidate "$inventory" --artifacts-dir "$staged" \
  --output /path/to/new-document-smoke-evidence
```

The quick profile runs the document-save and PSD live-shape cases. The runner keeps the PSDs, canvas bounds, sampled pixels, and app logs under `scenarios/`.

Crash recovery uses the shortest available autosave interval (five minutes) and runs as an optional release scenario. Use the same inventory to run it on its own.

```sh
python3 -B "$runner" run --manifest "$catalog" --profile release --target macos-arm64 \
  --scenario autosave-crash-recovery --candidate "$inventory" --artifacts-dir "$staged" \
  --output /path/to/new-crash-recovery-evidence
```

The crash scenario force-stops only the process it launched after the app publishes an autosave in its disposable settings directory. It records the recovery folder and file modes for diagnosis. Migration and permission enforcement require their own coverage.

Read `report.json` or `junit.xml` for the outcome. Advisory failures appear in the report even when the runner exits successfully.
