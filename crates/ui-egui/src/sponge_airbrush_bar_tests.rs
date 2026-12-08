//! #12977 on the options bar: the Sponge's Airbrush toggle sits right after Flow, is off by default, and turning it on
//! sends `airbrush` with the stroke (the build-up itself is tested in the engine: `sponge_airbrush_tests`).

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

const AIRBRUSH: &str = "Enable airbrush-style build-up effects";

fn bar() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    app.ui.tool = Tool::Sponge;
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1800.0, 300.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(move |ui, app: &mut Box<PhotocraftApp>| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

#[test]
fn the_toggle_sits_after_flow_and_before_vibrance() {
    let h = bar();
    let flow = h
        .query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Flow"))
        .expect("the Flow field")
        .rect();
    let airbrush = h.get_by_label(AIRBRUSH).rect();
    let vibrance = h.query_all_by_label("Vibrance").find(|n| n.accesskit_node().role() == Role::CheckBox).expect("Vibrance").rect();
    assert!(flow.right() <= airbrush.left(), "after Flow: {flow:?} {airbrush:?}");
    assert!(airbrush.right() <= vibrance.left(), "before Vibrance: {airbrush:?} {vibrance:?}");
}

#[test]
fn it_starts_off_and_a_click_sends_airbrush_with_the_stroke() {
    let mut h = bar();
    let sent = |h: &Harness<'static, Box<PhotocraftApp>>| crate::retouch_ui::dab_params(h.state(), Tool::Sponge).map(|(_, p)| p["airbrush"].clone());
    assert!(!h.state().ui.tool_options.sponge_airbrush, "off by default");
    assert_eq!(sent(&h), Some(json!(false)));
    h.get_by_label(AIRBRUSH).click();
    h.run_steps(3);
    assert!(h.state().ui.tool_options.sponge_airbrush, "the click turned it on");
    assert_eq!(sent(&h), Some(json!(true)), "the stroke asks for the build-up");
}
