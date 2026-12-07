# PhotoCraft test plan — gradient parity branch

## Branch and scope

- Required branch: `feature/picker-gradients-parity`.
- Validate PhotoCraft only. Do not run Craft framework tests/story suite, workspace-wide tests, or CI.
- Stage 1: `photocraft-ui-egui` (`crates/ui-egui`).
- Stage 2: `photocraft` (`apps/photocraft`), only after Stage 1 has exited and its result is recorded.

## Linux toolchain note

The system `/usr/bin/cargo` and `/usr/bin/rustc` are version 1.75.0 and cannot build this workspace.
The workspace requires Rust 1.95 or newer. The completed runs explicitly selected the installed
rustup stable toolchain (`rustc 1.100.1`, `cargo 1.100.1`) using `rustup which`; no alternate target
directory was used.

## Stage 1 — egui UI crate

From the repository root:

```bash
set -o pipefail
branch=$(git branch --show-current)
[ "$branch" = feature/picker-gradients-parity ] || exit 2
cargo_bin=$(rustup which cargo); rustc_bin=$(rustup which rustc); rustdoc_bin=$(rustup which rustdoc)
printf 'PhotoCraft egui tests — branch %s — %s — %s\n' "$branch" "$($rustc_bin --version)" "$(date --iso-8601=seconds)" | tee logs/photocraft-egui.log
RUSTC="$rustc_bin" RUSTDOC="$rustdoc_bin" "$cargo_bin" test --locked -p photocraft-ui-egui -j 2 --no-fail-fast 2>&1 | tee -a logs/photocraft-egui.log
rc=${PIPESTATUS[0]}
printf 'Cargo exit code: %s\nFinished: %s\n' "$rc" "$(date --iso-8601=seconds)" | tee -a logs/photocraft-egui.log
exit "$rc"
```

Cargo selected the library unit-test binary, 27 standalone integration-test binaries, and doctests.
All 27 integration files were found and all 27 binaries ran: `adjust_preview_gpu.rs`,
`arbitrary_rotation_preview.rs`, `batch_export_options.rs`, `camera_raw_histogram.rs`,
`camera_raw_localization.rs`, `camera_raw_scope.rs`, `camera_raw_zoom.rs`, `canvas_16f.rs`,
`checker_canvas.rs`, `color_managed_canvas.rs`, `crop_beyond_canvas.rs`, `crop_default_mode.rs`,
`crop_popup_keys.rs`, `custom_print_paper.rs`, `drag_preview_canvas.rs`, `export_as_scaling.rs`,
`full_res_preview.rs`, `gpu_device_loss.rs`, `layout_perf.rs`, `live_stroke_canvas.rs`,
`marquee_autoscroll.rs`, `paint_bucket_all_layers.rs`, `pattern_preview_canvas.rs`,
`system_locale.rs`, `ui_scale_canvas.rs`, `variables_data_sets.rs`, and `workspace_presets.rs`.

Log: `logs/photocraft-egui.log`.

## Stage 2 — desktop application

From the repository root, after Stage 1 has completed:

```bash
set -o pipefail
branch=$(git branch --show-current)
[ "$branch" = feature/picker-gradients-parity ] || exit 2
cargo_bin=$(rustup which cargo); rustc_bin=$(rustup which rustc); rustdoc_bin=$(rustup which rustdoc)
printf 'PhotoCraft application tests — branch %s — %s — %s\n' "$branch" "$($rustc_bin --version)" "$(date --iso-8601=seconds)" | tee logs/photocraft-app.log
RUSTC="$rustc_bin" RUSTDOC="$rustdoc_bin" "$cargo_bin" test --locked -p photocraft -j 2 --no-fail-fast 2>&1 | tee -a logs/photocraft-app.log
rc=${PIPESTATUS[0]}
printf 'Cargo exit code: %s\nFinished: %s\n' "$rc" "$(date --iso-8601=seconds)" | tee -a logs/photocraft-app.log
exit "$rc"
```

App integration source files: `command_line_usage.rs`, `control_exit_code.rs`, `mac_menu_appkit.rs`,
and `startup_without_display.rs`. The AppKit binary was invoked on Linux, but its native AppKit body
is platform-gated. The optional `heif` feature was not enabled.

Log: `logs/photocraft-app.log`.

## Shared execution constraints and break/resume notes

- Verify the branch before each stage; do not switch branches or change source while a test process runs.
- Use only the existing workspace `target/`; do not set `CARGO_TARGET_DIR` or create another target.
- Use `-j 2`; run one Cargo invocation at a time.
- Do not run full CI, workspace-wide tests, clippy, wasm, corpus, or unrelated package tests.
- Each run logs combined stdout/stderr and a final Cargo exit marker. A missing marker is not a pass.
- Preserve an interrupted log before a fresh attempt. Cargo can reuse existing `target/` artifacts.

## Previous interrupted attempts (not results)

- `logs/craft-ui.log` is from the earlier wrong-branch attempt on `feature/picker-merge`; it stopped
  during toolchain/dependency synchronization before tests ran.
- `logs/photocraft-egui-interrupted-pre-os.log` is the partial Windows attempt before the OS switch;
  it has no completion marker and is not a result on this branch.
- `logs/photocraft-egui-rustc175-blocked.log` records a Linux invocation that selected system Rust
  1.75.0 and stopped before compilation because the locked dependencies require newer Rust.

## Results

- All final runs verified branch `feature/picker-gradients-parity`, HEAD `58ebc8d28e`.
- Host/toolchain: Linux, rustc 1.100.1, cargo 1.100.1. The system Rust 1.75.0 is too old for this
  workspace; use the installed rustup toolchain as shown above.
- Initial complete Stage 1 package run (`logs/photocraft-egui.log`): Cargo exit 101. The egui
  library target reported 3,405 passed, 33 failed, and 13 ignored. All 27 standalone integration
  binaries passed (113 tests total); doctests reported 0 tests. The 33 failures were all in the
  library target and were investigated and fixed.
- Final Stage 1 library validation (`logs/photocraft-egui-lib-final.log`):
  `cargo test --locked -p photocraft-ui-egui --lib -j 2 --no-fail-fast` exited 0 with 3,438
  passed, 0 failed, and 13 ignored. This is the same library test target that had the 33 failures.
- Browser-focused follow-up (`logs/photocraft-egui-browser-focused-5.log`): 127 passed, 0 failed.
- Integration follow-up (`logs/photocraft-egui-integration-focused.log`): `system_locale` 1 passed
  and `workspace_presets` 9 passed. The other 25 integration binaries passed in the initial
  complete package run.
- A second complete egui package invocation could not finish: the linker failed while writing
  `checker_canvas` with `No space left on device` (`logs/photocraft-egui-fix2.log`). The workspace
  filesystem remained 99% used with about 14 GiB available. No target cleanup or alternate target
  directory was used. Therefore the final library suite is green, but there is no post-fix
  package-wide Cargo exit-0 marker for all 27 integration binaries together.
- Final Stage 2 app run (`logs/photocraft-app-final.log`): Cargo exit 0. Library: 182 passed,
  1 ignored; `command_line_usage`: 7 passed; `control_exit_code`: 4 passed;
  `startup_without_display`: 2 passed. Total: 195 passed, 1 ignored. The `mac_menu_appkit`
  harness was invoked on Linux, but its native AppKit body is platform-gated.
- The egui fixes changed only `crates/ui-egui` source/tests/catalogs. No files under
  `apps/photocraft` were modified. `git diff --check` was clean. A whole-file rustfmt check still
  reports pre-existing formatting drift in `state.rs` and `browser_ui_tests.rs`; unrelated blocks
  were not reformatted to avoid broad churn.

## Fixes applied

- Preserve the drag payload through egui's release frame so canonical root-boundary drops can
  commit; correct the root-boundary test point to remain inside the browser clip.
- Keep active domain presets separate from transient browser multi-selection visuals.
- Reset preference-save retry backoff when a new preference revision is attempted.
- Use the explicit group-expansion schema version in the restart test and seed picker groups in
  test harnesses that now start collapsed.
- Correct plural-label expectations, rename-dialog harness state, crop duplicate-name expectation,
  translation placeholder validation, and missing picker-menu translations across the catalogs.
- Correct test-only double-click timing for the 250 ms kittest frame interval and make the nested
  asset-group rename assertion target the nested asset group's own identity.
- Fix GPU recovery test setup so its save count excludes the one-time initial preferences write.

## GPU render timeout follow-up — 2026-12-07

- The rebuilt package run (`logs/photocraft-egui-rebuild.log`) reported 3,433 library tests passed,
  5 failed, and 13 ignored. All five failures occurred inside `Harness::render()` and reported the
  same wgpu `PollError` timeout; none failed a picker/drop/gradient assertion.
- The five exact tests were rerun one at a time (`logs/photocraft-egui-five-picker-rerun.log`):
  all 5 passed. The affected test groups were then rerun with Rust's test runner limited to two
  threads (`logs/photocraft-egui-five-groups-2threads.log`): gradient adapter 16/16 passed,
  asset-browser UI 127/127 passed, and panel docking 46/46 passed.
- Diagnosis: this is a GPU-test concurrency/timing issue, not an outdated expectation or a
  reproducible picker regression. `egui_kittest` 0.36.2 uses a 10-second wgpu device-poll timeout;
  `cargo -j 2` limits build jobs, not Rust test threads. This host exposes 8 CPUs, so the default
  test harness can run several GPU-rendering tests simultaneously. The affected tests all pass
  when isolated or when their containing groups run with two test threads.
- No production or test assertions were changed for this issue. For future egui package runs,
  limit Rust test concurrency explicitly with `-- --test-threads=2`; keep Cargo build parallelism
  at `-j 2` as before. The entire package was not rerun with this adjusted setting in this follow-up.
