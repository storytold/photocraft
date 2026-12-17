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
