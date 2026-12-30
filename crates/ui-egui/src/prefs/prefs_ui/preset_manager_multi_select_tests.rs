//! #26026: in the Preset Manager, Shift+click selects the range from the anchor and Ctrl+click toggles one preset, and
//! Delete removes exactly the selected presets and empties the selection. `edit.presets.presetManager` deletes a list
//! of indices or names in one call, so automation can do the same.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::{Manager, load_names, open_manager};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The Preset Manager open on Brushes, shown through `dialogs::run`.
fn manager() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    open_manager(&mut app);
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    crate::PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    assert!(h.state().framework.dialogs.get::<Manager>().is_some(), "the Preset Manager is open");
    h
}

/// The brush presets' names, in order.
fn brushes(h: &mut H) -> Vec<String> {
    load_names(h.state_mut(), "brushes")
}

/// Clicks the row named `name` with `modifiers` held.
fn click_row(h: &mut H, name: &str, modifiers: egui::Modifiers) {
    h.query_all_by_label(name).find(|n| n.accesskit_node().role() != Role::Label).unwrap_or_else(|| panic!("the row {name}")).click_modifiers(modifiers);
    h.run_steps(4);
}

/// The selected presets by index, in order.
fn selected(h: &H) -> Vec<usize> {
    let mut items: Vec<usize> = h.state().framework.dialogs.get::<Manager>().expect("the Preset Manager is open").selection().items.iter().copied().collect();
    items.sort_unstable();
    items
}

#[test]
fn shift_selects_a_range_ctrl_toggles_and_delete_removes_exactly_the_selection() {
    let mut h = manager();
    let names = brushes(&mut h);
    assert!(names.len() > 5, "enough brushes for a range and a toggle: {names:?}");
    click_row(&mut h, &names[0], egui::Modifiers::NONE);
    click_row(&mut h, &names[2], egui::Modifiers::SHIFT);
    assert_eq!(selected(&h), [0, 1, 2], "Shift+click selects the range from the anchor");
    click_row(&mut h, &names[4], egui::Modifiers::COMMAND);
    assert_eq!(selected(&h), [0, 1, 2, 4], "Ctrl+click adds one preset");
    click_row(&mut h, &names[1], egui::Modifiers::COMMAND);
    assert_eq!(selected(&h), [0, 2, 4], "Ctrl+click on a selected preset takes it out");

    h.get_by_role_and_label(Role::Button, "Delete").click();
    h.run_steps(4);
    let kept: Vec<String> = names.iter().enumerate().filter(|(i, _)| ![0, 2, 4].contains(i)).map(|(_, n)| n.clone()).collect();
    assert_eq!(brushes(&mut h), kept, "exactly the three selected presets are gone, not the ones the first delete moved up");
    assert!(selected(&h).is_empty(), "the selection is empty after the delete");
    assert!(h.state().framework.dialogs.get::<Manager>().is_some(), "the Preset Manager stays open");
}

#[test]
fn the_command_deletes_a_list_of_indices_or_names_in_one_call() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let names = load_names(&mut app, "patterns");
    assert!(names.len() > 3, "enough patterns: {names:?}");
    let out = app.run("edit.presets.presetManager", json!({"action": "delete", "kind": "patterns", "index": [2, 0]})).unwrap();
    let kept: Vec<String> = names.iter().enumerate().filter(|(i, _)| ![0, 2].contains(i)).map(|(_, n)| n.clone()).collect();
    assert_eq!(load_names(&mut app, "patterns"), kept, "indices name the presets as listed before the call");
    assert_eq!(out["patterns"], json!(kept), "the answer lists what is left");

    let brushes = load_names(&mut app, "brushes");
    let doomed = [brushes[3].clone(), brushes[1].clone()];
    app.run("edit.presets.presetManager", json!({"action": "delete", "kind": "brushes", "name": doomed})).unwrap();
    let left = load_names(&mut app, "brushes");
    assert_eq!(left.len(), brushes.len() - 2, "two names delete two brushes");
    assert!(doomed.iter().all(|name| !left.contains(name)), "{left:?}");

    let before = load_names(&mut app, "brushes");
    for missing in [100_000, u64::from(u32::MAX) + 1] {
        let refused = app.run("edit.presets.presetManager", json!({"action": "delete", "kind": "brushes", "index": [0, missing]}));
        assert!(refused.is_err(), "no preset at index {missing}");
        assert_eq!(load_names(&mut app, "brushes"), before, "a refused list deletes nothing");
    }
}
