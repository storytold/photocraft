//! #31931: Multi-select in the Shapes panel (Shift+click range, Ctrl/Cmd+click toggle for shapes
//! and groups, no tool/shape/document change on modifier clicks, Trash button and Delete key
//! removing every selected shape and group, including duplicate-named shapes).

use egui::{Event, Key, Modifiers, PointerButton, Pos2, accesskit::Role, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_engine::presets::PresetsExt;
use serde_json::json;

use super::preset_browser::{PresetKey, SHAPES, shapes_selection};
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness(setup: impl FnOnce(&mut PhotocraftApp)) -> H {
    let mut h = Harness::builder().with_size(vec2(1200.0, 800.0)).with_step_dt(1.0 / 60.0).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.run("file.new", json!({"width": 200, "height": 120})).unwrap();
        setup(&mut app);
        crate::menus::invoke(&mut app, &cc.egui_ctx, "window.panel.shapes", json!({})).unwrap();
        crate::menus::invoke(&mut app, &cc.egui_ctx, "window.panel.window", json!({"panel": "shapes", "native": false})).unwrap();
        app
    });
    h.run_steps(8);
    h
}

fn click(h: &mut H, pos: Pos2, modifiers: Modifiers) {
    h.event(Event::ModifiersChanged(modifiers));
    h.event(Event::PointerMoved(pos));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers });
        h.run_steps(1);
    }
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(4);
}

fn click_shape(h: &mut H, label: &str, modifiers: Modifiers) {
    let pos = h.get_by_role_and_label(Role::ListItem, label).rect().center();
    click(h, pos, modifiers);
}

fn click_group(h: &mut H, label: &str, modifiers: Modifiers) {
    let pos = h.get_by_role_and_label(Role::ListBoxOption, label).rect().center();
    click(h, pos, modifiers);
}

fn selected_keys(h: &H) -> Vec<PresetKey> {
    shapes_selection(&h.ctx, &h.state().ui.presets_ui).items
}

fn symbol_names(h: &H) -> Vec<String> {
    h.state().session.presets().shapes.iter().find(|g| g.name == "Symbols").map(|g| g.items.iter().map(|s| s.name.clone()).collect()).unwrap_or_default()
}

fn group_names(h: &H) -> Vec<String> {
    h.state().session.presets().shapes.iter().map(|g| g.name.clone()).collect()
}

fn define_polygon(app: &mut PhotocraftApp, name: &str, knots: &[[f64; 2]]) {
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
    app.run("edit.defineCustomShape", json!({"name": name})).unwrap();
}

fn add_three_duplicate_custom_shapes(app: &mut PhotocraftApp) {
    define_polygon(app, "Dup", &[[50.0, 0.0], [100.0, 100.0], [0.0, 100.0]]);
    define_polygon(app, "Dup", &[[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]]);
    define_polygon(app, "Dup", &[[50.0, 0.0], [100.0, 38.0], [82.0, 100.0], [18.0, 100.0], [0.0, 38.0]]);
}

fn custom_shape_knot_counts(h: &H) -> Vec<usize> {
    h.state().session.edit_state.custom_shapes.iter().map(|s| s.path.subpaths[0].knots.len()).collect()
}

#[test]
fn shift_click_selects_range_and_leaves_tool_shape_and_document_unchanged() {
    let mut h = harness(|_| {});
    click_shape(&mut h, "Heart", Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::CustomShape);
    assert_eq!(h.state().ui.presets_ui.custom_shape, "Heart");
    assert_eq!(selected_keys(&h), [PresetKey::Item("Heart".into())]);

    // Switch away from Custom Shape tool so we verify Shift+click does not switch it back.
    h.state_mut().ui.tool = Tool::Brush;
    let layers_before = h.state().session.active().unwrap().doc.walk().len();
    let history_before = h.state().session.active().unwrap().history.past_len();

    click_shape(&mut h, "Burst", Modifiers::SHIFT);
    assert_eq!(
        selected_keys(&h),
        [PresetKey::Item("Heart".into()), PresetKey::Item("Star".into()), PresetKey::Item("Six-Point Star".into()), PresetKey::Item("Burst".into()),],
        "Shift+click selects both endpoints and everything between them in list order"
    );
    assert_eq!(h.state().ui.tool, Tool::Brush, "Shift+click must not change the active tool");
    assert_eq!(h.state().ui.presets_ui.custom_shape, "Heart", "Shift+click must not change the Custom Shape tool's active shape");
    assert_eq!(h.state().session.active().unwrap().doc.walk().len(), layers_before, "Shift+click must not change the document");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history_before, "Shift+click must not add a history step");
}

#[test]
fn ctrl_click_toggles_shapes_and_groups_together_without_changing_tool_or_document() {
    let mut h = harness(|_| {});
    click_shape(&mut h, "Heart", Modifiers::NONE);
    assert_eq!(h.state().ui.presets_ui.custom_shape, "Heart");

    h.state_mut().ui.tool = Tool::Brush;
    let layers_before = h.state().session.active().unwrap().doc.walk().len();
    let history_before = h.state().session.active().unwrap().history.past_len();

    // Ctrl+click adds another shape.
    click_shape(&mut h, "Burst", Modifiers::COMMAND);
    assert_eq!(selected_keys(&h), [PresetKey::Item("Heart".into()), PresetKey::Item("Burst".into())]);
    assert_eq!(h.state().ui.tool, Tool::Brush);
    assert_eq!(h.state().ui.presets_ui.custom_shape, "Heart");

    // Ctrl+click adds a group alongside the shapes.
    click_group(&mut h, "Arrows", Modifiers::COMMAND);
    assert_eq!(selected_keys(&h), [PresetKey::Item("Heart".into()), PresetKey::Item("Burst".into()), PresetKey::Group("Arrows".into())]);
    assert_eq!(h.state().ui.tool, Tool::Brush);
    assert_eq!(h.state().ui.presets_ui.custom_shape, "Heart");

    // Ctrl+click removes a shape from the selection.
    click_shape(&mut h, "Heart", Modifiers::COMMAND);
    assert_eq!(selected_keys(&h), [PresetKey::Item("Burst".into()), PresetKey::Group("Arrows".into())]);
    assert_eq!(h.state().ui.tool, Tool::Brush);
    assert_eq!(h.state().ui.presets_ui.custom_shape, "Heart");
    assert_eq!(h.state().session.active().unwrap().doc.walk().len(), layers_before);
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history_before);
}

#[test]
fn trash_button_removes_all_selected_shapes_and_groups() {
    let mut h = harness(|_| {});
    click_shape(&mut h, "Heart", Modifiers::NONE);
    click_shape(&mut h, "Burst", Modifiers::COMMAND);
    click_group(&mut h, "Arrows", Modifiers::COMMAND);

    let trash = h.get_by_role_and_label(Role::Button, "Delete").rect().center();
    click(&mut h, trash, Modifiers::NONE);

    assert!(!h.state().ui.status_error, "deleting shapes and groups should succeed: {}", h.state().ui.status);
    let symbols = symbol_names(&h);
    assert!(!symbols.contains(&"Heart".to_string()));
    assert!(!symbols.contains(&"Burst".to_string()));
    assert!(symbols.contains(&"Star".to_string()), "unselected shapes stay");
    assert!(!group_names(&h).contains(&"Arrows".to_string()), "selected group is removed");
    assert!(group_names(&h).contains(&"Symbols".to_string()), "unselected groups stay");
    assert!(selected_keys(&h).is_empty(), "selection clears after deleting selected items");
}

#[test]
fn delete_key_removes_all_selected_shapes_and_groups() {
    let mut h = harness(|_| {});
    click_shape(&mut h, "Heart", Modifiers::NONE);
    click_shape(&mut h, "Six-Point Star", Modifiers::SHIFT);
    click_group(&mut h, "Arrows", Modifiers::COMMAND);

    h.key_press(Key::Delete);
    h.run_steps(4);

    assert!(!h.state().ui.status_error, "Delete key should remove every selected shape and group: {}", h.state().ui.status);
    let symbols = symbol_names(&h);
    assert!(!symbols.contains(&"Heart".to_string()));
    assert!(!symbols.contains(&"Star".to_string()));
    assert!(!symbols.contains(&"Six-Point Star".to_string()));
    assert!(symbols.contains(&"Burst".to_string()), "unselected shapes stay");
    assert!(!group_names(&h).contains(&"Arrows".to_string()), "selected group is removed");
    assert!(selected_keys(&h).is_empty(), "selection clears after Delete");
}

#[test]
fn deleting_duplicate_named_custom_shapes_removes_only_selected_ones() {
    // Case 1: Three shapes named "Dup" (3, 4, 5 knots); select only the middle one (4 knots) and click Trash.
    let mut h = harness(add_three_duplicate_custom_shapes);
    let dups: Vec<Pos2> = h.query_all_by_label("Dup").map(|n| n.rect().center()).collect();
    assert_eq!(dups.len(), 3, "three duplicate-named custom shapes are shown");
    click(&mut h, dups[1], Modifiers::NONE);
    let trash = h.get_by_role_and_label(Role::Button, "Delete").rect().center();
    click(&mut h, trash, Modifiers::NONE);
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
    assert_eq!(custom_shape_knot_counts(&h), [3, 5], "only the selected duplicate is removed");

    // Case 2: Select 1st (3 knots) and 3rd (5 knots) with Ctrl+click, then press Delete key.
    let mut h = harness(add_three_duplicate_custom_shapes);
    let dups: Vec<Pos2> = h.query_all_by_label("Dup").map(|n| n.rect().center()).collect();
    assert_eq!(dups.len(), 3);
    click(&mut h, dups[0], Modifiers::NONE);
    click(&mut h, dups[2], Modifiers::COMMAND);
    h.key_press(Key::Delete);
    h.run_steps(4);
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
    assert_eq!(custom_shape_knot_counts(&h), [4], "both selected duplicates are removed and the unselected middle one stays");

    // Case 3: Select all three duplicates with Shift+click and click Trash.
    let mut h = harness(add_three_duplicate_custom_shapes);
    let dups: Vec<Pos2> = h.query_all_by_label("Dup").map(|n| n.rect().center()).collect();
    assert_eq!(dups.len(), 3);
    click(&mut h, dups[0], Modifiers::NONE);
    click(&mut h, dups[2], Modifiers::SHIFT);
    let trash = h.get_by_role_and_label(Role::Button, "Delete").rect().center();
    click(&mut h, trash, Modifiers::NONE);
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
    assert!(custom_shape_knot_counts(&h).is_empty(), "all three selected duplicates are removed");
    assert!(!h.state().ui.presets_ui.selected.contains_key(SHAPES.id));
}

#[test]
fn deleting_group_and_its_own_shape_together_succeeds_without_error() {
    let mut h = harness(|_| {});
    click_shape(&mut h, "Heart", Modifiers::NONE);
    click_group(&mut h, "Symbols", Modifiers::COMMAND);
    assert_eq!(selected_keys(&h), [PresetKey::Item("Heart".into()), PresetKey::Group("Symbols".into())]);

    let trash = h.get_by_role_and_label(Role::Button, "Delete").rect().center();
    click(&mut h, trash, Modifiers::NONE);

    assert!(!h.state().ui.status_error, "deleting a group and its child shape together must not error: {}", h.state().ui.status);
    assert!(!group_names(&h).contains(&"Symbols".to_string()));
    assert!(group_names(&h).contains(&"Arrows".to_string()));
    assert!(selected_keys(&h).is_empty());
}
