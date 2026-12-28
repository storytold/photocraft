//! The Patterns panel's New button asks for the pattern's name in the Define Pattern dialog before it adds the
//! pattern (#31576). `pattern.presets.new` still adds one at once.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::presets::PresetsExt as _;
use serde_json::json;

use super::{PATTERNS, PresetEvent, PresetFooterEvent};
use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A document named `Tile.png` and the Patterns panel open.
fn panel() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "name": "Tile"})).unwrap();
    let mut h = app_harness(app);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.patterns", json!({"show": true})).unwrap();
    h.run_steps(6);
    h
}

fn press_new(h: &mut H) {
    let ctx = h.ctx.clone();
    super::apply(h.state_mut(), &ctx, PATTERNS, &[], &[], vec![PresetEvent::Footer(PresetFooterEvent::New)]);
    h.run_steps(4);
}

fn library(h: &H) -> Vec<String> {
    h.state().session.patterns.items.iter().map(|pattern| pattern.name.clone()).collect()
}

fn dialogs(h: &H) -> usize {
    h.state().framework.dialogs.open_dialogs().len()
}

fn name_field(h: &H) -> Option<String> {
    h.query_by_role_and_label(Role::TextInput, "Name:").and_then(|node| node.accesskit_node().value())
}

fn selected(h: &H) -> Option<String> {
    h.state().ui.presets_ui.selected.get("patterns").cloned()
}

/// The ids of the first folder that holds `id`, in order.
fn folder_of(h: &H, id: &str) -> Vec<String> {
    let groups = &h.state().session.presets().pattern_groups;
    groups.iter().find(|group| group.items.iter().any(|item| item == id)).map(|group| group.items.clone()).unwrap_or_default()
}

#[test]
fn new_opens_the_name_dialog_and_adds_nothing_before_ok() {
    let mut h = panel();
    let before = library(&h);
    press_new(&mut h);
    assert_eq!(dialogs(&h), 1, "the Define Pattern dialog is open");
    assert_eq!(name_field(&h).as_deref(), Some("Tile"), "the suggested name is the document's");
    assert_eq!(library(&h), before, "nothing is added yet");
}

#[test]
fn ok_adds_the_named_pattern_after_the_selected_one_and_selects_it() {
    let mut h = panel();
    let first = h.state_mut().run("pattern.presets.new", json!({"name": "First"})).unwrap()["pattern"].as_str().unwrap().to_owned();
    h.state_mut().run("pattern.presets.new", json!({"name": "Last"})).unwrap();
    h.state_mut().ui.presets_ui.selected.insert("patterns".into(), first.clone());
    h.run_steps(2);
    press_new(&mut h);
    h.event(egui::Event::Text("Mine".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(6);
    assert_eq!(dialogs(&h), 0, "the dialog closed");
    let added =
        h.state().session.patterns.items.iter().find(|pattern| pattern.name == "Mine").map(|pattern| pattern.id.clone()).expect("Mine is in the library");
    let folder = folder_of(&h, &added);
    let at = folder.iter().position(|id| *id == added).unwrap();
    assert_eq!(folder.get(at.wrapping_sub(1)), Some(&first), "right after the selected pattern: {folder:?}");
    assert_eq!(selected(&h), Some(added), "selected in the panel");
}

#[test]
fn cancel_adds_nothing() {
    let mut h = panel();
    let before = library(&h);
    press_new(&mut h);
    h.key_press(egui::Key::Escape);
    h.run_steps(6);
    assert_eq!(dialogs(&h), 0, "the dialog closed");
    assert_eq!(library(&h), before);
}

#[test]
fn a_rectangular_selection_suggests_pattern_1() {
    let mut h = panel();
    h.state_mut().run("select.rect", json!({"x": 4, "y": 4, "width": 16, "height": 16})).unwrap();
    press_new(&mut h);
    assert_eq!(name_field(&h).as_deref(), Some("Pattern 1"));
    h.key_press(egui::Key::Enter);
    h.run_steps(6);
    assert!(library(&h).iter().any(|name| name == "Pattern 1"), "{:?}", library(&h));
}

#[test]
fn the_command_still_adds_without_a_dialog() {
    let mut h = panel();
    let before = library(&h).len();
    h.state_mut().run("pattern.presets.new", json!({})).unwrap();
    assert_eq!(dialogs(&h), 0);
    assert_eq!(library(&h).len(), before + 1);
}
