//! The image layer's contextual task bar: its More menu names each row (#23404).

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// A 400 x 300 document with a pixel layer selected, the Move tool, and the task bar's More menu open.
fn more_menu_open() -> AppHarness {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.panels.context_task_bar = true;
    app.ui.tool = crate::state::Tool::Move;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1000.0, 700.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(6);
    assert!(crate::tools::place_action_bar::eligible(h.state()), "a selected pixel layer shows the task bar");
    h.get_by_label("More options").click();
    h.run_steps(4);
    h
}

fn menu_items(h: &AppHarness) -> Vec<String> {
    use egui::accesskit::Role;
    [Role::MenuItem, Role::MenuItemCheckBox]
        .into_iter()
        .flat_map(|role| h.query_all_by_role(role).filter_map(|n| n.accesskit_node().label()).collect::<Vec<_>>())
        .collect()
}

#[test]
fn the_more_menu_names_the_properties_row() {
    let h = more_menu_open();
    let items = menu_items(&h);
    assert!(items.iter().any(|l| l == "Properties"), "a Properties row: {items:?}");
    assert!(!items.iter().any(|l| l.contains("window.panel")), "no row shows a command id: {items:?}");
}

#[test]
fn the_properties_row_brings_the_panel_forward() {
    let mut h = more_menu_open();
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(false)).unwrap();
    h.run_steps(2);
    assert!(!crate::panel_docking::is_front(h.state(), "properties"));
    if h.query_by_label("Properties").is_none() {
        h.get_by_label("More options").click();
        h.run_steps(4);
    }
    h.get_by_role_and_label(egui::accesskit::Role::MenuItem, "Properties").click();
    h.run_steps(4);
    assert!(crate::panel_docking::is_front(h.state(), "properties"), "the row shows the Properties panel");
}
