//! #14338: Edit › Menus lists the menus as a tree. Top-level menus start collapsed and have no Visibility or Color
//! cell; a submenu is a row of its own, indented over its items, that can be hidden (it leaves the live menus with
//! everything in it, its items' own states kept and their controls greyed) or coloured (only its own row in the live
//! menus). OK keeps the open nodes and the selected row for the next opening, Cancel collapses the tree again.

use egui::accesskit::{Role, Toggled};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use photocraft_engine::prefs::MenuCustomization;
use serde_json::json;

use super::shortcut_capture_tests::harness;
use super::shortcuts::{COLOR_BLOCKED, press_ok};
use crate::PhotocraftApp;

const PASTE_SPECIAL: &str = "Edit > Paste Special";
const PASTE_INTO: &str = "edit.pasteSpecial.pasteInto";
const PASTE_IN_PLACE: &str = "edit.pasteSpecial.pasteInPlace";

fn open_menus(h: &mut Harness<'_, Box<PhotocraftApp>>) {
    crate::prefs_ui::open_shortcuts(h.state_mut(), 1);
    h.run_steps(2);
}

fn ok(h: &mut Harness<'_, Box<PhotocraftApp>>) {
    let ctx = h.ctx.clone();
    press_ok(h.state_mut(), &ctx);
    h.run_steps(2);
}

/// A hand moves to the control before it presses it (see `menu_set_tests::show_all`).
fn press(h: &mut Harness<'static, Box<PhotocraftApp>>, find: impl for<'a> Fn(&'a Harness<'static, Box<PhotocraftApp>>) -> Node<'a>) {
    find(h).hover();
    h.run_steps(1);
    find(h).click();
    h.run_steps(2);
}

/// The disclosure of the menu row `label`: the button that reports an expanded state (the menu bar's titles report
/// one too, as menu items).
fn disclosure<'h>(h: &'h Harness<'_, Box<PhotocraftApp>>, label: &'static str) -> Option<Node<'h>> {
    h.query_all_by_label(label).find(|n| n.accesskit_node().role() == Role::Button && n.accesskit_node().data().is_expanded().is_some())
}

/// The name of the tree row `label`: the button without an expanded state.
fn name<'h>(h: &'h Harness<'_, Box<PhotocraftApp>>, label: &'static str) -> Option<Node<'h>> {
    h.query_all_by_label(label).find(|n| n.accesskit_node().role() == Role::Button && n.accesskit_node().data().is_expanded().is_none())
}

fn expanded(h: &Harness<'_, Box<PhotocraftApp>>, label: &'static str) -> Option<bool> {
    disclosure(h, label).and_then(|n| n.accesskit_node().data().is_expanded())
}

fn open_node(h: &mut Harness<'static, Box<PhotocraftApp>>, label: &'static str) {
    press(h, |h| disclosure(h, label).unwrap_or_else(|| panic!("no disclosure for {label}")));
    assert_eq!(expanded(h, label), Some(true), "{label} opened");
}

/// The control `label` with `role` on the same line as the tree row `row`.
fn in_row<'h>(h: &'h Harness<'_, Box<PhotocraftApp>>, row: &'static str, role: Role, label: &'static str) -> Node<'h> {
    let line = name(h, row).unwrap_or_else(|| panic!("no row {row}")).rect();
    h.query_all_by_label(label)
        .filter(|n| n.accesskit_node().role() == role)
        .find(|n| (line.top()..=line.bottom()).contains(&n.rect().center().y))
        .unwrap_or_else(|| panic!("no {label} on the row {row}"))
}

fn disabled(node: &Node<'_>) -> bool {
    node.accesskit_node().is_disabled()
}

/// The Edit menu of the live menus, as the menu bar builds it.
fn edit_menu(app: &PhotocraftApp) -> Vec<craft::menu::Node> {
    crate::menus::fresh_bar(app).menus.into_iter().find(|m| m.title == "Edit").expect("Edit").children
}

fn paste_special(nodes: &[craft::menu::Node]) -> Option<&craft::menu::Node> {
    nodes.iter().find(|n| matches!(n, craft::menu::Node::Submenu { label, .. } if label == "Paste Special"))
}

#[test]
fn the_tree_starts_collapsed_and_shows_submenus_as_indented_rows() {
    let mut h = harness();
    open_menus(&mut h);
    for top in ["File", "Edit", "Layer", "Help"] {
        assert_eq!(expanded(&h, top), Some(false), "{top} starts collapsed");
    }
    assert!(h.query_all_by_label("Visibility").next().is_none(), "top-level menus have no Visibility cell");
    assert!(h.query_all_by_label("Color").all(|n| n.accesskit_node().role() != Role::ComboBox), "nor a Color cell");
    assert!(name(&h, "Paste Special>").is_none(), "nothing under a collapsed menu is listed");

    open_node(&mut h, "Edit");
    assert!(name(&h, "Paste Special>").is_some(), "the submenu is a row of its own");
    assert!(name(&h, "Paste Into").is_none(), "its items wait under it");
    assert_eq!(expanded(&h, "Paste Special>"), Some(false));
    let _ = in_row(&h, "Paste Special>", Role::ComboBox, "Color");
    open_node(&mut h, "Paste Special>");
    let left = |label: &'static str| name(&h, label).unwrap_or_else(|| panic!("{label}")).rect().left();
    assert!(left("Edit") < left("Paste Special>") && left("Paste Special>") < left("Paste Into"), "each depth is indented further");
    assert!(
        (left("Paste Special>") - left("Fade…")).abs() < 0.5,
        "a submenu row's name lines up with its menu's items: {} and {}, Edit's disclosure {:?}",
        left("Paste Special>"),
        left("Fade…"),
        disclosure(&h, "Edit").map(|n| n.rect())
    );
}

#[test]
fn a_hidden_submenu_greys_its_items_keeps_their_states_and_leaves_the_live_menus() {
    let mut h = harness();
    h.state_mut().run("edit.menus", json!({"hide": [PASTE_INTO]})).unwrap();
    open_menus(&mut h);
    open_node(&mut h, "Edit");
    open_node(&mut h, "Paste Special>");
    assert!(!disabled(&in_row(&h, "Paste in Place", Role::Button, "Visibility")), "live while the submenu is shown");
    press(&mut h, |h| in_row(h, "Paste Special>", Role::Button, "Visibility"));
    for item in ["Paste in Place", "Paste Into"] {
        assert!(disabled(&in_row(&h, item, Role::Button, "Visibility")), "{item}'s eye is greyed");
        let color = in_row(&h, item, Role::ComboBox, "Color");
        assert!(disabled(&color), "{item}'s colour can't be opened");
        assert_eq!(color.accesskit_node().description().as_deref(), Some(COLOR_BLOCKED), "{item} says why");
    }
    // A greyed eye does nothing.
    press(&mut h, |h| in_row(h, "Paste in Place", Role::Button, "Visibility"));
    ok(&mut h);
    let hidden = &h.state().session.prefs().menus.hidden;
    assert!(hidden.iter().any(|id| id == PASTE_SPECIAL), "the submenu is hidden: {hidden:?}");
    assert!(hidden.iter().any(|id| id == PASTE_INTO) && !hidden.iter().any(|id| id == PASTE_IN_PLACE), "its items keep their own states: {hidden:?}");
    let rows = crate::menus::menu_rows(h.state());
    assert!(rows.iter().all(|r| r.path != ["Edit", "Paste Special"]), "the live menus leave everything in it out");
    assert!(paste_special(&edit_menu(h.state())).is_none(), "and the submenu with it");
    assert!(rows.iter().any(|r| r.command.id == "edit.fade"), "the rest of Edit stays");

    h.state_mut().run("edit.menus", json!({"show": [PASTE_SPECIAL]})).unwrap();
    let rows = crate::menus::menu_rows(h.state());
    assert!(rows.iter().any(|r| r.command.id == PASTE_IN_PLACE), "shown again, the submenu has its items back");
    assert!(rows.iter().all(|r| r.command.id != PASTE_INTO), "but not the one hidden on its own");
}

#[test]
fn a_coloured_submenu_tints_only_its_own_row_and_keeps_the_colour_when_hidden() {
    let mut h = harness();
    // Edit › Transform has another title with no document open (#29673).
    h.state_mut().run("file.new", json!({"width": 64, "height": 48})).unwrap();
    open_menus(&mut h);
    open_node(&mut h, "Edit");
    press(&mut h, |h| in_row(h, "Paste Special>", Role::ComboBox, "Color"));
    press(&mut h, |h| h.query_all_by_label("Blue").last().expect("the Blue entry"));
    press(&mut h, |h| in_row(h, "Paste Special>", Role::Button, "Visibility"));
    ok(&mut h);
    let prefs = h.state().session.prefs();
    assert_eq!(prefs.menus.colors.get(PASTE_SPECIAL).map(String::as_str), Some("blue"), "a hidden row keeps its colour");
    h.state_mut().run("edit.menus", json!({"show": [PASTE_SPECIAL]})).unwrap();
    let edit = edit_menu(h.state());
    let Some(craft::menu::Node::Submenu { tint, children, .. }) = paste_special(&edit) else { panic!("Paste Special in {edit:?}") };
    assert!(tint.is_some(), "the submenu's own row is tinted");
    assert!(children.iter().all(|n| !matches!(n, craft::menu::Node::Item(item) if item.tint.is_some())), "its items are not");
    let transform = edit.iter().find_map(|n| match n {
        craft::menu::Node::Submenu { label, tint, .. } if label == "Transform" => Some(*tint),
        _ => None,
    });
    assert_eq!(transform, Some(None), "nor another submenu");
}

#[test]
fn edit_menus_takes_submenu_ids_and_refuses_a_malformed_one() {
    let mut h = harness();
    let app = h.state_mut();
    app.run("edit.menus", json!({"hide": [PASTE_SPECIAL], "color": {"Layer > New": "red"}})).unwrap();
    let menus = &app.session.prefs().menus;
    assert!(menus.hidden.iter().any(|id| id == PASTE_SPECIAL) && menus.colors.contains_key("Layer > New"));
    for bad in [json!({"hide": ["Edit > "]}), json!({"show": [" > Paste"]}), json!({"color": {"Edit >  > Fill": "red"}})] {
        assert!(app.run("edit.menus", bad.clone()).is_err(), "{bad} names no submenu");
    }
    assert!(app.run("edit.menus", json!({"hide": ["File > Open Recent"]})).is_err(), "Open Recent holds Clear Recent File List");
    app.run("edit.menus", json!({"show": [PASTE_SPECIAL]})).unwrap();
    assert!(!app.session.prefs().menus.hidden.iter().any(|id| id == PASTE_SPECIAL));
}

/// An item that can't be hidden is never inside a submenu that can: hiding the submenu would hide the item.
#[test]
fn no_hideable_submenu_holds_an_item_that_cannot_be_hidden() {
    let h = harness();
    for row in crate::menus::base_rows(h.state()).iter().filter(|r| r.label != "---" && !MenuCustomization::hideable(&r.command.id)) {
        for depth in 2..=row.path.len() {
            let id = MenuCustomization::submenu_id(&row.path[..depth]);
            assert!(!MenuCustomization::hideable(&id), "{id} can be hidden, and {} with it", row.command.id);
        }
    }
}

#[test]
fn ok_keeps_the_open_nodes_and_the_selected_row_and_cancel_collapses_them() {
    let mut h = harness();
    open_menus(&mut h);
    open_node(&mut h, "Edit");
    press(&mut h, |h| name(h, "Paste Special>").expect("Paste Special row"));
    let selected = |h: &Harness<'_, Box<PhotocraftApp>>| name(h, "Paste Special>").and_then(|n| n.accesskit_node().toggled()).map(|t| t == Toggled::True);
    assert_eq!(selected(&h), Some(true), "a click selects the row");
    ok(&mut h);
    open_menus(&mut h);
    assert_eq!(expanded(&h, "Edit"), Some(true), "OK kept Edit open");
    assert_eq!(selected(&h), Some(true), "and the selected row");
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert!(!crate::prefs_ui::shortcuts_open(h.state()), "Escape cancels the dialog");
    open_menus(&mut h);
    assert_eq!(expanded(&h, "Edit"), Some(false), "after Cancel the tree is collapsed again");
    assert!(name(&h, "Paste Special>").is_none());
}
