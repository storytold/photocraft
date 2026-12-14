//! Tool Presets: choosing a preset applies its tool and options; the + button stores the current tool's own options.

use photocraft_engine::presets::PresetsExt;
use photocraft_engine::{EngineError, Result as EngineResult};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::state::Tool;

/// Options a tool preset neither stores nor applies, though Reset Tool resets them: the
/// Gradient / Classic gradient mode sits outside the reference application's tool presets (#17494).
const NOT_IN_PRESETS: &[&str] = &["gradient_classic"];

/// Resize Windows to Fit lives in Preferences › Zoom Resizes Windows, not in [`crate::state::ToolOptions`].
/// A Zoom preset still stores and restores it under this key (#18192).
const ZOOM_RESIZES_WINDOWS: &str = "zoom_resizes_windows";

/// A chosen tool change clears the highlight; the pen's temporary eraser end keeps the selected tool.
/// A clicked preset already names the tool it switches to, so it stays selected.
pub(crate) fn clear_other_tool_selection(app: &mut PhotocraftApp) {
    let current = crate::tool_memory::selected(app);
    let other_tool = app
        .ui
        .presets_ui
        .selected
        .get("toolPresets")
        .and_then(|name| app.session.presets().tool_presets.iter().find(|preset| &preset.name == name))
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
    app.session
        .presets()
        .tool_presets
        .iter()
        .filter(|preset| !only || Tool::from_name(&preset.tool) == Some(current))
        .map(|preset| (preset.name.clone(), preset.tool.clone()))
        .collect()
}

/// What `ui.inspect` reports of the options bar's tool preset picker (#16796): whether it is open, Current Tool Only and
/// the presets it lists. A row is applied with `ui.click` on its accessible name.
pub(crate) fn inspect_picker(app: &PhotocraftApp) -> Value {
    let presets: Vec<Value> = listed(app).into_iter().map(|(name, tool)| json!({"name": name, "tool": tool})).collect();
    json!({"open": app.ui.tool_preset_picker, "currentToolOnly": super::current_tool_only(app), "presets": presets})
}

/// A pick of the preset `name` in the options bar's tool preset picker: it becomes the selected tool preset
/// and [`select`] applies it.
pub(crate) fn pick(app: &mut PhotocraftApp, name: &str) {
    if select(app, name) {
        app.ui.presets_ui.selected.insert("toolPresets".into(), name.to_owned());
    }
}

/// Apply a tool preset: the shell switches tools when recognized, applies any stored brush, and applies its options; the engine applies its colour.
pub fn select(app: &mut PhotocraftApp, name: &str) -> bool {
    match select_with_result(app, name) {
        Ok(_) => true,
        Err(error) => {
            app.ui.status = error.to_string();
            app.ui.status_error = true;
            false
        }
    }
}

/// Tool-preset selection for a desktop Action step: retain the engine's typed failure and let the
/// shell perform the same tool-memory switch as an ordinary picker selection.
pub(crate) fn select_for_action(app: &mut PhotocraftApp, params: Value, defer_brush_to_next_step: bool) -> EngineResult<Value> {
    let name = params.get("preset").and_then(Value::as_str).unwrap_or_default().to_owned();
    select_with_params(app, &name, params, defer_brush_to_next_step)
}

fn select_with_result(app: &mut PhotocraftApp, name: &str) -> EngineResult<Value> {
    select_with_params(app, name, json!({"preset": name, "deferBrush": true}), false)
}

fn select_with_params(app: &mut PhotocraftApp, name: &str, params: Value, defer_brush_to_next_step: bool) -> EngineResult<Value> {
    // PLAN: assumes `ToolOptions::crop` is `Clone + PartialEq` (tools-w45).
    let crop_before = app.ui.tool_options.crop.clone();
    // The engine must validate the brush against the same per-tool baseline that sync_tool_brush
    // will install, before it commits the preset's foreground color.
    let brush_base = app
        .session
        .presets()
        .tool_presets
        .iter()
        .find(|preset| preset.name == name && preset.options.get("brush").is_some_and(Value::is_object))
        .and_then(|preset| Tool::from_name(&preset.tool))
        .map(|tool| crate::paint_mouse::tool_preset_brush_base(app, tool));
    // Keep the current tool's brush intact until the shell has switched to the preset's tool.
    if let Some(base) = brush_base
        && !app.session.stage_tool_preset_brush_base(name, base)
    {
        return Err(EngineError::Other("A deferred tool preset is already being validated".into()));
    }
    let result = app.run_typed("tool.presets.select", params);
    app.session.clear_staged_tool_preset_brush_base(name);
    let r = result?;
    if let Some(tool) = r["tool"].as_str().and_then(Tool::from_name) {
        crate::tool_memory::select(app, tool);
        // Each tool keeps its own brush (#218), so switch it in before the preset's brush lands
        // on it. The engine deferred the brush so it cannot overwrite the outgoing tool's memory.
        crate::paint_mouse::sync_tool_brush(app);
    }
    // Older/imported presets can carry a tool name the shell no longer recognizes. They still
    // apply their brush to the current tool, as the engine command did before brush deferral.
    if let Some(b) = r["options"].get("brush").filter(|b| b.is_object()) {
        if !defer_brush_to_next_step {
            app.run_typed("tools.setBrush", json!({"brush": b}))?;
        }
        // This is a stored tool-preset brush, not a pick from the brush library. In
        // particular, do not leave the selected tool's previous brush preset current. Clear it
        // before a deferred Action step can pause between tool selection and its brush patch.
        app.session.tools.current_preset = None;
        app.session.tools.current_preset_occurrence = 0;
        app.session.tools.pending_preset_entry = None;
        app.session.tools.brush_changed();
    }
    if let Some(stored) = r["options"].get("toolOptions").filter(|o| o.is_object()) {
        // A preset saved by an older build holds the old option keys: read them once, here.
        let mut stored = stored.clone();
        // PLAN: `tool_memory::upgrade(&mut Value)` per cx.P6 (tools-w71) does not exist at the base.
        crate::tool_memory::upgrade(&mut stored);
        // Resize Windows to Fit is the preference, not a ToolOptions field (#18192).
        let zoom_resizes = stored.get(ZOOM_RESIZES_WINDOWS).and_then(Value::as_bool);
        let show_reference_point = stored
            .get_mut("transform")
            .and_then(Value::as_object_mut)
            .and_then(|transform| transform.remove("showReferencePoint"))
            .and_then(|value| value.as_bool());
        let mut cur = serde_json::to_value(&app.ui.tool_options).unwrap_or_default();
        if let (Some(c), Some(o)) = (cur.as_object_mut(), stored.as_object()) {
            for (k, v) in o.iter().filter(|(k, _)| !NOT_IN_PRESETS.contains(&k.as_str()) && k.as_str() != ZOOM_RESIZES_WINDOWS) {
                // An object option (`sample_all`, one per tool) takes only the entries the
                // preset stored, so the other tools' keep theirs (#5524).
                match (c.get_mut(k), v) {
                    (Some(Value::Object(have)), Value::Object(set)) => have.extend(set.clone()),
                    _ => {
                        c.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        if let Ok(opts) = serde_json::from_value(cur) {
            let auto_erase_before = app.ui.tool_options.pencil_auto_erase;
            *app.ui.tool_options = opts;
            // A preset that switches Auto Erase ends the Pencil's chain, as the options bar does.
            if app.ui.tool_options.pencil_auto_erase != auto_erase_before {
                app.last_pencil_auto_erase = None;
            }
            if let Some(show) = show_reference_point {
                crate::transform_tool::set_reference_point(app, show);
            }
        }
        if let Some(on) = zoom_resizes {
            app.session.prefs.edit(|p| p.general.zoom_resizes_windows = on);
        }
    }
    // As the options bar does: a crop preset's ratio (or W x H) fits the frame at once.
    if app.ui.tool_options.crop != crop_before {
        // PLAN: `crop_ui::refit(app, editing: bool)` per tl.P1 (tools-w45) does not exist at the base.
        crate::crop_ui::refit(app, false);
    }
    Ok(r)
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
mod tests {
    use super::*;
    use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
    use photocraft_engine::presets::PresetsExt;

    fn app() -> Box<PhotocraftApp> {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        app.sync_views();
        app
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
        select(&mut app, "Stored Brush");
        assert_eq!(app.session.tools.current_preset, None);

        // A deliberate brush-library pick still establishes its identity for Update Brush.
        app.run("tools.setBrush", json!({"preset": "Chalk"})).unwrap();
        assert_eq!(app.session.tools.current_preset.as_deref(), Some("Chalk"));
    }

    /// Presets imported with a retired tool name still apply their stored brush to the current tool.
    #[test]
    fn applying_a_brush_preset_with_an_unknown_tool_keeps_the_brush_fallback() {
        let mut app = app();
        app.ui.tool = Tool::Brush;
        crate::paint_mouse::sync_tool_brush(&mut app);
        app.run("tools.setBrush", json!({"preset": "Chalk"})).unwrap();
        assert_eq!(app.session.tools.current_preset.as_deref(), Some("Chalk"));
        assert_eq!(Tool::from_name("retiredBrushTool"), None);

        app.run("tool.presets.new", json!({"name": "Imported Brush", "tool": "retiredBrushTool", "options": {"brush": {"size": 73.0}}})).unwrap();
        select(&mut app, "Imported Brush");

        assert_eq!(app.ui.tool, Tool::Brush);
        assert_eq!(app.session.tools.brush.size, 73.0);
        assert_eq!(app.session.tools.current_preset, None);
    }

    /// `deferBrush` delays only the brush while the shell takes it over (it hands over its
    /// destination brush); the regular command path still applies it immediately.
    #[test]
    fn engine_tool_preset_selection_only_defers_the_brush_when_requested() {
        let mut app = app();
        app.run("tools.setBrush", json!({"preset": "Chalk"})).unwrap();
        let before_brush = (*app.session.tools.brush).clone();
        let before_color = app.session.tools.foreground;
        app.run(
            "tool.presets.new",
            json!({
                "name": "Deferred Brush",
                "tool": "brush",
                "options": {"brush": {"size": 73.0}, "foreground": [0.2, 0.8, 0.3]}
            }),
        )
        .unwrap();

        assert!(app.session.stage_tool_preset_brush_base("Deferred Brush", before_brush.clone()));
        app.run("tool.presets.select", json!({"preset": "Deferred Brush", "deferBrush": true})).unwrap();
        assert_eq!(*app.session.tools.brush, before_brush);
        assert_ne!(app.session.tools.foreground, before_color, "foreground still applies immediately");
        assert_eq!(app.session.tools.current_preset.as_deref(), Some("Chalk"));

        app.run("tool.presets.select", json!({"preset": "Deferred Brush"})).unwrap();
        assert_eq!(app.session.tools.brush.size, 73.0);
        assert_eq!(app.session.tools.current_preset, None);
    }

    #[test]
    fn desktop_action_replays_deferred_tool_preset_on_the_recalled_destination_brush() {
        use std::sync::Arc;

        let mut app = app();
        let tile = photocraft_engine::paint::GrayTile::from_fn(2, 2, |x, y| if x == y { 1.0 } else { 0.0 });
        let preview = Arc::new(tile.preview(2));
        let stored = |key: &str, full| photocraft_engine::paint::StoredTile { key: key.into(), width: 2, height: 2, preview: Arc::clone(&preview), full };
        let missing_brush = photocraft_engine::BrushSettings {
            tip: photocraft_engine::paint::TipShape::Stored(stored("missing-active-brush-tip", None)).into(),
            ..Default::default()
        };
        let eraser_brush = photocraft_engine::BrushSettings {
            tip: photocraft_engine::paint::TipShape::Stored(stored("removed-library-eraser-tip", Some(Arc::new(tile.clone())))).into(),
            ..Default::default()
        };
        app.ui.tool = Tool::Brush;
        app.ui.brush_tool = Tool::Brush;
        *app.session.tools.brush = missing_brush.clone();
        app.ui.tool_brushes.push((Tool::Eraser, eraser_brush.clone()));
        app.run("tool.presets.new", json!({"name": "Partial Eraser", "tool": "eraser", "options": {"brush": {"size": 73.0}}})).unwrap();

        app.run("actions.record", json!({"name": "Select Partial Eraser"})).unwrap();
        assert!(select(&mut app, "Partial Eraser"));
        app.run("actions.stop", json!({})).unwrap();
        let action = app.session.actions().list.actions().iter().find(|action| action.name == "Select Partial Eraser").unwrap();
        assert_eq!(action.steps.len(), 2, "the headless action retains its engine brush step");
        assert_eq!(action.steps[0].command, "tool.presets.select");
        assert_eq!(action.steps[0].params["deferBrush"], true);
        assert_eq!(action.steps[1].command, "tools.setBrush");

        // The user's active Brush is missing its required stored tile; the Eraser's recalled one
        // remains loaded in per-tool UI memory and is the only valid destination baseline.
        app.ui.tool = Tool::Brush;
        app.ui.brush_tool = Tool::Brush;
        *app.session.tools.brush = missing_brush;
        // Selecting the Eraser normally restores its brush-library marker alongside its
        // remembered brush; the stored tool preset must clear this marker even while deferring
        // the recorded brush patch to the next Action step.
        let eraser_key = format!("{:?}", Tool::Eraser);
        app.session.tools.tool_presets.retain(|(tool, _)| tool != &eraser_key);
        app.session.tools.tool_presets.push((eraser_key.clone(), "Chalk".into()));
        assert_eq!(
            app.session.tools.tool_presets.iter().find(|(tool, _)| tool == &eraser_key).map(|(_, name)| name.as_str()),
            Some("Chalk"),
            "tool-memory sync will restore this Eraser identity before the preset applies",
        );
        let journal_start = app.session.journal.len();
        let played = app.run("actions.play", json!({"action": "Select Partial Eraser"})).unwrap();

        assert!(played.get("failed").is_none(), "{played}");
        assert_eq!(app.session.journal[journal_start..].iter().filter(|(id, _)| id == "tools.setBrush").count(), 1);
        assert_eq!(app.ui.tool, Tool::Eraser);
        assert_eq!(app.session.tools.brush.size, 73.0);
        assert_eq!(app.session.tools.current_preset, None, "the preset cleared the Eraser's restored Chalk identity");
        assert_eq!(app.session.tools.current_preset_occurrence, 0);
        assert!(app.session.tools.pending_preset_entry.is_none());
        assert!(matches!(&*app.session.tools.brush.tip, photocraft_engine::paint::TipShape::Stored(tile) if tile.full.is_some()));
    }

    #[test]
    fn playing_from_the_recorded_brush_step_still_applies_it() {
        let mut app = app();
        app.run("tool.presets.new", json!({"name": "Partial Brush", "tool": "brush", "options": {"brush": {"size": 73.0}}})).unwrap();
        app.session
            .actions_mut()
            .list
            .push(Action::new(
                "Preset then brush",
                vec![
                    ActionStep::new("tool.presets.select", json!({"preset": "Partial Brush", "deferBrush": true})),
                    ActionStep::new("tools.setBrush", json!({"brush": {"size": 73.0}})),
                ],
            ))
            .unwrap();
        app.run("tools.setBrush", json!({"brush": {"size": 12.0}})).unwrap();

        let journal_start = app.session.journal.len();
        let played = app.run("actions.play", json!({"action": "Preset then brush", "from": 1})).unwrap();

        assert!(played.get("failed").is_none(), "{played}");
        assert_eq!(app.session.tools.brush.size, 73.0);
        assert_eq!(app.session.journal[journal_start..].iter().filter(|(id, _)| id == "tools.setBrush").count(), 1);
    }

    /// Invalid deferred brush data is refused before the command changes foreground or the shell switches tools.
    #[test]
    fn invalid_deferred_brush_keeps_the_current_tool_and_foreground() {
        let mut app = app();
        app.ui.tool = Tool::Brush;
        crate::paint_mouse::sync_tool_brush(&mut app);
        app.run("tools.setBrush", json!({"preset": "Chalk"})).unwrap();
        let before_brush = (*app.session.tools.brush).clone();
        let before_foreground = app.session.tools.foreground;
        app.run(
            "tool.presets.new",
            json!({
                "name": "Invalid Deferred Eraser",
                "tool": "eraser",
                "options": {"brush": {"size": 5001.0}, "foreground": [0.2, 0.8, 0.3]}
            }),
        )
        .unwrap();

        select(&mut app, "Invalid Deferred Eraser");

        assert_eq!(app.ui.tool, Tool::Brush);
        assert_eq!(*app.session.tools.brush, before_brush);
        assert_eq!(app.session.tools.foreground, before_foreground);
        assert_eq!(app.session.tools.current_preset.as_deref(), Some("Chalk"));
        assert!(app.ui.status_error);
    }

    /// A missing stored tip is rejected before selecting the preset's tool or color.
    #[test]
    fn missing_deferred_brush_tip_keeps_the_current_selection_unchanged() {
        let mut app = app();
        app.ui.tool = Tool::Brush;
        let before_brush = (*app.session.tools.brush).clone();
        let before_foreground = app.session.tools.foreground;
        let before_options = (*app.ui.tool_options).clone();
        app.ui.presets_ui.selected.insert("toolPresets".into(), "Existing".into());
        let preview = photocraft_engine::paint::GrayTile::from_fn(1, 1, |_, _| 1.0);
        let stored_brush = photocraft_engine::BrushSettings {
            tip: photocraft_engine::paint::TipShape::Stored(photocraft_engine::paint::StoredTile {
                key: "missing-tip".into(),
                width: 1,
                height: 1,
                preview: std::sync::Arc::new(preview),
                full: None,
            })
            .into(),
            ..Default::default()
        };
        app.run(
            "tool.presets.new",
            json!({
                "name": "Missing Tip Eraser",
                "tool": "eraser",
                "options": {"brush": stored_brush, "foreground": [0.2, 0.8, 0.3]}
            }),
        )
        .unwrap();

        pick(&mut app, "Missing Tip Eraser");

        assert_eq!(app.ui.tool, Tool::Brush);
        assert_eq!(*app.session.tools.brush, before_brush);
        assert_eq!(app.session.tools.foreground, before_foreground);
        assert_eq!(*app.ui.tool_options, before_options);
        assert_eq!(app.ui.presets_ui.selected.get("toolPresets").map(String::as_str), Some("Existing"));
        assert!(app.ui.status_error);
    }

    /// An older partial brush patch inherits from the selected tool's brush, not the outgoing brush.
    #[test]
    fn partial_deferred_brush_checks_the_destination_tool_baseline() {
        let mut app = app();
        app.ui.tool = Tool::Brush;
        app.ui.brush_tool = Tool::Brush;
        let outgoing = (*app.session.tools.brush).clone();
        let before_foreground = app.session.tools.foreground;
        let before_options = (*app.ui.tool_options).clone();
        let preview = photocraft_engine::paint::GrayTile::from_fn(1, 1, |_, _| 1.0);
        let destination = photocraft_engine::BrushSettings {
            tip: photocraft_engine::paint::TipShape::Stored(photocraft_engine::paint::StoredTile {
                key: "missing-destination-tip".into(),
                width: 1,
                height: 1,
                preview: std::sync::Arc::new(preview),
                full: None,
            })
            .into(),
            ..Default::default()
        };
        app.ui.tool_brushes.push((Tool::Eraser, destination.clone()));
        app.run(
            "tool.presets.new",
            json!({
                "name": "Partial Missing Tip Eraser",
                "tool": "eraser",
                "options": {"brush": {"size": 73.0}, "foreground": [0.2, 0.8, 0.3]}
            }),
        )
        .unwrap();

        pick(&mut app, "Partial Missing Tip Eraser");

        assert_eq!(app.ui.tool, Tool::Brush);
        assert_eq!(*app.session.tools.brush, outgoing);
        assert_eq!(app.session.tools.foreground, before_foreground);
        assert_eq!(*app.ui.tool_options, before_options);
        assert_eq!(app.ui.tool_brushes.iter().find(|(tool, _)| *tool == Tool::Eraser).map(|(_, brush)| brush), Some(&destination));
        assert!(app.ui.status_error);
    }

    /// A cross-tool brush preset must not be saved over the outgoing tool's remembered brush or
    /// leave the incoming tool marked as its unrelated brush-library preset.
    #[test]
    fn applying_a_cross_tool_brush_preset_preserves_each_tools_brush_recall() {
        let mut app = app();
        app.ui.tool = Tool::Brush;
        crate::paint_mouse::sync_tool_brush(&mut app);
        app.run("tools.setBrush", json!({"preset": "Chalk"})).unwrap();
        app.run("tools.setBrush", json!({"brush": {"size": 22.0}})).unwrap();
        let brush = serde_json::to_value(&*app.session.tools.brush).unwrap();

        crate::tool_memory::select(&mut app, Tool::Eraser);
        crate::paint_mouse::sync_tool_brush(&mut app);
        app.run("tools.setBrush", json!({"preset": "Chalk"})).unwrap();
        crate::tool_memory::select(&mut app, Tool::Brush);
        crate::paint_mouse::sync_tool_brush(&mut app);
        assert_eq!(app.session.tools.current_preset.as_deref(), Some("Chalk"));

        let stored_brush = serde_json::to_value(&*app.session.tools.brush).unwrap();
        app.run("tool.presets.new", json!({"name": "Stored Eraser", "tool": "eraser", "options": {"brush": {"size": 73.0}}})).unwrap();
        select(&mut app, "Stored Eraser");
        assert_eq!(app.ui.tool, Tool::Eraser);
        assert_eq!(app.session.tools.brush.size, 73.0);
        assert_eq!(app.session.tools.current_preset, None);

        crate::tool_memory::select(&mut app, Tool::Brush);
        crate::paint_mouse::sync_tool_brush(&mut app);
        assert_eq!(serde_json::to_value(&*app.session.tools.brush).unwrap(), brush);
        assert_eq!(app.session.tools.current_preset.as_deref(), Some("Chalk"));

        crate::tool_memory::select(&mut app, Tool::Eraser);
        crate::paint_mouse::sync_tool_brush(&mut app);
        assert_eq!(app.session.tools.brush.size, 73.0);
        assert_eq!(app.session.tools.current_preset, None);
        assert_eq!(stored_brush["size"], json!(22.0));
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
