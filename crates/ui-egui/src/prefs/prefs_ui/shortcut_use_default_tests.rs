//! #14309: Use Default in Edit › Keyboard Shortcuts is greyed while the selected command has its default keys.
//! Otherwise it puts the default key into the command's cell as a pending edit, with the conflict warning when another
//! command now holds it; accepting moves the key back, and OK saves it. How the pending cell behaves is craft-menu's
//! own (its `pending` trials); these tests drive PhotoCraft's dialog through it.

use craft::keymap::{Binding, CommandRef, Policy};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use super::shortcut_capture_tests::harness;
use super::shortcuts::{press_ok, rebind};
use crate::PhotocraftApp;

const VIA_COPY: &str = "layer.new.layerViaCopy";
/// The command that is given Layer Via Copy's key.
const OTHER: &str = "edit.search";

/// Whether each button named `name` can be clicked.
fn buttons(h: &Harness<'_, Box<PhotocraftApp>>, name: &str) -> Vec<bool> {
    enabled(h, Role::Button, name)
}

/// Whether each link named `name` can be clicked: the pending cell's warning offers its actions as links.
fn links(h: &Harness<'_, Box<PhotocraftApp>>, name: &str) -> Vec<bool> {
    enabled(h, Role::Link, name)
}

/// Whether each node of `role` named `name` can be clicked.
fn enabled(h: &Harness<'_, Box<PhotocraftApp>>, role: Role, name: &str) -> Vec<bool> {
    h.query_all_by_role(role).filter(|node| node.accesskit_node().label().as_deref() == Some(name)).map(|node| !node.accesskit_node().is_disabled()).collect()
}

/// Clicks the one button or warning link named `name`.
fn click(h: &mut Harness<'_, Box<PhotocraftApp>>, name: &str) {
    let button = h
        .query_all_by_role(Role::Button)
        .chain(h.query_all_by_role(Role::Link))
        .find(|node| node.accesskit_node().label().as_deref() == Some(name))
        .unwrap_or_else(|| panic!("a button or link named {name}"));
    button.click();
    h.run_steps(2);
}

fn keys(app: &PhotocraftApp, id: &str) -> Vec<String> {
    let session = app.prefs_rt.shortcuts.as_ref().expect("the dialog is open");
    session.keymap.bindings(&CommandRef::new(id)).iter().map(ToString::to_string).collect()
}

/// Opens the dialog and selects `id`'s row, so the detail pane shows its Use Default.
fn open_on(h: &mut Harness<'static, Box<PhotocraftApp>>, id: &str) {
    crate::prefs_ui::open_shortcuts(h.state_mut(), 0);
    h.run_steps(2);
    select(h, id);
}

fn select(h: &mut Harness<'static, Box<PhotocraftApp>>, id: &str) {
    h.state_mut().prefs_rt.shortcuts.as_mut().expect("the dialog is open").state.select(&CommandRef::new(id));
    h.run_steps(2);
}

/// The other command takes Layer Via Copy's key, as giving it that key in the dialog does.
fn other_takes_the_key(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    rebind(h.state_mut(), &CommandRef::new(OTHER), Binding::parse("Cmd+J").unwrap(), Policy::Steal).expect("the key moves");
    h.run_steps(2);
    assert!(keys(h.state(), VIA_COPY).is_empty(), "Layer Via Copy lost its key");
}

#[test]
fn use_default_is_greyed_while_the_command_has_its_default_keys() {
    let mut h = harness();
    open_on(&mut h, VIA_COPY);
    assert_eq!(buttons(&h, "Use Default"), [false], "nothing to restore");
    other_takes_the_key(&mut h);
    select(&mut h, VIA_COPY);
    assert_eq!(buttons(&h, "Use Default"), [true], "the default key is gone");
}

#[test]
fn use_default_warns_when_another_command_holds_the_key_and_accept_moves_it_back() {
    let mut h = harness();
    open_on(&mut h, VIA_COPY);
    other_takes_the_key(&mut h);
    select(&mut h, VIA_COPY);
    click(&mut h, "Use Default");
    let warning: Vec<String> = h.query_all_by_label_contains("is used by").filter_map(|node| node.accesskit_node().label()).collect();
    assert!(!warning.is_empty(), "the conflict warning shows, as for a typed key");
    assert!(keys(h.state(), VIA_COPY).is_empty(), "nothing moves before Accept");
    assert_eq!(links(&h, "Accept and Go to Conflict"), [true]);
    assert_eq!(links(&h, "Undo Changes"), [true]);
    click(&mut h, "Accept");
    assert_eq!(keys(h.state(), VIA_COPY), ["Cmd+J"], "Layer Via Copy has its default key");
    assert!(keys(h.state(), OTHER).is_empty(), "taken from the other command");

    let ctx = h.ctx.clone();
    press_ok(h.state_mut(), &ctx);
    h.run_steps(2);
    let main = |id: &str| crate::shortcuts::effective_shortcut(h.state(), id, photocraft_engine::prefs::bindable_items().find(|i| i.0 == id).and_then(|i| i.3));
    assert_eq!(main(VIA_COPY).as_deref(), Some("Cmd+J"), "OK saved it");
    assert!(main(OTHER).is_none_or(|k| k.is_empty()), "the other command has no key");
}

#[test]
fn undo_changes_leaves_the_key_where_it_is() {
    let mut h = harness();
    open_on(&mut h, VIA_COPY);
    other_takes_the_key(&mut h);
    select(&mut h, VIA_COPY);
    click(&mut h, "Use Default");
    click(&mut h, "Undo Changes");
    assert!(keys(h.state(), VIA_COPY).is_empty());
    assert_eq!(keys(h.state(), OTHER), ["Cmd+J"]);
}
