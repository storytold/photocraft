# PhotoCraft picker integration — technical plan

## 1. Purpose and operating constraints

This document is the implementation-oriented plan for bringing the picker work from `feature/picker-gradients-parity` into current `main` on `feature/picker-merge`. The intended operation is a substantial subsystem integration, not a conventional ancestry merge and not a series of unrelated helper ports.

The feature branch contains a large, coherent PhotoCraft asset-browser implementation. Preserve that implementation as a system wherever possible. Main has since evolved substantially, and its newer behavior must not be lost. The target is to carry the feature browser forward into main's current application architecture while retaining every main-only behavior in the affected areas.

Implementation constraints:

- Do not run full Rust test suites or full CI unless explicitly requested.
- Batch implementation and focused tests, then validate in batches.
- Run Rust tests with `-j 2`.
- Use only the repository's existing `target/` build directory. Never create parallel target directories or run builds in parallel.
- Prefer source and test inspection before expensive compilation. When a focused test fails, inspect the surrounding code and test assumptions before retrying.
- Formatting checks are allowed.

## 2. Source refs and history facts

The confirmed source ref is `feature/picker-gradients-parity`, tip `58ebc8d28e17db9c93e1c5ebffe06947e1dec93d` (`Improve picker dialogs and style presets`).

| Ref | Commit |
|---|---|
| `main` | `958e138cb9951cad6ee621dfc02ef7d3b69eb40b` |
| `feature/picker-gradients-parity` | `58ebc8d28e17db9c93e1c5ebffe06947e1dec93d` |
| Merge base | `d95fdf3181c01ad41e95456091a394b105a9afb2` |

`git rev-list --left-right --count main...feature/picker-gradients-parity` reports `18762 131`. From the merge base, the path comparison reports 5,080 paths changed on main, 146 on the feature branch, and 79 overlapping paths. This is substantial history and architecture divergence. The path overlap is not a merge-conflict count; it demonstrates why a routine branch merge is the wrong implementation model.

The working branch `feature/picker-merge` was created from main. The research workspace was clean before the planning documents were created. No source merge, cherry-pick, build, or test has been performed.

The operator has also cloned Craft locally at `C:\Users\Manuel\Documents\GitHub\craft-libs` (sibling directory to PhotoCraft). The checkout was inspected and found clean on `main`, tracking `origin/main`, at `55ce4428befed485269e463db4d0494982e5768f` (2026-12-06). This is the current upstream source checkout available for direct inspection and, if explicitly needed, coordinated local development. PhotoCraft itself remains pinned to Craft revision `fa00c191092c35b8ce355801a48cdc611d02e817`; do not change that pin merely because the newer clone is available.

## 3. Integration architecture

### 3.1 Preserve the PhotoCraft browser as a coherent subsystem

The feature browser should be brought into main substantially intact under `crates/ui-egui/src/pickers/`. Preserve the internal module relationships and domain models first; then adapt the outer boundaries to main's current app state, commands, rendering, panels, and dependency APIs.

The key design point is that the feature browser owns PhotoCraft asset semantics. It is not merely a different visual skin for Craft's generic preset browser.

The feature hierarchy supports:

- Mixed peers: assets/cards and groups can be ordered together at each hierarchy level.
- Nested groups with path-based identity.
- Per-level custom ordering and persisted hierarchy/open state.
- Distinct drop destinations: before, after, prepend into a group, and append into a group.
- Multi-object selection and movement while preserving relative order.
- Selection snapshots/anchors, inline item and group rename, and sequential rename flows.

The framework preset browser's inspected model does not express all of these rules. Its preset/group constraints and its `Gap { key, insert }` / `Onto` host drop model do not encode all of the feature's distinctions. In particular, a display-order gap is not interchangeable with the feature's semantic distinction between appending within a group's children and placing an object after that group's subtree. Keep the custom hierarchy, identity, and drop-resolution model as the source of truth.

Use the framework browser or picker components where their behavior matches a surface's requirements. They remain useful for compatible rendering primitives and picker/popover patterns, but must not be made the authoritative model for hierarchy-heavy PhotoCraft asset surfaces.

### 3.2 Use main's current application and Craft infrastructure

Main's engine, application, workspace, panel registry, and framework integration are authoritative. The feature branch's older UI shell, app-owned docking, and vendored UI framework are not migration targets.

Main currently depends on the external `craft` facade and related crates from `https://github.com/storytold/craft-libs` at revision `fa00c191092c35b8ce355801a48cdc611d02e817`. The operator has made a local clone available at `C:\Users\Manuel\Documents\GitHub\craft-libs`, currently clean on `main` at `55ce4428befed485269e463db4d0494982e5768f`. Use this checkout to inspect real source, exports, feature gates, and compatibility when adapting PhotoCraft. Inspection of the exact pinned revision confirms that `crates/ui-shell/src/shell/document_window.rs` already defines and exports `DocumentWindowStyle` alongside `DocumentWindow`; the local newer `main` retains that API. Therefore, the stated window-style requirement does not by itself require a dependency bump; keep main's existing pin unless a concrete integration need is found at the API boundary. Remove the feature branch's `vendor/craft-ui` folder and its path dependency; do not copy it into main.

The Craft checkout's `AGENTS.md` adds repository-specific constraints that matter if Craft itself needs changes: Craft is a shared Rust library repository, not a place for PhotoCraft app code; Storytold git dependencies should use one revision merged on Craft `main`; a dependency revision move should be its own PR; and checks should be scoped to changed crates (`cargo fmt --check`, `cargo clippy -p <crate> --all-targets -- -D warnings`, and `cargo test -p <crate>`). Its standards also require checking relevant issues/PRs and recent main changes before coding, and prohibit copying third-party product code/assets/wording. These rules apply to work performed in the Craft repository; they do not replace the operator's stricter PhotoCraft test/runtime constraints.

Retain main's current:

- `craft` dependency/facade and current framework integration patterns.
- Docking behavior in `crates/ui-egui/src/panels/panel_docking.rs`.
- Panel registry, workspace state, saved layouts, visibility, floating/tab activation, and layout migration.
- Main app shell and window host. Add the required window-style integration through the external dependency rather than reviving the old feature docking/window implementation.

The feature picker surfaces should be hosted inside main's current panel/workspace architecture. Keep picker-domain state and behavior in the picker subsystem; keep window lifetime, docking, panel registration, and workspace persistence in main's app/framework layer.

### 3.3 Preserve main's engine split and command contracts

The feature branch has the older monolithic engine under `crates/engine/src/`. Main has moved implementation into `crates/engine-core`, `crates/engine-paint`, and `crates/engine-vector`; `crates/engine` is a facade with command registration and re-exports.

Never restore the old engine tree or replace current engine files wholesale. Map feature-only semantics into the appropriate current crate and preserve main's command IDs, argument/result types, identity rules, persistence, and error behavior. The UI adapters should target main's current command contracts.

## 4. Concrete source map and migration units

### 4.1 Feature picker tree

The feature branch contains 40 Rust files and 22,855 lines under `crates/ui-egui/src/pickers/`. The inspected breakdown is:

| Feature subtree/file | Files / lines | Responsibility and integration treatment |
|---|---:|---|
| `browser/` | 23 files / 14,005 lines | Carry as the core browser subsystem: asset projection, hierarchy, identity, selection, actions, drag/drop, context/panel menus, dialogs, inline rename and UI tests. Preserve internal module boundaries and adapt host/render/app access. |
| `adapters/` | 7 files / 4,139 lines | Carry as the asset-domain layer: brush projection, brush picker, brush actions, gradients, patterns, swatches and tests. Adapt engine calls to main. |
| `state.rs` | 1,847 lines | Carry the picker state model and persistence behavior as a coherent unit; integrate with main's application preference lifecycle and add migration/serde compatibility. |
| `panels.rs` | 1,478 lines | Carry picker panel composition and route it through main's panel registry/workspace. |
| `shell.rs` | 490 lines | Carry shared picker shell/presentation and adapt to current Craft/window style and theme APIs. |
| `recents_bar.rs` | 323 lines | Carry shared recent-item presentation and behavior; retain main brush-specific recent behavior as a regression requirement. |
| `search.rs` | 165 lines | Carry shared search behavior and state integration. |
| `footer.rs` | 153 lines | Carry footer controls and route actions through current adapter/command contracts. |
| `picker_panel_menu.rs` | 156 lines | Carry PhotoCraft-specific menu behavior and integrate with main panel/menu APIs. |
| `preset_previews.rs` | 88 lines | Carry preview helpers where they remain compatible with main rendering and texture lifetimes. |
| `mod.rs` | 11 lines | Rewire module exports in main. |

The feature picker tree has approximately 18,871 lines outside explicitly named test files and 3,984 lines in `*_tests.rs` / `*tests.rs` files. There are 412 `#[test]` cases in the picker tree. Test functions embedded in production modules are additional to the named test-file line count.

### 4.2 Browser internals to retain together

The `browser/` modules are interdependent and should not be selectively dismantled. The principal files are:

- `asset_browser.rs` (1,469 lines): browser composition and UI.
- `browser_actions.rs` (1,279): browser action processing.
- `browser_interaction.rs` (415): interaction behavior.
- `data.rs` (637): projected browser data and persisted ordering/hierarchy data.
- `dragging.rs` (623) and `dragging_model.rs` (593): drag interaction and semantic drop destinations.
- `hierarchy.rs` (250), `hierarchy_model.rs` (256), and `hierarchy_utils.rs` (156): hierarchy representation and operations.
- `path_identity_model.rs` (907) and `identity.rs` (127): path-aware identity and resolution.
- `selection.rs` (106) and `selection_operations.rs` (49): selection state and operations.
- `context_menu.rs` (846), `panel_menu.rs` (562), and `popup_dialogs.rs` (1,169): PhotoCraft browser actions and dialogs.
- `inline_rename.rs` (94), `groups.rs` (152), and `items.rs` (47): rename and item/group operations.
- `browser_ui_tests.rs` (3,502) and `action_tests.rs` (320): substantial behavior coverage.

Port these as a unit. Changes should be concentrated at integration seams: app/context access, asset data projection, engine command calls, framework widgets, texture/preview access, theme/icons, panel routing, and persistence lifecycle.

### 4.3 Feature adapters and picker state

The adapter modules are not interchangeable generic widgets. They translate PhotoCraft's asset models and engine commands into browser items and actions. Retain the adapter boundaries for brushes, gradients, patterns, and swatches. Shapes, Styles, and Tool Presets also have existing feature/main surface behavior that must be covered in the capability/regression inventory, even where they use shared or inline adapters rather than dedicated files.

The feature `state.rs` includes per-panel display modes, search visibility/query, recent identities and visibility, selected group/path, custom order and hierarchy state, multi-selection snapshots/anchors, inline rename and sequential rename state, and brush-picker presentation preferences. Bring this state model forward without blindly replacing main's whole app `UiState`. Integrate it as picker-owned state and connect it to main's established preference load/save lifecycle.

### 4.4 Main integration points and retained baseline

The following main files are directly relevant to integration and must be inspected/updated as boundary adapters rather than discarded indiscriminately:

| Main path | Current responsibility | Retention rule |
|---|---|---|
| `crates/ui-egui/src/panels/preset_browser.rs` | Craft preset browser host, event/command mapping, previews and app-specific behavior | Keep compatible framework use and main-specific behavior; route hierarchy-heavy surfaces to custom browser where required. |
| `crates/ui-egui/src/panels/preset_browser/tests.rs` | Main preset-browser mapping and UI behavior tests | Keep all still-relevant tests; adapt only tests whose component host is deliberately replaced. |
| `crates/ui-egui/src/panels/preset_panels.rs` and submodules | Preset panel wrappers and per-panel state | Preserve panel-specific behavior and map panels to the new shared browser/adapters. |
| `crates/ui-egui/src/tools/brush_picker.rs` | Brush picker host, field/popover lifecycle, recent and command integration | Preserve main-only brush popup behavior; replace only the presentation/data path proven equivalent. |
| `crates/ui-egui/src/panels/brush_panel/brushes.rs` | Brush panel UI and framework brush-picker integration | Retain main behavior while adapting the feature brush browser. |
| `crates/ui-egui/src/panels/brush_panel/tests.rs` | Brush panel tests | Keep as regression baseline. |
| `crates/ui-egui/src/panels/brush_panel/brushes_drop_group_tests.rs` | Brush group/drop behavior | Keep and extend for feature hierarchy semantics. |
| `crates/ui-egui/src/panels/swatches_ui.rs` | Main swatches UI | Preserve main swatches behavior and compare it with feature adapter before deciding replacement boundaries. |
| `crates/ui-egui/src/panels/registry.rs`, `panels.rs` | Panel registration and routing | Keep main registry/workspace; register integrated feature panels through it. |
| `crates/ui-egui/src/state.rs` | Main app UI state | Keep main app state architecture; embed or connect picker-owned state without replacing unrelated fields. |
| `crates/ui-egui/src/prefs/prefs_ui/startup.rs` and preference modules | Preference startup/restore lifecycle | Connect picker restore/save and migrations through main lifecycle. |
| `crates/ui-egui/src/panels/panel_docking.rs` | Dock/workspace integration | Retain main implementation. |

The selected main baseline files above total approximately 5,633 lines. This is a measured subset for orientation, not a deletion estimate: it includes shared state, registry and test files that will remain, as well as picker presentation that may be replaced or adapted.

## 5. Main behavior that must not regress

Main's current implementation is not a placeholder. It already has real functionality and tests. Treat these as explicit regression contracts:

### Brush picker and brush panel

- Escape behavior and restoration of typed values.
- Open/close lifecycle and focus behavior.
- Brush size/hardness validation and range-alert behavior.
- Gear menu actions.
- Recent brush selection and recent-state persistence.
- Shared brush picker entrypoint behavior for canvas right-click and options-bar usage.
- Brush group creation, rename/move/drop behavior, and panel-specific commands.

Relevant main tests include `brush_picker_escape_tests.rs`, `brush_picker_gear_menu_tests.rs`, `brush_picker_range_alert_tests.rs`, `brush_picker_recent_tests.rs`, `panels/brush_panel/tests.rs`, and `panels/brush_panel/brushes_drop_group_tests.rs`.

### Preset browser and other asset surfaces

- Existing event-to-engine-command mappings.
- Existing per-panel preset selection and apply behavior.
- Canvas drop zones and asset application behavior.
- Thumbnail and texture-cache lifecycle behavior.
- Gradient/pattern/style/shape/tool-preset panel-specific actions and menus.
- Existing swatches operations and panel behavior.

Relevant main coverage includes `panels/preset_browser/tests.rs`, preset panel tests, gradient panel thumbnail/double-click tests, tool preset tests, and panel-specific menu tests.

### Workspace and panels

- Panel registration, visibility, tab activation, floating, saved layouts, and layout migration.
- Docking/window lifetime and current window-style behavior.
- Panel menu/command routing and restoration after restart.

Main's panel docking/workspace tests remain part of the regression inventory. The feature branch's old docking tests are not a substitute.

## 6. Engine and asset-contract integration

### 6.1 Styles model delta

The feature branch's `crates/engine/src/presets/styles.rs` contains fields absent from main's `crates/engine-core/src/presets/styles.rs`:

- `effects_included` and `effects_enabled`.
- `effects_reference`.
- `blending_included`.
- `excluded_channels`.
- `blend_if`.
- `advanced` blending settings.

Feature style creation also accepts `includeEffects` and `includeBlending`, and the feature implementation handles optional blending-channel, Blend If, and advanced blending data. Main's model currently contains effects, blend mode, fill opacity, and opacity, but not all of these additional fields.

This is a genuine engine-model compatibility gap. Preserve main's engine module split and current model behavior, then port the missing semantics into `engine-core` (or the correct current owner) if the integrated picker/style workflow depends on them. Preserve serialization defaults and compatibility for existing saved styles. Add tests for round-trip serialization, create/apply behavior, omitted optional fields, and legacy style data. Do not copy the feature file over main's model.

### 6.2 Brush and other preset commands

The feature branch's old `brush_preset_cmds.rs` and other preset command modules must be mapped by command behavior to main's current command implementation, including `crates/engine-core/src/cmd/brush_preset_cmds.rs` and the current preset modules. Retain main command IDs and contracts where present. Add only missing feature semantics; do not create duplicate command layers.

### 6.3 Name collisions and identity

The feature branch has `presets/collisions.rs` with case-insensitive uniqueness and repair helpers. Main has current uniqueness helpers and command validation. Compare exact behavior before porting: case sensitivity, suffix format, preservation of existing names, import/repair behavior, and group-vs-item scope. Browser path identity must remain distinct from an engine preset key where the same key can exist in different source groups.

### 6.4 Persistence

Keep the feature browser's custom ordering/hierarchy and picker preference semantics. Connect them to main's preference lifecycle, add serde defaults, and provide explicit migrations for any serialized format that must remain readable. Preserve main's current saved workspace and panel layout formats. Picker asset hierarchy and application docking layout are separate persistence domains and should remain separate.

## 7. Craft dependency, window styles, icons and theme

### Craft dependency and window styles

Remove `vendor/craft-ui` and all `craft_ui::*` imports/path dependency usage from the integrated code. Use the external `craft` dependency already used by main. Its current pinned revision already provides `DocumentWindow` and `DocumentWindowStyle`; keep that revision pinned and reproducible unless a concrete required API is absent. Adapt the custom picker shell and panel host to the current Craft APIs. Do not bring back the feature branch's old docking implementation or app-level window model.

### Icons

The feature branch changes `icons.rs` and `icon_data.rs` substantially; the direct diff for those modules is approximately 529 insertions and 115 deletions. The icon helper APIs are coupled to the feature's vendored Craft UI. Keep main's current icon catalog and framework registration as the baseline. Inventory the glyphs required by the carried picker tree, map to existing main/framework icons, and port only genuinely missing picker-specific assets/mappings. Update paths and API usage as part of the coherent picker integration.

### Theme

Main's Craft theme/tokens and app theme are authoritative. The feature's old theme module and constants should not overwrite them. Adapt the custom browser's semantic states (selection, hover, drag source, drop target, disabled, empty, thumbnail/list modes, recent strip and popup surfaces) to main's current theme/token API. Retain main theme tests and add picker state coverage where needed.

## 8. Test migration and regression approach

The feature picker tree contains 412 test cases and 3,984 lines in explicitly named test files. The largest is `browser/browser_ui_tests.rs` at 3,502 lines; `browser/action_tests.rs` has 320 lines and `adapters/brushes_tests.rs` has 162 lines. These tests are valuable evidence of expected behavior, but geometry, host setup, and framework assumptions must be adapted to main.

The migration rule is not to discard the feature tests. Preserve the behavior coverage and port tests alongside their subsystem where practical. Update only the harness, host construction, command stubs, geometry acquisition, and app integration necessary for main. Retain all main tests as regression coverage, even when a test file or component implementation is reorganized.

Prefer invariant-based assertions for selection, path identity, item/group ordering, exact drop destination, emitted command, applied asset, persisted state, focus/rename behavior, popup lifecycle, and workspace restoration. Use geometric assertions when geometry is itself the contract, and derive coordinates from the integrated layout rather than carrying over stale constants.

Implementation validation sequence:

1. Run formatting on changed Rust files.
2. Run focused browser model/action tests after the browser tree is integrated.
3. Run focused adapter tests by asset family.
4. Run focused persistence/migration tests.
5. Run main brush picker, brush panel, preset panel, swatches, and panel/workspace regression tests in small batches.
6. Run a focused app compile/check after code and tests have been batched.

Use `-j 2`, one `target/` directory, and no parallel build/test invocations. Do not run full suite or CI unless requested.

## 9. Merge execution sequence

### Stage 1 — Establish the dependency and integration base

- Use the confirmed source ref, `feature/picker-gradients-parity`.
- Keep main's external Craft pin; its `DocumentWindow` / `DocumentWindowStyle` API is already present at the pinned revision.
- Keep main's engine split, app shell, theme, workspace, panel registry and docking implementation.
- Remove the vendored Craft UI from the planned incoming file set.

### Stage 2 — Bring in the picker subsystem as a unit

- Copy/adapt the feature `pickers/` tree as a coherent set: browser, adapters, state, panels, shell, recents, search, footer, menus and previews.
- Preserve the internal browser models and test organization.
- Resolve compile-time integration at the subsystem boundaries rather than rewriting the browser architecture.

### Stage 3 — Connect PhotoCraft asset models and commands

- Connect each adapter to main's current asset types and command contracts.
- Preserve brush, gradient, pattern, swatch, shape, style and tool-preset behaviors from both branches.
- Port required engine-only semantics into the current engine crates, including the identified Styles model delta where required.

### Stage 4 — Host panels and windows in main

- Register and route integrated picker panels through main's registry/workspace.
- Adapt picker window/panel styling to the external Craft dependency's window-style support.
- Retain main docking, saved layouts, floating/tab activation, and panel command behavior.
- Reconcile app state and preference persistence without replacing unrelated main state.

### Stage 5 — Complete visual and regression integration

- Map picker glyphs into main's icon catalog and picker states into main's theme tokens.
- Preserve feature picker behavior tests and all main regression tests.
- Run focused tests in batches and fix integration regressions before considering the merge complete.

## 10. Expected diff size

### Measured source basis

| Source area | Measured size |
|---|---:|
| Feature `pickers/` total | 40 files / 22,855 lines |
| Feature browser | 23 files / 14,005 lines |
| Feature adapters | 7 files / 4,139 lines |
| Feature picker state | 1,847 lines |
| Feature picker panels | 1,478 lines |
| Feature shell | 490 lines |
| Feature explicitly named test files | 3,984 lines |
| Feature picker test cases | 412 tests |
| Feature `vendor/craft-ui` | 23 files / 5,639 lines to exclude |
| Selected existing main picker/integration files | approximately 5,633 lines |

### Working estimate for the integrated patch

| Patch component | Estimated insertions / rewrites | Estimated deletions |
|---|---:|---:|
| Browser, hierarchy, identity, drag/drop, menus and dialogs | 11k–14k | 1k–3k |
| Asset adapters, picker state, panel composition, shell, search, recents and footer | 6k–8k | 1k–2k |
| Ported/adapted feature tests and new main regression tests | 3k–5k | 0–1k |
| Main app integration, preference migration, panel routing, Craft window styles, icon/theme adapters | 1k–3k | 0.5k–1.5k |
| **Planning envelope** | **21k–30k** | **2.5k–7.5k** |

The practical expectation is roughly 20k–27k insertions and 3k–7k deletions for the initial integration, with net growth of approximately 13k–24k lines. The wider component envelope allows for tests and adapters that may be rewritten more extensively once integrated. External dependency revision changes and any engine-model extension are additional and are not included in the line estimate.

This is intentionally a substantial patch. The feature picker implementation alone is approximately 18.9k non-test lines. Main's selected existing picker-related baseline is approximately 5.6k lines, but much of that includes behavior, tests, shared state, panel registry, and workspace integration that must remain. Consequently, the expected deletion count is not the whole main picker baseline: only superseded presentation/data paths should be removed, while regression behavior and main infrastructure remain.

## 11. Completion criteria

The integration is complete when:

- The feature's PhotoCraft-specific browser hierarchy, path identity, custom ordering, multi-selection, exact drop semantics, rename, menus, dialogs, search, recents and display modes operate in main.
- Brushes, Gradients, Patterns, Swatches, Shapes, Styles and Tool Presets have their required feature behavior without losing existing main behavior.
- Main's brush picker lifecycle, validation, recent behavior, panel commands and drop behavior remain intact.
- Main's engine split and command registration remain intact; required feature-only engine semantics are represented in current crates and serialized compatibly.
- The vendored `vendor/craft-ui` implementation and stale `craft_ui` imports are gone from the integrated application.
- Main's existing external Craft pin provides `DocumentWindow` / `DocumentWindowStyle`, and main's docking/workspace/panel registry remain the host architecture.
- Picker state and legacy preference data restore safely; saved workspace/panel layouts continue to work.
- Main icon/theme foundations remain intact with all required picker visuals mapped.
- Feature picker test coverage is carried forward in adapted form and main regression tests pass in focused batches.
- The application builds successfully using the single `target/` directory.

## 12. Research state

The current work is source inspection and planning only. No application source files have been modified, no branch merge/cherry-pick has been performed, and no build or test has been run. The only working-tree additions are the documents in `merge-research/`.
