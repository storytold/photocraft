//! #25822: the Pattern Fill dialog's pattern picker shows the library's folders, closed when it opens, then the
//! patterns in no folder, and its toolbar has the gear menu of the pattern library's rows, which run the Patterns
//! panel's commands. Driven through the dialog on the dialog host, with clicks.
use craft::ui::dialog::{StackDialog, StandardPrompt};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use photocraft_engine::presets::{Group, PresetsExt};
use serde_json::json;

use super::{PatternFillDialog, canvas_key, display_doc, open_new, take};
use crate::PhotocraftApp;
use crate::dialogs::layer_style::pattern_field::{PatternLook, remembered_look};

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

/// The id of the open question, when a `StandardPrompt` is open.
fn question(h: &H) -> Option<craft::ui::dialog::DialogId> {
    h.state().framework.dialogs.get::<StandardPrompt>().map(StackDialog::id)
}

/// Answers the open question with OK.
fn confirm(h: &mut H) {
    let id = question(h).expect("a question is open");
    crate::dialogs::testing::confirm(h.state_mut(), id).expect("the question closes");
    h.run_steps(4);
}

/// Delete Pattern… asks "Delete the pattern "<name>"?" first: until OK the library and the dialog's pattern are as they
/// were, and Cancel keeps them so.
#[test]
fn delete_pattern_asks_and_cancel_leaves_the_library_and_the_dialog_unchanged() {
    let mut h = opened();
    let pattern = held(&h);
    let before = library(&h);
    gear_row(&mut h, "Delete Pattern…");
    let name = h.state().session.patterns.items.iter().find(|p| p.id == pattern).expect("in the library").display_name().to_string();
    assert!(h.query_all_by_label(&format!("Delete the pattern \"{name}\"?")).next().is_some(), "the question names the pattern");
    assert_eq!(library(&h), before, "nothing is deleted before OK");
    let id = question(&h).expect("the question is open");
    crate::dialogs::testing::cancel(h.state_mut(), id).expect("the question closes");
    h.run_steps(4);
    assert!(question(&h).is_none(), "the question closed");
    assert_eq!(library(&h), before, "Cancel leaves the library");
    assert_eq!(held(&h), pattern, "and the dialog's pattern");
}

/// OK on the question removes the dialog's pattern from the library, leaves the others, and moves the dialog to a
/// pattern still there, so OK of the dialog can still make the layer.
#[test]
fn delete_pattern_removes_the_dialogs_pattern_and_moves_off_it() {
    let mut h = opened();
    let pattern = held(&h);
    let before = library(&h);
    assert!(before.contains(&pattern), "the dialog's pattern is a library pattern");
    gear_row(&mut h, "Delete Pattern…");
    confirm(&mut h);
    let after = library(&h);
    assert!(!after.contains(&pattern), "the dialog's pattern left the library: {after:?}");
    assert!(before.iter().filter(|id| **id != pattern).all(|id| after.contains(id)), "the other patterns stay");
    let now = held(&h);
    assert!(after.contains(&now), "the dialog holds a library pattern: {now:?} in {after:?}");
}

/// A pattern deleted from the gear is still in the open picker; picking it again moves the dialog off it.
#[test]
fn a_deleted_pattern_picked_again_from_the_open_picker_is_left() {
    let mut h = opened();
    let pattern = held(&h);
    gear_row(&mut h, "Delete Pattern…");
    confirm(&mut h);
    let ctx = h.ctx.clone();
    let id = super::open_id(h.state()).expect("the dialog is open");
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "pattern", json!(pattern)).expect("the open picker still offers it");
    h.run_steps(4);
    assert!(library(&h).contains(&held(&h)), "the dialog holds a library pattern, not the deleted one: {:?}", held(&h));
}

/// With a single library pattern, a pattern added after the dialog opened is not one the dialog accepts: Delete leaves
/// the dialog where it is and says no pattern is left, rather than moving to a pattern it refuses.
#[test]
fn deleting_the_only_offered_pattern_says_no_pattern_is_left() {
    let mut h = opened();
    // Reopen on a library of one pattern.
    let ctx = h.ctx.clone();
    let open = super::open_id(h.state()).expect("the dialog is open");
    crate::dialogs::cancel(h.state_mut(), &ctx, open).expect("the dialog closes");
    h.run_steps(4);
    h.state_mut().session.presets_mut().pattern_groups.clear();
    h.state_mut().session.patterns.items.truncate(1);
    open_new(h.state_mut()).expect("the Pattern Fill dialog opens again");
    h.run_steps(6);
    let pattern = held(&h);
    gear_row(&mut h, "New Pattern…");
    assert_eq!(library(&h).len(), 2, "the new pattern is in the library");
    gear_row(&mut h, "Delete Pattern…");
    confirm(&mut h);
    assert!(!library(&h).contains(&pattern), "the pattern left the library");
    assert!(h.state().ui.status_error, "the status bar says nothing is left to fill with");
    assert!(h.state().ui.status.contains("No pattern is left"), "{}", h.state().ui.status);
}

/// The view picked in the gear is kept apart from the Layer Style dialog's, which opens as it did.
#[test]
fn a_view_picked_in_the_gear_is_not_the_layer_style_pickers_view() {
    let mut h = opened();
    gear_row(&mut h, "Large List");
    let kept = h.ctx.data(|data| data.get_temp::<PatternLook>(super::look_id()));
    assert_eq!(kept, Some(PatternLook::LargeList), "the dialog remembers its own view");
    assert_eq!(remembered_look(&h.ctx), PatternLook::SmallThumbnail, "the Layer Style dialog's view is unchanged");
}

/// Importing a pattern over the dialog's own id replaces its pixels: the canvas preview is built again.
#[test]
fn the_canvas_preview_follows_a_library_pattern_replaced_while_the_dialog_is_open() {
    let mut h = opened();
    let pattern = held(&h);
    let app = h.state_mut();
    let (_, preview_before) = display_doc(app, 0).expect("the canvas previews the new fill");
    let key_before = canvas_key(app).expect("the canvas has a key");
    let replaced = app.session.patterns.items.iter().find(|p| p.id == pattern).expect("in the library").clone();
    app.session.patterns.upsert(replaced);
    let (_, preview_after) = display_doc(app, 0).expect("the canvas previews the new fill");
    assert_ne!(preview_before, preview_after, "the preview is built again");
    assert_ne!(canvas_key(app), Some(key_before), "the canvas draws again");
}
