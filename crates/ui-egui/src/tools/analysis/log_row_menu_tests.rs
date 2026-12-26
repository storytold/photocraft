//! #30799: a right-click on a Measurement Log row selects that row alone and opens a menu with Export… and Delete for it.
//! The menu opens from the keyboard too; the empty area below the rows opens none.

use egui::accesskit::Role;
use egui::{Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::theme::AppTheme;
use crate::tools::analysis::log_panel;
use crate::{PhotocraftApp, Services};

const RECORD: &str = "image.analysis.recordMeasurements";
type H = Harness<'static, Box<PhotocraftApp>>;

/// An app whose log has three ruler rows, "Ruler 1" to "Ruler 3", all selected.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
    app.run("image.analysis.selectDataPoints", json!({"ruler": ["label", "length"]})).unwrap();
    let ctx = app.ctx().clone();
    app.run("image.analysis.rulerTool", json!({"start": [10, 50], "end": [60, 50]})).unwrap();
    app.ui.tool = crate::state::Tool::Ruler;
    for _ in 0..3 {
        crate::menus::invoke(&mut app, &ctx, RECORD, json!({})).unwrap();
    }
    let ids: Vec<u64> = app.session.analysis.log.iter().map(|r| r.id).collect();
    app.ui.analysis.log_selected = craft::behavior::Selection::new(ids.clone(), ids.last().copied(), ids.first().copied());
    app
}

fn panel(app: Box<PhotocraftApp>) -> H {
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(700.0, 400.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                log_panel::body(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, AppTheme::pro());
    h.run_steps(4);
    h
}

fn ids(h: &H) -> Vec<u64> {
    h.state().session.analysis.log.iter().map(|r| r.id).collect()
}

fn row_at(h: &H, name: &str) -> Pos2 {
    h.query_all_by_label(name).next().unwrap_or_else(|| panic!("no row {name}")).rect().center()
}

fn right_click(h: &mut H, pos: Pos2) {
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
    }
    h.run_steps(4);
}

fn menu_items(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::MenuItem).filter_map(|n| n.accesskit_node().label()).collect()
}

#[test]
fn a_right_click_on_one_of_several_selected_rows_leaves_only_that_row_selected() {
    let mut h = panel(app());
    let all = ids(&h);
    let at = row_at(&h, "Ruler 2");
    right_click(&mut h, at);
    assert_eq!(h.state().ui.analysis.log_selected.items, vec![all[1]]);
}

#[test]
fn the_menu_holds_export_and_delete() {
    let mut h = panel(app());
    let at = row_at(&h, "Ruler 2");
    right_click(&mut h, at);
    let items = menu_items(&h);
    assert!(items.iter().any(|i| i == "Export…"), "{items:?}");
    assert!(items.iter().any(|i| i == "Delete"), "{items:?}");
}

#[test]
fn delete_removes_that_row_alone_and_leaves_nothing_selected() {
    let mut h = panel(app());
    let all = ids(&h);
    let at = row_at(&h, "Ruler 2");
    right_click(&mut h, at);
    h.get_by_role_and_label(Role::MenuItem, "Delete").click();
    h.run_steps(4);
    assert_eq!(ids(&h), vec![all[0], all[2]]);
    assert!(h.state().ui.analysis.log_selected.items.is_empty());
}

#[test]
fn a_right_click_below_the_rows_opens_no_menu_and_keeps_the_selection() {
    let mut h = panel(app());
    let all = ids(&h);
    let last = row_at(&h, "Ruler 3");
    right_click(&mut h, Pos2::new(last.x, last.y + 120.0));
    assert!(menu_items(&h).is_empty());
    assert_eq!(h.state().ui.analysis.log_selected.items, all);
}

#[test]
fn the_menu_opens_from_the_keyboard_on_the_focused_row() {
    let mut h = panel(app());
    let at = row_at(&h, "Ruler 2");
    // A primary click focuses the row; the menu key then asks for its menu.
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    }
    h.run_steps(4);
    h.key_press_modifiers(Modifiers::SHIFT, egui::Key::F10);
    h.run_steps(4);
    let items = menu_items(&h);
    assert!(items.iter().any(|i| i == "Delete"), "{items:?}");
}
