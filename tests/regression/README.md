# PhotoCraft release regression

The Rust integration test runs the CLI inside the staged macOS DMG. It draws two strokes with the same brush and different pressures, saves the document, then reopens it. It checks that each stroke has a continuous cross-section through its center and that the lower-pressure stroke is narrower. The fixture contains two synthetic pressure samples authored for this test.

On Apple Silicon, put Python 3.9+ and Cargo on your PATH and run from the PhotoCraft checkout that matches the DMG's build commit. Use PhotoCraft's pinned Rust toolchain. The Python runner mounts the DMG and invokes Cargo for the small, standalone test crate. Cargo reuses the checkout's target directory and dependency cache. The application binary comes from the staged DMG.

```sh
python3 -B ../craft-common-actions/scripts/craft-regression.py check-release \
  --manifest tests/regression/brush-pressure.json --target macos-arm64 \
  --artifacts-dir /path/to/staged --artifact macos-universal-dmg PhotoCraft.dmg \
  --output /path/to/new-evidence-directory
```

The command writes the package inventory, JSON and JUnit results, a release decision, the measured widths, and the saved document. To rehearse a failure, make a scratch copy of the pressure fixture with both samples set to the same value and update the fixture path and SHA-256 in a scratch copy of the catalog. Keep the catalog beside the adapter and pass it with `--manifest`. The same check should report equal widths and exit 1.

## Release rollout

1. Land the reusable workflow and Python runner on `craft-common-actions@main`.
2. Land PhotoCraft's catalog, Rust test, and `macos-regression-manifest` setting together. The scheduled dry run validates the catalog. The next normal release runs the test on the universal macOS packaging worker after signing and verification.
3. On the first release run, confirm the macOS job summary accepts one required case, `brush-pressure`, and the draft job verifies the checksum of the tested DMG before creating the draft.

The macOS summary measures the release check through its decision. Actions lists the tooling checkout and evidence upload step times separately.

The `macos-regression-results-<attempt>` archive contains `candidate.json`, `brush-pressure/pressure.json`, and `release-decision.json`. These identify the DMG, record the measured widths, and show the release decision. If the run stops before the test starts, check the version job log or `preflight-error.json` in the archive.
