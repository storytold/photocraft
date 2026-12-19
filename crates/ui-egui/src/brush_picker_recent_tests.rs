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

fn three_same_name_tips(presets: &[photocraft_paint::BrushPreset]) -> Vec<photocraft_paint::BrushPreset> {
    let duplicates: Vec<_> = ["Soft Round", "Chalk", "Charcoal"]
        .into_iter()
        .zip([11.0, 22.0, 33.0])
        .map(|(source_name, size)| {
            let mut preset = presets.iter().find(|preset| preset.name == source_name).expect("factory preset exists").clone();
            preset.name = "Same name".into();
            preset.builtin = false;
            preset.captures.size = true;
            preset.brush.size = size;
            preset
        })
        .collect();
    assert_ne!(duplicates[0].brush.tip.source(), duplicates[1].brush.tip.source());
    assert_ne!(duplicates[1].brush.tip.source(), duplicates[2].brush.tip.source());
    assert_ne!(duplicates[0].brush.tip.source(), duplicates[2].brush.tip.source());
    duplicates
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
fn deleting_a_same_name_peer_drops_the_ambiguous_recent() {
    let mut app = app();
    let originals = app.session.tools.presets.clone();
    let original_names = names(&app);
    let mut duplicates = three_same_name_tips(&originals);
    duplicates.extend(originals.iter().cloned());
    *app.session.tools.presets = std::sync::Arc::new(duplicates);

    let seed = original_names[0].clone();
    pick(&mut app, &seed);
    let mut h = harness(app);
    assert!(h.query_by_label("Recent brushes").is_some());
    let unique_preset = originals.iter().find(|preset| preset.captures.size && preset.name != seed).unwrap();
    let unique = unique_preset.name.clone();
    let unique_size = unique_preset.brush.size;

    h.state_mut().run("tools.setBrush", json!({"preset":"Same name", "presetOccurrence":1})).unwrap();
    assert_eq!(h.state().session.tools.brush.size, 22.0);
    note_recent(h.state_mut());
    h.run_steps(1);
    h.state_mut().run("tools.setBrush", json!({"preset":unique})).unwrap();
    note_recent(h.state_mut());
    h.run_steps(1);
    assert!(h.state().ui.brush_picker_state.recent.iter().any(|entry| entry.key == BrushKey::Duplicate { name: "Same name".into(), nth: 1 }));

    let expected_healthy: Vec<_> =
        h.state().ui.brush_picker_state.recent.iter().filter(|entry| entry.key.preset_name().is_none_or(|(name, _)| name != "Same name")).cloned().collect();
    h.state_mut().run("brush.presets.delete", json!({"name":"Same name", "occurrence":0})).unwrap();
    h.run_steps(2);
    note_recent(h.state_mut());
    h.run_steps(1);
    let remaining_sizes: Vec<_> = h.state().session.tools.presets.iter().filter(|preset| preset.name == "Same name").map(|preset| preset.brush.size).collect();
    assert_eq!(remaining_sizes, [22.0, 33.0]);
    assert_eq!(h.state().ui.brush_picker_state.recent, expected_healthy, "unrelated prior Recent entries retain order");
    assert!(h.state().ui.brush_picker_state.recent.iter().any(|entry| entry.key == BrushKey::Preset(seed.clone())));
    assert!(h.state().ui.brush_picker_state.recent.iter().any(|entry| entry.key == BrushKey::Preset(unique.clone())));
    assert_eq!(h.state().session.tools.brush.size, unique_size);
    assert!(h.get_by_label("Recent brushes").query_all_by_label_contains("Same name").next().is_none(), "displayed Recent omits the ambiguous duplicate tile");
    let alternate = originals.iter().find(|preset| preset.name != unique && preset.captures.size && preset.brush.size != unique_size).unwrap();
    h.state_mut().run("tools.setBrush", json!({"preset":alternate.name})).unwrap();
    note_recent(h.state_mut());
    h.run_steps(1);
    let recent = h.get_by_label("Recent brushes");
    let tiles: Vec<_> = recent.query_all_by_label_contains(&unique).collect();
    assert_eq!(tiles.len(), 1, "the healthy preset remains as one displayed tile");
    tiles[0].click();
    h.run_steps(3);
    assert_eq!(h.state().session.tools.brush.size, unique_size, "the displayed healthy Recent tile reselects its preset");
}

#[test]
fn unrelated_edits_keep_healthy_recents_and_duplicate_reorders_drop_only_ambiguous_keys() {
    let mut app = app();
    let originals = app.session.tools.presets.clone();
    let mut duplicates = three_same_name_tips(&originals);
    duplicates.extend(originals.iter().cloned());
    *app.session.tools.presets = std::sync::Arc::new(duplicates);
    pick(&mut app, &originals[0].name);
    pick(&mut app, "Same name");
    pick(&mut app, &originals[1].name);
    let healthy: Vec<_> =
        app.ui.brush_picker_state.recent.iter().filter(|entry| entry.key.preset_name().is_none_or(|(name, _)| name != "Same name")).cloned().collect();
    let unrelated = originals.iter().find(|preset| preset.name != originals[0].name && preset.name != originals[1].name).unwrap().name.clone();
    app.run("brush.presets.rename", json!({"name":unrelated, "newName":"Unrelated renamed"})).unwrap();
    note_recent(&mut app);
    assert!(healthy.iter().all(|entry| app.ui.brush_picker_state.recent.contains(entry)), "unrelated edit preserves healthy prior Recent entries");
    app.run("brush.presets.move", json!({"name":"Same name", "occurrence":1, "before":"Same name"})).unwrap();
    note_recent(&mut app);
    assert!(healthy.iter().all(|entry| app.ui.brush_picker_state.recent.contains(entry)), "duplicate reorder preserves unrelated Recent entries");
    assert!(
        !app.ui.brush_picker_state.recent.iter().any(|entry| entry.key.preset_name().is_some_and(|(name, _)| name == "Same name")),
        "reorder drops stale duplicate identities"
    );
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
