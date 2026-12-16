//! #11884: the Brush Preset picker's row of recently used brushes under the search field. The framework picker draws
//! the row and its gear box; PhotoCraft notes the current preset once per frame, wherever it was chosen, and remembers
//! Show Recent Brushes with the picker's other view settings.

use std::sync::Arc;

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

/// Three distinct tip presets with deliberately different captured sizes and one display name.
fn same_name_duplicates(presets: &[photocraft_paint::BrushPreset]) -> Vec<photocraft_paint::BrushPreset> {
    let duplicates: Vec<_> = ["Soft Round", "Chalk", "Charcoal"]
        .into_iter()
        .zip([11.0, 22.0, 33.0])
        .map(|(source_name, size)| {
            let mut preset = presets.iter().find(|preset| preset.name == source_name).expect("factory presets provide each distinct tip").clone();
            preset.name = "Same name".into();
            preset.builtin = false;
            // These built-ins normally keep the active size. The test needs picking the duplicate to
            // apply its stored size so it can verify which entry the occurrence identifies.
            preset.captures.size = true;
            preset.brush.size = size;
            preset
        })
        .collect();
    assert_ne!(duplicates[0].brush.tip.source(), duplicates[1].brush.tip.source());
    assert_ne!(duplicates[1].brush.tip.source(), duplicates[2].brush.tip.source());
    assert_ne!(*duplicates[0].brush.tip, *duplicates[1].brush.tip, "the duplicate rows use different tip shapes");
    assert_ne!(*duplicates[1].brush.tip, *duplicates[2].brush.tip, "the duplicate rows use different tip shapes");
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
        .map(|key| match key {
            BrushKey::Preset(name) | BrushKey::PresetOccurrence { name, .. } => name.clone(),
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
fn the_row_keeps_at_most_eight() {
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
fn deleting_an_earlier_duplicate_drops_only_ambiguous_recent_tiles() {
    let mut app = app();
    let original_names = names(&app);
    let original_presets = app.session.tools.presets.clone();
    assert!(original_presets.iter().any(|preset| preset.name == "Airbrush Soft" && preset.captures.size && preset.brush.size == 80.0));
    assert!(original_presets.iter().any(|preset| preset.name == "Airbrush Pressure Flow" && preset.captures.size && preset.brush.size == 120.0));
    let mut duplicates = same_name_duplicates(&original_presets);
    duplicates.extend(original_presets.iter().cloned());
    *app.session.tools.presets = Arc::new(duplicates);
    let first_recent = original_names.first().expect("factory presets provide a first Recent entry").clone();
    pick(&mut app, &first_recent);
    let mut h = harness(app);
    assert!(h.query_by_label("Recent brushes").is_some(), "mounted picker shows Recent");
    assert_eq!(
        h.state().ui.brush_picker_state.recent.first(),
        Some(&BrushKey::Preset(first_recent)),
        "the seed Recent entry is recorded against the replaced library"
    );
    let prior_recent = h.state().ui.brush_picker_state.recent.clone();
    let unique_preset = original_presets
        .iter()
        .find(|preset| {
            preset.captures.size
                && !prior_recent
                    .iter()
                    .any(|key| matches!(key, BrushKey::Preset(recent) | BrushKey::PresetOccurrence { name: recent, .. } if recent == &preset.name))
        })
        .expect("an unrelated preset that captures size is available outside the initial Recent entries");
    let unique = unique_preset.name.clone();
    let unique_size = unique_preset.brush.size;

    // Select the middle tip and then a different brush through the production command path.
    h.state_mut().run("tools.setBrush", json!({"preset": "Same name", "presetOccurrence": 1})).unwrap();
    assert_eq!(h.state().session.tools.brush.size, 22.0, "occurrence one selects the middle tip");
    note_recent(h.state_mut());
    h.run_steps(1);
    assert_eq!(
        h.state().ui.brush_picker_state.recent.first(),
        Some(&BrushKey::PresetOccurrence { name: "Same name".into(), occurrence: 1 }),
        "the selected middle duplicate becomes the first Recent entry"
    );

    h.state_mut().run("tools.setBrush", json!({"preset": unique.clone()})).unwrap();
    assert_eq!(h.state().session.tools.brush.size, unique_size, "switching applies the distinct preset");
    note_recent(h.state_mut());
    h.run_steps(1);
    assert_eq!(h.state().ui.brush_picker_state.recent.first(), Some(&BrushKey::Preset(unique.clone())));
    assert!(h.state().ui.brush_picker_state.recent.iter().any(|key| matches!(key, BrushKey::PresetOccurrence { name, occurrence: 1 } if name == "Same name")));
    let expected_after_delete: Vec<_> = h
        .state()
        .ui
        .brush_picker_state
        .recent
        .iter()
        .filter(|key| !matches!(key, BrushKey::Preset(name) | BrushKey::PresetOccurrence { name, .. } if name == "Same name"))
        .cloned()
        .collect();

    h.state_mut().run("brush.presets.delete", json!({"name": "Same name", "occurrence": 0})).unwrap();
    h.run_steps(2);
    note_recent(h.state_mut());
    h.run_steps(1);

    let former_third =
        h.state().session.tools.presets.iter().filter(|preset| preset.name == "Same name").nth(1).expect("the former third tip remains").brush.size;
    assert_eq!(former_third, 33.0, "the old occurrence-one key would now address the former third tip");
    assert_eq!(h.state().ui.brush_picker_state.recent, expected_after_delete, "the ambiguous Recent key is dropped while unrelated entries retain their order");
    assert!(h.state().ui.brush_picker_state.recent.contains(&BrushKey::Preset(unique.clone())), "the unrelated Recent entry remains");
    {
        let recent = h.get_by_label("Recent brushes");
        assert!(recent.query_all_by_label_contains("Same name").next().is_none(), "the displayed Recent subtree has no ambiguous duplicate tile");
    }
    h.run_steps(1);
    assert_eq!(h.state().ui.brush_picker_state.recent, expected_after_delete, "the next frame does not repopulate the ambiguous tile");

    // Make another preset current so clicking the retained Recent tile must select it again.
    let alternate = original_presets
        .iter()
        .find(|preset| preset.captures.size && preset.name != unique && preset.name != "Same name" && preset.brush.size != unique_size)
        .expect("an ordinary preset that captures a distinct size is available");
    h.state_mut().run("tools.setBrush", json!({"preset": alternate.name})).unwrap();
    assert_eq!(h.state().session.tools.brush.size, alternate.brush.size, "the alternate is current before the tile click");
    note_recent(h.state_mut());
    h.run_steps(1);

    {
        let recent = h.get_by_label("Recent brushes");
        let tiles: Vec<_> = recent.query_all_by_label_contains(&unique).collect();
        assert_eq!(tiles.len(), 1, "the unrelated preset has one matching tile inside Recent");
        tiles[0].click();
    }
    h.run_steps(3);
    assert_eq!(h.state().session.tools.brush.size, unique_size, "clicking its Recent tile reselects the unrelated preset");
    assert_eq!(h.state().ui.brush_picker_state.recent.first(), Some(&BrushKey::Preset(unique)));
}

#[test]
fn first_observation_and_unrelated_edits_keep_the_same_duplicate_entry() {
    let mut app = app();
    let original_presets = app.session.tools.presets.clone();
    let mut duplicates = same_name_duplicates(&original_presets);
    duplicates.extend(original_presets.iter().cloned());
    *app.session.tools.presets = Arc::new(duplicates);

    app.run("tools.setBrush", json!({"preset": "Same name", "presetOccurrence": 1})).unwrap();
    note_recent(&mut app);
    let key = BrushKey::PresetOccurrence { name: "Same name".into(), occurrence: 1 };
    assert_eq!(app.ui.brush_picker_state.recent.first(), Some(&key), "the initial library observation records the selected duplicate");

    let unrelated = original_presets.iter().find(|preset| preset.name != "Same name").unwrap().name.clone();
    app.run("brush.presets.rename", json!({"name": unrelated, "newName": "Unrelated rename"})).unwrap();
    note_recent(&mut app);
    assert_eq!(app.session.tools.brush.size, 22.0, "the active duplicate remains the same entry");
    assert_eq!(app.ui.brush_picker_state.recent.first(), Some(&key), "an unrelated edit does not erase the duplicate Recent entry");
}

#[test]
fn editing_an_earlier_sibling_tracks_the_active_entry_and_allows_reselection() {
    let mut app = app();
    let original_presets = app.session.tools.presets.clone();
    let mut duplicates = same_name_duplicates(&original_presets);
    duplicates.extend(original_presets.iter().cloned());
    *app.session.tools.presets = Arc::new(duplicates);
    app.run("tools.setBrush", json!({"preset": "Same name", "presetOccurrence": 1})).unwrap();
    note_recent(&mut app);

    app.run("brush.presets.delete", json!({"name": "Same name", "occurrence": 0})).unwrap();
    assert_eq!(app.session.tools.brush.size, 22.0, "deleting the earlier sibling preserves the selected tip");
    assert_eq!(app.session.tools.current_preset_occurrence, 0, "the selected source is remapped to its new occurrence");
    note_recent(&mut app);
    assert_eq!(
        app.ui.brush_picker_state.recent.first(),
        Some(&BrushKey::Preset("Same name".into())),
        "the active first occurrence uses the canonical preset key"
    );

    app.run("tools.setBrush", json!({"preset": "Same name", "presetOccurrence": 1})).unwrap();
    assert_eq!(app.session.tools.brush.size, 33.0, "the explicit selection targets the surviving third tip");
    note_recent(&mut app);
    assert_eq!(
        app.ui.brush_picker_state.recent.first(),
        Some(&BrushKey::PresetOccurrence { name: "Same name".into(), occurrence: 1 }),
        "an intentional same-name reselection is not suppressed"
    );
}

#[test]
fn moving_distinct_tip_duplicates_drops_the_old_recent_occurrence() {
    let mut app = app();
    let original_presets = app.session.tools.presets.clone();
    let mut duplicates = same_name_duplicates(&original_presets);
    duplicates.extend(original_presets.iter().cloned());
    *app.session.tools.presets = Arc::new(duplicates);

    app.run("tools.setBrush", json!({"preset": "Same name", "presetOccurrence": 0})).unwrap();
    note_recent(&mut app);
    app.run("tools.setBrush", json!({"preset": original_presets[1].name})).unwrap();
    note_recent(&mut app);
    assert!(app.ui.brush_picker_state.recent.contains(&BrushKey::Preset("Same name".into())));

    app.run("brush.presets.move", json!({"name": "Same name", "occurrence": 1, "before": "Same name"})).unwrap();
    assert_eq!(app.session.tools.presets[0].brush.size, 22.0, "the moved occurrence changes the key-to-brush mapping");
    assert_eq!(app.session.tools.presets[1].brush.size, 11.0);
    note_recent(&mut app);
    assert!(
        !app.ui
            .brush_picker_state
            .recent
            .iter()
            .any(|key| matches!(key, BrushKey::Preset(name) | BrushKey::PresetOccurrence { name, .. } if name == "Same name")),
        "the old occurrence is removed when the distinct tip rows move"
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
