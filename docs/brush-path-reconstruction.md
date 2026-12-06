# Sparse brush path reconstruction

> Integration notes updated 2026-12-06. Original investigation and implementation: 2026-10-25–26.

Fast freehand curves could become a chain of straight chords in PhotoCraft. The investigation
recorded in “Compare Krita and Photocraft brushes” found that position smoothing and dense dab
spacing did not reconstruct the missing curved geometry. Krita's freehand path reconstruction
and macOS input handling informed the architectural comparison; this change is an original Rust
implementation, with no Krita code or brush assets imported.

The original comparison distinguished Krita's Basic/Weighted curve paths from its No Smoothing
polyline path. PhotoCraft already consumed every pointer move delivered within a frame; simply
adding more dabs or raising smoothing could not recover geometry or events discarded earlier.
The native coalescing change was an input-preservation investigation target, not a measured
sample-rate or latency improvement. Position and sensor timing were still separate streams.

## Original contribution and discussion

[PR #9587](https://github.com/storytold/photocraft/pull/9587) contains the original implementation
(`3ccc7a5d4`) and Mixer Brush compatibility follow-up (`f1b5abbe3`). It was still open when checked
on 2026-12-06. The original branch is `fatjester:codex/smooth-fast-brush-curves`.

The [issue-comment index](https://github.com/storytold/photocraft/pull/9587#issuecomment-6419323016)
records the reporter follow-ups posted on October 26:

- [#2138](https://github.com/storytold/photocraft/issues/2138) is the interpolation tracker;
  [#9187](https://github.com/storytold/photocraft/issues/9187) describes the Windows mouse case.
- [#4731](https://github.com/storytold/photocraft/issues/4731),
  [#5040](https://github.com/storytold/photocraft/issues/5040),
  [#6237](https://github.com/storytold/photocraft/issues/6237) and
  [#316](https://github.com/storytold/photocraft/issues/316) contain related fast-curve reports.
  Duplicate closure does not demonstrate that the painting behavior is fixed.
- [#7993](https://github.com/storytold/photocraft/issues/7993) overlaps through a report of
  straight segments at 1% spacing; disconnected dabs and pressure concerns are broader.
- [#2057](https://github.com/storytold/photocraft/issues/2057) concerns lag. Curve reconstruction
  does not establish an input-to-display latency fix or resolve its Eyedropper/Pen follow-up.
- [PR #317](https://github.com/storytold/photocraft/pull/317) supplies earlier input-event recovery.
  [PR #6131](https://github.com/storytold/photocraft/pull/6131) is parallel interpolation work;
  check overlap before proposing another upstream contribution.

## Pipeline and invariants

The regular painting pipeline is now:

`pointer samples → position smoothing → cubic reconstruction → distance/time spacing → dabs → coverage → pixels`

- [`StrokeInterpolator`](../crates/paint/src/interpolate.rs) uses one sample of lookahead,
  adaptive subdivision at 0.125 document-pixel flatness, maximum depth 10, and a 16,384-pixel
  span guard. Reconstruction runs with smoothing at 0% too.
- The latest segment remains provisional. Finishing a cloned generator renders the live tail;
  the next sample resolves that segment, and release commits it once. Batch boundaries,
  preview requests, seeded jitter and dual brushes must not change the final dabs.
- Taps, straight lines, reversals, turns of 90 degrees or sharper and aliased Pencil geometry
  are preserved. Pressure, tilt, wheel and time interpolate with the path; barrel rotation
  follows its shorter arc.
- Dense retouch previews combine provisional coverage with older coverage in tiles absent
  from the tail. Treating those holes as empty erased previous Clone Stamp coverage.
- Sequential effects (Mixer Brush, Smudge, Dodge/Burn and other `LiveDab` tools) explicitly
  use `DabGenerator::new_polyline` for both live and replay paths. Curving them requires
  replaceable effect-state snapshots as well as replaceable pixels.
- The macOS monitor disables AppKit mouse coalescing while monitoring. A shared lease restores
  the original setting only after the last monitor drops, regardless of drop order. Other
  platforms receive the shared Rust geometry change, without this AppKit-specific adjustment.

## November 6 base refresh

The local `main` was fast-forwarded to upstream `b49c6c97c` (PhotoCraft 0.20.1).
The two original commits were reapplied on `codex/brush-update-20261106`. The original PR branch
was retained. Integration adjustments preserve upstream changes:

- Engine modules moved beneath `crates/engine/src/cmd/`; retouch logic is now split between
  `retouch_cmds/clone.rs` and `retouch_cmds/dab.rs`.
- `LiveDab` now uses its own generator instead of recording an accumulating renderer. It and
  its test reference explicitly select the sequential path, as does Mixer Brush.
- Coverage tiles now use packed keys. The dense tail lookup uses `tile_key` accordingly,
  retaining upstream brush rasterization, parallelism and mipmap-cache improvements.
- The brush/gap documents retain the newer upstream entries and their existing estimates.
- The [overlapping-monitor review finding](https://github.com/storytold/photocraft/pull/9587#discussion_r4373557106)
  was reproduced with a native regression, then addressed with shared coalescing ownership.
  The regression checks both drop orders, both original settings and continued event delivery.

## December 6 integration

The PR was brought onto upstream `2355ab461a026d2d35cda4753670837476b2b70d`
(PhotoCraft 0.24.1) at the contributor's request. The published PR history is retained.
This refresh is an explicit base update; merge conflicts alone were not treated as a reason
to restart checks while waiting for maintainer review.

During validation upstream merged [#21312](https://github.com/storytold/photocraft/pull/21312).
The first verified refresh includes `6e72c64a87fe0fdb25a427615bc512bc5684abca`, still version 0.24.1,
including the accepted craft-libs `fa00c191` and egui `079906a4` pins, icon-atlas test adaptations,
Artboard hand-over and crop-layer panel corrections. These upstream changes merge unchanged;
this feature does not independently move dependency pins or alter CI. That brush
source is `7feabbc8ed20501eb20439926af77cd77e373d40`.

The final refresh includes the subsequent upstream 0.24.2 release,
`ab4c265ce33a025f7d626637372aa9e31ee3fff5`, including the accepted Delete/Fill,
Brushes-panel ordering, export-type and Layers-menu changes. This merge was clean and required
no additional brush implementation changes. The resulting application source is
`f034e1224852c8dc3efebfe28bb6b4c70d34fed1`.

- Painting commands now live in `crates/engine-paint`; live Mixer Brush and sequential retouch
  paths retain their explicit polyline generators there.
- Preserve the upstream reference-calibrated smoothing, per-sample pressure-presence handling,
  indexed streaming dab generation, History Brush accumulation, Pencil grid bridging and Block
  endpoints. Reconstruction still follows the smoother and precedes the walker.
- Preserve per-format sampled-tip anchors in `StrokeRenderer` and the sequential-stroke
  working-region budget and `Result` error propagation.
- Keep the canvas harness's boxed application and shared-context setup.
- Selection Brush's painted boundary and closed fill share exact polygon geometry. Its shared
  live/commit tip uses `StrokeRenderer::new_polyline`, so closing a loop keeps the measured
  straight edge instead of bowing into previously unselected pixels. The existing closing-edge
  regression exposed this integration issue (coverage 9/255 where it requires zero); none of
  its assertions was changed.
- The buffered-walker oracle now walks reconstructed geometry before comparing every dab
  with streaming generation. The sampled-tip Direction regression has an extra collinear point
  so it still exercises both exactly axis-aligned and turned dabs, with its pixel assertions
  unchanged. The sequential regression now checks the working-region budget's `Result`.

The [monitor review](https://github.com/storytold/photocraft/pull/9587#discussion_r4497767688)
was confirmed addressed and resolved by CodeRabbit on November 6. A later December 6 review
raised two comments about the same airbrush backlog defect
([correctness](https://github.com/storytold/photocraft/pull/9587#discussion_r4818652861),
[excessive work](https://github.com/storytold/photocraft/pull/9587#discussion_r4818652867)).
Subdivision could turn a stalled timestamp interval into many small intervals that each evaded
`PathWalker`'s existing catch-up limit. The new regression reproduced 3,018 dabs on a curved
input versus 19 on the straight reference. Commit `533b1420921e755b07fbde27eb6f50dbd8b92703`
leaves segments exceeding that airbrush limit unsplit, allowing the existing recovery guard
to see the complete interval. Ordinary intervals still reconstruct; stationary intervals retain
their existing accumulation and recovery. The regression passes after the fix and checks all
three behaviors. This is the final application source, superseding the initial 0.24.2 build.

The older SonarCloud, CI and documentation runs expired while awaiting maintainer approval;
that is not a completed analysis of the brush code. New fork workflow runs require maintainer
approval as well; this PR does not change the workflows to bypass it.

Other open approaches were checked: [#6131](https://github.com/storytold/photocraft/pull/6131)
fits curves before smoothing when Smoothing is enabled, and
[#16462](https://github.com/storytold/photocraft/pull/16462) adds an opt-in Smooth Curves setting.
This PR reconstructs after smoothing by default, including with smoothing disabled or at 0%,
preserves sharp corners and Pencil geometry, previews the newest segment provisionally, and
keeps stateful sequential effects immediate. These are alternatives for maintainer review;
none is claimed merged or closed by this refresh.

## Validation and remaining work

### Final December 6 verification — PhotoCraft 0.24.2

Final application source: `533b1420921e755b07fbde27eb6f50dbd8b92703`, including the airbrush
review fix, on upstream `ab4c265ce33a025f7d626637372aa9e31ee3fff5`. Checks ran locally on
macOS arm64 with Rust 1.100 and the same verified 21-font craft-fonts input listed below.

| Check | Final result |
|---|---|
| Paint | 374 passed, 1 ignored, including the new airbrush backlog regression |
| Engine paint | 1,151 passed, 6 ignored, including the unchanged Selection Brush closing-edge test |
| Tablet | 21 unit tests plus the native monitor lifecycle harness passed |
| Interface library | 7,000 passed, 19 failed, 5 ignored; all 18 canvas stroke tests passed |
| Baseline comparison | Every final failure matched the saved exact-upstream production executable in isolation: 18 fail on both; the perspective-crop menu-state test passes alone on both |
| Causal canvas regression | Repeated on the final executable: passes with the fix, fails its original arc-pixel assertion on upstream production code |
| Strict Clippy | All targets of all four affected packages and their dependencies passed with `-D warnings`, without allowances |
| Adversarial commands | All eight ignored `panic_hunt` shards passed |
| Architecture/routing | 30 crates, no layer violations; no direct panel-command mutations |
| WebAssembly | 22 crates plus optional HEIF support passed |
| Formatting and feature-diff whitespace | Passed |
| Final native bundle | 0.24.2 arm64, HEIF and bundled fonts; signature, plist, system-library dependencies and ZIP integrity verified; startup, sparse-arc painting at 0% smoothing and clean quit passed |

The selected native command has 8,547 distinct passing tests, including the native monitor
harness; repeated isolated checks are not added to that total. Its exit status remains failing
because of the 19 interface failures. The compiled interface integration binary was not executed
because that command stopped at the failing interface library. No new test ignores, skipped
assertions or lint allowances were introduced.

The final comparison reuses the upstream executable built for the preceding 0.24.2 comparison
(exact upstream production sources, retaining only this PR's canvas regression file), then runs
every final failure and the curve assertion against both executables. The isolated results all
match. The empty-layer-cache test, which failed in the earlier full-suite run, passes in this
final full-suite run as well as both earlier isolated runs.

The final local bundle and archive identify source `533b14209` and build date 2026-12-06.
They use the same local release-profile overrides described below. The optional shortcut-import
offer was declined in a disposable test profile; no external shortcut set was imported. The
sparse-arc pixel reached alpha 254/255 after queued pointer events committed to the actual canvas.
No new latency/throughput benchmark, manual side-by-side image or physical-tablet/Windows/Linux
check is claimed for this refresh. The PR's comparison image remains dated November 6.

### Earlier validation

The original October 25 comparison used the same seven samples on a radius-140 px arc at 0%
smoothing: maximum radial dab error fell from 4.7704 px to 0.1522 px. Three alternating release
benchmark runs on a 6016×6016 image with 200 px brushes showed median throughput changes from
−0.9% to +1.9% across RGBA8/16/32F and CMYKA8. These are historical measurements, not results
from the November base refresh and not latency measurements.

The original rebased PR recorded 6,855 passing tests, 27 missing-font UI failures, and unrelated
strict-lint blockers. Those counts describe the October base only.

Validation on the November 6 base (Rust 1.95, without the optional craft-fonts build input):

| Check | Result |
|---|---|
| Paint | 163 tests passed |
| Tablet | 16 unit tests and the native monitor lifecycle regression passed; the new overlap regression failed before the lease fix |
| Engine | 3,806 unit/integration tests passed |
| Interface library | 5,301 passed, 23 failed, 22 ignored; all 20 canvas stroke tests passed |
| Adversarial commands | The freshly built `panic_hunt` executable passed `no_command_panics_or_hangs_on_adversarial_params` with `--ignored` |
| Dependency layers | 31 crates, no violations |
| WebAssembly | 24 crates and optional codec HEIF support passed |
| Strict paint/tablet Clippy | Passed, all targets |
| Quick performance harness | Passed, 85 scenarios; contended run, no matching machine baseline, full-size budgets not applied |
| Formatting and diff whitespace | Passed |
| Broader strict Clippy | Blocked by unchanged upstream lints described below; all four changed packages pass all-target checks with `--no-deps` and those three lint categories allowed |

There were 9,288 distinct passing tests across those test runs. The interface failures comprise
19 missing-glyph panics, three Type-tool font-selection mismatches, and one recent-thumbnail
cache-interval assertion. The three font-selection mismatches and thumbnail assertion repeat
when run in isolation. These failures are in unchanged components; they are not claimed fixed.
The combined test command stopped after the failing interface unit binary, so interface
integration binaries were not run in that command. Native Windows/Linux testing was outside that source refresh. A macOS application was
subsequently packaged from the November 6 source, with its startup, sparse-arc painting and
clean quit checked; the historical manual comparison in the PR uses that build.

Unrestricted strict Clippy stops on `psd/src/codepage.rs:243` (`nonminimal_bool`). Checking the
selected packages with `--no-deps` also exposes existing `collapsible_match` warnings in
`engine/src/cmd/atn_cmds/steps_layer_style.rs:90` and `engine/src/cmd.rs:323`,
`manual_range_contains` in `ui-egui/src/canvas/tool_cursor/pen.rs:95`, and
`nonminimal_bool` in `ui-egui/src/menus/menu_keys.rs:376` and `menu_nav.rs:347`.
The final affected-package check passed with only `collapsible_match`, `nonminimal_bool` and
`manual_range_contains` allowed; no source-level lint suppressions were added.

The quick performance harness completed successfully and wrote `target/perf/results.json`
and `target/perf/summary.md`. Its high-load marker and different baseline machine class mean
these timings are smoke-check evidence only, not a before/after speed claim or proof that
full-size performance budgets are met. A fresh current-renderer arc/S-curve comparison was also
rendered and visually checked: the same sparse input follows curves with reconstruction and
straight chords with the explicit polyline generator, both at 0% smoothing.

Validation on the December 6 first verified 0.24.1 base (`6e72c64a8`, integrated brush source
`7feabbc8e`), using Rust 1.100 and all 21 verified fonts from craft-fonts
`cc9269cd8d8258785dac603fba3122e5d2556795`:

| Check | Result |
|---|---|
| Paint | 373 passed, 1 ignored |
| Tablet | 21 unit tests and the native monitor lifecycle regression passed |
| Engine paint | 1,151 passed, 6 ignored; the unchanged Selection Brush closing-edge regression passes |
| Interface library | 6,983 passed, 19 failed, 5 ignored; all 18 canvas stroke tests passed |
| Upstream comparison | The same 18 of the 19 interface failures fail in isolation on both integrated and upstream production sources; the remaining menu-state test passes in isolation on both |
| Causal canvas regression | `sparse_fast_curve_through_the_canvas_does_not_paint_straight_chords` passes with reconstruction and fails its arc-pixel assertion on upstream production code |
| Strict Clippy | All targets of paint, tablet, engine-paint and ui-egui passed with `-D warnings`, including dependencies and without lint allowances |
| Adversarial commands | All eight ignored `panic_hunt` shards passed |
| Dependency layers and panel commands | 30 crates checked with no layer violations; no direct panel mutations |
| WebAssembly | 22 crates and optional HEIF support passed |
| Formatting and feature-diff whitespace | Passed |
| Native application | Release build with HEIF and bundled fonts; arm64, ad-hoc signature, plist, system-library dependencies and ZIP integrity checked; startup, sparse-arc painting at 0% smoothing and clean quit passed in an isolated profile |

There were 8,529 distinct passing tests in the selected native test command, including the
native monitor harness. The interface integration binary compiled but was not executed because
the combined command stopped at the interface unit-test failures. These are not all-green
workspace results. No tests were newly skipped, ignored or weakened for this refresh.

For the baseline comparison, all changed Rust sources were temporarily restored to exact
upstream `6e72c64a8`, retaining only the `cfg(test)` canvas regression file from this PR.
The same font inputs were used. The 18 persistent failures concern menu/input/dialog lifecycle,
CJK font rendering/loading and Type-tool transform controls. The additional full-suite failure,
`menus::perspective_crop_menu_states_tests::a_complete_quad_gates_file_and_window_actions_until_cleared`,
passes alone on both versions. The unchanged sparse-canvas test fails specifically because its
arc pixel is absent on upstream production code, then passes with the integrated fix. All
integrated sources were restored byte-for-byte after this comparison.

The local macOS bundle identifies source `7feabbc8e`, version 0.24.1 and build date 2026-12-06.
It uses local release-profile overrides of 16 codegen units for the three largest app crates
(ui-egui, engine-core and engine-paint); these overrides are not repository changes. The packaged
app's sparse arc reached alpha 254/255 at the tested pixel after queued pointer events reached
the canvas. No new manual side-by-side image, latency benchmark, throughput benchmark or
Windows/Linux/physical-tablet check was performed for this base. The PR's November 6 image and
the earlier timing measurements remain historical evidence.

The first 0.24.2 integration (`f034e1224`) passed 8,545 distinct native tests, including all
18 canvas stroke tests; the interface library reported 6,999 passed, 20 failed and 5 ignored.
Rebuilding exact upstream production code at `ab4c265ce` with only the canvas regression file
retained again made that regression fail its arc-pixel assertion. Running all 20 interface
failures individually on both versions produced the same 18 persistent failures; the
perspective-crop menu-state and empty-layer-cache tests passed alone on both. The new
empty-layer-cache failure was at its cache-reuse assertion, before its painting step.
This comparison predates the narrow airbrush follow-up. The first 0.24.2 bundle also passed
signature, bundle, ZIP and native startup/curve/quit checks; it is preserved with its source hash
in the filename rather than presented as the final build.

To repeat the affected-package checks with the pinned toolchain and a verified craft-fonts
checkout supplied through `CRAFT_FONTS_DIR` (`CRAFT_FONTS_REQUIRED=1`):

```sh
cargo test --locked -p photocraft-paint -p photocraft-tablet -p photocraft-engine-paint -p photocraft-ui-egui --lib --tests
cargo clippy --locked -p photocraft-paint -p photocraft-tablet -p photocraft-engine-paint -p photocraft-ui-egui --all-targets -- -D warnings
cargo test --locked -p photocraft-engine --test panic_hunt -- --ignored
cargo xtask layers
cargo xtask panel-commands
cargo xtask wasm
cargo fmt --all --check
```

The baseline procedure keeps the same toolchain/fonts and canvas test file, replaces production
Rust sources with the named upstream commit, rebuilds, and runs the unchanged arc assertion and
each full-suite failure separately. Restore the integrated sources afterward. This separates
persistent failures from full-suite-only failures without changing assertions or adding ignores.

Current regression locations:

- [`interpolation_tests.rs`](../crates/paint/src/interpolation_tests.rs): sparse arcs, corners,
  sensors, batching, dual brushes, all three depths, dense tail holes and sequential paths.
- [`monitor_macos.rs`](../crates/tablet/tests/monitor_macos.rs): native events and monitor lifecycle.
- [`mixer_live_tests.rs`](../crates/engine-paint/src/cmd/brush_cmds/mixer_live_tests.rs) and
  [`retouch_cmds/tests.rs`](../crates/engine-paint/src/cmd/retouch_cmds/tests.rs): live/reference/replay.
- [`stroke_timing_tests.rs`](../crates/ui-egui/src/stroke_timing_tests.rs): actual canvas input,
  sparse curves and preview/commit behavior.

Still open: real-tablet and Photoshop comparisons; native Windows/Linux verification; paired
native position/timestamp capture; replaceable sequential-effect state; large-brush responsiveness.
The original follow-up priorities were to measure native samples against delivered stroke points,
then consider an ordered queue carrying position, time, pressure, tilt, rotation and contact state
together. If current profiling still shows synchronous painting blocking input, evaluate a paint
worker consuming that queue. Recheck the newer upstream parallel rasterizer before deciding on
that scheduling work; improved responsiveness and reconstructed geometry are separate concerns.
This work does not claim full Photoshop or Krita brush parity. See [brush parity](brush-parity.md)
and [gap G4](gaps.md#g4-brush-feel) for the broader scope.
