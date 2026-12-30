//! #25822: the Pattern Fill dialog's pattern picker shows the library's folders, closed when it opens, then the
//! patterns in no folder, and its toolbar has the gear menu of the pattern library's rows, which run the Patterns
//! panel's commands. Driven through the dialog on the dialog host, with clicks.
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use photocraft_engine::presets::{Group, PresetsExt};
use serde_json::json;

use super::{PatternFillDialog, open_new, take};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The patterns the tests use, by shown name. Built-in patterns only serve as the pixel source: each is taken under a
/// name and an id of its own (`tile-<index>`), so nothing here depends on what the shipped library holds.
const TILES: [&str; 6] = ["Plain", "Stripes", "Dots", "Linen", "Canvas", "Unfiled"];

/// The gear menu's rows as the reference application lists them, separators left out.
const GEAR_ROWS: [&str; 11] = [
    "New Pattern…",
    "Rename Pattern…",
    "Delete Pattern…",
    "Text Only",
    "Small Thumbnail",
    "Large Thumbnail",
    "Small List",
    "Large List",
    "Append Default Patterns…",
    "Import Patterns…",
    "Export Selected Patterns…",
];

/// A document and a library of our own: "Basics" holds the first three patterns, "Cloth" the next two, and `Unfiled`
/// belongs to no folder.
fn app_with_patterns() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    let mut builtins = photocraft_engine::pattern_cmds::builtin();
    app.session.patterns.items.clear();
    for (index, name) in TILES.iter().enumerate() {
        let mut pattern = builtins.remove(0);
        pattern.id = format!("tile-{index}");
        pattern.name = (*name).to_string();
        app.session.patterns.upsert(pattern);
    }
    app.session.presets_mut().pattern_groups = vec![
        Group::new("Basics", vec!["tile-0".to_string(), "tile-1".to_string(), "tile-2".to_string()]),
        Group::new("Cloth", vec!["tile-3".to_string(), "tile-4".to_string()]),
    ];
    app
}

/// Layer › New Fill Layer › Pattern… open on the dialog host.
fn opened() -> H {
    let app = app_with_patterns();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 900.0)).with_context(ctx).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            app.framework.dialogs.run(ui);
            take(app, ui.ctx());
        },
        app,
    );
    open_new(h.state_mut()).expect("the Pattern Fill dialog opens");
    h.run_steps(6);
    h
}

/// A node's accessible name, without a trailing colon.
fn name_of(node: &Node<'_>) -> String {
    node.accesskit_node().label().map(|label| label.trim_end_matches(':').to_string()).unwrap_or_default()
}

/// Opens the Pattern field's popup.
fn open_popup(h: &mut H) {
    h.query_all_by_role(Role::ComboBox).rfind(|node| name_of(node) == "Pattern").expect("the Pattern field").click();
    h.run_steps(6);
}

/// Whether a node named `label` is shown.
fn shown(h: &H, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

/// The rows of the open gear menu, top to bottom: (top, name, disabled).
fn gear_rows(h: &H) -> Vec<(f32, String, bool)> {
    let mut rows: Vec<(f32, String, bool)> = [Role::MenuItem, Role::MenuItemRadio, Role::MenuItemCheckBox]
        .into_iter()
        .flat_map(|role| h.query_all_by_role(role).map(|node| (node.rect().top(), name_of(&node), node.accesskit_node().is_disabled())).collect::<Vec<_>>())
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows
}

/// Opens the popup and its gear menu.
fn open_gear(h: &mut H) {
    open_popup(h);
    h.query_all_by_label("Pattern Options").next().expect("the gear button").click();
    h.run_steps(4);
}

/// Opens the gear and clicks its enabled row named `label`.
fn gear_row(h: &mut H, label: &str) {
    open_gear(h);
    let rows = gear_rows(h);
    assert!(rows.iter().any(|(_, name, disabled)| name == label && !disabled), "the gear menu has an enabled {label:?} row: {rows:?}");
    let row = [Role::MenuItem, Role::MenuItemRadio, Role::MenuItemCheckBox]
        .into_iter()
        .find_map(|role| h.query_all_by_role(role).find(|node| name_of(node) == label))
        .unwrap_or_else(|| panic!("the {label:?} row"));
    row.click();
    h.run_steps(6);
}

/// The ids of the library's patterns.
fn library(h: &H) -> Vec<String> {
    h.state().session.patterns.items.iter().map(|pattern| pattern.id.clone()).collect()
}

/// The pattern the dialog holds.
fn held(h: &H) -> String {
    h.state().framework.dialogs.get::<PatternFillDialog>().expect("the dialog is open").current().pattern.clone()
}

/// The popup opens with the library's folders closed: their headers show, their patterns do not, and the pattern in no
/// folder does.
#[test]
fn the_folders_are_closed_when_the_picker_opens() {
    let mut h = opened();
    open_popup(&mut h);
    assert!(shown(&h, "Basics") && shown(&h, "Cloth"), "the folders show");
    for inside in ["Stripes", "Dots", "Linen", "Canvas"] {
        assert!(!shown(&h, inside), "{inside} stays inside its closed folder");
    }
    assert!(shown(&h, "Unfiled"), "the pattern in no folder shows");
}

/// The picker's gear lists the pattern library's rows in the reference application's order.
#[test]
fn the_gear_menu_lists_the_library_rows_in_order() {
    let mut h = opened();
    open_gear(&mut h);
    let rows: Vec<String> = gear_rows(&h).into_iter().map(|(_, name, _)| name).collect();
    assert_eq!(rows, GEAR_ROWS, "the gear menu's rows");
    let disabled: Vec<String> = gear_rows(&h).into_iter().filter(|(_, _, disabled)| *disabled).map(|(_, name, _)| name).collect();
    assert!(disabled.contains(&"Append Default Patterns…".to_string()), "Append Default Patterns has no command yet: {disabled:?}");
}

/// New Pattern… defines a pattern into the library, as the Patterns panel's New does.
#[test]
fn new_pattern_adds_a_pattern_to_the_library() {
    let mut h = opened();
    let before = library(&h);
    gear_row(&mut h, "New Pattern…");
    let after = library(&h);
    assert_eq!(after.len(), before.len() + 1, "the library holds one more pattern: {before:?} then {after:?}");
    assert!(before.iter().all(|id| after.contains(id)), "and keeps the ones it had");
}

/// Delete Pattern… removes the dialog's pattern from the library, leaves the others, and moves the dialog to a pattern
/// still there, so OK can still make the layer.
#[test]
fn delete_pattern_removes_the_dialogs_pattern_and_moves_off_it() {
    let mut h = opened();
    let pattern = held(&h);
    let before = library(&h);
    assert!(before.contains(&pattern), "the dialog's pattern is a library pattern");
    gear_row(&mut h, "Delete Pattern…");
    let after = library(&h);
    assert!(!after.contains(&pattern), "the dialog's pattern left the library: {after:?}");
    assert!(before.iter().filter(|id| **id != pattern).all(|id| after.contains(id)), "the other patterns stay");
    let now = held(&h);
    assert!(after.contains(&now), "the dialog holds a library pattern: {now:?} in {after:?}");
}
