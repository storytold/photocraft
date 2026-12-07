# Picker capability and regression matrix

## Purpose and source refs

This matrix records observed picker behavior and the integration treatment for carrying the feature's substantial PhotoCraft browser into main. It is not a proposal to replace the custom browser with the framework preset library.

Inspected refs:

- Main: `958e138cb9951cad6ee621dfc02ef7d3b69eb40b`.
- Feature: `58ebc8d28e17db9c93e1c5ebffe06947e1dec93d` (`feature/picker-gradients-parity`).
- Craft revision currently pinned by main: `fa00c191092c35b8ce355801a48cdc611d02e817`.
- Local Craft checkout: `C:\Users\Manuel\Documents\GitHub\craft-libs`, clean `main` at `55ce4428befed485269e463db4d0494982e5768f` when inspected.

No build or tests have been run as part of this matrix. Statements below distinguish observed source behavior from integration treatment.

## 1. Surface-by-surface integration matrix

| Surface | Feature implementation | Existing main implementation | Integration treatment |
|---|---|---|---|
| Brushes | Shared custom browser plus brush adapter/projection, brush panel and popup integration; supports the feature hierarchy, path identity, custom ordering and browser interactions. | `tools/brush_picker.rs`, `panels/brush_panel/brushes.rs`, engine command adapters and dedicated brush picker/panel tests. | Bring the custom browser and brush adapter forward. Integrate with main brush values/commands and panel host. Preserve main popup lifecycle, Escape/value restoration, range validation, gear actions, recents and brush group/drop behavior. |
| Gradients | Custom browser adapter with PhotoCraft gradient rows/actions and shared hierarchy/order behavior. | Framework preset browser and gradient panel/picker integration in `panels/preset_browser.rs` and preset panel modules. | Use the custom browser where the feature's hierarchy and ordering rules apply. Retain main gradient apply, canvas-drop, thumbnail, texture-cache and picker behavior. Keep compatible framework popovers where they already satisfy the interaction. |
| Patterns | Custom browser adapter with pattern-specific rows/actions and shared browser behavior. | Framework preset browser/picker and pattern panel integration. | Bring forward the adapter and shared browser behavior; preserve main pattern commands, panel menu/footer policy, picker behavior and canvas/apply semantics. |
| Swatches | Dedicated feature adapter (744 lines) with browser projection, swatch-specific actions and presentation. | Main `panels/swatches_ui.rs` (602 lines) with existing swatches UI and application behavior. | Compare and combine at the surface boundary. Do not delete the main swatches panel wholesale. Preserve every main swatch operation while adopting feature browser capabilities and adapter behavior. |
| Shapes | Feature uses shared/inline adapter behavior rather than a dedicated adapter file; picker/browser behavior is covered through shared modules. | Main framework preset browser/picker and shape panel integration. | Retain main shape commands and panel behavior. Use the custom browser for any feature-specific hierarchy/order/selection behavior required by the asset browser; keep framework popovers where they meet the product behavior. |
| Styles | Feature uses shared/inline picker behavior and has expanded style creation/application data semantics. | Main framework preset browser/panel and current `engine-core` `StylePreset` model. | Preserve main style panel and command behavior; integrate feature picker UX. Reconcile the feature-only stored effect/blending fields in the current engine model rather than replacing main's engine file. |
| Tool Presets | Feature uses shared/inline browser and picker behavior. | Main framework preset browser and tool preset panel/commands. | Preserve main tool-preset commands, file operations, panel menus and apply behavior. Bring in shared browser capabilities where they are required; retain framework-based popovers when compatible. |

## 2. Feature browser behavior to preserve

These are capabilities of the feature browser's models and UI, not assumptions that the framework already supplies them.

| Capability | Feature source | Required integration behavior |
|---|---|---|
| Mixed card/group peers at root and within each group | `browser/data.rs`, `hierarchy*.rs`, `path_identity_model.rs` | Preserve a single ordered sibling sequence containing both assets and groups at every level. |
| Nested groups and path identity | `browser/hierarchy.rs`, `hierarchy_model.rs`, `path_identity_model.rs`, `identity.rs` | Preserve full path-qualified identity and resolve actions against the correct source group. |
| Same key/name in separate branches | `identity.rs`, `path_identity_model.rs` | Do not collapse browser identity to a library-wide unique preset name/key. |
| Root items lifted from a source group | `hierarchy_model.rs`, `projection.rs`, `data.rs` | Preserve the root-item token and source-aware identity semantics. |
| Custom order and persisted hierarchy | `data.rs`, `hierarchy_utils.rs`, `state.rs` | Persist ordered mixed sequences, empty groups, and expanded/collapsed state; retain legacy data migration. |
| Exact drop destinations | `dragging_model.rs`, `dragging.rs` | Preserve `Before`, `After`, `Prepend`, and `Append` as distinct semantic destinations. |
| Stale-snapshot protection | `dragging_model.rs` | Reject a move if the hierarchy snapshot used to calculate the destination is stale. |
| Atomic multi-node moves | `dragging_model.rs`, `selection_operations.rs` | Resolve effective roots in visible order, subsume selected descendants under selected ancestors, and reject the entire move if any node cannot be accepted. |
| Selection and range/toggle semantics | `selection.rs`, `selection_operations.rs`, `browser_interaction.rs` | Preserve selection anchors, snapshots, multi-select and group selection behavior. |
| Inline and sequential rename | `inline_rename.rs`, `browser_actions.rs`, `state.rs` | Preserve item/group rename and queued rename flows. |
| Context/panel menus and popup dialogs | `context_menu.rs`, `panel_menu.rs`, `popup_dialogs.rs`, `picker_panel_menu.rs` | Preserve PhotoCraft-specific actions, confirmation behavior, and dialog keyboard semantics. |
| Display modes, search and recents | `state.rs`, `search.rs`, `recents_bar.rs`, `footer.rs` | Preserve per-panel display mode/search visibility/query and recent identity/visibility behavior. |
| Adapter-specific asset actions | `adapters/*.rs` | Keep asset-specific actions and map them to main's current command contracts. |

## 3. Hierarchy and drag/drop invariants

The following rules are encoded in the feature models and tests and must remain true after integration.

| ID | Invariant | Integration consequence |
|---|---|---|
| H1 | Root and every group contain one ordered mix of assets and groups. | Do not normalize the hierarchy to “all presets, then all folders”. |
| H2 | A card can be lifted from a backing group into the root sequence without losing its logical identity. | Browser identity must include source/path context rather than relying only on the engine key. |
| H3 | Group depth is bounded at 32; a move is rejected if the resulting subtree would exceed the limit. | Retain depth and subtree-height validation. |
| H4 | Identity is path-qualified; equal names may exist in different branches; opaque IDs are rekeyed on rename/move where required. | Do not impose library-wide name uniqueness as a substitute for identity. |
| H5 | `Before`, `After`, `Prepend`, and `Append` are distinct. Appending to a group's children differs from placing an item after the group's subtree. | Keep the feature's semantic drop target and resolution model. A flat display index alone is insufficient. |
| H6 | Multi-node moves use effective roots in visible order; selected ancestors subsume descendants; moves are atomic. | Preserve whole-move validation and stable relative ordering. |
| H7 | Persisted layout includes ordered mixed sequences, expanded-state semantics, empty groups and root-item tokens, with lenient legacy reads. | Keep picker hierarchy persistence separate from application docking layout persistence. |

### Framework boundary

The inspected Craft preset library/browser at main's pinned revision has a constrained preset/group ordering model. Its reorder rules distinguish preset-to-preset/group and group-to-group placement; it does not represent every mixed-peer move required by H1. Its host drop events use an index gap (`Gap { key, insert }`) or `Onto`, which does not by itself retain the feature's full container-aware H5 destination. Its library identity/name model also differs from the feature's path-qualified identity rules.

Consequently:

- Do not use Craft `PresetLibrary` as the authoritative PhotoCraft hierarchy or identity model.
- Keep the feature hierarchy, identity, data and drag-resolution models.
- Craft remains the application/window/panel infrastructure and can supply compatible rendering, menus, footer primitives, search/zoom controls and popover picker patterns.
- Where a framework browser is used, it must not override or simplify the feature hierarchy and drag rules.

## 4. Main regression inventory

These main behaviors remain required regardless of how much picker presentation is replaced.

| Area | Main behavior to retain | Existing test coverage |
|---|---|---|
| Brush popup | Escape handling, typed-value restoration, open/close/focus lifecycle | `brush_picker_escape_tests.rs` |
| Brush validation | Size/hardness range validation and alert behavior | `brush_picker_range_alert_tests.rs` |
| Brush gear actions | Gear menu contents and action routing | `brush_picker_gear_menu_tests.rs` |
| Brush recents | Recent brush behavior and state persistence | `brush_picker_recent_tests.rs` |
| Brush panel | Main brush panel actions and state | `panels/brush_panel/tests.rs` |
| Brush group/drop | Existing group and drop behavior | `panels/brush_panel/brushes_drop_group_tests.rs` |
| Preset browser | Main event-to-command mapping, per-panel behavior, canvas drop geometry and texture-cache behavior | `panels/preset_browser/tests.rs` and preset panel tests |
| Gradient/pattern/shape/style/tool presets | Existing asset apply, preview, panel menu and picker behavior | Main preset panel and surface-specific tests |
| Swatches | Existing main swatch operations and panel behavior | `panels/swatches_ui.rs` and associated app coverage |
| Workspace/panels | Registration, visibility, tab activation, floating, saved layouts and migration | Main panel docking/workspace tests |

Feature tests add coverage for browser-specific behavior; they do not replace these main regression tests.

## 5. Main integration points

| Main path | Integration responsibility |
|---|---|
| `crates/ui-egui/src/panels/preset_browser.rs` | Retain main-compatible framework host behavior and event/command mapping; do not make it the hierarchy source of truth. |
| `crates/ui-egui/src/panels/preset_panels.rs` and submodules | Map asset surfaces to the integrated browser/adapters while retaining panel-specific behavior. |
| `crates/ui-egui/src/tools/brush_picker.rs` | Preserve main popup/field lifecycle and connect the integrated brush adapter/browser. |
| `crates/ui-egui/src/panels/brush_panel/brushes.rs` | Host the integrated brush browser while retaining main brush panel actions. |
| `crates/ui-egui/src/panels/swatches_ui.rs` | Retain main swatch behavior and connect feature swatch adapter/browser capabilities. |
| `crates/ui-egui/src/panels/registry.rs`, `panels.rs` | Register and route panels through main's current workspace and registry. |
| `crates/ui-egui/src/state.rs` | Keep main app state; integrate picker-owned state without replacing unrelated state. |
| `crates/ui-egui/src/prefs/prefs_ui/startup.rs` and preference modules | Restore/save picker state and perform preference migrations through main's lifecycle. |
| `crates/ui-egui/src/panels/panel_docking.rs` | Retain main's Craft-backed docking/workspace implementation. |

## 6. Engine and persistence compatibility

### Styles

Feature `crates/engine/src/presets/styles.rs` stores `effects_included`, `effects_enabled`, `effects_reference`, `blending_included`, `excluded_channels`, `blend_if`, and `advanced` blending settings. It also handles include-effects/include-blending creation and optional blending data. Main `crates/engine-core/src/presets/styles.rs` has effects, blend mode, fill opacity and opacity, but not all of those stored fields. Port any required missing semantics into the current engine architecture with serialization defaults and compatibility tests; do not overwrite main's file.

### Other engine behavior

Map feature brush/preset commands to main's current `engine-core`, `engine-paint`, `engine-vector`, and engine facade APIs. Keep main command IDs/contracts when they already exist. Compare uniqueness/collision rules and import/export behavior before adding feature-only semantics. The feature's old engine layout is not a source tree to transplant.

### Persistence domains

Picker hierarchy/order/selection/display/search/recents state belongs to the picker preference model. Workspace docking and panel layout belong to main's workspace model. Keep these separate, add serde defaults, and preserve legacy picker preference reads where applicable.

## 7. Icons, theme and framework integration

- Remove the feature's `vendor/craft-ui` folder and `craft_ui::*` integration.
- Use main's existing external `craft` dependency pin; it already contains `DocumentWindow` and `DocumentWindowStyle`. Use the local Craft checkout for direct source/API inspection; do not bump the pin solely because the newer checkout exists.
- Keep main's panel/window host, workspace and docking behavior.
- Keep main's icon catalog and theme/token system. Map picker glyphs and semantic visual states into them; add only genuinely missing picker-specific assets.
- Do not transplant the feature's old theme or icon helper implementation wholesale because those helpers are coupled to the vendored UI layer.

## 8. Feature test inventory and porting treatment

The feature picker tree has 412 `#[test]` cases. Explicitly named test files contain 3,984 lines: `browser/browser_ui_tests.rs` (3,502), `browser/action_tests.rs` (320), and `adapters/brushes_tests.rs` (162). Keep their behavioral coverage and port/adapt the tests alongside the browser subsystem. Rewrite host construction, command stubs, and geometry acquisition only where main's architecture differs.

Use behavioral assertions for hierarchy, identity, selection, ordering, exact drop target, atomic moves, command mapping, applied asset, persistence, rename/focus, popup lifecycle and workspace restoration. Preserve geometry assertions where geometry is itself the behavior under test.

## 9. Integration sequence

1. Use the confirmed feature source ref and retain main's existing Craft pin unless a concrete missing API is identified.
2. Keep main's engine split, app shell, theme, workspace, panel registry and docking implementation.
3. Bring the feature `pickers/` tree into main as a coherent subsystem, including browser models and test organization.
4. Adapt app context, state ownership, preference restore/save, engine commands, rendering, icons and theme at subsystem boundaries.
5. Connect each asset surface and retain its main regression behavior.
6. Port required engine-only semantics into current engine crates, including Styles serialization/model compatibility.
7. Remove stale vendored Craft UI files/imports and complete window-style/panel-host integration.
8. Run formatting and focused test batches with `-j 2`, one `target/` directory, and no full-suite/CI run unless requested.

## 10. Scope and size reference

| Area | Measured size |
|---|---:|
| Feature picker tree | 40 files / 22,855 lines |
| Feature browser | 23 files / 14,005 lines |
| Feature adapters | 7 files / 4,139 lines |
| Feature picker state | 1,847 lines |
| Feature picker panels | 1,478 lines |
| Feature picker test cases | 412 |
| Feature explicitly named test files | 3,984 lines |
| Feature vendored Craft UI to exclude | 23 files / 5,639 lines |
| Selected main picker/integration baseline | approximately 5,633 lines |

The expected initial patch is approximately 20k–27k insertions and 3k–7k deletions, with net growth of roughly 13k–24k lines. See [merge-research.md](merge-research.md), section 10, for the component-level estimate and its basis.
