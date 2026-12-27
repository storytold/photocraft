//! #19016: only Tool Presets inline rename opts into an exactly empty, still-addressable name.
use super::*;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;
use egui::{Key, Modifiers};
use egui_kittest::{Harness, kittest::Queryable};
use photocraft_engine::prefs::SavedPrefsExt as _;
use photocraft_engine::presets::{PresetsExt, tools::ToolPreset};

const FIRST: &str = "First";
const SECOND: &str = "Second";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.ui.tool = Tool::Brush;
    app.session.presets_mut().tool_presets = [(FIRST, 37.0), (SECOND, 52.0)]
        .into_iter()
        .map(|(name, size)| ToolPreset { name: name.into(), tool: "brush".into(), options: json!({"brush": {"size": size}}) })
        .collect();
    app
}

fn rename(app: &mut PhotocraftApp, from: &str, to: &str, allow: bool) -> Result<Value, String> {
    app.run("tool.presets.edit", json!({"action": "rename", "preset": from, "name": to, "allowEmptyName": allow}))
}

#[test]
fn explicit_empty_rename_keeps_one_addressable_preset_and_survives_reload() {
    let mut app = app();
    let before = app.session.presets().tool_presets.clone();
    assert!(app.run("tool.presets.edit", json!({"action": "rename", "preset": FIRST, "name": ""})).is_err(), "missing opt-in remains strict");
    assert!(rename(&mut app, FIRST, "", false).is_err(), "modal/default rename remains strict");
    assert!(rename(&mut app, FIRST, "   ", true).is_err(), "whitespace does not become the empty identity");
    assert_eq!(app.session.presets().tool_presets, before);
    assert_eq!(rename(&mut app, FIRST, "", true).unwrap()["name"], "");
    assert!(rename(&mut app, SECOND, "", true).is_err(), "a second empty name is refused");
    assert_eq!(app.session.presets().tool_presets.iter().filter(|p| p.name.is_empty()).count(), 1);
    assert!(app.run("tool.presets.select", json!({"preset": " "})).is_err(), "a whitespace key cannot alias empty");
    let chosen = app.run("tool.presets.select", json!({"preset": ""})).unwrap();
    assert_eq!(chosen["name"], "");
    assert_eq!(app.session.tools.brush.size, 37.0);
    let mut saved: Value = serde_json::from_str(&app.session.prefs_to_json()).unwrap();
    saved["presets"]["tool_presets"].as_array_mut().unwrap().push(json!({"name": "", "tool": "eraser", "options": {}}));
    let mut restored = photocraft_engine::Session::new();
    restored.load_prefs_json(&saved.to_string()).unwrap();
    assert_eq!(restored.presets().tool_presets.iter().filter(|p| p.name.is_empty()).count(), 1);
    assert_eq!(restored.execute("tool.presets.select", json!({"preset": ""})).unwrap()["name"], "");
    assert_eq!(rename(&mut app, "", "Renamed", false).unwrap()["name"], "Renamed");
    rename(&mut app, "Renamed", "", true).unwrap();
    let before = app.session.presets().tool_presets.clone();
    assert!(app.run("tool.presets.edit", json!({"action": "delete", "preset": ["", "missing"]})).is_err());
    assert_eq!(app.session.presets().tool_presets, before, "bulk delete is all or nothing");
    assert_eq!(app.run("tool.presets.edit", json!({"action": "delete", "preset": ""})).unwrap()["deleted"], 1);
    assert_eq!(app.session.presets().tool_presets.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), [SECOND]);
    let before = app.session.presets().tool_presets.clone();
    assert!(app.run("tool.presets.new", json!({"name": "", "tool": "crop", "allowEmptyName": true})).is_err(), "the opt-in belongs to rename only");
    assert_eq!(app.session.presets().tool_presets, before, "a rejected creation changes no presets");
    let created = app.run("tool.presets.new", json!({"name": "", "tool": "crop"})).unwrap();
    assert!(!created["name"].as_str().unwrap().is_empty(), "new presets retain their fallback-name policy");
}

#[test]
fn only_the_tool_panel_sends_the_explicit_inline_opt_in() {
    for panel in [TOOL_PRESETS, GRADIENTS, PATTERNS, STYLES, SHAPES] {
        let mut app = app();
        let event = PresetEvent::rename(PresetKey::Item(FIRST.into()), "");
        let Some(Act::Run(_, params)) = act(panel, &event, &[], Some(FIRST)) else { panic!("rename is a command") };
        assert_eq!(params.get("allowEmptyName").and_then(Value::as_bool), (panel.id == TOOL_PRESETS.id).then_some(true));
        if panel.id == TOOL_PRESETS.id {
            app.ui.presets_ui.selected.insert(panel.id.into(), FIRST.into());
            let ctx = app.ctx().clone();
            apply(&mut app, &ctx, panel, &[], &[], vec![event]);
            assert_eq!(app.ui.presets_ui.selected.get(panel.id).map(String::as_str), Some(""));
            apply(&mut app, &ctx, panel, &[], &[], vec![PresetEvent::select(PresetKey::Item(String::new()), craft::keymap::Mods::default())]);
            assert_eq!(app.session.tools.brush.size, 37.0);
        }
    }
}

fn key(h: &mut Harness<'_, Box<PhotocraftApp>>, key: Key, modifiers: Modifiers) {
    h.input_mut()
        .events
        .extend([egui::Event::ModifiersChanged(modifiers), egui::Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers }]);
    h.run_steps(1);
    h.input_mut()
        .events
        .extend([egui::Event::Key { key, physical_key: Some(key), pressed: false, repeat: false, modifiers }, egui::Event::ModifiersChanged(Modifiers::NONE)]);
    h.run_steps(3);
}

fn has_icon(shape: &egui::Shape, row: egui::Rect) -> bool {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter().any(|shape| has_icon(shape, row)),
        egui::Shape::PaintChunk(shapes) => shapes.iter().any(|shape| has_icon(&shape.shape, row)),
        egui::Shape::Mesh(mesh) => mesh.texture_id != egui::TextureId::default() && row.contains(mesh.calc_bounds().center()),
        _ => false,
    }
}

#[test]
fn committing_the_inline_field_empty_leaves_an_icon_row_that_still_applies() {
    let app = app();
    let mut h = Harness::builder().with_size(egui::vec2(500.0, 600.0)).build_app(|ui, app| tool_presets_panel(app, ui), app);
    h.run_steps(4);
    PresetBrowser::request_rename(&h.ctx, browser_id(TOOL_PRESETS), &PresetKey::Item(FIRST.into()));
    h.run_steps(4);
    key(&mut h, Key::A, Modifiers::COMMAND);
    key(&mut h, Key::Backspace, Modifiers::NONE);
    key(&mut h, Key::Enter, Modifiers::NONE);
    assert!(h.state().session.presets().tool_presets.iter().any(|p| p.name.is_empty()));
    h.state_mut().run("tools.setBrush", json!({"size": 5.0})).unwrap();
    let row = h.query_by_label("Brush Tool").expect("the unnamed row exposes its tool");
    assert!(h.output().shapes.iter().any(|shape| has_icon(&shape.shape, row.rect())), "the empty label keeps its tool icon");
    row.click();
    h.run_steps(4);
    assert_eq!(h.state().session.tools.brush.size, 37.0, "the empty-name row still applies its preset");
    assert_eq!(h.state().ui.presets_ui.selected.get(TOOL_PRESETS.id).map(String::as_str), Some(""));
}

/// Of three presets named "Ink", the middle one is being renamed while the first may be deleted from outside.
#[test]
fn an_inline_rename_never_lands_on_the_preset_that_took_the_rows_place() {
    use crate::panels::preset_panels::tool_presets::row_key;
    for deleted in [false, true] {
        let mut app = app();
        app.session.presets_mut().tool_presets =
            [10.0, 20.0, 30.0].map(|size| ToolPreset { name: "Ink".into(), tool: "brush".into(), options: json!({"brush": {"size": size}}) }).into();
        let mut h = Harness::builder().with_size(egui::vec2(500.0, 600.0)).build_app(|ui, app| tool_presets_panel(app, ui), app);
        h.run_steps(4);
        PresetBrowser::request_rename(&h.ctx, browser_id(TOOL_PRESETS), &PresetKey::Item(row_key("Ink", 1)));
        h.run_steps(4);
        key(&mut h, Key::A, Modifiers::COMMAND);
        h.input_mut().events.push(egui::Event::Text("Quill".into()));
        h.run_steps(2);
        if deleted {
            h.state_mut().run("tool.presets.edit", json!({"action": "delete", "preset": "Ink", "occurrence": 0})).unwrap();
            h.run_steps(1);
        }
        key(&mut h, Key::Enter, Modifiers::NONE);
        let presets = &h.state().session.presets().tool_presets;
        let renamed: Vec<_> = presets.iter().filter(|p| p.name == "Quill").map(|p| p.options["brush"]["size"].clone()).collect();
        assert_eq!(renamed, if deleted { vec![] } else { vec![json!(20.0)] });
    }
}

#[test]
fn a_second_empty_inline_rename_quietly_keeps_the_name_and_selection() {
    let mut app = app();
    rename(&mut app, FIRST, "", true).unwrap();
    app.session.presets_mut().tool_presets[0].tool = "crop".into();
    crate::panels::preset_panels::tool_presets::remember_selection(&mut app, SECOND);
    app.ui.status = "previous status".into();
    app.ui.status_error = false;
    let ctx = app.ctx().clone();
    let key = PresetKey::Item(SECOND.into());
    // Only the Brush preset is visible. The unnamed Crop preset still owns the empty name.
    apply(&mut app, &ctx, TOOL_PRESETS, &[], std::slice::from_ref(&key), vec![PresetEvent::rename(key.clone(), "")]);
    assert_eq!(app.ui.status, "previous status");
    assert!(!app.ui.status_error);
    assert_eq!(app.ui.presets_ui.selected.get(TOOL_PRESETS.id).map(String::as_str), Some(SECOND));
    assert_eq!(app.session.presets().tool_presets.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["", SECOND]);
}

#[test]
fn renaming_to_empty_respects_sort_by_tool() {
    for sorted in [false, true] {
        let mut app = app();
        // Another tool's preset between the two brushes: unsorted, the renamed brush has no neighbour to pass.
        app.session.presets_mut().tool_presets.insert(1, ToolPreset { name: "Heal".into(), tool: "healing".into(), options: json!({}) });
        app.run("tool.presets.sortByTool", json!({"on": sorted})).unwrap();
        rename(&mut app, SECOND, "", true).unwrap();
        let names: Vec<_> = app.session.presets().tool_presets.iter().map(|preset| preset.name.as_str()).collect();
        assert_eq!(names, if sorted { ["Heal", "", FIRST] } else { [FIRST, "Heal", ""] });
    }
}

#[test]
fn converting_an_unnamed_tool_preset_creates_an_addressable_brush() {
    let mut app = app();
    app.run("brush.presets.save", json!({"name": "BRUSH"})).unwrap();
    rename(&mut app, FIRST, "", true).unwrap();
    let result = app.run("tool.presets.convertAll", json!({})).unwrap();
    assert_eq!(result["converted"][1], SECOND, "named presets keep their names");
    let name = result["converted"][0].as_str().unwrap();
    assert!(!name.trim().is_empty(), "a converted brush needs a name for editing");
    assert!(!name.eq_ignore_ascii_case("BRUSH"), "conversion must not replace the existing brush");
    app.run("brush.presets.rename", json!({"name": name, "newName": "Renamed converted brush"})).unwrap();
    app.run("brush.presets.delete", json!({"name": "Renamed converted brush"})).unwrap();
    assert_eq!(app.session.presets().tool_presets[0].name, "", "the source keeps its empty name");
}
