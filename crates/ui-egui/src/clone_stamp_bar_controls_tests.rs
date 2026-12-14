//! #12603: Clone Stamp opens and closes the Clone Source panel from its options bar.

use egui::accesskit::{Role, Toggled};
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

fn bar() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    app.ui.tool = Tool::CloneStamp;
    let mut h = Harness::builder().with_size(vec2(1800.0, 300.0)).with_step_dt(1.0 / 60.0).build_app(
        |ui, app| {
            crate::panels::options_bar(app, ui);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

fn control<'a>(h: &'a Harness<'static, Box<PhotocraftApp>>, role: Role, label: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(role)
        .find(|node| node.accesskit_node().label().is_some_and(|name| name.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("could not find the {label} control"))
}

#[test]
fn clone_stamp_toggle_tracks_clone_source_without_changing_brush_settings() {
    const BRUSH: &str = "Toggle the Brush Settings panel";
    const SOURCE: &str = "Toggle the Clone Source panel";
    let mut h = bar();
    let brush = h.get_by_role_and_label(Role::Button, BRUSH).rect();
    let source = h.get_by_role_and_label(Role::Button, SOURCE).rect();
    let mode = control(&h, Role::ComboBox, "Mode").rect();
    assert!(brush.right() <= source.left() && source.right() <= mode.left(), "Brush Settings, Clone Source, then Mode");

    let toggled = |h: &Harness<'static, Box<PhotocraftApp>>, label| h.get_by_role_and_label(Role::Button, label).accesskit_node().toggled();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.brushSettings", json!({"show": true})).unwrap();
    h.run_steps(3);
    assert_eq!(toggled(&h, SOURCE), Some(Toggled::False));
    for (shown, expected) in [(true, Toggled::True), (false, Toggled::False)] {
        h.get_by_role_and_label(Role::Button, SOURCE).click();
        h.run_steps(3);
        assert_eq!(crate::panel_docking::is_shown(h.state(), "cloneSource"), shown);
        assert_eq!(toggled(&h, SOURCE), Some(expected));
        assert_eq!(toggled(&h, BRUSH), Some(Toggled::True));
    }
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.cloneSource", json!({"show": true})).unwrap();
    h.run_steps(3);
    assert_eq!(toggled(&h, SOURCE), Some(Toggled::True), "tracks the Window menu");
}
