//! #11884: the Brush Preset picker's row of recently used brushes under the search field. The framework picker draws
//! the row and its gear box; PhotoCraft notes the current preset once per frame, wherever it was chosen, and remembers
//! Show Recent Brushes with the picker's other view settings.

use crate::app::framework::BuildApp as _;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::*;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.ui.tool = Tool::Brush;
    app.sync_views();
    app
}

fn names(app: &PhotocraftApp) -> Vec<String> {
    app.session.tools.presets.iter().map(|p| p.name.clone()).collect()
}

/// Picks preset `name` the way any route does, then runs the frame's note.
fn pick(app: &mut PhotocraftApp, name: &str) {
    app.run("tools.setBrush", json!({ "preset": name })).unwrap();
    note_recent(app);
}

fn recent(app: &PhotocraftApp) -> Vec<String> {
    app.ui
        .brush_picker_state
        .recent
        .iter()
        .map(|entry| match &entry.key {
            BrushKey::Preset(name) | BrushKey::Duplicate { name, .. } => name.clone(),
            BrushKey::Folder { group, .. } => format!("folder {group}"),
        })
        .collect()
}

#[test]
fn the_current_preset_goes_to_the_front_once() {
    let mut app = app();
    let n = names(&app);
    assert!(n.len() >= 4, "{n:?}");
    for name in [&n[0], &n[1], &n[2]] {
        pick(&mut app, name);
    }
    assert_eq!(recent(&app), [n[2].clone(), n[1].clone(), n[0].clone()], "newest first");
    pick(&mut app, &n[0]);
    assert_eq!(recent(&app), [n[0].clone(), n[2].clone(), n[1].clone()], "moved to the front, not twice");
}

#[test]
fn the_row_keeps_at_most_seven() {
    let max = BrushPickerState::<BrushKey>::RECENT_MAX;
    let mut app = app();
    let n = names(&app);
    assert!(n.len() > max + 2, "enough built-in presets: {}", n.len());
    for name in n.iter().take(max + 3) {
        pick(&mut app, name);
    }
    let r = recent(&app);
    assert_eq!(r.len(), max);
    assert_eq!(r[0], n[max + 2], "the newest stays");
    assert!(!r.contains(&n[0]), "the oldest dropped");
}

#[test]
fn a_preset_changed_anywhere_is_noted_by_the_frame() {
    let mut app = app();
    let n = names(&app);
    app.run("tools.setBrush", json!({ "preset": n[1] })).unwrap();
    assert!(recent(&app).is_empty(), "nothing until a frame runs");
    note_recent(&mut app);
    assert_eq!(recent(&app), [n[1].clone()]);
    let revision = app.ui.brush_picker_state.revision();
    note_recent(&mut app);
    assert_eq!(app.ui.brush_picker_state.revision(), revision, "a frame with nothing new writes nothing");
}

#[test]
fn a_deleted_preset_leaves_the_row() {
    let mut app = app();
    let n = names(&app);
    pick(&mut app, &n[0]);
    pick(&mut app, &n[1]);
    app.run("brush.presets.delete", json!({ "name": n[0] })).unwrap();
    note_recent(&mut app);
    assert_eq!(recent(&app), [n[1].clone()], "no stale entry");
}

#[test]
fn a_preset_picked_in_another_case_is_noted_by_its_own_name() {
    let mut app = app();
    let n = names(&app);
    let shouted = n[1].to_ascii_uppercase();
    assert_ne!(shouted, n[1], "the preset's name has lower-case letters");
    pick(&mut app, &shouted);
    assert_eq!(recent(&app), [n[1].clone()], "noted under the preset's own name");
}

#[test]
fn show_recent_brushes_is_remembered_and_shows_by_default() {
    let mut app = app();
    restore(&mut app);
    assert!(app.ui.brush_picker_state.recent_row, "the row shows by default");
    let mut settings = app.ui.brush_picker_state.settings();
    settings.recent_row = false;
    save(&mut app, &settings);
    let saved = app.session.prefs().brush_picker.clone();
    let mut fresh = self::app();
    fresh.session.prefs.edit(|p| p.brush_picker = saved);
    restore(&mut fresh);
    assert!(!fresh.ui.brush_picker_state.recent_row, "the hidden row stays hidden after a restart");
}

/// The canvas picker, opened near the canvas's top left (room below for the whole gear menu).
fn harness(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(vec2(1200.0, 900.0)).with_step_dt(1.0 / 60.0).with_context(app.ctx().clone()).build_app(
        |ui, app: &mut PhotocraftApp| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            // The canvas shows the picker itself (`canvas_tool_menu::run`).
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    let r = h.state().last_canvas_rect;
    open(h.state_mut(), [r.left() + 20.0, r.top() + 10.0]);
    h.run_steps(3);
    h
}

#[test]
fn the_gear_box_hides_the_row_and_saves_the_view() {
    let mut app = app();
    let n = names(&app);
    pick(&mut app, &n[2]);
    let mut h = harness(app);
    assert!(h.query_by_label("Recent brushes").is_some(), "the row shows under the search field");
    h.get_by_label("Brush Preset Options").click();
    h.run_steps(2);
    h.get_by_label("Show Recent Brushes").click();
    h.run_steps(3);
    assert!(!h.state().ui.brush_picker_state.recent_row, "the box turned the row off");
    assert!(h.query_by_label("Recent brushes").is_none(), "the row is hidden");
    assert_eq!(h.state().session.prefs().brush_picker["recent_row"], json!(false), "remembered with the picker's view");
}

#[test]
fn a_deleted_preset_leaves_the_row_while_another_spelling_stays() {
    let mut app = app();
    let n = names(&app);
    let shouted = n[0].to_ascii_uppercase();
    let mut twin = app.session.tools.presets[0].clone();
    twin.name = shouted.clone();
    std::sync::Arc::make_mut(&mut *app.session.tools.presets).push(twin);
    pick(&mut app, &n[0]);
    pick(&mut app, &n[1]);
    app.run("brush.presets.delete", json!({ "name": n[0] })).unwrap();
    note_recent(&mut app);
    assert!(names(&app).contains(&shouted), "the other spelling stays in the library");
    assert_eq!(recent(&app), [n[1].clone()], "its entry does not stand for the other spelling");
}

/// Adds three presets called "Twin", of sizes 31, 32 and 33.
fn add_twins(app: &mut PhotocraftApp) {
    let lib = std::sync::Arc::make_mut(&mut *app.session.tools.presets);
    for size in [31.0, 32.0, 33.0] {
        let mut twin = lib[0].clone();
        (twin.name, twin.brush.size) = ("Twin".into(), size);
        lib.push(twin);
    }
}

/// The sizes of the "Twin" presets the row's entries stand for.
fn twins(app: &PhotocraftApp) -> Vec<f32> {
    let recent = &app.ui.brush_picker_state.recent;
    recent.iter().filter_map(|e| e.key.preset_in(&app.session.tools.presets)).filter(|p| p.name == "Twin").map(|p| p.brush.size).collect()
}

/// The keys of the row stay on their own presets while namesakes before them go, and leave with them.
#[test]
fn an_entry_follows_its_own_namesake() {
    let mut app = app();
    let n = names(&app);
    add_twins(&mut app);
    app.run("tools.setBrush", json!({"preset": "Twin", "presetOccurrence": 1})).unwrap();
    note_recent(&mut app);
    pick(&mut app, &n[1]);
    assert_eq!(twins(&app), [32.0]);

    app.run("brush.presets.delete", json!({"name": "Twin"})).unwrap();
    note_recent(&mut app);
    assert_eq!(twins(&app), [32.0], "the entry stays on its preset, now the first of the name");

    app.run("brush.presets.delete", json!({"name": "Twin"})).unwrap();
    note_recent(&mut app);
    assert!(names(&app).contains(&"Twin".to_string()), "a namesake remains");
    assert_eq!(recent(&app), [n[1].clone()], "the entry goes with its preset");
}

/// A brush used while the pointer is on the row waits to join it, and follows its preset meanwhile.
#[test]
fn a_waiting_entry_follows_its_own_namesake() {
    let mut app = app();
    let n = names(&app);
    add_twins(&mut app);
    pick(&mut app, &n[2]);
    let mut h = harness(app);
    let row = h.get_by_label("Recent brushes").rect().center();
    h.hover_at(row);
    h.run_steps(2);
    h.state_mut().run("tools.setBrush", json!({"preset": "Twin", "presetOccurrence": 1})).unwrap();
    note_recent(h.state_mut());
    pick(h.state_mut(), &n[1]);
    assert!(twins(h.state()).is_empty(), "the brush waits while the pointer is on the row");

    h.state_mut().run("brush.presets.delete", json!({"name": "Twin"})).unwrap();
    note_recent(h.state_mut());
    h.hover_at(egui::pos2(1190.0, 890.0));
    h.run_steps(2);
    assert_eq!(twins(h.state()), [32.0], "it joins the row as the preset that was used");
}

#[test]
fn a_deleted_waiting_entry_pushes_none_out_of_a_full_row() {
    let max = BrushPickerState::<BrushKey>::RECENT_MAX;
    let mut app = app();
    let n = names(&app);
    add_twins(&mut app);
    for name in n.iter().take(max) {
        pick(&mut app, name);
    }
    let full = recent(&app);
    assert_eq!(full.len(), max);
    let mut h = harness(app);
    let row = h.get_by_label("Recent brushes").rect().center();
    h.hover_at(row);
    h.run_steps(2);
    h.state_mut().run("tools.setBrush", json!({"preset": "Twin", "presetOccurrence": 1})).unwrap();
    note_recent(h.state_mut());
    pick(h.state_mut(), &full[0]);
    h.state_mut().run("brush.presets.delete", json!({"name": "Twin", "occurrence": 1})).unwrap();
    note_recent(h.state_mut());
    assert_eq!(recent(h.state()), full, "the row keeps every entry it showed");
}
