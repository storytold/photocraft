//! #26036: a right-click on a Preset Manager row selects only that row and opens the type's menu. Tools: New Tool
//! Preset… (greyed), Rename Tool Preset…, Delete Tool Preset, a separator, Convert to Brush Preset (greyed). Contours:
//! New Contour… (greyed), Rename Contour…, Delete Contour. Rename… opens the type's name dialog; Delete deletes at once
//! and leaves nothing selected.

use egui::accesskit::Role;
use egui::{Modifiers, PointerButton, Pos2, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::*;

type H = Harness<'static, Box<PhotocraftApp>>;

const TITLE: &str = "Preset Manager";

/// The app drawn by its dialog layer, with the Preset Manager open on `kind`.
fn harness(kind: &str) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let id = open_manager(&mut app);
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "kind", json!(kind)).unwrap();
    take(&mut app, &ctx);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h
}

fn fields(h: &H) -> Value {
    h.state().framework.dialogs.get::<Manager>().expect("the Preset Manager is open").json_fields().unwrap()
}

fn names(h: &H) -> Vec<String> {
    serde_json::from_value(fields(h)["rows"].clone()).unwrap()
}

fn selected(h: &H) -> Vec<u64> {
    serde_json::from_value(fields(h)["selected"].clone()).unwrap_or_default()
}

/// The manager's row of the preset `name`.
fn row(h: &H, name: &str) -> Rect {
    let dialog = h.query_all_by_role(Role::Dialog).find(|n| n.accesskit_node().label().as_deref() == Some(TITLE)).expect("the manager").rect();
    h.query_all_by_label(name).map(|n| n.rect()).find(|r| dialog.contains(r.center())).unwrap_or_else(|| panic!("the row of {name}"))
}

fn click(h: &mut H, at: Pos2, button: PointerButton) {
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
}

/// The rows of the open popup menus, as (label, enabled, rect).
fn menu_rows(h: &H) -> Vec<(String, bool, Rect)> {
    let is_row = |role: Role| matches!(role, Role::MenuItem | Role::MenuItemCheckBox | Role::MenuItemRadio);
    h.query_all_by_role(Role::Menu)
        .flat_map(|menu| {
            menu.children_recursive()
                .filter(|node| is_row(node.accesskit_node().role()))
                .map(|node| (node.accesskit_node().label().unwrap_or_default().to_string(), !node.accesskit_node().is_disabled(), node.rect()))
                .collect::<Vec<_>>()
        })
        .collect()
}

fn menu_item(h: &H, label: &str) -> Rect {
    menu_rows(h).into_iter().find(|(each, ..)| each == label).unwrap_or_else(|| panic!("the menu has {label}")).2
}

fn dialog_open(h: &H, title: &str) -> bool {
    h.query_all_by_role(Role::Dialog).any(|n| n.accesskit_node().label().as_deref() == Some(title))
}

/// The open name dialog of Rename….
fn name_dialog(h: &H) -> Option<craft::ui::dialog::DialogId> {
    h.state().framework.dialogs.open_dialogs().into_iter().find(|d| d.key.as_deref() == Some(NAME)).map(|d| d.id)
}

#[test]
fn a_right_click_selects_only_its_row_and_opens_the_tools_menu() {
    let mut h = harness("tools");
    let list = names(&h);
    assert!(list.len() >= 2, "Tools lists presets: {list:?}");
    let at = row(&h, &list[0]).center();
    click(&mut h, at, PointerButton::Primary);
    assert_eq!(selected(&h), [0], "a click selects its row");
    let at = row(&h, &list[1]).center();
    click(&mut h, at, PointerButton::Secondary);
    assert_eq!(selected(&h), [1], "a right-click selects only the row it lands on");
    let rows = menu_rows(&h);
    let labels: Vec<&str> = rows.iter().map(|(label, ..)| label.as_str()).collect();
    assert_eq!(labels, ["New Tool Preset…", "Rename Tool Preset…", "Delete Tool Preset", "Convert to Brush Preset"], "{rows:?}");
    let enabled: Vec<bool> = rows.iter().map(|(_, on, _)| *on).collect();
    assert_eq!(enabled, [false, true, true, false], "New… and Convert to Brush Preset are greyed");
}

#[test]
fn the_contours_menu_has_new_rename_and_delete_contour() {
    let mut h = harness("contours");
    let list = names(&h);
    let at = row(&h, &list[1]).center();
    click(&mut h, at, PointerButton::Secondary);
    let rows = menu_rows(&h);
    let labels: Vec<&str> = rows.iter().map(|(label, ..)| label.as_str()).collect();
    assert_eq!(labels, ["New Contour…", "Rename Contour…", "Delete Contour"], "{rows:?}");
    assert!(!rows[0].1 && rows[1].1 && rows[2].1, "New Contour… is greyed: {rows:?}");
    assert_eq!(selected(&h), [1]);
}

#[test]
fn rename_opens_the_types_name_dialog_and_ok_renames_while_cancel_keeps_the_name() {
    let mut h = harness("tools");
    let list = names(&h);
    let at = row(&h, &list[0]).center();
    click(&mut h, at, PointerButton::Secondary);
    let rename = menu_item(&h, "Rename Tool Preset…");
    click(&mut h, rename.center(), PointerButton::Primary);
    assert!(dialog_open(&h, "Tool Preset Name"), "Rename opens the Tool Preset Name dialog");
    let id = name_dialog(&h).expect("the name dialog is open");
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    assert_eq!(names(&h), list, "Cancel leaves the name");

    let at = row(&h, &list[0]).center();
    click(&mut h, at, PointerButton::Secondary);
    let rename = menu_item(&h, "Rename Tool Preset…");
    click(&mut h, rename.center(), PointerButton::Primary);
    let id = name_dialog(&h).expect("the name dialog is open again");
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "name", json!("Renamed From The Menu")).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    assert!(name_dialog(&h).is_none(), "OK closes the name dialog");
    let after = names(&h);
    assert_eq!(after.len(), list.len());
    assert!(after.iter().any(|name| name == "Renamed From The Menu"), "OK renames the preset: {after:?}");
    assert!(!after.contains(&list[0]), "the old name is gone: {after:?}");
}

#[test]
fn rename_contour_opens_the_contour_name_dialog() {
    let mut h = harness("contours");
    let list = names(&h);
    let at = row(&h, &list[0]).center();
    click(&mut h, at, PointerButton::Secondary);
    let rename = menu_item(&h, "Rename Contour…");
    click(&mut h, rename.center(), PointerButton::Primary);
    assert!(dialog_open(&h, "Contour Name"), "Rename opens the Contour Name dialog");
}

#[test]
fn delete_from_the_menu_deletes_at_once_and_leaves_nothing_selected() {
    let mut h = harness("tools");
    let list = names(&h);
    let dialogs = h.state().framework.dialogs.open_dialogs().len();
    let at = row(&h, &list[1]).center();
    click(&mut h, at, PointerButton::Secondary);
    let delete = menu_item(&h, "Delete Tool Preset");
    click(&mut h, delete.center(), PointerButton::Primary);
    assert_eq!(h.state().framework.dialogs.open_dialogs().len(), dialogs, "no prompt opens");
    let after = names(&h);
    assert_eq!(after.len() + 1, list.len(), "one preset is gone");
    assert!(!after.contains(&list[1]) || list.iter().filter(|name| **name == list[1]).count() > 1, "the clicked preset is gone: {after:?}");
    assert!(selected(&h).is_empty(), "nothing is selected after the delete");
}
