//! The image layer's contextual task bar: its More menu starts with More Properties, above the bar's own rows (#16947),
//! and names each row (#23404).

use egui::accesskit::Role;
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
    open_more(&mut h);
    h
}

fn open_more(h: &mut AppHarness) {
    h.get_by_label("More options").click();
    h.run_steps(4);
}

/// The labels of the menu's rows, top to bottom.
fn menu_items(h: &AppHarness) -> Vec<String> {
    let mut rows: Vec<(f32, String)> = [Role::MenuItem, Role::MenuItemCheckBox]
        .into_iter()
        .flat_map(|role| h.query_all_by_role(role))
        .filter_map(|n| Some((n.rect().min.y, n.accesskit_node().label()?)))
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, label)| label).collect()
}

#[test]
fn the_more_menu_starts_with_more_properties_then_hide_reset_pin() {
    let h = more_menu_open();
    assert_eq!(menu_items(&h), ["More Properties", "Hide bar", "Reset bar position", "Pin bar position"]);
}

#[test]
fn more_properties_shows_the_panel_and_never_hides_it() {
    let mut h = more_menu_open();
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(false)).unwrap();
    h.run_steps(2);
    assert!(!crate::panel_docking::is_front(h.state(), "properties"));
    for pick in ["from closed", "already in front"] {
        if h.query_by_label("More Properties").is_none() {
            open_more(&mut h);
        }
        h.get_by_role_and_label(Role::MenuItem, "More Properties").click();
        h.run_steps(4);
        assert!(crate::panel_docking::is_front(h.state(), "properties"), "{pick}: the row shows the Properties panel");
    }
}
