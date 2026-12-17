//! Tool Presets: choosing a preset applies its tool and options; the + button stores the current tool's own options.

use photocraft_engine::presets::{PresetsExt, tools::ToolPreset};
use serde_json::{Value, json};

use super::run;
use crate::PhotocraftApp;
use crate::state::Tool;

/// Options a tool preset neither stores nor applies, though Reset Tool resets them: the
/// Gradient / Classic gradient mode sits outside the reference application's tool presets (#17494).
const NOT_IN_PRESETS: &[&str] = &["gradient_classic"];

/// Resize Windows to Fit lives in Preferences › Zoom Resizes Windows, not in [`crate::state::ToolOptions`].
/// A Zoom preset still stores and restores it under this key (#18192).
const ZOOM_RESIZES_WINDOWS: &str = "zoom_resizes_windows";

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
    (key.to_owned(), None)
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
        ToolSelection {
            key: key.to_owned(),
            row: row.clone(),
            unique: presets.iter().filter(|p| *p == row).count() == 1,
            revision: revision(app),
            duplicate_rows: (presets.iter().filter(|p| *p == row).count() > 1).then(|| presets.clone()),
        }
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

/// A menu can be invoked before the next paint reconciles a changed library.
pub(crate) fn selection_is_current(app: &PhotocraftApp) -> bool {
    app.ui.presets_ui.tool_selection.as_ref().is_some_and(|s| {
        Some(&s.key) == app.ui.presets_ui.selected.get("toolPresets")
            && (s.revision == revision(app)
                || (s.revision.0 == revision(app).0 && s.duplicate_rows.as_ref().is_some_and(|rows| *rows == app.session.presets().tool_presets)))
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

pub(crate) fn row_matches(presets: &[photocraft_engine::presets::tools::ToolPreset], key: &str, snapshot: &Value) -> bool {
    let (name, occurrence) = row_parts(key);
    photocraft_engine::presets::tools::preset_index(presets, &name, occurrence.unwrap_or(0)).and_then(|i| serde_json::to_value(&presets[i]).ok()).as_ref()
        == Some(snapshot)
}

pub(crate) fn row_index(app: &PhotocraftApp, key: &str) -> Option<usize> {
    let (name, occurrence) = row_parts(key);
    photocraft_engine::presets::tools::preset_index(&app.session.presets().tool_presets, &name, occurrence.unwrap_or(0))
}

/// A chosen tool change clears the highlight; the pen's temporary eraser end keeps the selected tool.
/// A clicked preset already names the tool it switches to, so it stays selected.
pub(crate) fn clear_other_tool_selection(app: &mut PhotocraftApp) {
    let current = crate::tool_memory::selected(app);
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

/// The tool presets the Tool Presets panel and the options bar's tool preset picker list, as (name, tool name): with
/// Current Tool Only on, the current tool's alone.
pub(crate) fn listed(app: &PhotocraftApp) -> Vec<(String, String)> {
    let only = super::current_tool_only(app);
    let current = app.ui.tool;
    let mut counts = std::collections::HashMap::<&str, usize>::new();
    app.session
        .presets()
        .tool_presets
        .iter()
        .filter_map(|preset| {
            let count = counts.entry(&preset.name).or_default();
            let key = row_key(&preset.name, *count);
            *count += 1;
            (!only || Tool::from_name(&preset.tool) == Some(current)).then(|| (key, preset.tool.clone()))
        })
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
    remember_selection(app, name);
    select(app, name);
}

/// Apply a tool preset through the same command as the control channel.
pub fn select(app: &mut PhotocraftApp, name: &str) {
    run(app, "tool.presets.select", row_params(name));
}

/// Run the registered command against the destination tool's brush. Commit the tool switch and
/// remember the outgoing brush only after the engine accepts the preset.
pub(crate) fn run_selection(app: &mut PhotocraftApp, params: Value) -> photocraft_engine::Result<Value> {
    let preset = params["preset"].as_str().and_then(|name| {
        let occurrence = params["occurrence"].as_u64().unwrap_or(0) as usize;
        photocraft_engine::presets::tools::preset_index(&app.session.presets().tool_presets, name, occurrence).map(|i| &app.session.presets().tool_presets[i])
    });
    let tool = preset.and_then(|preset| Tool::from_name(&preset.tool));
    let brush_has_no_owner =
        tool.is_some_and(|tool| !crate::paint_mouse::has_brush_picker(tool)) && preset.is_some_and(|preset| preset.options["brush"].is_object());
    // The engine can apply an explicit preset brush for any tool. When the destination has no brush,
    // run against a temporary copy so the editor's previous tool keeps the brush it still owns.
    let previous = brush_has_no_owner.then(|| {
        let tools = &mut app.session.tools;
        let temporary = tools.brush.clone();
        (std::mem::replace(&mut tools.brush, temporary), tools.brush_rev, tools.brush_gesture.take())
    });
    let outgoing = tool.and_then(|tool| {
        let (brush, saved) = crate::paint_mouse::brush_for_tool(app, tool)?;
        Some((tool, std::mem::replace(&mut app.session.tools.brush, brush.into()), saved))
    });
    let result = crate::jobs_ui::run_typed(app, "tool.presets.select", params);
    if let Some((brush, revision, gesture)) = previous {
        let tools = &mut app.session.tools;
        (tools.brush, tools.brush_rev, tools.brush_gesture) = (brush, revision, gesture);
    }
    let reply = match result {
        Ok(reply) => reply,
        Err(error) => {
            if let Some((_, live, _)) = outgoing {
                app.session.tools.brush = live;
            }
            return Err(error);
        }
    };
    if let Some((tool, _, saved)) = outgoing {
        crate::paint_mouse::finish_brush_switch(app, tool, saved);
    }
    if let Some(tool) = tool {
        crate::tool_memory::select(app, tool);
    }
    if let Some(stored) = reply["options"].get("toolOptions").filter(|o| o.is_object()) {
        apply_tool_options(app, tool, stored.clone());
    }
    Ok(reply)
}

fn apply_tool_options(app: &mut PhotocraftApp, tool: Option<Tool>, mut stored: Value) {
    let crop_before = app.ui.tool_options.crop.clone();
    // A preset saved by an older build holds the old option keys: read them once, here.
    crate::tool_memory::upgrade(&mut stored);
    let keys = tool.map(crate::tool_reset::option_keys);
    // Resize Windows to Fit is the preference, not a ToolOptions field (#18192): only a Zoom preset sets it.
    let zoom_resizes = stored.get(ZOOM_RESIZES_WINDOWS).and_then(Value::as_bool).filter(|_| tool.is_none_or(|tool| tool == Tool::Zoom));
    let show_reference_point = stored
        .get_mut("transform")
        .and_then(Value::as_object_mut)
        .and_then(|transform| transform.remove("showReferencePoint"))
        .and_then(|value| value.as_bool())
        .filter(|_| keys.is_none_or(|keys| keys.contains(&"transform")));
    let sets_type_size = stored.get("type_size").is_some() && keys.is_none_or(|keys| keys.contains(&"type_size"));
    let auto_erase_before = app.ui.tool_options.pencil_auto_erase;
    let mut cur = serde_json::to_value(&app.ui.tool_options).unwrap_or_default();
    if let (Some(c), Value::Object(o)) = (cur.as_object_mut(), stored) {
        let sample_all = tool.and_then(crate::tool_reset::sample_all_key);
        for (key, mut value) in o {
            let field = key.as_str();
            if field == ZOOM_RESIZES_WINDOWS {
                continue;
            }
            if field == "sample_all" && tool.is_some() {
                let (Some(sample_key), Some(map)) = (&sample_all, value.as_object_mut()) else { continue };
                map.retain(|name, _| name == sample_key);
            } else if NOT_IN_PRESETS.contains(&field) || keys.is_some_and(|keys| !keys.contains(&field)) {
                continue;
            }
            match (c.get_mut(&key), value) {
                (Some(Value::Object(have)), Value::Object(set)) => have.extend(set),
                (_, value) => {
                    c.insert(key, value);
                }
            }
        }
    }
    if let Ok(opts) = serde_json::from_value(cur) {
        *app.ui.tool_options = opts;
        // A preset that switches Auto Erase ends the Pencil's chain, as the options bar does.
        if app.ui.tool_options.pencil_auto_erase != auto_erase_before {
            app.last_pencil_auto_erase = None;
        }
        if sets_type_size {
            let size = app.ui.tool_options.type_size;
            crate::type_tool::remember_size_choice(app, size);
        }
        if let Some(show) = show_reference_point {
            crate::transform_tool::set_reference_point(app, show);
        }
    }
    if let Some(on) = zoom_resizes {
        app.session.prefs.edit(|p| p.general.zoom_resizes_windows = on);
    }
    // As the options bar does: a crop preset's ratio (or W x H) fits the frame at once.
    if app.ui.tool_options.crop != crop_before {
        crate::crop_ui::refit(app, false);
    }
}

/// The `tool.presets.new` params for the + button: `tool`'s own options only, so choosing the
/// preset later leaves the other tools' settings alone.
pub(crate) fn new_params(app: &PhotocraftApp, tool: Tool) -> Value {
    let all = serde_json::to_value(&app.ui.tool_options).unwrap_or_default();
    let mut own: serde_json::Map<String, Value> = crate::tool_reset::option_keys(tool)
        .iter()
        .filter(|k| !NOT_IN_PRESETS.contains(k))
        .filter_map(|k| Some(((*k).to_string(), all.get(*k)?.clone())))
        .collect();
    if tool == Tool::Type
        && let Some(size) = crate::type_tool::new_type_size(app)
    {
        own.insert("type_size".into(), json!(size));
    }
    if let Some(transform) = own.get_mut("transform").and_then(Value::as_object_mut) {
        transform.insert("showReferencePoint".into(), json!(app.session.prefs().tools.show_reference_point));
    }
    // Sample All Layers is each tool's own (#5524): store `tool`'s alone.
    if let Some(k) = crate::tool_reset::sample_all_key(tool)
        && let Some(v) = all.get("sample_all").and_then(|m| m.get(&k))
    {
        own.insert("sample_all".into(), json!({ k: v }));
    }
    // Resize Windows to Fit is Preferences › Zoom Resizes Windows (#18192).
    if tool == Tool::Zoom {
        own.insert(ZOOM_RESIZES_WINDOWS.into(), json!(app.session.prefs().general.zoom_resizes_windows));
    }
    json!({"name": tool.label(), "tool": tool.id(), "options": {"toolOptions": own}})
}

#[cfg(test)]
#[path = "gradient_preset_classic_mode_tests.rs"]
mod gradient_preset_classic_mode_tests;

#[cfg(test)]
#[path = "tool_presets_select_command_tests.rs"]
mod tool_presets_select_command_tests;

#[cfg(test)]
mod tests {
    #[test]
    fn stale_duplicate_row_snapshot_is_rejected_after_reordering() {
        let mut rows = vec![
            photocraft_engine::presets::tools::ToolPreset { name: "Ink".into(), tool: "brush".into(), options: serde_json::json!({"brush": {"size": 20}}) },
            photocraft_engine::presets::tools::ToolPreset { name: "Ink".into(), tool: "brush".into(), options: serde_json::json!({"brush": {"size": 80}}) },
        ];
        let key = super::row_key("Ink", 1);
        let snapshot = serde_json::to_value(&rows[1]).unwrap();
        assert!(super::row_matches(&rows, &key, &snapshot));
        rows.swap(0, 1);
        assert!(!super::row_matches(&rows, &key, &snapshot));
    }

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

    #[test]
    fn selection_tracks_renamed_and_created_rows_and_ignores_metadata() {
        let mut app = app();
        let reply = app.run("tool.presets.new", json!({"name": "Test Ink", "tool": "brush", "options": {}})).unwrap();
        let name = reply["name"].as_str().unwrap();
        remember_selection(&mut app, name);
        let reply = app.run("tool.presets.edit", json!({"action": "rename", "preset": name, "name": "Test Ink Renamed"})).unwrap();
        let key = renamed_row_key(name, reply["name"].as_str().unwrap());
        remember_selection(&mut app, &key);
        assert!(selection_is_current(&app));
        app.session.presets_mut().tool_preset_sets.push("test set".into());
        assert!(selection_is_current(&app));
        app.session.presets_mut().tool_presets.push(ToolPreset { name: "Other".into(), tool: "brush".into(), options: json!({}) });
        assert!(!selection_is_current(&app));
        reconcile_selection(&mut app);
        assert!(selection_is_current(&app));
        assert_eq!(app.ui.presets_ui.selected.get("toolPresets"), Some(&key));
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
        assert!(app.ui.presets_ui.selected.get("toolPresets").is_none());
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
        app.ui.tool_options.feather = 5.0;
        let p = new_params(&app, Tool::RectMarquee);
        let r = app.run("tool.presets.new", p).unwrap();
        let name = r["name"].as_str().unwrap().to_string();
        let stored = app.session.presets().tool_presets.iter().find(|t| t.name == name).unwrap().options["toolOptions"].as_object().unwrap().clone();
        assert_eq!(stored["feather"], json!(5.0));
        assert!(stored.keys().all(|k| !k.starts_with("crop") && !k.starts_with("move")), "{stored:?}");
        let mut flipped = serde_json::to_value(&app.ui.tool_options).unwrap();
        flip_bools(&mut flipped);
        flipped["feather"] = json!(0.0);
        *app.ui.tool_options = serde_json::from_value(flipped.clone()).unwrap();
        select(&mut app, &name);
        let after = serde_json::to_value(&app.ui.tool_options).unwrap();
        assert_eq!(after["feather"], json!(5.0));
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
