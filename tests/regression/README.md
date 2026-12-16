# PhotoCraft release regression

The existing PhotoCraft Release workflow reads [brush-pressure.json](brush-pressure.json) after packaging and verifying the universal macOS DMG. The catalog runs only in the release profile. Brush pressure is required. The broader suite is advisory while the macOS Actions runner is qualified.

The shared Python runner checks the package hash and embedded build commit, mounts the DMG, and invokes one named Rust test from the manifest. Each test drives the app or CLI inside the mounted DMG and writes its check results and evidence for the runner to collect. The desktop cases use an isolated settings folder, temporary documents, and authenticated loopback control. The MCP case runs the bundled CLI in headless mode. The PhotoCraft build and its download are the inputs to the suite. The CI uploads evidence separately.

## Coverage

| Scenario | Automated behavior | [Dec 15 smoke plan](https://photocraft-testplan.vercel.app/r/nightly-20261215/area/smoke.md) |
| --- | --- | --- |
| `brush-pressure` | Lower pressure produces a narrower visible stroke. Both widths survive save and reopen. | Additional release safeguard |
| `document-save-smoke` | Open a PNG in the packaged editor, commit Free Transform by clicking the pasteboard, save the committed pixels, and reopen the PSD in a fresh process. | SMK-PLT-01, SMK-FIO-02, SMK-TRF-01 |
| `psd-live-shape-roundtrip` | Preserve a live rectangle's geometry and fill in PSD. Resize it after reopen and verify the composite. | SMK-FIO-01 |
| `autosave-crash-recovery` | Wait for the scheduled autosave, force-stop the isolated editor, then verify the recovered pixels and unchanged source PNG. | SMK-FIO-03 |
| `desktop-pixels-and-masks` | Verify Multiply, clipping, reduced fill, and PSD persistence. Exercise marquee-constrained fill and undo/redo, a non-destructive selection mask, Select and Mask preview and commit, and symmetric strokes and their disable behavior. | SMK-LAY-01, SMK-SEL-01, SMK-PNT-01 |
| `desktop-actions-type-and-windows` | Record and replay edits, disable a recorded step, route document switching through the Window menu, float and redock a document, and verify editable point and paragraph text. | SMK-ACT-01, SMK-UI-01, SMK-TYP-01, SMK-FIO-01 |
| `bundled-agent-document-flow` | Check the CLI version, MCP discovery and document resources, bounded PNG previews, JPEG quality settings, and an invalid parameter response that preserves the working document. | SMK-API-01 |

These are Apple Silicon slices. The plan also calls for platform-specific installs, real-device behavior, native input, a broader PSD corpus, recovery permissions and migration, and comparisons against reference behavior. The published Dec 15 Nightly disables desktop control. Use a control-enabled release package for this catalog.

The synthetic [pressure samples](fixtures/brush-pressure.json) and [marker geometry](fixtures/transform-marker.json) are authored for PhotoCraft under its repository license. The [Rust fixture helpers](tests/it/document.rs) and PhotoCraft create the test documents at runtime.

## Test crate

[Cargo.toml](Cargo.toml) builds one integration-test binary for all seven scenarios. The crate is outside the app workspace and uses the same pinned Craft libraries as PhotoCraft for PNG fixtures, MCP, and control protocol helpers. Each scenario keeps its own working directory and verdict. Cargo reuses the test binary across the catalog run. The macOS Release job invokes the catalog after packaging.

## Run locally

Use a logged-in Apple Silicon desktop, Python 3.9+, and the pinned Rust toolchain for the standalone release test crate. Run from the checkout that matches the DMG's embedded build commit. For a previously published package, copy the test suite into a disposable worktree at that commit.

```sh
runner=/path/to/craft-common-actions/scripts/craft-regression.py
staged=/path/to/staged
catalog=tests/regression/brush-pressure.json

python3 -B "$runner" check-release --manifest "$catalog" --target macos-arm64 \
  --artifacts-dir "$staged" --artifact macos-universal-dmg PhotoCraft.dmg \
  --output /path/to/new-release-evidence
```

To iterate on a case, use the inventory from a previous run or generate it with `inventory`. Pass `--scenario` once for each case you want to run.

```sh
python3 -B "$runner" inventory --manifest "$catalog" --artifacts-dir "$staged" \
  --artifact macos-universal-dmg PhotoCraft.dmg > /path/to/candidate.json

python3 -B "$runner" run --manifest "$catalog" --profile release --target macos-arm64 \
  --scenario desktop-pixels-and-masks --candidate /path/to/candidate.json \
  --artifacts-dir "$staged" --output /path/to/new-targeted-evidence
```

Crash recovery waits on the shortest supported autosave interval of five minutes. It force-stops only the process the test launched. Brush pressure records 40 measured CLI stroke round trips after warm-up. The latency measurements are observation-only.

## Review the result

In GitHub Actions, open the macOS package job's `macos-regression-results-<attempt>` artifact. `report.json` and `junit.xml` give the per-scenario result. `scenarios/` contains supporting evidence, and `release-decision.json` gives the required gate decision. Advisory failures appear in the report even if the required gate succeeds.

To rehearse a brush-pressure failure, copy the fixture in a disposable worktree, set both pressure values equal, and update its catalog hash. A targeted run should report equal widths and fail the required case.
