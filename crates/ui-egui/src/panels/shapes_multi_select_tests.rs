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

fn confirm_delete(h: &mut H) {
    assert!(
        crate::dialogs::alerts::prompt_tagged::<super::preset_browser::PendingShapesDelete>(h.state()).is_some(),
        "confirmation dialog should be open before deleting multiple shapes or a group"
    );
    h.key_press(Key::Enter);
    h.run_steps(4);
}

#[test]
fn trash_button_removes_all_selected_shapes_and_groups() {
    let mut h = harness(|_| {});
    click_shape(&mut h, "Heart", Modifiers::NONE);
    click_shape(&mut h, "Burst", Modifiers::COMMAND);
    click_group(&mut h, "Arrows", Modifiers::COMMAND);

    let trash = h.get_by_role_and_label(Role::Button, "Delete").rect().center();
    click(&mut h, trash, Modifiers::NONE);
    assert!(symbol_names(&h).contains(&"Heart".to_string()), "nothing is deleted before confirming");
    confirm_delete(&mut h);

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
fn cancelling_delete_confirmation_keeps_all_selected_shapes_and_groups() {
    let mut h = harness(|_| {});
    click_shape(&mut h, "Heart", Modifiers::NONE);
    click_shape(&mut h, "Burst", Modifiers::COMMAND);
    click_group(&mut h, "Arrows", Modifiers::COMMAND);

    let trash = h.get_by_role_and_label(Role::Button, "Delete").rect().center();
    click(&mut h, trash, Modifiers::NONE);
    assert!(crate::dialogs::alerts::prompt_tagged::<super::preset_browser::PendingShapesDelete>(h.state()).is_some());
    h.key_press(Key::Escape);
    h.run_steps(4);

    assert!(crate::dialogs::alerts::prompt_tagged::<super::preset_browser::PendingShapesDelete>(h.state()).is_none());
    let symbols = symbol_names(&h);
    assert!(symbols.contains(&"Heart".to_string()) && symbols.contains(&"Burst".to_string()), "cancelling keeps all shapes");
    assert!(group_names(&h).contains(&"Arrows".to_string()), "cancelling keeps selected groups");
    assert_eq!(
        selected_keys(&h),
        [PresetKey::Item("Heart".into()), PresetKey::Item("Burst".into()), PresetKey::Group("Arrows".into())],
        "cancelling keeps the selection"
    );
}

#[test]
fn delete_key_removes_all_selected_shapes_and_groups() {
    let mut h = harness(|_| {});
    click_shape(&mut h, "Heart", Modifiers::NONE);
    click_shape(&mut h, "Six-Point Star", Modifiers::SHIFT);
    click_group(&mut h, "Arrows", Modifiers::COMMAND);

    h.key_press(Key::Delete);
    h.run_steps(4);
    assert!(symbol_names(&h).contains(&"Heart".to_string()), "nothing is deleted before confirming");
    confirm_delete(&mut h);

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
    confirm_delete(&mut h);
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
    confirm_delete(&mut h);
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
    confirm_delete(&mut h);

    assert!(!h.state().ui.status_error, "deleting a group and its child shape together must not error: {}", h.state().ui.status);
    assert!(!group_names(&h).contains(&"Symbols".to_string()));
    assert!(group_names(&h).contains(&"Arrows".to_string()));
    assert!(selected_keys(&h).is_empty());
}

#[test]
fn space_picks_the_lead_shape_for_the_custom_shape_tool() {
    let mut h = harness(|_| {});
    click_shape(&mut h, "Heart", Modifiers::NONE);
    click_shape(&mut h, "Burst", Modifiers::COMMAND);
    assert_eq!(selected_keys(&h), [PresetKey::Item("Heart".into()), PresetKey::Item("Burst".into())]);

    h.state_mut().ui.tool = Tool::Brush;
    let layers_before = h.state().session.active().unwrap().doc.walk().len();
    h.key_press(Key::Space);
    h.run_steps(4);

    assert_eq!(h.state().ui.tool, Tool::CustomShape, "Space on a shape selects the Custom Shape tool");
    assert_eq!(h.state().ui.presets_ui.custom_shape, "Burst", "Space picks the shape of the lead row");
    assert_eq!(selected_keys(&h), [PresetKey::Item("Burst".into())], "a pick leaves the one shape selected");
    assert_eq!(h.state().session.active().unwrap().doc.walk().len(), layers_before, "Space places no shape");
}

#[test]
fn ctrl_double_click_places_nothing_and_keeps_the_selection() {
    let mut h = harness(|_| {});
    click_shape(&mut h, "Heart", Modifiers::NONE);
    h.state_mut().ui.tool = Tool::Brush;
    let layers_before = h.state().session.active().unwrap().doc.walk().len();
    let history_before = h.state().session.active().unwrap().history.past_len();

    // Two quick Ctrl+clicks add the shape and take it out again: a double click to the browser.
    let pos = h.get_by_role_and_label(Role::ListItem, "Burst").rect().center();
    h.event(Event::ModifiersChanged(Modifiers::COMMAND));
    h.event(Event::PointerMoved(pos));
    h.run_steps(1);
    for _ in 0..2 {
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::COMMAND });
            h.run_steps(1);
        }
    }
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(4);

    assert_eq!(h.state().session.active().unwrap().doc.walk().len(), layers_before, "a modified double click places no shape");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history_before, "a modified double click adds no history step");
    assert_eq!(h.state().ui.presets_ui.custom_shape, "Heart");
    assert_eq!(h.state().ui.tool, Tool::Brush);
    assert_eq!(selected_keys(&h), [PresetKey::Item("Heart".into())], "the second Ctrl+click took the shape out again");
}

#[test]
fn trash_keeps_selected_shapes_in_a_closed_group() {
    let mut h = harness(|_| {});
    click_shape(&mut h, "Heart", Modifiers::NONE);
    click_shape(&mut h, "Burst", Modifiers::COMMAND);
    click_group(&mut h, "Arrows", Modifiers::COMMAND);
    h.state_mut().ui.presets_ui.browsers.get_mut(SHAPES.id).unwrap().toggled.insert(PresetKey::Group("Symbols".into()));
    h.run_steps(4);

    let trash = h.get_by_role_and_label(Role::Button, "Delete").rect().center();
    click(&mut h, trash, Modifiers::NONE);
    confirm_delete(&mut h);

    let symbols = symbol_names(&h);
    assert!(symbols.contains(&"Heart".to_string()) && symbols.contains(&"Burst".to_string()), "shapes the panel does not show stay");
    assert!(!group_names(&h).contains(&"Arrows".to_string()), "the shown selected group is removed");
}

#[test]
fn a_selection_follows_its_shapes_through_a_preset_manager_delete() {
    let mut h = harness(add_three_duplicate_custom_shapes);
    let dups: Vec<Pos2> = h.query_all_by_label("Dup").map(|n| n.rect().center()).collect();
    assert_eq!(dups.len(), 3);
    click_shape(&mut h, "Heart", Modifiers::NONE);
    click(&mut h, dups[1], Modifiers::COMMAND);

    crate::prefs::prefs_ui::presets::run_event(h.state_mut(), "customShapes", egui_pattern_delete(0));
    h.run_steps(4);
    assert_eq!(custom_shape_knot_counts(&h), [4, 5]);

    let trash = h.get_by_role_and_label(Role::Button, "Delete").rect().center();
    click(&mut h, trash, Modifiers::NONE);
    confirm_delete(&mut h);
    assert_eq!(custom_shape_knot_counts(&h), [5], "the selected duplicate, not the one that took its place, is deleted");
    assert!(!symbol_names(&h).contains(&"Heart".to_string()));
}

fn egui_pattern_delete(index: usize) -> craft::ui::patterns::presets::PresetEvent<usize> {
    craft::ui::patterns::presets::PresetEvent::Delete(index)
}

#[test]
fn dragging_one_of_several_selected_shapes_moves_nothing() {
    use craft::behavior::{EditEvent, Mixed};
    use craft::ui::contract::ReorderMove;
    use craft::ui::patterns::presets::PresetEvent;
    use std::sync::Arc;

    let key = |name: &str| PresetKey::Item(name.into());
    let rows = [PresetKey::Group("Symbols".into()), key("Heart"), key("Star"), key("Burst")];
    let moved = |keys: Vec<PresetKey>| {
        let mv = ReorderMove::new(key("Heart"), keys, 2, false);
        PresetEvent::Reorder(EditEvent::set(Mixed::Same(mv.clone()), mv, Arc::from("Reorder"), None))
    };
    assert!(super::preset_browser::act(SHAPES, &moved(vec![key("Heart")]), &rows, None).is_some(), "one shape moves");
    assert!(super::preset_browser::act(SHAPES, &moved(vec![key("Heart"), key("Burst")]), &rows, None).is_none(), "several selected shapes do not");
}

#[test]
fn a_confirmed_delete_of_a_group_with_spaces_around_its_name_reports_that_it_stays() {
    let mut h = harness(|app| {
        // `shape.presets.new` trims a name, so a padded group comes from a saved or imported library.
        let mut padded = app.session.presets().shapes.iter().find(|g| g.name == "Arrows").unwrap().clone();
        padded.name = " Pad ".into();
        app.session.presets_mut().shapes.push(padded);
    });
    click_group(&mut h, " Pad ", Modifiers::NONE);
    h.key_press(Key::Delete);
    h.run_steps(4);
    confirm_delete(&mut h);

    assert!(group_names(&h).contains(&" Pad ".to_string()), "the padded group is left in place");
    assert!(h.state().ui.status_error, "the skipped group is reported");
    assert!(h.state().ui.status.contains("Pad"), "the report names the group: {}", h.state().ui.status);
}

#[test]
fn stale_delete_confirmation_is_rejected_when_custom_shapes_change() {
    let mut h = harness(add_three_duplicate_custom_shapes);
    let dups: Vec<Pos2> = h.query_all_by_label("Dup").map(|n| n.rect().center()).collect();
    assert_eq!(dups.len(), 3);
    click(&mut h, dups[0], Modifiers::NONE);
    click(&mut h, dups[2], Modifiers::COMMAND);
    let trash = h.get_by_role_and_label(Role::Button, "Delete").rect().center();
    click(&mut h, trash, Modifiers::NONE);
    assert!(crate::dialogs::alerts::prompt_tagged::<super::preset_browser::PendingShapesDelete>(h.state()).is_some());

    // Replace the first duplicate with a different single-subpath "Dup" while the confirmation is open.
    crate::prefs::prefs_ui::presets::run_event(h.state_mut(), "customShapes", egui_pattern_delete(0));
    define_polygon(h.state_mut(), "Dup", &[[0.0, 0.0], [50.0, 0.0], [100.0, 50.0], [50.0, 100.0], [0.0, 100.0], [0.0, 50.0]]);
    assert_eq!(custom_shape_knot_counts(&h), [4, 5, 6]);

    confirm_delete(&mut h);
    assert!(h.state().ui.status_error, "stale confirmation should report an error instead of deleting replaced shapes");
    assert_eq!(custom_shape_knot_counts(&h), [4, 5, 6], "no replacement shapes are deleted");
}
