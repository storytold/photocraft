//! Tool Presets: choosing a preset applies its tool and options; the + button stores the current tool's own options.

use photocraft_doc::vector::Path;
use photocraft_engine::presets::{PresetsExt, tools::ToolPreset};
use serde_json::{Value, json};

use super::run;
use crate::PhotocraftApp;
use crate::panels::preset_browser;
use crate::state::Tool;

/// Options a tool preset neither stores nor applies. The Gradient / Classic gradient mode sits outside
/// the reference application's tool presets (#17494), as does Constrain Path Dragging for Path Selection
/// and Direct Selection (#13279, #13214). Reset Tool still resets these two options. The internal stroke-group
/// memory belongs to preferences, not to any one tool's preset. Content-Aware Scale's remembered options are listed under
/// Move but are not a Move preset's: a Protect channel name belongs to one document, and Reset Tool on
/// Move keeps them (#30921).
const NOT_IN_PRESETS: &[&str] =
    &["gradient_classic", "path_constrain_dragging", "shape_stroke_memory", "content_aware_amount", "content_aware_protect", "content_aware_skin_tones"];

/// Resize Windows to Fit lives in Preferences › Zoom Resizes Windows, not in [`crate::state::ToolOptions`].
/// A Zoom preset still stores and restores it under this key (#18192).
const ZOOM_RESIZES_WINDOWS: &str = "zoom_resizes_windows";

/// The pattern the Paint Bucket fills with is the library's current one, not in [`crate::state::ToolOptions`].
/// A Paint Bucket preset whose Source is Pattern stores its id under this key (#31827).
const BUCKET_PATTERN: &str = "bucket_pattern";

/// The colour of new type, RGBA: a type preset stores the colour itself, not [`crate::state::TypeColor`] (#31825).
const TYPE_COLOR: &str = "type_color";

// Keep ordinary names as browser keys. Escape the reserved prefix and encode later occurrences.
pub(crate) fn row_key(name: &str, occurrence: usize) -> String {
    if occurrence == 0 && !name.starts_with("tool-row:") { name.to_owned() } else { format!("tool-row:{}", json!([name, occurrence])) }
}

pub(crate) fn row_parts(key: &str) -> (String, Option<usize>) {
    if let Some(encoded) = key.strip_prefix("tool-row:")
        && let Ok((name, occurrence)) = serde_json::from_str::<(String, usize)>(encoded)
    {
        return (name, Some(occurrence));
    }
    if let Some(encoded) = key.strip_prefix("tool-row:")
        && let Ok((name, occurrence, _)) = serde_json::from_str::<(String, usize, bool)>(encoded)
    {
        return (name, Some(occurrence));
    }
    (key.to_owned(), None)
}

/// The preset's name for the interface: the bundled presets keep English names in the engine and
/// in saved files, so the display name goes through the catalog while the row key stays as is.
pub(crate) fn display_name(key: &str) -> String {
    let (name, _) = row_parts(key);
    crate::i18n::t(&name).to_owned()
}

/// The key the Tool Presets panel gives the row `key` for one pass, when `key` has come to stand for another preset
/// ([`take_moved_rows`]).
pub(crate) fn moved_row_key(key: &str) -> String {
    let (name, occurrence) = row_parts(key);
    format!("tool-row:{}", json!([name, occurrence.unwrap_or(0), true]))
}

/// The tool preset list as last seen.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ToolRows {
    revision: Option<(u64, u64)>,
    changes: u64,
    rows: Vec<ToolPreset>,
}

impl ToolRows {
    /// How often the list changed, as [`rows_changes`] last counted.
    pub(crate) fn changes(&self) -> u64 {
        self.changes
    }
}

/// A number that moves when the tool preset list changes, unlike [`revision`], which every kind of preset moves: a
/// right-click that applies a Gradient preset sets the current gradient.
pub(crate) fn rows_changes(app: &mut PhotocraftApp) -> u64 {
    let now = revision(app);
    let seen = &mut app.ui.presets_ui.tool_rows;
    if seen.revision != Some(now) {
        let rows = &app.session.presets().tool_presets;
        let first = seen.revision.is_none();
        if first || seen.revision.is_some_and(|(source, _)| source != now.0) || seen.rows != *rows {
            seen.changes += u64::from(!first);
            seen.rows.clone_from(rows);
        }
        seen.revision = Some(now);
    }
    seen.changes
}

/// The keys that stand for another preset than when the Tool Presets panel was last drawn, once: a row of the same name
/// before them was deleted, say.
pub(crate) fn take_moved_rows(app: &mut PhotocraftApp) -> std::collections::HashSet<String> {
    let changes = rows_changes(app);
    let ui = &mut app.ui.presets_ui;
    if ui.tool_rows_drawn.as_ref().is_some_and(|drawn| drawn.changes == changes) {
        return Default::default();
    }
    let Some(drawn) = ui.tool_rows_drawn.replace(ui.tool_rows.clone()) else { return Default::default() };
    let before: std::collections::HashMap<String, &ToolPreset> = keyed(&drawn.rows).collect();
    keyed(&ui.tool_rows.rows).filter(|(key, row)| before.get(key).is_some_and(|old| old != row)).map(|(key, _)| key).collect()
}

/// Every preset of `rows` with its [`row_key`].
fn keyed(rows: &[ToolPreset]) -> impl Iterator<Item = (String, &ToolPreset)> {
    let mut counts = std::collections::HashMap::<&str, usize>::new();
    rows.iter().map(move |preset| {
        let count = counts.entry(&preset.name).or_default();
        let key = row_key(&preset.name, *count);
        *count += 1;
        (key, preset)
    })
}

/// Notes the row `name` a right-click menu is open on, with the [`rows_changes`] at its opening: a menu that stays open
/// on the same row keeps its first note.
pub(crate) fn observe_menu(stamp: &mut Option<(String, u64)>, name: &str, changes: u64) {
    if !stamp.as_ref().is_some_and(|(target, _)| target == name) {
        *stamp = Some((name.to_owned(), changes));
    }
}

/// A selected row and its uniqueness at the time its key was captured.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ToolSelection {
    key: String,
    row: ToolPreset,
    unique: bool,
    revision: (u64, u64),
    duplicate_rows: Option<Vec<ToolPreset>>,
}

/// The tracked library's source and write count.
pub(crate) fn revision(app: &PhotocraftApp) -> (u64, u64) {
    let revision = app.session.presets().revision();
    (revision.source, revision.count)
}

/// Capture the raw occurrence before any external command can change its ordinal.
pub(crate) fn remember_selection(app: &mut PhotocraftApp, key: &str) {
    let (name, occurrence) = row_parts(key);
    let presets = &app.session.presets().tool_presets;
    let selected = preset_index(presets, &name, occurrence.unwrap_or(0)).map(|i| {
        let row = &presets[i];
        let unique = !presets.iter().enumerate().any(|(index, preset)| index != i && preset == row);
        ToolSelection { key: key.to_owned(), row: row.clone(), unique, revision: revision(app), duplicate_rows: (!unique).then(|| presets.clone()) }
    });
    app.ui.presets_ui.tool_selection = selected;
    if app.ui.presets_ui.tool_selection.is_some() {
        app.ui.presets_ui.selected.insert("toolPresets".into(), key.to_owned());
    } else {
        app.ui.presets_ui.selected.remove("toolPresets");
    }
}

/// Follow a uniquely identifiable unchanged row through external library edits. Equal rows
/// cannot be distinguished after a write, so discard the selection in that case.
pub(crate) fn reconcile_selection(app: &mut PhotocraftApp) {
    let Some(key) = app.ui.presets_ui.selected.get("toolPresets") else {
        app.ui.presets_ui.tool_selection = None;
        return;
    };
    // A key set without a row of its own, or with a row captured for another key, stands for the row it names now.
    // The brush picker's Escape is not such a case: `restore_selection` sets the key together with its stored row.
    if app.ui.presets_ui.tool_selection.as_ref().is_none_or(|s| &s.key != key) {
        let key = key.clone();
        remember_selection(app, &key);
        return;
    }
    if selection_is_current(app) {
        let observed = revision(app);
        if let Some(selection) = &mut app.ui.presets_ui.tool_selection {
            selection.revision = observed;
        }
        return;
    }
    let next = app.ui.presets_ui.tool_selection.as_ref().filter(|s| &s.key == key && s.unique).and_then(|s| {
        let current = &app.session.presets().tool_presets;
        let mut matches = current.iter().enumerate().filter(|(_, p)| *p == &s.row);
        let (index, found) = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        let occurrence = current[..index].iter().filter(|p| p.name == found.name).count();
        Some(row_key(&found.name, occurrence))
    });
    match next {
        Some(key) => remember_selection(app, &key),
        None => {
            app.ui.presets_ui.selected.remove("toolPresets");
            app.ui.presets_ui.tool_selection = None;
        }
    }
}

/// The highlight and the row it is on, for [`restore_selection`].
pub(crate) fn snapshot_selection(app: &mut PhotocraftApp) -> Option<ToolSelection> {
    reconcile_selection(app);
    app.ui.presets_ui.tool_selection.clone()
}

/// Puts a highlight back on the row it was on, not on the row that now has its occurrence: it follows the row through
/// changes made meanwhile, and stays off when the row can't be told apart ([`reconcile_selection`]).
pub(crate) fn restore_selection(app: &mut PhotocraftApp, selection: ToolSelection) {
    app.ui.presets_ui.selected.insert("toolPresets".into(), selection.key.clone());
    app.ui.presets_ui.tool_selection = Some(selection);
    reconcile_selection(app);
}

/// A menu can be invoked before the next paint reconciles a changed library.
pub(crate) fn selection_is_current(app: &PhotocraftApp) -> bool {
    let observed = revision(app);
    app.ui.presets_ui.tool_selection.as_ref().is_some_and(|s| {
        Some(&s.key) == app.ui.presets_ui.selected.get("toolPresets")
            && (s.revision == observed
                || (s.revision.0 == observed.0 && s.duplicate_rows.as_ref().is_some_and(|rows| *rows == app.session.presets().tool_presets)))
    })
}

fn preset_index(rows: &[photocraft_engine::presets::tools::ToolPreset], name: &str, occurrence: usize) -> Option<usize> {
    photocraft_engine::presets::tools::preset_index(rows, name, occurrence)
}

pub(crate) fn row_params(key: &str) -> Value {
    let (name, occurrence) = row_parts(key);
    json!({"preset": name, "occurrence": occurrence.unwrap_or(0)})
}

pub(crate) fn renamed_row_key(key: &str, canonical_name: &str) -> String {
    if row_parts(key).0 == canonical_name { key.to_owned() } else { row_key(canonical_name, 0) }
}

/// A delayed action must still refer to the same occurrence in the same library.
/// Equal rows can shift into the same ordinal after a deletion. Compare the whole
/// ordered list and its source, while allowing writes to unrelated preset metadata.
pub(crate) fn dialog_snapshot(app: &PhotocraftApp) -> Value {
    json!({"source": revision(app).0, "rows": app.session.presets().tool_presets})
}

pub(crate) fn dialog_matches(app: &PhotocraftApp, snapshot: &Value) -> bool {
    *snapshot == dialog_snapshot(app)
}

pub(crate) fn row_index(app: &PhotocraftApp, key: &str) -> Option<usize> {
    let (name, occurrence) = row_parts(key);
    photocraft_engine::presets::tools::preset_index(&app.session.presets().tool_presets, &name, occurrence.unwrap_or(0))
}

/// A chosen tool change clears the highlight; temporary tools keep the selected tool.
/// A clicked preset already names the tool it switches to, so it stays selected.
pub(crate) fn clear_other_tool_selection(app: &mut PhotocraftApp) {
    let mut current = crate::tool_memory::selected(app);
    // A letter held while the pen's eraser end is down gives back the Eraser, which itself gives back this tool.
    if current == Tool::Eraser {
        current = app.stylus.tool_before_eraser.unwrap_or(current);
    }
    if current == Tool::Eyedropper
        && let Some(crate::dialogs::canvas_input::DropperTool::Replaced(tool)) = app.dialog_dropper_tool
    {
        current = tool;
    }
    let other_tool = app
        .ui
        .presets_ui
        .selected
        .get("toolPresets")
        .and_then(|name| row_index(app, name).map(|i| &app.session.presets().tool_presets[i]))
        .and_then(|preset| Tool::from_name(&preset.tool))
        .is_some_and(|tool| tool != current);
    if other_tool {
        app.ui.presets_ui.selected.remove("toolPresets");
    }
}

/// Whether a tool preset is selected and still in the library, which a reset, a replace or a delete takes it out of.
pub(crate) fn selected_exists(app: &PhotocraftApp) -> bool {
    app.ui.presets_ui.selected.get("toolPresets").is_some_and(|name| app.session.presets().tool_presets.iter().any(|preset| &preset.name == name))
}

/// Whether a tool preset is still selected but no longer in the library. A selection that is gone, because a tool
/// switch dropped it, is not one: nothing is left to clear.
pub(crate) fn selected_is_missing(app: &PhotocraftApp) -> bool {
    app.ui.presets_ui.selected.contains_key("toolPresets") && !selected_exists(app)
}

/// The tool presets the Tool Presets panel and the options bar's tool preset picker list, as (name, tool name): with
/// Current Tool Only on, the current tool's alone.
pub(crate) fn listed(app: &PhotocraftApp) -> Vec<(String, String)> {
    let only = super::current_tool_only(app);
    let current = app.ui.tool;
    keyed(&app.session.presets().tool_presets)
        .filter(|(_, preset)| !only || Tool::from_name(&preset.tool) == Some(current))
        .map(|(key, preset)| (key, preset.tool.clone()))
        .collect()
}

/// What `ui.inspect` reports of the options bar's tool preset picker (#16796): whether it is open, Current Tool Only,
/// the presets it lists and its size in points the last time it was shown (#19786; `null` before that). A row is
/// applied with `ui.click` on its accessible name.
pub(crate) fn inspect_picker(app: &PhotocraftApp) -> Value {
    let presets: Vec<Value> = listed(app).into_iter().map(|(name, tool)| json!({"name": row_parts(&name).0, "tool": tool})).collect();
    let size = app.ui.tool_preset_picker_size.map(|size| json!({"width": size.x, "height": size.y}));
    json!({"open": app.ui.tool_preset_picker, "currentToolOnly": super::current_tool_only(app), "presets": presets, "size": size})
}

/// A pick of the preset `name` in the options bar's tool preset picker: it becomes the selected tool preset
/// and [`select`] applies it.
pub(crate) fn pick(app: &mut PhotocraftApp, name: &str) {
    select_row(app, name);
}

/// Apply a tool preset through the same command as the control channel.
pub fn select(app: &mut PhotocraftApp, name: &str) -> bool {
    run(app, "tool.presets.select", json!({"preset": name, "deferBrush": true})).is_some()
}

/// Apply a picker or browser row key, including its encoded occurrence.
pub(crate) fn select_row(app: &mut PhotocraftApp, key: &str) {
    let mut params = row_params(key);
    params["deferBrush"] = json!(true);
    if run(app, "tool.presets.select", params).is_some() {
        remember_selection(app, key);
    }
}

/// Run the registered command against the destination tool's brush. Commit the tool switch and
/// remember the outgoing brush only after the engine accepts the preset.
pub(crate) fn run_selection(app: &mut PhotocraftApp, params: Value) -> photocraft_engine::Result<Value> {
    run_selection_with_action_brush(app, params, false)
}

/// Replay a tool preset from a desktop Action, leaving a matching recorded brush step to apply it.
pub(crate) fn select_for_action(app: &mut PhotocraftApp, mut params: Value, defer_brush_to_next_step: bool) -> photocraft_engine::Result<Value> {
    params["deferBrush"] = json!(defer_brush_to_next_step);
    run_selection_with_action_brush(app, params, defer_brush_to_next_step)
}

fn run_selection_with_action_brush(app: &mut PhotocraftApp, params: Value, defer_brush_to_next_step: bool) -> photocraft_engine::Result<Value> {
    let preset = params["preset"].as_str().and_then(|name| {
        let occurrence = match params.get("occurrence") {
            None | Some(Value::Null) => 0,
            Some(value) => usize::try_from(value.as_u64()?).ok()?,
        };
        photocraft_engine::presets::tools::preset_index(&app.session.presets().tool_presets, name, occurrence)
            .map(|index| &app.session.presets().tool_presets[index])
    });
    let tool = preset.and_then(|preset| Tool::from_name(&preset.tool));
    let preset_has_brush = preset.is_some_and(|preset| preset.options["brush"].is_object());
    // A bundled preset names only the options that differ from the tool's defaults: the rest go back to them (#31884).
    let bundled = preset.is_some_and(photocraft_engine::presets::tools::is_bundled);
    let brush_has_no_owner = tool.is_some_and(|tool| !crate::paint_mouse::has_brush_picker(tool)) && preset_has_brush;
    // The engine can apply an explicit preset brush for any tool. When the destination has no brush,
    // run against a temporary copy so the editor's previous tool keeps the brush it still owns.
    let previous = brush_has_no_owner.then(|| {
        let tools = &mut app.session.tools;
        let temporary = tools.brush.clone();
        (
            std::mem::replace(&mut tools.brush, temporary),
            tools.brush_rev,
            tools.brush_gesture.take(),
            tools.current_preset.clone(),
            tools.current_preset_occurrence,
            tools.pending_preset_entry.clone(),
        )
    });
    let outgoing = tool.and_then(|tool| {
        let (brush, saved) = crate::paint_mouse::brush_for_tool(app, tool)?;
        Some((tool, std::mem::replace(&mut app.session.tools.brush, brush.into()), saved))
    });
    let before_reset = tool.filter(|tool| bundled && preset_has_brush && crate::paint_mouse::has_brush_picker(*tool)).map(|tool| {
        let fresh = crate::paint_mouse::fresh_brush(tool, &app.session.tools.brush);
        std::mem::replace(&mut app.session.tools.brush, fresh.into())
    });
    let outgoing_preset = outgoing
        .as_ref()
        .map(|_| (app.session.tools.current_preset.clone(), app.session.tools.current_preset_occurrence, app.session.tools.pending_preset_entry.clone()));
    let preset_name = params["preset"].as_str().unwrap_or_default().to_owned();
    let defer_brush = defer_brush_to_next_step && !brush_has_no_owner && tool.is_some_and(crate::paint_mouse::has_brush_picker) && preset_has_brush;
    let staged_brush = defer_brush.then(|| (*app.session.tools.brush).clone());
    if let Some(base) = staged_brush
        && !app.session.stage_tool_preset_brush_base(&preset_name, base)
    {
        if let Some(brush) = before_reset {
            app.session.tools.brush = brush;
        }
        if let Some((_, live, _)) = outgoing {
            app.session.tools.brush = live;
        }
        if let Some((brush, revision, gesture, current, occurrence, pending)) = previous {
            let tools = &mut app.session.tools;
            (tools.brush, tools.brush_rev, tools.brush_gesture) = (brush, revision, gesture);
            (tools.current_preset, tools.current_preset_occurrence, tools.pending_preset_entry) = (current, occurrence, pending);
        }
        return Err(photocraft_engine::EngineError::Other("A deferred tool preset is already being validated".into()));
    }
    let brush_revision_before_command = app.session.tools.brush_rev;
    let result = crate::jobs_ui::run_typed(app, "tool.presets.select", params);
    app.session.clear_staged_tool_preset_brush_base(&preset_name);
    if let Some((brush, revision, gesture, current, occurrence, pending)) = previous {
        let tools = &mut app.session.tools;
        (tools.brush, tools.brush_rev, tools.brush_gesture) = (brush, revision, gesture);
        (tools.current_preset, tools.current_preset_occurrence, tools.pending_preset_entry) = (current, occurrence, pending);
    }
    let mut reply = match result {
        Ok(reply) => reply,
        Err(error) => {
            if let Some(brush) = before_reset {
                app.session.tools.brush = brush;
            }
            if let Some((_, live, _)) = outgoing {
                app.session.tools.brush = live;
            }
            if let Some((current, occurrence, pending)) = outgoing_preset {
                let tools = &mut app.session.tools;
                (tools.current_preset, tools.current_preset_occurrence, tools.pending_preset_entry) = (current, occurrence, pending);
            }
            return Err(error);
        }
    };
    let brush_applied_by_engine = app.session.tools.brush_rev != brush_revision_before_command;
    if let Some((current, occurrence, pending)) = outgoing_preset {
        let tools = &mut app.session.tools;
        (tools.current_preset, tools.current_preset_occurrence, tools.pending_preset_entry) = (current, occurrence, pending);
    }
    if let Some((tool, _, saved)) = outgoing {
        crate::paint_mouse::finish_brush_switch(app, tool, saved);
    }
    if let Some(tool) = tool {
        crate::tool_memory::select(app, tool);
    }
    if !brush_has_no_owner && (defer_brush || brush_applied_by_engine) && reply["options"].get("brush").is_some_and(Value::is_object) {
        app.session.tools.current_preset = None;
        app.session.tools.current_preset_occurrence = 0;
        app.session.tools.pending_preset_entry = None;
        app.session.tools.brush_changed();
    }
    let mut warnings = Vec::new();
    // A preset without `toolOptions` (or with null) has none to apply; one holding anything but an object cannot be read.
    let stored = reply["options"].get("toolOptions").filter(|o| !o.is_null()).cloned();
    if let Some(stored) = stored.or_else(|| bundled.then(|| json!({})))
        && !(stored.is_object() && apply_tool_options(app, tool, stored, bundled, reply["options"].get("foreground").is_some()))
    {
        // The tool is switched but the options did not decode (hand-edited, or from a newer build), so none of them
        // were applied: say so instead of reporting a plain success.
        warnings.push(tl!("The options of this tool preset could not be read. The tool keeps its current options.").to_owned());
    }
    if tool == Some(Tool::CustomShape)
        && let Some(stored) = reply["options"].get(CUSTOM_SHAPE).filter(|shape| !shape.is_null())
        && let Err(warning) = apply_custom_shape(app, stored)
    {
        warnings.push(warning);
    }
    if !warnings.is_empty() {
        // The rest of the preset is applied, so this is a notice, not a failed command. Whoever shows the reply (a
        // command's side results, an action's report) puts it in the status bar.
        reply["warning"] = json!(warnings.join(" "));
    }
    Ok(reply)
}

/// The key of a Custom Shape preset's `options` with the tool's shape: its name, its group and its path. The shape is
/// not in [`crate::state::ToolOptions`].
const CUSTOM_SHAPE: &str = "customShape";

/// What a Custom Shape preset stores of the tool's shape; `None` when the tool has no shape.
fn stored_custom_shape(app: &PhotocraftApp) -> Option<Value> {
    use photocraft_engine::presets::shapes;
    let groups = shapes::all_groups(&app.session);
    let ui = &app.ui.presets_ui;
    let (gi, ii) = preset_browser::shape_at_as(&groups, shapes::has_custom_shapes(&app.session), ui.shape(), ui.custom_shape_path.as_ref())?;
    let group = groups.get(gi)?;
    let shape = group.items.get(ii)?;
    Some(json!({"name": shape.name, "group": group.name, "path": shape.path}))
}

/// Makes the shape a preset stored ([`stored_custom_shape`]) the Custom Shape tool's. The shape is found by its path, so
/// it may have been renamed or moved, and another shape that got its name is not taken for it. When it is no longer in the
/// library the tool keeps its shape, and the message for the user is returned.
fn apply_custom_shape(app: &mut PhotocraftApp, stored: &Value) -> Result<(), String> {
    use photocraft_engine::presets::shapes;
    let name = stored["name"].as_str().unwrap_or_default();
    let groups = shapes::all_groups(&app.session);
    let keys = preset_browser::shape_keys(&groups, shapes::has_custom_shapes(&app.session));
    let path: Option<Path> = serde_json::from_value(stored["path"].clone()).ok();
    // Of several shapes with this path, the one with the stored name, then the one in the stored group.
    let found = path.and_then(|path| {
        groups
            .iter()
            .zip(&keys)
            .flat_map(|(group, keys)| group.items.iter().zip(keys).map(move |(shape, key)| (group, shape, key)))
            .filter(|(_, shape, _)| same_path(&shape.path, &path))
            .min_by_key(|(group, shape, _)| (shape.name != name, stored["group"] != group.name.as_str()))
            .map(|(_, shape, key)| (key.clone(), shape.path.clone()))
    });
    match found {
        Some((key, path)) => {
            let has_custom = shapes::has_custom_shapes(&app.session);
            let chosen = preset_browser::chosen_tool_key(&groups, has_custom, &key);
            // The shape found by its path stays the chosen one however its key moves.
            app.ui.presets_ui.custom_shape_path = Some(path);
            app.ui.presets_ui.custom_shape = chosen;
            Ok(())
        }
        None => {
            let template = "The custom shape \"{name}\" of this tool preset is no longer in the library. The tool keeps its current shape.";
            Err(crate::i18n::fmt(tl!(template), &[("name", name)]))
        }
    }
}

/// Whether two paths are the same outline. Saving a path as JSON can change the last digit of a coordinate.
fn same_path(a: &Path, b: &Path) -> bool {
    let near = |a: f64, b: f64| (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0);
    a.fill_rule == b.fill_rule
        && a.inverted == b.inverted
        && a.subpaths.len() == b.subpaths.len()
        && a.subpaths.iter().zip(&b.subpaths).all(|(a, b)| {
            a.closed == b.closed
                && a.op == b.op
                && a.knots.len() == b.knots.len()
                && a.knots.iter().zip(&b.knots).all(|(a, b)| {
                    [(a.anchor, b.anchor), (a.in_ctrl, b.in_ctrl), (a.out_ctrl, b.out_ctrl)].iter().all(|(a, b)| near(a.x, b.x) && near(a.y, b.y))
                })
        })
}

/// Cuts a preset's `path_options` to what `tool`'s preset holds. The Ellipse's gear shows the Path Options' Color and
/// Thickness alone (#13233): the others, the Rubber Band among them, are the Pen's.
fn keep_own_path_options(tool: Tool, path_options: &mut Value) {
    if tool == Tool::EllipseShape
        && let Some(path_options) = path_options.as_object_mut()
    {
        path_options.retain(|name, _| matches!(name.as_str(), "color" | "thickness"));
    }
}

/// Lays a preset's `stored` options over the current ones, or with `reset` over `tool`'s defaults. Returns `false` when
/// the merged options do not decode, in which case none of them are applied.
fn apply_tool_options(app: &mut PhotocraftApp, tool: Option<Tool>, mut stored: Value, reset: bool, foreground_included: bool) -> bool {
    // A preset saved by an older build holds the old option keys: read them once, here.
    crate::tool_memory::upgrade(&mut stored);
    if let Some(stored) = stored.as_object_mut() {
        crate::tool_memory::drop_unreadable_edges(stored);
    }
    let keys = tool.map(crate::tool_reset::option_keys);
    // A preset saved without a colour, or with a damaged one, leaves the colour of new type alone.
    let type_color = stored
        .as_object_mut()
        .and_then(|options| options.remove(TYPE_COLOR))
        .and_then(|value| serde_json::from_value::<[f32; 4]>(value).ok())
        .filter(|color| tool.is_some_and(Tool::is_type) && color.iter().all(|v| v.is_finite()));
    // A preset with a ratio or size of its own is a choice of it, also when that value is the stored one a selection's
    // frame ignores.
    let sets_crop = stored.get("crop").is_some_and(|crop| crop.get("ratio").is_some() || crop.get("size").is_some());
    let crop_before =
        if sets_crop && keys.is_none_or(|keys| keys.contains(&"crop")) { crate::crop_ui::shown_options(app) } else { app.ui.tool_options.crop.clone() };
    // Resize Windows to Fit is the preference, not a ToolOptions field (#18192): only a Zoom preset sets it.
    let zoom_resizes = stored.get(ZOOM_RESIZES_WINDOWS).and_then(Value::as_bool).filter(|_| tool.is_none_or(|tool| tool == Tool::Zoom));
    // A preset file may hold the id beside any Source: only the preset's own Pattern Source takes it.
    let pattern_source = tool == Some(Tool::PaintBucket) && stored.get("bucket_fill_pattern").and_then(Value::as_bool) == Some(true);
    let bucket_pattern = stored.as_object_mut().and_then(|stored| stored.remove(BUCKET_PATTERN)).filter(|_| pattern_source);
    let show_reference_point = stored
        .get_mut("transform")
        .and_then(Value::as_object_mut)
        .and_then(|transform| transform.remove("showReferencePoint"))
        .and_then(|value| value.as_bool())
        .filter(|_| keys.is_none_or(|keys| keys.contains(&"transform")));
    let sets_type_size = stored.get("type_size").is_some() && keys.is_none_or(|keys| keys.contains(&"type_size"));
    let sets_mask_mode = tool == Some(Tool::AdjustmentBrush) && stored.get("adjustment_brush_subtract").is_some();
    let sets_type = crate::type_tool::chosen_preset::sets_type_options(tool, &stored);
    let auto_erase_before = app.ui.tool_options.pencil_auto_erase;
    // A pen preset saved before Path mode had its own operation holds `pen_path_op` only: it used to
    // set the Path-mode operation too, so clear the current Path-mode pick and let it fall back to the
    // preset's value (#23962). A preset storing both keys keeps the stored pick, and other tools'
    // presets never touch the pen Path-mode pick.
    let old_pen_preset = matches!(tool, Some(Tool::Pen | Tool::FreeformPen | Tool::CurvaturePen))
        && stored.get("pen_path_op").is_some()
        && stored.get("pen_path_mode_op").is_none();
    let mut start = (*app.ui.tool_options).clone();
    if let Some(tool) = tool.filter(|_| reset) {
        crate::tool_reset::reset_options_except(&mut start, tool, NOT_IN_PRESETS);
    }
    let mut cur = serde_json::to_value(&start).unwrap_or_default();
    if let (Some(c), Value::Object(o)) = (cur.as_object_mut(), stored) {
        if old_pen_preset {
            c.remove("pen_path_mode_op");
        }
        for (key, mut value) in o {
            let field = key.as_str();
            if field == ZOOM_RESIZES_WINDOWS {
                continue;
            }
            if let Some(tool) = tool.filter(|_| crate::tool_reset::PER_TOOL_FIELDS.contains(&field)) {
                let own = crate::tool_reset::own_entry(&app.ui.tool_options, tool, field);
                let (Some((own, _)), Some(map)) = (own, value.as_object_mut()) else { continue };
                map.retain(|name, _| *name == own);
            } else if NOT_IN_PRESETS.contains(&field) || keys.is_some_and(|keys| !keys.contains(&field)) {
                continue;
            }
            if field == "path_options"
                && let Some(tool) = tool
            {
                keep_own_path_options(tool, &mut value);
            }
            if field == "spot_mode" && !value.as_str().is_some_and(photocraft_engine::retouch_cmds::spot_healing_mode_supported) {
                value = json!("normal");
            }
            match (c.get_mut(&key), value) {
                (Some(Value::Object(have)), Value::Object(set)) => have.extend(set),
                (_, value) => {
                    c.insert(key, value);
                }
            }
        }
    }
    let decoded = serde_json::from_value(cur);
    let applied = decoded.is_ok();
    if let Ok(mut opts) = decoded {
        crate::tool_memory::drop_default_edges(&mut opts);
        // A hand-edited preset may hold a Range or Exposure the options bar could never set.
        crate::tool_memory::sanitize_tone(&mut opts);
        // Not serialized: without it the Adjustment Brush would follow the active layer anew and drop the user's pick.
        opts.adjustment_brush_followed = app.ui.tool_options.adjustment_brush_followed;
        *app.ui.tool_options = opts;
        // A preset that includes its colour keeps it: the engine has set the swatches, and a grey or a colour
        // can't round-trip through the Subtract flag.
        if sets_mask_mode && !foreground_included {
            crate::adjustment_brush::apply_stored_mode(app);
        }
        // A preset that switches Auto Erase ends the Pencil's chain, as the options bar does.
        if app.ui.tool_options.pencil_auto_erase != auto_erase_before {
            app.last_pencil_auto_erase = None;
        }
        if sets_type_size {
            let size = app.ui.tool_options.type_size;
            crate::type_tool::remember_size_choice(app, size);
        }
        if let Some(color) = type_color {
            crate::type_tool::set_new_type_color(app, color);
        }
        if sets_type {
            crate::type_tool::chosen_preset::remember(app);
        }
        if let Some(show) = show_reference_point {
            crate::transform_tool::set_reference_point(app, show);
        }
        // Set here and not through `pattern.presets.select`, which is journaled as a step of its own. A
        // pattern no longer in the library leaves the current one.
        if let Some(id) = bucket_pattern.as_ref().and_then(Value::as_str)
            && app.session.patterns.items.iter().any(|pattern| pattern.id == id)
        {
            app.session.presets_mut().pattern = Some(id.to_owned());
        }
        // As the options bar does: a crop preset's ratio (or W x H) fits the frame at once. Only once the options
        // took it: a rejected preset leaves them, and so the frame, as they were.
        crate::crop_ui::refit(app, &crop_before, false);
    }
    // Only with the rest of the preset: when its options did not decode, nothing of it is applied (the warning says so).
    if let Some(on) = zoom_resizes.filter(|_| applied) {
        app.session.prefs.edit(|p| p.general.zoom_resizes_windows = on);
    }
    applied
}

/// The `tool.presets.new` params for the + button: `tool`'s own options only, so choosing the
/// preset later leaves the other tools' settings alone. The Path Options' Color and Thickness are
/// the Pen's and the Ellipse's alike, so an Ellipse preset holds and sets those two.
pub(crate) fn new_params(app: &PhotocraftApp, tool: Tool) -> Value {
    let all = serde_json::to_value(&app.ui.tool_options).unwrap_or_default();
    let mut own: serde_json::Map<String, Value> = crate::tool_reset::option_keys(tool)
        .iter()
        .filter(|k| !NOT_IN_PRESETS.contains(k))
        .filter_map(|k| Some(((*k).to_string(), all.get(*k)?.clone())))
        .collect();
    if let Some(path_options) = own.get_mut("path_options") {
        keep_own_path_options(tool, path_options);
    }
    // On an existing adjustment layer's mask the colours hold the Adjustment Brush's mode (#31172).
    if tool == Tool::AdjustmentBrush {
        own.insert("adjustment_brush_subtract".into(), json!(crate::adjustment_brush::subtracts(app)));
    }
    if tool == Tool::Type
        && let Some(size) = crate::type_tool::new_type_size(app)
    {
        own.insert("type_size".into(), json!(size));
    }
    if tool.is_type() {
        own.insert(TYPE_COLOR.into(), json!(crate::type_tool::new_type_color(app, &app.ui.tool_options)));
    }
    if let Some(transform) = own.get_mut("transform").and_then(Value::as_object_mut) {
        transform.insert("showReferencePoint".into(), json!(app.session.prefs().tools.show_reference_point));
    }
    // Sample All Layers (#5524), Feather and Anti-alias are each tool's own: store `tool`'s alone.
    for field in crate::tool_reset::PER_TOOL_FIELDS {
        if let Some((k, v)) = crate::tool_reset::own_entry(&app.ui.tool_options, tool, field) {
            own.insert(field.into(), json!({ k: v }));
        }
    }
    // Resize Windows to Fit is Preferences › Zoom Resizes Windows (#18192).
    if tool == Tool::Zoom {
        own.insert(ZOOM_RESIZES_WINDOWS.into(), json!(app.session.prefs().general.zoom_resizes_windows));
    }
    if tool == Tool::PaintBucket
        && app.ui.tool_options.bucket_fill_pattern
        && let Some(pattern) = crate::panels::options_bar::fill::bucket_pattern(app)
    {
        own.insert(BUCKET_PATTERN.into(), json!(pattern.id));
    }
    let mut options = json!({"toolOptions": own});
    if tool == Tool::CustomShape
        && let Some(shape) = stored_custom_shape(app)
    {
        options[CUSTOM_SHAPE] = shape;
    }
    json!({"name": tool.label(), "tool": tool.id(), "options": options})
}

#[cfg(test)]
#[path = "tool_presets_custom_shape_tests.rs"]
mod tool_presets_custom_shape_tests;

#[cfg(test)]
#[path = "gradient_preset_classic_mode_tests.rs"]
mod gradient_preset_classic_mode_tests;

#[cfg(test)]
#[path = "tool_presets_bucket_pattern_tests.rs"]
mod tool_presets_bucket_pattern_tests;

#[cfg(test)]
#[path = "tool_presets_type_color_tests.rs"]
mod tool_presets_type_color_tests;

#[cfg(test)]
#[path = "tool_presets_select_command_tests.rs"]
mod tool_presets_select_command_tests;

#[cfg(test)]
#[path = "tool_presets_bundled_reset_tests.rs"]
mod tool_presets_bundled_reset_tests;

#[cfg(test)]
mod tests {
    #[test]
    fn tool_row_keys_distinguish_duplicates_and_reserved_names() {
        let first = super::row_key("Print", 0);
        let second = super::row_key("Print", 1);
        let reserved = super::row_key(&second, 0);
        assert_ne!(first, second);
        assert_ne!(second, reserved);
        assert_eq!(super::row_parts(&second), ("Print".into(), Some(1)));
        assert_eq!(super::row_params(&first), serde_json::json!({"preset": "Print", "occurrence": 0}));
        assert_eq!(super::renamed_row_key(&second, "Print"), second);
        assert_eq!(super::renamed_row_key(&second, "New"), "New");
        assert_eq!(super::row_parts(&reserved), (second, Some(0)));
    }

    use super::*;

    fn app() -> Box<PhotocraftApp> {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        app.sync_views();
        app
    }

    /// A tool preset's brush is a stored snapshot, not a brush-library pick that Update Brush may overwrite.
    #[test]
    fn applying_a_same_tool_brush_preset_clears_the_brush_library_identity() {
        let mut app = app();
        app.ui.tool = Tool::Brush;
        crate::paint_mouse::sync_tool_brush(&mut app);
        app.run("tools.setBrush", json!({"preset": "Chalk"})).unwrap();
        assert_eq!(app.session.tools.current_preset.as_deref(), Some("Chalk"));

        let brush = serde_json::to_value(&*app.session.tools.brush).unwrap();
        app.run("tool.presets.new", json!({"name": "Stored Brush", "tool": "brush", "options": {"brush": brush}})).unwrap();
        assert!(select(&mut app, "Stored Brush"));
        assert_eq!(app.session.tools.current_preset, None);

        app.run("tools.setBrush", json!({"preset": "Chalk"})).unwrap();
        assert_eq!(app.session.tools.current_preset.as_deref(), Some("Chalk"));
    }

    #[test]
    fn identical_print_size_selection_survives_saving_the_set() {
        let mut app = app();
        app.run("tool.presets.loadSet", json!({"set": "printSize", "mode": "replace"})).unwrap();
        app.run("tool.presets.loadSet", json!({"set": "printSize", "mode": "append"})).unwrap();
        let key = row_key("Selection 4 x 6 in", 1);
        remember_selection(&mut app, &key);
        assert!(app.ui.presets_ui.tool_selection.as_ref().is_some_and(|s| !s.unique));
        app.run("tool.presets.save", json!({"path": "/sets/print.pcpresets", "listOnly": true})).unwrap();
        reconcile_selection(&mut app);
        assert!(selection_is_current(&app));
        assert_eq!(app.ui.presets_ui.selected.get("toolPresets"), Some(&key));
        assert_eq!(app.ui.presets_ui.tool_selection.as_ref().unwrap().revision, revision(&app));
        app.session.presets_mut().tool_presets.swap(0, 1);
        assert!(!selection_is_current(&app));
        reconcile_selection(&mut app);
        assert!(!app.ui.presets_ui.selected.contains_key("toolPresets"));
    }
    #[test]
    fn tool_preset_switches_tool_and_options() {
        let mut app = app();
        app.ui.tool = Tool::Brush;
        select(&mut app, "Radial Gradient");
        assert_eq!(app.ui.tool, Tool::Gradient);
        assert_eq!(app.ui.tool_options.gradient_style, "radial");
        select(&mut app, "Background Eraser Once 40 px");
        assert_eq!(app.ui.tool, Tool::BackgroundEraser);
        assert_eq!(app.session.tools.brush.size, 40.0);
        assert_eq!(Tool::CloneStamp.id(), "cloneStamp");
        assert_eq!(Tool::PatternStamp.id(), "patternStamp");
        assert_eq!(Tool::from_name(Tool::CustomShape.id()), Some(Tool::CustomShape));
    }

    #[test]
    fn literal_names_and_picker_rows_select_distinct_presets() {
        let mut app = app();
        let literal = r#"tool-row:["Ink",1]"#;
        use photocraft_engine::presets::tools::ToolPreset;
        app.session.presets_mut().tool_presets = vec![
            ToolPreset { name: "Ink".into(), tool: "brush".into(), options: json!({"brush": {"size": 10.0}}) },
            ToolPreset { name: "Ink".into(), tool: "brush".into(), options: json!({"brush": {"size": 80.0}}) },
            ToolPreset { name: literal.into(), tool: "crop".into(), options: json!({"toolOptions": {"crop_ratio": "1:1"}}) },
        ];
        crate::tools::crop_presets::select(&mut app, literal);
        assert_eq!(app.ui.tool, Tool::Crop);
        pick(&mut app, &row_key("Ink", 1));
        assert_eq!(app.ui.tool, Tool::Brush);
        assert_eq!(app.session.tools.brush.size, 80.0);
        pick(&mut app, &row_key(literal, 0));
        assert_eq!(app.ui.tool, Tool::Crop);
        assert!(selection_is_current(&app));
    }

    #[test]
    fn applying_spot_healing_preset_restores_only_supported_modes() {
        let mut app = app();
        app.ui.tool_options.spot_mode = "screen".into();
        for (name, saved, expected) in [("Unsupported", Some("overlay"), "normal"), ("Replace mode", Some("replace"), "replace"), ("Older", None, "replace")] {
            let mut options = json!({"spot_type": "proximityMatch"});
            if let Some(saved) = saved {
                options["spot_mode"] = json!(saved);
            }
            app.run("tool.presets.new", json!({"name": name, "tool": Tool::SpotHealing.id(), "options":{"toolOptions":options}})).unwrap();
            assert!(select(&mut app, name));
            assert_eq!(app.ui.tool_options.spot_mode, expected);
            assert_eq!(app.ui.tool_options.spot_type, "proximityMatch");
        }
    }

    /// A Dodge or Burn preset holding a Range the engine refuses (or an Exposure off the bar's scale) applies Midtones and a
    /// clamped Exposure, as the remembered options do; the other tool's section is left alone.
    #[test]
    fn a_tone_preset_with_an_unknown_range_applies_midtones() {
        let mut app = app();
        app.ui.tool_options.dodge.range = "highlights".into();
        for (name, tool, range, exposure, expected) in
            [("Bad Burn", Tool::Burn, "bogus", 500.0, ("midtones", 100.0)), ("Good Burn", Tool::Burn, "shadows", 20.0, ("shadows", 20.0))]
        {
            let options = json!({"toolOptions": {"burn": {"range": range, "exposure": exposure}}});
            app.run("tool.presets.new", json!({"name": name, "tool": tool.id(), "options": options})).unwrap();
            assert!(select(&mut app, name));
            assert_eq!(app.ui.tool, Tool::Burn);
            assert_eq!((app.ui.tool_options.burn.range.as_str(), app.ui.tool_options.burn.exposure), expected, "{name}");
            assert_eq!(app.ui.tool_options.dodge.range, "highlights", "{name}: Dodge keeps its own Range");
        }
    }

    /// #23962: a Pen preset saved before Path mode had its own operation stores `pen_path_op` only;
    /// applying it sets the Path-mode operation from that value instead of keeping the current pick.
    /// A preset storing both keys keeps its stored Path-mode pick.
    #[test]
    fn an_old_pen_preset_sets_the_path_mode_operation_from_pen_path_op() {
        let mut app = app();
        app.run("tool.presets.new", json!({"name": "Old Pen", "tool": Tool::Pen.id(), "options": {"toolOptions": {"pen_path_op": "combine"}}})).unwrap();
        app.ui.tool_options.pen_path_mode_op = Some("intersect".into());
        select(&mut app, "Old Pen");
        assert_eq!(crate::tools::vector_ui::pen_path_mode_op(&app.ui.tool_options), "combine", "the preset's operation reaches Path mode");
        app.run(
            "tool.presets.new",
            json!({"name": "New Pen", "tool": Tool::Pen.id(), "options": {"toolOptions": {"pen_path_op": "combine", "pen_path_mode_op": "subtract"}}}),
        )
        .unwrap();
        select(&mut app, "New Pen");
        assert_eq!(crate::tools::vector_ui::pen_path_mode_op(&app.ui.tool_options), "subtract", "a stored Path-mode pick is kept");
        // A preset of another tool that happens to carry `pen_path_op` (an old full-options Brush
        // preset) must not reset the current Path-mode pick (#24037 review).
        app.ui.tool_options.pen_path_mode_op = Some("exclude".into());
        app.run("tool.presets.new", json!({"name": "Old Brush", "tool": Tool::Brush.id(), "options": {"toolOptions": {"pen_path_op": "combine"}}})).unwrap();
        select(&mut app, "Old Brush");
        assert_eq!(crate::tools::vector_ui::pen_path_mode_op(&app.ui.tool_options), "exclude", "a non-pen preset leaves the Path-mode pick alone");
    }

    /// A crop preset picked in Tool Presets fits the frame to its ratio at once, as the options
    /// bar's dropdown does.
    #[test]
    fn a_crop_tool_preset_fits_the_frame_to_its_ratio() {
        let mut app = app();
        app.ui.tool = Tool::Crop;
        // The tool draws its default frame in its first pass.
        crate::canvas::testing::frame(&mut app);
        let size = |app: &PhotocraftApp| crate::crop_ui::frame(app).and_then(|frame| frame.crop_size());
        assert_eq!(size(&app), Some((64.0, 48.0)));
        app.run("tool.presets.new", json!({"name": "Square", "tool": "crop", "options": {"toolOptions": {"crop_ratio": "1:1"}}})).unwrap();
        select(&mut app, "Square");
        crate::canvas::testing::frame(&mut app);
        assert_eq!(size(&app), Some((48.0, 48.0)));
    }

    #[test]
    fn a_crop_tool_preset_that_keeps_the_ratio_does_not_start_a_crop() {
        let mut app = app();
        app.ui.tool = Tool::Crop;
        app.ui.tool_options.crop.ratio = craft::draw::ui::crop::CROP_RATIOS[1];
        crate::canvas::testing::frame(&mut app);
        app.run("tool.presets.new", json!({"name": "Grid", "tool": "crop", "options": {"toolOptions": {"crop": {"guide": "grid"}}}})).unwrap();
        select(&mut app, "Grid");
        assert_eq!(app.ui.tool_options.crop.guide, craft::behavior::geometry::CropGuide::Grid);
        assert!(!crate::crop_ui::pending(&app));
    }

    #[test]
    fn a_crop_tool_preset_with_the_stored_ratio_fits_the_selections_frame() {
        let mut app = app();
        app.run("select.rect", json!({"x": 8, "y": 8, "width": 40, "height": 20})).unwrap();
        app.run("tool.presets.new", json!({"name": "Square", "tool": "crop", "options": {"toolOptions": {"crop_ratio": "1:1"}}})).unwrap();
        app.run("tool.presets.new", json!({"name": "Grid", "tool": "crop", "options": {"toolOptions": {"crop": {"guide": "grid"}}}})).unwrap();
        select(&mut app, "Square");
        app.ui.tool = Tool::Crop;
        crate::canvas::testing::frame(&mut app);
        let size = |app: &PhotocraftApp| crate::crop_ui::frame(app).and_then(|frame| frame.crop_size());
        assert_eq!(size(&app), Some((40.0, 20.0)));
        select(&mut app, "Grid");
        assert!(!crate::crop_ui::pending(&app), "a preset without a ratio leaves the selection's frame");
        select(&mut app, "Square");
        let (width, height) = size(&app).unwrap();
        assert!(crate::crop_ui::pending(&app) && (width - height).abs() < 1e-6, "{width} x {height}");
    }

    #[test]
    fn a_rejected_crop_tool_preset_leaves_the_selections_frame() {
        let mut app = app();
        app.run("select.rect", json!({"x": 8, "y": 8, "width": 40, "height": 20})).unwrap();
        app.run("tool.presets.new", json!({"name": "Square", "tool": "crop", "options": {"toolOptions": {"crop_ratio": "1:1"}}})).unwrap();
        // A ratio that is no ratio: the options cannot read the merged preset.
        app.run("tool.presets.new", json!({"name": "Broken", "tool": "crop", "options": {"toolOptions": {"crop": {"ratio": 5}}}})).unwrap();
        select(&mut app, "Square");
        app.ui.tool = Tool::Crop;
        crate::canvas::testing::frame(&mut app);
        let size = |app: &PhotocraftApp| crate::crop_ui::frame(app).and_then(|frame| frame.crop_size());
        let stored = app.ui.tool_options.crop.clone();
        select(&mut app, "Broken");
        assert_eq!(app.ui.tool_options.crop, stored, "the rejected preset changes no option");
        assert!(!crate::crop_ui::pending(&app), "a rejected preset leaves the selection's frame");
        assert_eq!(size(&app), Some((40.0, 20.0)));
    }

    /// Every bool of `value` turned over, so a test sees which options a preset left alone.
    fn flip_bools(value: &mut Value) {
        match value {
            Value::Bool(b) => *b = !*b,
            Value::Object(map) => map.values_mut().for_each(flip_bools),
            _ => {}
        }
    }

    /// #7356: a preset made with + keeps only its own tool's options, so choosing it doesn't
    /// reset the Crop tool's Delete Cropped Pixels or the Move tool's Auto-Select.
    #[test]
    fn new_tool_preset_stores_only_its_tools_options() {
        let mut app = app();
        app.ui.tool = Tool::RectMarquee;
        app.ui.tool_options.set_feather(Tool::RectMarquee, 5.0);
        let p = new_params(&app, Tool::RectMarquee);
        let r = app.run("tool.presets.new", p).unwrap();
        let name = r["name"].as_str().unwrap().to_string();
        let stored = app.session.presets().tool_presets.iter().find(|t| t.name == name).unwrap().options["toolOptions"].as_object().unwrap().clone();
        assert_eq!(stored["selection_feather"], json!({"rectMarquee": 5.0}));
        assert!(stored.keys().all(|k| !k.starts_with("crop") && !k.starts_with("move")), "{stored:?}");
        let mut flipped = serde_json::to_value(&app.ui.tool_options).unwrap();
        // Exercise unrelated user options without constructing a contradictory active-group flag.
        let group = flipped.as_object_mut().unwrap().remove("shape_stroke_memory").unwrap();
        flip_bools(&mut flipped);
        flipped["shape_stroke_memory"] = group;
        flipped["selection_feather"] = json!({"rectMarquee": 1.0, "lasso": 2.0});
        *app.ui.tool_options = serde_json::from_value(flipped.clone()).unwrap();
        select(&mut app, &name);
        let after = serde_json::to_value(&app.ui.tool_options).unwrap();
        assert_eq!(after["selection_feather"], json!({"rectMarquee": 5.0, "lasso": 2.0}), "the Lasso's Feather is not this preset's");
        for (key, value) in flipped.as_object().unwrap().iter().filter(|(key, _)| !stored.contains_key(*key)) {
            assert_eq!(&after[key], value, "{key} is not this preset's option");
        }
    }

    /// #5524 with #7356: a Blur preset keeps Blur's Sample All Layers and leaves the Magic Wand's
    /// alone, both when it is made and when it is chosen.
    #[test]
    fn new_tool_preset_stores_only_its_tools_sample_all_layers() {
        let mut app = app();
        app.ui.tool = Tool::Blur;
        app.ui.tool_options.sample_all.blur = true;
        let p = new_params(&app, Tool::Blur);
        assert_eq!(p["options"]["toolOptions"]["sample_all"], json!({"blur": true}));
        let name = app.run("tool.presets.new", p).unwrap()["name"].as_str().unwrap().to_string();
        app.ui.tool_options.sample_all.blur = false;
        app.ui.tool_options.sample_all.magic_wand = true;
        select(&mut app, &name);
        assert!(app.ui.tool_options.sample_all.blur);
        assert!(app.ui.tool_options.sample_all.magic_wand, "the Magic Wand's Sample All Layers is not Blur's");
    }
}

#[cfg(test)]
mod automatic_type_size_tests {
    use super::*;

    #[test]
    fn saving_the_shown_type_default_keeps_it_when_the_preset_is_selected() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
        app.sync_views();
        app.ui.tool = Tool::Type;
        app.ui.views[0].zoom = 0.5;
        app.ui.tool_options.type_size = 77.0;
        let params = new_params(&app, Tool::Type);
        assert_eq!(params["options"]["toolOptions"]["type_size"], 100.0);
        let made = app.run("tool.presets.new", params).unwrap();
        let name = made["name"].as_str().unwrap();
        app.ui.views[0].zoom = 2.0;
        select(&mut app, name);
        assert_eq!(crate::type_tool::new_type_size(&app), Some(100.0));
        assert_eq!(app.ui.tool_options.type_size, 100.0);
    }
}
