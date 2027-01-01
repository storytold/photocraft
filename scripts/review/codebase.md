# PhotoCraft reviewer's map

How the code connects, where state lives, and what to check when a PR touches each area. Built 2026-11-16, every
fact re-checked in code on 2026-12-25 at origin/main 25d9a58c068 and craft-libs 1e872cb47a. Code moves (a fifth of the
names here were gone after five weeks): check every fact you rely on against the reviewed head before citing it. Paths
are under `crates/ui-egui/src/` unless they say otherwise.

Sections: Input, tools and UI state · Commands, documents, automation and jobs · Document model, pixels and
rendering · Tests, actions and export.

## Input, tools and UI state

The most common trap: **there is no central "tool changed" hook**. Every piece of per-tool state must clean itself
up, and each path that changes the tool does a different part of the cleanup. `canvas/tools/mod.rs::tool_changed`
exists, but no tool switch calls it (see 3).

### 1. Which tool is "the tool"?
- `app.ui.tool`: the selected tool (`ui.inspect` > `tool`). There is no override field and no "effective tool" function.
- `canvas/tools/mod.rs::with_rig` picks what runs in a canvas pass, first match wins: the open dialog's armed pick
  (`dialogs/canvas_input.rs::armed`, active document only), an open Free Transform, a symmetry session, the selected
  tool's `Family`. `CanvasTools.gesture_pick` latches that choice for the gesture.
- On top, **only on a document's primary canvas** and without changing `ui.tool`:
  - Cmd = Move (`takes_command_stand_in`, `command_stand_in_now`). Not for Move, Hand, Rotate View, Crop,
    Perspective Crop, Slice and vector tools, an open type box or an open Free Transform.
  - Alt = Eyedropper (`cursor_policy::alt_eyedropper`) or the Clone Stamp/Healing source pick.
  - Momentary tools: Space Hand, Cmd+Space and Alt+Space Zoom (`canvas_tools.momentary.held()`).
- Held spring letters and the pen's eraser end **do** write `ui.tool`. `tool_memory::selected(app)` undoes both
  (`ui.spring.previous`, `stylus.tool_before_eraser`): the tool to persist and remember.
- `canvas_input::shown_tool(app)`: what the options bar shows. It is the Eyedropper while Fill, Stroke or Replace Color
  is open. The foreground/background Color Picker's dropper instead really sets `ui.tool = Eyedropper` and
  `disarm_dropper` puts the old tool back, unless a tool was chosen meanwhile (`tool_chosen`).

Review questions:
- Persistence needs `selected()`, the bar `shown_tool()`. Does an `app.ui.tool == X` check miss the Cmd Move, the Alt
  Eyedropper, the Space Hand, a dialog's pick or an open transform?
- Should a new tool take the Cmd or Alt stand-in, and does it on a second view, where stand-ins don't run?

### 2. Pointer pipeline: press, drag, release
Flow: `canvas.rs::canvas_view` > `canvas/document_display.rs::show` > `canvas/tools/mod.rs::run` > `ToolHost::run`
(craft-libs crates/ui-canvas/src/canvas/tool_host.rs) > `after_run`, which calls each family's `drain`. Then
`canvas_tool_menu::run` handles context menu requests.

- **`CanvasTool`** (craft-libs crates/ui-canvas/src/canvas/tool.rs): `press`, `drag`, `release`, `hover`,
  `cancel(reason)`, `key`, `regions`, `takes`, `cursor`.
  - `press` runs on the button-down pass, **not after the drag threshold**.
  - It returns `Claimed` (drag and release follow), `Done` (press spent, **no drag and no release**) or `Ignored`
    (offered to the stand-in whose key is held, else spent). A refused secondary press can open the context menu.
  - `drag` runs once per pass at the latest position, past the slop. A tool with `takes_every_move` gets each move,
    also inside the slop. A drag runs again when the view moved or the modifiers changed.
  - A release past the slop with no drag before it gets one final `drag` first.
- **Modifiers, per moment** (`phase_mods` in craft-libs crates/ui-contract/src/primitives/sensing.rs):

  | Call | `ToolPointer.mods` |
  |---|---|
  | `press` | the press event's |
  | `drag` | held in this pass; the release's if the button came up in the pass that started the drag |
  | `release` (a click too) | **the release event's** |
  | hover, cursor, key | `ToolContext.mods`: held now |

  - A tool that must honour "Alt at the press" stores it in `press` (e.g. `press_mods` in `vector_ui/host.rs`).
- **`Preflight`** (`canvas/tools/mod.rs`) wraps the selected tool. Primary press order: color HUD chord, quick pick,
  bucket click on the pasteboard, shape Alt sample, `refused` (hidden or locked target, rasterize prompt, group, clone
  without a source), adjustment brush Alt click, then the tool. A refusal returns `Done`. A dialog's pick skips it.
- **Ends without a release:** `cancel(reason)` instead. Causes: Escape, window focus loss, tool disabled, a second
  finger, the canvas not drawn for a pass (reported when it is shown again), a document switch (`HostChanged`).
  - Every tool with drag state needs `cancel` to drop it. Escape in a gesture never reaches `key`.
- **State borrow:** `run` takes `CanvasTools` out of the app for the pass. Code called from a tool sees
  `app.canvas_tools` **empty**. A nested `ToolScope::with_app` panics.
- **Mid-gesture tool change:** the family is chosen from `ui.tool` each pass, so writing `ui.tool` during a gesture
  hands the rest to another family. `spring_tools::tick` and `sync_eraser_tool` wait for `tools::in_gesture`.
- **Documents, panes, windows** (`canvas/document_windows.rs`):
  - A canvas is `CanvasHost { idx, window, view }`; `canvas_id()` keys its gesture state. Per-canvas egui ids need all
    three, not just `idx`.
  - A document can have several views (New Window for Document). `ui.views[idx]` is the **front** view, the others are
    in `ui.extra_views`. Use `view_of`/`view_mut`, not `ui.views[idx]`, for the view being drawn.
  - `CanvasHost::is_primary` = the document's own front view. It is **per document**: every open document has one, so
    a primary canvas can show a non-active document.
  - The `primary` argument of `canvas_view` is another thing: the active view of the main area, or `focused` in a
    floating window.
  - Tools run on every shown canvas; stand-ins, regions and the color HUD only on `is_primary`; Crop and dialog picks
    only on the active document.
  - A press on another pane activates it after the pass. A press in a floating window activates it **before** its
    tools run, so that press works on the new document.
  - The Eyedropper samples an inactive document without activating it (`sampling::in_inactive_document`).
  - `end_foreign_gesture` cancels a gesture begun on another document (`gesture_on`) at the next active canvas pass;
    `cancel_document_gesture(doc)` does it now.
- **Under a dialog:** its modal layer takes the press; Hand and Zoom still pass. Floating windows drop presses, keys
  and wheel under a modal but keep moves and releases.
- `document_area::each_pass` does the once-per-pass work (stylus flip, layer picker prune, crop on leave). It returns
  early in a Batch preview.

Review questions:
- Which moment's modifiers does the tool need, and does it store the press's when it reads them on release?
- Does `cancel` undo everything `press` and `drag` started (preview, command scope, `app` fields)?
- Does the press return `Done` where a release is still needed?
- Does it work in a floating window, in a second view of the same document and on a non-active pane?
- Is per-canvas state keyed by the whole `CanvasHost`?

### 3. Tool switches and the cleanup each path does
There is no observer. Cleanup happens in two ways.

**(a) The writer does it.** `tool_memory::select(app, tool)` is the canonical explicit choice. It:
1. commits a pending bucket mode (`options_bar::fill::commit_bucket_mode`)
2. clears `stylus.tool_before_eraser` and `ui.spring`
3. calls `frame_tool::clear` when leaving Frame
4. clears `last_stroke_end` (Shift-click anchor); `switch_stands` ends the Adjustment Brush's "Choose an object"
5. calls `move_hover::tool_switched`, sets `ui.tool`, calls `canvas_input::tool_chosen`
6. calls `ended_by_tool`: clears `artboard_tool.adding` and another tool's preset highlight

It does **not** cancel a running gesture. Some comments say `tools::tool_changed` cleans up on a tool switch (e.g.
`tools/type_path_placement.rs`); it runs only for document changes and layer transfer.

`select` is used by the toolbar, tool commands in `menus/invoke.rs`, `ui.set {tool}` and `ui.pointer {tool}`, tool
presets and `pen_resume`.

Other writers bypass it, each with a partial copy:

| Writer | Does | Leaves out |
|---|---|---|
| `input/shortcut_dispatch.rs::pick_tool` (letters) | bucket mode, stroke anchor, `ended_by_tool`; `switch_stands` and `tool_chosen` only when no spring starts | `frame_tool::clear`, `move_hover` |
| `input/stylus.rs::sync_eraser_tool`, to the Eraser | stroke anchor, `ended_by_tool` | the rest |
| the same, back to the tip | stroke anchor | the rest, `ended_by_tool` too |
| `input/spring_tools.rs::tick`, return | bucket mode, stroke anchor | the rest, `ended_by_tool` too |
| Color Picker dropper (`dialogs/canvas_input.rs`) | `ended_by_tool` | the rest |
| type edit start (`tools/type_tool.rs`, `type_tool/editing.rs`, `type_tool/pointer.rs`) | stores `ui.text_edit_return_tool` | the rest |
| Set Measurement Scale (`tools/analysis/dialogs.rs`) | sets Ruler, clears spring and eraser, restores the old tool at the end | the rest |

List them all: `git grep -n "ui\.tool = " -- crates/ui-egui/src apps` (most hits are tests).

**(b) Self-validation each frame.**
- `PhotocraftApp::sync_views` (`app/commands.rs`; start of `logic_frame` and after commands):
  - on a document change it resets the selected path, the canvas tool menu, Crop's Fill and a greyed gradient mode
  - then `cancel_stale` of the Pen draft, Direct Selection, type transform, CAM transform, distort, vector tools, and
    `object_finder::drop_stale_kept`. `distort_ui` checks the document only.
- `logic_frame`: commits a type edit when the tool is no longer a Type tool, `type_tool::end_if_left`,
  `transform_tool::end_if_left`.
- `document_area::each_pass`: `layer_picker::prune`, and `crop_ui::each_pass` for a pending crop on leaving.
- `tools::run`: closes lasso and fill outlines of other tools (`end_outlines_but`). `perspective_crop_ui::drain`
  cancels when the tool changed.

**`ui.spring`** (`input/spring_tools.rs`):
- It is written to JSON but never read back (`skip_deserializing`).
- It springs back only while `ui.tool == s.tool` and no type edit is open, and after a running gesture. A short tap
  or a tool picked another way stands.

**Per-tool brush** (`canvas/paint_mouse.rs::sync_tool_brush`):
- The swap is keyed on `ui.tool` against `ui.brush_tool`. It runs each `ui_body`, and right after `select` in the
  control and menu paths. Brush edits land in whichever brush is live at that moment.

Review questions:
- Does new transient state (a mode, a draft, a picker, a preview) get cleared on every route in the table, the spring
  return and the stylus flip back especially? Or does it store its tool, document and revision and cancel itself in
  `sync_views`?
- Does it survive a held letter or the eraser end, which are only temporary (`spring_tools::holds`)?
- Is a new writer of `ui.tool` going through `tool_memory::select`? If not, why not?

### 4. Options bar visibility
- `ui_body` (`app/frame.rs`) passes `options_shown = panels.options_bar && (!home || floating bar)` to the shell. The
  bar is absent on Home unless it floats.
- **The bar is memoized.** It replays its last run until `panels/region_versions.rs::options_bar` changes or input
  reaches it. App state it shows that is not in that version goes stale. `tool_options`, brush, colours, active
  document and commands are in it. Docked panels, status bar, toolbar and title bar have the same kind of version.
- **Logic placed only in the bar does not run while it is hidden or replayed**: clamping, reconciling, committing,
  alerts. Values can still change through `ui.set`, presets, a tool switch or Reset Tool.
- Keys: `shortcuts::handle` runs in `logic_frame`, before any panel draws. Escape is read last,
  `shortcuts::escape_keys` at the end of `ui_body`, after dialogs and windows. A new state that owns Escape must be in
  its "taken" list or claim the key. Canvas tools claim keys for the **next** pass.

Review questions:
- Is everything the bar or panel newly shows in its `region_versions` key, also when it changes without a command?
- Does the behaviour hold with the bar hidden, on Home, and with a tool switch while a field has focus?
- Is a clamp also applied where the value is restored or set (`tool_memory::sanitize`, `ui.set` parsing)?
- Does Escape close only the new popup, and not also cancel something under it?

### 5. Value fields and units
- The field is `craft::ui::text::NumberField` (craft-libs crates/ui-widgets/src/text/number.rs). App wrappers:
  `tools/option_cells.rs::NumberCell`, and `number_field`, `percent_field`, `whole_percent_field` in
  `panels/options_bar.rs`.
- **Plain typed numbers apply per keystroke.** Expressions, snapping fields, mixed fields and cleared text wait for the
  commit. `commit_typed` and `applies_on_commit` make every entry wait; `commit_outside_range` only an out-of-range one.
- Use the event kind, not "changed": `events.committed()` for a step that must run once. Live changes of a gesture
  coalesce into one history step through `history_keys::coalesce`; brush edits go through `brush_panel::commit_keyed`.
- Escape and Enter differ (`NumberKeys`):
  - options bar (`Bar`): Escape restores the value from before the focus and leaves; Enter commits and leaves
  - elsewhere (`Plain`): Escape restores the value from before the typing; Enter commits and keeps the focus
- Entries are held to the range. A stored value outside it is shown as it is, unless `clamp_display` is set. The
  range alert comes from the field's `out_of_range` output (`option_cells::range_alert`).
- A field that takes typed units needs a `unit_kind`; `.lengths(LengthUnits::new(..., ppi))` gives it a resolution
  (e.g. `panels/doc_props_ui.rs`).
- `edit_target` keeps a late commit from landing in a newly selected target.

Review questions:
- Does a caller run a command or a history step per keystroke or scrub step without a coalesce key?
- What happens on focus loss, Escape, Tab, or a tool, layer or document switch mid-typing?
- Can the range be reversed or NaN?
- Is the resolution taken from the right document?

### 6. Dialogs and document binding
- Dialogs live in `app.framework.dialogs` (`DialogHost`). Command dialogs are `HostedParamDialog`s opened by
  `dialogs.rs::params::open_param(app, key, fields, captured, build)`.
- `PARAM_FAMILIES` (`dialogs.rs`) routes by dialog key; **the first `owns(key)` wins**, the generic filter family is
  last. Hooks: `run` (OK), `check`, `cancel`, `footer`, `listing`, `document`.
- What a dialog remembers from its opening is `app.framework.captured[key]`, read with `params::captured`.
- **There is still no generic document binding.** Each family opts in:
  - `document` hook: the dialog closes with its document (`cancel_for_closed`). Smart filter, New Layer, Rename
    Layers, Manage Missing Fonts, history copy, data set import, analysis, File Info.
  - `check` against the captured document (and layer): OK is refused after a switch. Fill, Stroke, Equalize.
  - `app.with_document(captured, ...)`: runs on the original document. File Info, missing fonts.
  - Some dialogs outside these families keep a `DocId` of their own (guide layout, Color Picker, shape fill).
  - A family with none of these acts on `session.active()` at OK, the generic filter family too.
- OK: with a `check`, a refusal keeps the dialog open. **Without one, the dialog closes first and then `run` runs**,
  so an error there loses the user's input.
- Cancel goes to the family's `cancel` hook. A dialog with a preview or other side effects needs one.
- Prompts (`PROMPTS`) answer with their escape choice on cancel; one replaced by the host reaches no handler.
- Control: `ui.dialog.open/set/confirm/cancel/apply` (`control/dialogs.rs`). They take results at once, **without a UI
  frame**. `set` is refused while a child dialog is open. `apply` is only for Preferences. Old field names are mapped
  in `map_request`. Find and Replace, Match Font and Keyboard Shortcuts are outside the host.

Review questions:
- Is the target document or layer captured at open and checked at OK and in the preview?
- Does a new family sit above the generic ones in `PARAM_FAMILIES`, with its key owned by no earlier row?
- Can OK fail? Then it needs a `check`, so the dialog stays open.
- Does OK work when automation set the fields and no UI frame ran? Is Cancel symmetrical with OK?

### 7. UI state persistence and the control channel
- `UiState` (`state.rs`) is serde. Transient fields use `#[serde(skip)]` or `skip_deserializing` (spring, transform,
  layer picker).
- `#[serde(default)]` on a field gives the **field type's** `Default` (false, None), not the struct's. Fields that
  must default to true use `default = "yes"`.
- **Tool options, the selected tool, colours and per-tool brushes persist through `tool_memory.rs`.**
  - `persist` runs each frame, except while a pointer button is down, and stores only what differs from the default.
  - `restore` upgrades old keys, applies the saved fields one by one, then `sanitize` clamps numbers.
  - A new numeric `ToolOptions` field needs a `sanitize` entry, or a hand-edited file can start the tool with a value
    its control cannot produce.
- **`ui.set`** (`control/dispatch.rs::ui_set`):
  - A new field goes into `UI_SET_FIELDS` (`control/params.rs`, a fixed-size array) and the parser. Everything is
    validated before anything is applied; the tool is selected before per-tool settings.
  - Object fields go through `params::merged_object`: serialize, insert the patch keys, deserialize. That resets the
    struct's `#[serde(skip)]` fields. The merge is **shallow**: a nested object is replaced whole. `panels.task_bar`
    is merged on its own.
- **`ui.pointer`** drives the same `ToolHost` (`ToolHost::inject`), on the active document's primary canvas. All its
  events carry the same modifiers, and it **replies before the events run**.
- **`ui.inspect`** (`control/inspect.rs`) hand-picks what it reports. `toolOptions` is reported whole, so new fields
  there show up by themselves; any other new state does not (`ui.spring` is not reported).

Review questions:
- Does new state need to be persisted, skipped, shown in inspect, or made settable through `ui.set`?
- Do old settings without the key still load, with the intended default?
- Does a `ui.set` patch reset a skipped field or drop the rest of a nested object?

Not verified: where the whole `UiState` is written to disk; how the shell's Tab and full-screen hiding treats the
options bar.

## Commands, documents, automation and jobs

### 1. Engine command registry (`crates/engine-core/src/registry.rs`)
- `CommandSpec { id, label, menu, shortcut, params, enabled, run, journal }`. `command_spec!`/`cmd!` set
  `journal: true`; read-only queries are hand-built with `journal: false`. On a duplicate id the first wins.
- Tables: `crates/engine-core/src/cmd/` (`table/`, `*_cmds.rs`), `engine-paint/src/cmd/` (painting),
  `engine-vector/src/cmd/` (paths, shapes, comps, notes). `crates/engine` is a facade: `install.rs` joins tables and
  hooks; a new id goes into `install/command_ids.txt` (order of menu, palette, `command.list`; unlisted ids last).
- `command.list` sets `needsDocument` only with no document open and a reason starting "no document", "no active
  document" or "no open document": rewording a reason changes what agents see.
- **Unknown param keys are refused** (`param_check.rs`), read from the spec's `params` doc string. Exempt: docs with a
  top-level `…` or that do not parse, ids on a crate's `INCOMPLETE` list (may only shrink), `_`-prefixed keys,
  `coalesce`/`target`, `implied()` keys.
Review: a key `run` reads but the `params` doc lacks (refused, or silent for an INCOMPLETE id)? `enabled` agrees with
what `run` refuses? File-path params on the automation deny lists (section 5)? `panic_hunt` safe?

### 2. Execution (`engine-core/src/session/execute.rs`, `jobs.rs::Session::dispatch`)
Order: take `live_commit` → sync scratch state → `spec` lookup → `request_params` hooks → **`self.authorize` gate**
(nested commands too) → `AuthorizationScope` (thread-local, carries the gate into smart-object re-renders and workers)
→ `redirect` (Last Filter) → `validate_params` → **`before_command` hooks (the floating selection drops here)** →
`admit` → `spec.run` in `catch_unwind` (panic becomes `Err`) → job, or `after_command` + journal.
- **`admit`**: `color_channels::refusal`, `explicit_layer_enabled` (a documented `"layer":id` is judged on that layer),
  `precondition` (then `spec.enabled`), `job_conflict`, `hidden_target::refusal`, admit hooks. `precheck()` =
  validate + `admit`; complete only for `PRECHECKED` (`doc_state.rs`).
- **Floating selection** (`cmd/float_cmds.rs`): `admit` runs before the drop, so a refused command leaves the piece
  floating, and again after it. A refusal made only by `run` or the second `admit` **leaves the drop: a "Move" step and
  a moved selection** (rolled back only for exact Indexed Color, Fill, Crystallize's empty layer). `keeps_floating`
  lists `view.`, `window.`, `help.`, `prefs.` and a few ids.

**`Session::edit(label, f)` / `edit_with` is the only safe document mutation.** `f` runs on a copy; commit only on `Ok`.
**What `f` wrote outside the document (Session fields, services, disk) is not rolled back on `Err`.** It bumps the
revision and computes `last_damage`. `record == false` makes no step but still dirties.
- **Coalescing**: a step merges only if its `"coalesce"` key equals `st.coalesce`. Undo, redo, an unkeyed or an
  unrecorded edit end the run. **Consolidation** (`action_history.rs`): with `actions.create_single_history_state` a
  played action folds into one "Action: name" state per document; Clear History/purge stays a boundary.
- **History States** (`performance.historyStates`, 1..1000, default 50; `crates/ops/src/lib.rs`): the current state
  counts, so `max_states - 1` past states are kept, plus a byte budget; the History Brush source is never evicted. To
  take back a compound's step use `Session::rollback()` (restores evicted states), not `undo()`.
Review: mutation of `st.doc` outside `edit`? Two `edit`s = two steps, and a failure after the first? A refusal made in
`run` that belongs in `enabled`/`admit` (floating drop, menu state)? State ids or indices kept across eviction?

### 3. Revision, dirty flag, documents (`doc_state.rs`, `session/documents.rs`, `session/history.rs` in engine-core)
- `is_dirty()` = `revision != saved_revision`. `keeps_clean(before)` keeps a clean doc clean for selection-only
  changes. View-only changes use `bump_view_revision(!is_dirty())` or restore cleanness by hand (`mask_view_cmds`).
- Undo/redo bump the revision too, keep path and name, and return `false` while a job runs on the doc.
- `Session.docs` + `active: Option<usize>`. **Every `edit` acts on the active document.** `add_document` re-ids a
  colliding `DocId` and activates it. `close(index)` runs `document_closing` hooks and cancels its jobs. A loop with
  `set_active` must restore the previous document by id.
- Every `active_mut()` borrow moves the doc's `Tracked` revision that views key on: read through `active()` first.
Review: marked saved only after a successful write of the document itself (copy, failure, cancel, "wrote nothing" stay
dirty)? A view-only toggle dirtying a clean doc? A tab *index* kept across close/reorder instead of a `DocId`?

### 4. UI command path (`crates/ui-egui/src/app/commands.rs`, `menus.rs`, `menus/{invoke,state,enable_rules}.rs`)
- **`PhotocraftApp::run`**: prompts intercept; installs `automation_authorize` as `session.authorize` **only while
  `automation_input` is set** and no gate exists; then `run_command_at_depth`: end the Apply Data Set preview, cancel a
  stale vector edit, `automation_command`, commit an open Free Transform for `PRECHECKED` ids, intercepts (docking,
  smart SVG, transform, crop, type), then `actions.play` / view / `jobs_ui::run`, then `sync_command_side_effects`.
- **`jobs_ui::run` returns `Ok({"job":id,"pending":true})` with `app.background_jobs` on: the edit has not happened
  yet.** Default false (tests); the desktop app turns it on unless `PHOTOCRAFT_INLINE_JOBS`.
- **`menus::invoke`**: Perspective Crop block → `automation_command` → mode-change prompts → `type_box_preview::end_drag`
  → `enable_rules::refusal` → no-document and view-close refusals → **`discard_ui::intercept`** → `invoke_unguarded`.
- **The modal gate is not in `invoke`.** `menus::menu_gate` feeds `command_gate` (runtime: menus, keys) and
  `menus::allows` (control `execute_command`). Under a dialog only the `NAV_COMMANDS` and `updates.status` pass.
- **Enable rules**: menus and shortcuts read `menus::is_enabled` = shell rules (`enable_rules::disabled`, crop, view,
  type, transform), then the engine. `invoke` asks only `enable_rules::refusal`; `app.run`/`engine.execute` see only
  the engine's refusal. The engine's `disabled_reason` covers `precondition` + `job_conflict`, not `hidden_target`,
  param checks or admit hooks.
Review: `Ok` treated as done when it may be `pending`? A rule only in the shell that agents bypass, or only in `run` so
the menu stays live? A new entry point calling `app.run` past the modal gate or the discard intercept?

### 5. Control channel and the automation gate (`ui-egui/src/control.rs`, `control/`, `apps/photocraft/src/services.rs`, `crates/automation/src/workspace.rs`)
- **`control::handle`** installs `services.automation_authorize` for the request and restores it after: work done in a
  later frame no longer has it.
- **`engine.execute`/`ui.menu.invoke`** → `execute_command`: `menus::allows`, `automation_command`. `engine.execute` of
  an engine command calls the app's `run` with `programmatic_playback = true`: **bypasses the discard prompt and
  dialogs**. `ui.menu.invoke` and shell-only ids go through `menus::invoke`. `wait` (default) waits for a started job.
- **`ui.set`**: allowlist `UI_SET_FIELDS`; `UiSet::parse` validates everything before any apply. No engine gate.
- **`ui.dialog.set`** edits without the gate. **`ui.dialog.confirm`** judges `command_of` (`hosted_command`) with the
  fields. **A dialog whose OK, preview or sync touches files but whose key is no command needs its own row.** Previews:
  `automation_preview.rs::confirmed_as`, keep in step. `ui.dialog.apply` is Preferences only.
- **`ui.window.open`** is refused under a dialog, then calls `set_active` first: a failure leaves the doc switched.
- `app.open` → `automation_read`; `app.save` → `save_automation_typed`; **`app.quit`** sets `allow_close` (no prompt).
- **The gate is a deny list** (`authorize_engine_command`): `file.*` outside a safe list, `layer.smartObjects.*` outside
  an in-memory list, `params_contain_ambient_path`, `command_uses_ambient_path` (per id), profile commands, `prefs.set`
  sections that grant paths. Desktop adds `image.mode.*` outside `DESKTOP_MODE_CHANGES` and `measurementLog.export`.
  Headless/MCP use `authorize_engine_step`. Actions automation wrote keep a gate (`session.automation_gate`).
Review: a new command or param that reads/writes a path but escapes the deny lists? A UI path that decodes a user-named
file without the gate? A scratch `Session` made without copying `authorize` and `automation_gate`?

### 6. Frame order, save, close, autosave (`app/frame.rs`, `prefs/prefs_ui/save.rs`, `dialogs/discard_ui.rs`)
- `logic_frame` (also runs hidden/minimised): `sync_views` → **`drain_control`** → type/transform settling →
  `prefs_ui::tick` (load, recovery, persist, autosave) → `i18n::sync_context` → close decision → `jobs_ui::tick` →
  `shortcuts::handle` → opens and drops. `ui_frame` (real passes only): playback tick, panels, canvas, dialogs →
  `poll_file_dialog` → `issue_captures`.
- State that only the UI pass refreshes is stale for control requests in the same `drain_control` loop, and while no UI
  pass runs. `ui.inspect` should derive such values from current state.
- **Autosave** (timer: `craft-libs crates/platform/src/autosave/timer.rs`) writes each dirty document whose revision
  changed and has no write in flight; it discards the recovery copy once the doc is clean or gone.
- **Preview trap.** Whatever is in `DocState.doc` gets autosaved, saved, returned by `app.save`, counted by `is_dirty`.
  The pattern is a temporary document outside the session (`dialogs/adjust_preview.rs`). Apply Data Set swaps the
  session doc: autosave waits, and `end_preview` runs only from `run_command_at_depth` and `menus/invoke.rs`.
- `discard_ui.rs`: `DISCARDING` lists discarding commands; `close_decision` covers every exit route and waits for saves
  and prints; an open transform counts as dirty; `saved_document` releases the prompt only once the doc is clean.
Review: a new discarding command missing in `DISCARDING`? A reader of `doc` that can see a preview?

### 7. Jobs and Batch (`engine-core/src/jobs.rs`, `ui-egui/src/jobs_ui.rs`, `engine-core/src/cmd/file_cmds/batch_run.rs`)
- `apply_job` refuses "the document changed while it ran" unless the doc's `Arc` is still the snapshot
  (`Weak::ptr_eq`), and a closed doc unless the job committed. It applies on the job's document and layer selection,
  then restores the user's. `job_conflict` blocks journaled commands on that doc except `independent_of_document`.
- One atomic `state`: `CANCEL_REQUESTED`, `COMMITTED`, `WORK_FINISHED`. `commit()` = point of no return before an
  external effect. An `Ok` from a job cancelled meanwhile counts as cancelled, except jobs that report partial results
  (Batch: `"cancelled": true`). Batch Esc is a phase machine (`batch_before_write`, `batch_after_write`, ...).
- Folder Batch: a scratch `Session` per input (gate, prefs, colour settings copied). Open-documents Batch runs **inline
  on the live session**, switches with `set_active`, restores by id, marks a recorded Save as saved and puts the
  revision back on failure. Names are planned up front (`batch_naming`, `OutputClaims`).
Review: files written before a cancel kept in `files`? Output encoded with the chosen format, not the input's extension?
Long live-session work blocking the UI? New state a scratch session needs but does not get?

### 8. Preferences and i18n
- Saved in `config.toml` by `craft-libs crates/settings` (three-way merge with other instances); `preferences.json` is
  only imported while there is no `config.toml`. **Two migration paths** in `engine-core/src/prefs/saved.rs`: `migrate`
  (TOML, by version) and `parse_prefs_json` (old JSON). Loading is lenient (wrong type → default + `InvalidPref`);
  `set_saved_prefs` resets values later edits would refuse. A new bounded pref needs that and a range in
  `prefs/validate.rs`. Use `edit_prefs` (applies engine-side effects), not `prefs.edit`.
- `tl!(s)` translates with a thread-local language set each frame from `interface.language` (`"auto"`: the OS languages,
  `craft-libs crates/i18n`). Shell refusals from `menus::invoke` are `tl!` text too, so control clients can get them
  translated.
- **Lib unit tests (`cfg(test)`) are English.** **Integration tests (`crates/ui-egui/tests/it`) compile the lib without
  `cfg(test)`**: `auto` and the decimal separator follow the machine. They pin
  `app.session.prefs.edit(|p| p.interface.language = "en".into())` (as `crop_defaults.rs`) or assert no translated text.
Review: UI-text assert without the pin (in `tests/it`)? Decimal-separator dependence? A test that fails on a missing
translation (none may)? Logic matching a translated label or message?

## Document model, pixels and rendering

Engine code is split: `crates/engine-core` (session, registry, most `src/cmd/*`), `engine-paint` (brush, eraser, retouch),
`engine-vector` (path edit, comps, type styles), `engine` (install, integration tests). Paths below starting with `cmd/` are
under `crates/engine-core/src/`.

### 1. `crates/doc`
- `Layer`: `visible`, `locks`, `blend`, `opacity` (content + effects), `fill_opacity` (content only), `clipped`, `mask`,
  `vector_mask`, `effects`, `content`, `frame`, `psd_blocks`, `psd_id`, `psd_rect`, `fill_cache`, `link_group`,
  `excluded_channels`, `blend_if`, `advanced`, `video`, `xmp`, `generative`. `LayerContent`: Raster, Group, Adjustment,
  Fill, Text, Shape, Smart, **Filter** (a filter over the composite beneath it).
- `surface()` gives Raster pixels or the *cache* of Text/Shape/Smart; `surface_mut()` only Raster. Writing a cache is not
  editing the layer. **A layer that has a mask is not thereby a pixel layer**: `has_pixel_layer` exists three times:
  `engine-paint/src/cmd/retouch_cmds.rs` accepts "pixels or a mask" (groups, text, shapes with a mask pass),
  `eraser_cmds.rs` and `cmd/enabled.rs` only Raster.
- Background = `Document::background()` (the first layer, when it has the Background mark and `has_background_traits`: the locks alone do not make one), never by name.
- Groups: `Layer::group()` blends PassThrough; `Group { children, expanded, artboard, frame_stroke }`; `MAX_GROUP_DEPTH =
  100` (`.pcraft` save and load, PSD, ORA and KRA import enforce it).
- **Locks and visibility are inherited**: `Document::locks_at` / `effective_locks`, `shown_at`. Reading `layer.locks` or
  `layer.visible` directly misses the group's state.
- `LayerMask { surface, enabled, linked, density, feather }`: `reveal_all()`/`hide_all()` are GRAY8 surfaces whose **default
  pixel** is 1 or 0 (empty tiles are not "reveal"). `value()` applies density `1 - d*(1-v)`, 1 when disabled. **Feather is
  applied by the compositor.**
- Artboard = a **top-level** group with `Group.artboard = Some(Artboard { rect, background, preset })`;
  `Document::artboards()` looks only at `doc.layers`. `ArtboardBackground::rgba()` is sRGB, `None` = transparent.
- `Layer::duplicate` reassigns ids recursively, clears `psd_id`, keeps everything else (`link_group`, `xmp`).
Review: new field handled in `.pcraft`, PSD io, cross-document copy, move and colour conversion? Ancestor-aware
lock/visibility checks? Tile-less mask assumed to reveal? `match` on content with `_ =>` hiding Filter layers?

### 2. `crates/compose` (the CPU oracle)
- `composite_stack_at_with`: siblings bottom to top; a clipping group = base + following `clipped` layers; a clipped layer
  without base composites as ordinary; a hidden base skips its group. 8/16-bit: every visible adjustment or filter layer
  quantizes the backdrop (`adjustment_quantum`: 255 / 32768).
- `composite_layer_with`: Blend Clipped Layers as Group, channel restrictions, Blend If, knockout, then
  `composite_artboard_with` or `composite_layer_plain_with`.
- **Pass-through** children draw straight into the backdrop only with no frame, PassThrough, fill_opacity >= 1, no effects,
  no Blend If, no visible filter layer among the children, and not a clip base holding a visible adjustment; otherwise
  isolated (`render_content_with`).
- Filter layers (`filter_layer.rs`): the engine installs the renderer (`set_renderer`); without one the backdrop is
  unchanged. They recomposite the stack beneath past the tile by the filter's reach.
- Masks (`extents::mask_vals`) = pixel mask × vector mask; feathered masks use the canvas-wide cached
  `masks::combined_mask`; `masks::pixel_feather_reach` = halo to add to a mask edit's damage.
- **Effects source**: `effect_shape` = content alpha **with masks applied**, completed by a filled shape's outline;
  Transparency Shapes Layer off = the whole layer × masks; a fill layer's shape ends at the canvas.
  `advanced::effects_source` drops masks when the `*_mask_hides_effects` flags are set. `effects::margin` is the reach.
- **Artboard**: clip to `ab.rect ∩ backdrop`, blend the background in at **Normal, 100 %, outside the group** (ignores its
  blend, opacity, mask, effects), then the plain group, copy back. Nothing outside the board changes; the background never
  feeds the board's effects.
- Bounds (`extents.rs`): `layer_bounds` (artboard → rect, fill/filter/shapeless → canvas); `composite_bounds` (`None` = may
  draw anywhere, adds effect reach); `change_bounds` (`None` for adjustments and filter layers; **excludes the effect reach
  of enclosing groups**); `change_bounds_in` (in place, never translate it for a Move preview).
- **Effect pass order** (`effects/composite.rs::composite_with_effects_prepared_with`): exterior effects on `work` → layer
  pixels `lay` (premerged with `work` when `premerges_layer`) → interior effects, then the vector stroke (swapped when
  `stroke_under_interior`) → inside strokes → inner bevel → shape alpha (not when premerged) → outside strokes and outer
  bevel on `work` → merge `lay` into `work` (layer blend; by shape coverage when premerged) → `Both` bevel → `write_back` at
  layer opacity. The GPU planner (`gpu/src/plan/planner.rs::effects`, `effect_*`) mirrors this chain and returns
  `Unsupported` for what it cannot do (Stroke Emboss, noisy shadows/glows): a CPU change that neither mirrors nor refuses
  there splits screen and export.
- Other paths: `crates/gpu` (~1/255 of the CPU or `Unsupported` → CPU fallback; Multichannel, filter layers and CMYK ink
  blending refused in `plan.rs`, more in `setup.rs::supports`), `compose/cmyk.rs` and `gray_bands.rs` (gated by `supports`),
  `native_lab.rs`, `native.rs`. A semantic change in `composite.rs` may need a mirror or an exclusion there.
Review: a fast path keeping every guard (clipping, masks, text gamma, `LAB_MIX`, Transparency Shapes off)? A temporary
layer/group built by export, crop or preview helpers keeping the existing mask, effect-source flags and blend? Board
background outside the effect stack at Normal? A hard edge feathered by accident? A "Normal" shortcut taken only when every
child is Normal? Reach computed after adding the content? A mask copy failure treated as reveal-all? GPU/CMYK/Lab paths
updated or excluded? Enclosing groups' effect margins in damage?

### 3. Pixels (`crates/color`, `crates/raster`)
- `SampleType` = U8 | U16 | F32 (no F16). `ColorMode`: Bitmap, Grayscale, Indexed (stored as RGB, palette in
  `Document.color_table`), Rgb, Cmyk, Lab (normalised L/100, (a+128)/255, (b+128)/255), Multichannel, Duotone.
- `read_sample`/`write_sample` index raw bytes (panic out of range); integers clamp and round, NaN → 0; **F32 is stored
  unclamped** (HDR and NaN pass through: sanitize first).
- **Infallible reads (`read_region`, `read_region_into`, `read_samples_into`, `read_rgba_into`) return zero bytes for a
  spilled tile that cannot be read back.** `try_read_region` returns `AllocationError::ScratchRead`;
  `engine-core/src/allocation.rs::read_region` only guards the allocation, not the scratch read. **Export and encode code
  must use `Surface::try_*` or check `scratch_health()`**, or a scratch failure writes black/transparent pixels.
- `write_region` / `write_region_par` `assert_eq!` the length (panic path for input-sized data). `try_write_region` writes
  tile by tile: a late failure leaves earlier tiles written; stage on a copy (`s.edit`).
- `from_rgba_into` and `Color::in_mode` go through sRGB. `with_cmyk_space` is a **thread-local** profile scope; rayon
  workers must enter it themselves. Document conversions use `craft-cms` (craft-libs crates/cms).
Review: `u8`-only or 3-channel indexing (`px[3]` as alpha in Gray, `c[..3]` in CMYK)? 0..255 tolerances at 16/32f? CMYK/Lab
inks lost through sRGB? CMYK scope lost in a parallel loop? Indexed or Bitmap palette kept when painting
(`brush_cmds.rs::paint_color_table`), adding a background or flattening? Scratch failures propagated before bytes are
written?

### 4. Paths (`crates/vector`, `doc/src/vector.rs`)
- Subpaths fold with their `PathOp`. **`Path::effective_op(i)` is `Combine` for i == 0 whatever is stored** (and indexes
  directly: panics out of range). `PathOp::Join` puts a subpath into the previous component (`Path::components()`); the
  rasterizer uses `effective_op(c.start)` per component. An empty vector mask reveals everything (hides when inverted).
Review: copying, duplicating, reordering or deleting subpaths: does each op still mean the same at its new index (a copy of
subpath 0 keeps a stored op that becomes active; deleting subpath 0 promotes the next)? Join components kept? A path edit
that leaves `live` or `psd_raw` set?

### 5. Paint and targeting
- **`cmd/channel_cmds/targeting.rs::target_of`**: `"mask"`, `"filterMask"`, `"quickMask"`, `{"channel": i}`; **any other
  value silently becomes Pixels** (colour targets `{"color"}`/`{"colors"}` are read by `color_channels.rs`).
  `target_surface`: transparency lock only for Pixels; layer targets through `cmd/enabled.rs::paint_surface` (checks
  inherited locks; `surface_mut`, so non-raster pixels are refused, generative layers too). An eraser on a mask or channel
  paints the background swatch (`erase_with_background`).
- **Refusal texts are chosen per command id and per target kind.** A text written for one target (pixels) must not be shown
  for another (mask, channel, group); refusals a mask or channel target used to give must survive.
- Refusals before dispatch: `engine-core/src/hidden_target.rs::refusal` (command-id list `GATED`, plus `path.stroke`; an
  alpha target is refused only for the Eraser and Color Replacement) and `color_channels.rs::refusal` (needs Raster; refuses
  `newLayer`; with 2+ channels refuses move and transforms).
Review: new paint/retouch id in `GATED` (not listed today: `paint.patternStamp`, `paint.remove`, `paint.contentAwareMove`,
`paint.adjustmentBrush`)? Through `color_channels::refusal`? Preview and commit resolve the same target? Selected channels
validated against the *layer's* format?

### 6. Moving and copying layers
- `cmd/ops.rs::translate_layer` moves raster pixels, the layer mask **only if `linked`**, `effects.reference`, video frames,
  generative variations, text, smart objects, an artboard rect, groups recursively. **It does not move vector masks, shapes
  or frames:** `cmd/vector_cmds/shape.rs::translate_vectors` does (vector mask only if `linked`), and every move must call
  both. `layer_copy_cmds::translate_copies` calls both and also moves unlinked masks. Fill and adjustment content does not
  move. The `_wrapped` variants are for Pattern Preview.
- `cmd/layer_copy_cmds.rs::adapt_copies`: remaps `link_group`/`contents_id`, converts mode or profile
  (`convert_document_from`), depth, type resolution, styles (`adopt_text_styles`, destination wins), shapes.
  **`color_cmds.rs::convert_color` converts only colours whose `mode == from`.** `convert_layer_colors` misses a group's
  `frame_stroke`, `Layer.frame`'s stroke, a custom artboard background and adjustment params.
Review: both translate calls made, with the destination document as the snapshot? Copies remapped when a job lands?

### 7. `.pcraft` and PSD
- Loading uses exhaustive literals in `crates/format/src/convert.rs` (a new doc field fails to compile there). **The save
  side (`LayerM`/`ContentM` in `manifest.rs`, built by `layer_m`) is not forced** (only `AlphaChannel` is destructured): a
  field can load with a default and never save. Nested serde types saved by `clone()` need `#[serde(default)]` on new
  fields.
- PSD (`crates/io`): unmodelled blocks stay in `Layer::psd_blocks` minus `psd_import::REGENERATED`;
  `psd_export::content_blocks` reuses an adjustment/fill block only while it still parses to the current value; `lmfx` is
  dropped when effects change, a stale `lrFX` too. A saved path's `psd_raw` is reused only while it decodes to `path`. Is a
  stale raw block invalidated when a PR edits its field?
- **Text on export** (`psd_export.rs::type_blocks`/`type_tysh`): `psd_raw`, else a generated `build_tysh`; when neither
  exists the imported `TySh` is dropped and a "no TySh data" warning is given.
- `type_cmds.rs::store_render` sets `psd_raw` to `build_tysh`'s result, whose template is the old `psd_raw`: once it returns
  `None`, the reference application's extras are lost for every later rebuild.

## Tests, actions and export

**Shared code:** PSD, codecs, colour management, tablet input, action model and more come from craft-libs, all at one `rev`
in the root `Cargo.toml` (`craft-psd`, `craft-image-codecs` as `photocraft-codecs`, `craft-cms`, ...). Translation catalogs
live in storytold/craft-i18n (pinned in `craft-i18n.rev`). A PR that edits such parsing or rows here is aimed at the wrong
place.

### 1. Test infrastructure
- **ui-egui**: `tests/it/main.rs` links ~50 modules; most tests are unit tests under `src/**`. Usual setup:
  `PhotocraftApp::new(Session::new(), Default::default())`, `app.run("file.new", ..)`, `app.sync_views()`.
- **Real canvas vs direct calls**: canvas tests use `egui_kittest::Harness` with real `PointerMoved`/`PointerButton` events
  at `last_canvas_rect` (e.g. `tests/it/gpu_tests/live_stroke_canvas.rs`); unit tests show the area through
  `canvas/testing.rs::document_area`. `testing::tool_event` / `app.run` skip the view, press-path and hit-testing logic:
  they do not prove a pointer, modifier-timing, zoom or view fix. Does a test assert the history label, not just pixels?
- **Language, env**: pin with `i18n::language_scope(Lang::EN)`, `direction_scope`. `PHOTOCRAFT_LOCALE` is read without a
  test guard and cached (`text/src/cjk.rs`; nextest skips only the OS query); `PHOTOCRAFT_UI_DIRECTION` is ignored only
  under `cfg(test)` and cached in a `OnceLock` (integration tests see the developer's env). `set_var` in a test races
  parallel threads.
- **Fonts**: without `CRAFT_FONTS_DIR`, `photocraft_text::CRAFT_FONTS` is empty. A text-metric or snapshot test that needs a
  specific font must skip without it.
- **Translations**: without `CRAFT_I18N_DIR` the interface is English only; no test may fail because a catalog lacks a row
  (`cargo xtask i18n-report` only reports).
- **Temp dirs**: `tempfile` and `std::env::temp_dir()` both are common. **New write/export tests should own a
  `tempfile::TempDir` guard** (unique, removed on drop). A shared `temp_dir().join(name)`, even with the pid, is shared
  between the threads of one `cargo test` process and leaks files when the test fails.
- **GPU**: `photocraft_testkit::gpu_lock()` (process-wide mutex; on Linux keeps one Vulkan instance) and
  `crates/gpu/tests/it/main.rs`'s own `GPU_LOCK` + kept `instance()`. Every device test takes the lock on its first line;
  omitting it crashes WARP/Mesa under parallel `cargo test`. No adapter → skip (not allowed when `WGPU_BACKEND` is set).
- **nextest vs `cargo test`**: `.config/nextest.toml` = one process per test, `gpu` group capped at 4: all of photocraft-gpu
  and tests in modules named `gpu_tests` or `*_gpu_tests`. **A new device test outside such a module misses the cap.**
  `cargo test` shares statics, `OnceLock`s, thread-locals and env across threads; tests of process-wide state go in
  `crates/engine/tests/global_state/`.
- **panic_hunt** (`crates/engine/tests/panic_hunt.rs`, `#[ignore]`): every command × 8 param sets. `Session::execute`
  contains panics as `Err`, so a test asserting only `is_err()` does not prove no panic happened.

### 2. Generated docs and floors
- `crates/ui-egui/src/menus/parity.rs::FLOOR` only ever rises; `cargo xtask parity` regenerates `docs/parity-checklist.md`;
  `HEADLESS` marks there must stay current (`headless_marks_are_current`).
- `cargo xtask scorecard --check` fails when `docs/scorecard.md` is stale; the CI step only warns. A new
  scorecard row, pref field, crate root or menu item usually needs a regenerated scorecard.

### 3. Actions (`cmd/actions_cmds.rs`, `cmd/actions_edit_cmds.rs`, `engine-core/src/actions_record.rs`, `ui-egui/src/panels/actions/`)
- Model in craft-libs crates/automation/src/actions: `Action { name, steps, disabled, dialogs, set, color, automation,
  options }` (**no id**; names may repeat), `ActionList` (every edit bumps `revision()`), `ActionPlayer`. Limits: 100,000
  playback steps, nesting 16, Batch depth 4.
- Lookup: `resolve_call`: with `set`, that set's first action of exactly this name, no fallback; without, the first name
  match; a number = a row. Playback reads `ActionState::playable()` (a Batch's `called` list first).
- Numeric references are rewritten by `shift_action_calls` after inserts (`actions.play`, `file.automate.batch`,
  `file.automate.createDroplet`). `update_calls_after_delete` covers these and `actions.conditional` `then`/`else`;
  `rename_call` covers play, conditional and Batch without `steps`, **not** createDroplet. A call to a deleted action is
  marked `<key>Deleted` and refused.
- Recording (`portable`): the active single layer's id is dropped; other `layer` ids become unique names; a `layers` array
  is made portable only for `layer.renameLayer`, else it stays document-local ids.
- **Two players**: the engine `actions.play` (CLI, MCP, Batch; never waits) and the UI runner (`panels/actions/runner.rs`:
  `play`, `conditional`, `ShellRunner`), which pauses at dialogs, Stop steps and editors. A pause stores a `PausedPlayback`
  under a token; `resume` continues by `PlayRef` (name + set) and refuses when a paused action or
  caller (`played`) is no longer equal to its snapshot, or the automation gate changed.
- `.atn` (`cmd/atn_cmds/`): import maps events through `ev!` tables (`F(key, param, Kind)`); keys not in the table are
  dropped silently; `Mapped::Unsupported { harmless }` becomes `actions.photoshopStep`. `Descriptor::get` returns the first
  item with a key. Export: an adapter that refuses the params fails the save (or is skipped with `skipUnsupported`);
  commands without an adapter are kept as PhotoCraft library events when allowed. `fields_to` omits params not in the table,
  so a setting the event cannot hold belongs in `UNHOLDABLE` or `unless`.
Review: rename/delete/move rewriting every reference kind (`actions.play`, conditional `then`/`else` and their sets, Batch
and droplet `action`)? Same name in two sets? Continuations re-validated against the snapshot? Completed-step counts carried
across a pause? Fix needed in both players? New param reaching the `.atn` or refused? Lossy export refused, not written?
Repeated descriptor keys rejected?

### 4. Export and file output
- `cmd/file_cmds/save.rs::encode(doc, path_or_ext, ..)` → `photocraft_io::export_with` picks the encoder **by extension**.
  `save_doc(doc, path)` encodes by the path's extension; `save_doc_as(doc, path, format)` by `format`.
  `io/src/lib.rs::checked_stages` refuses output when scratch tiles became unreadable during that export, but code that
  flattens into a **new** document first and then encodes it is not covered by the source's check.
- `cmd/file_cmds/paths.rs`: `join(dir, name)` (uses `/`, keeps a trailing separator), `forward_slashes`, `sanitize` (no
  length cap; guards Windows device names), `stem`, `same_file`, `destination_identity`. `batch_naming.rs` caps names at 255
  bytes. **An empty `dir` makes `join` return a bare relative name**; deriving a folder with `path[..rfind('/')]` loses the
  root for `/x.pdf`; handle `\` and drive roots too.
- `atomic_write` (`crates/format/src/atomic.rs`, via `paths::write_file`) protects one file at a time; a multi-file
  all-or-nothing write exists only for small text files (`engine-core/src/prefs/files.rs::write_files_atomically`). A loop
  that writes file N after files 1..N-1 leaves them on disk when N fails: check every target first, and remove or report
  earlier outputs on a later failure.
- Batch (`batch_run.rs`): scratch session; `validate_flat_outputs` / `validate_error_log` stop overwriting inputs.
Review: encoder from the selected format, not the target's extension? Format token validated before it becomes an extension?
Writes bypassing `write_file`/`atomic_write`?
