//! #11963: the Pencil's options bar has the Smoothing Options gear right after its Smoothing
//! field, with Pulled String Mode, Stroke Catch-up, Catch-up on Stroke End and Adjust for Zoom on
//! the Pencil's own brush, greyed at 0 % Smoothing.

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

const GEAR: &str = "Smoothing options";
const OPTIONS: [&str; 4] = ["Pulled String Mode", "Stroke Catch-up", "Catch-up on Stroke End", "Adjust for Zoom"];

fn bar() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    app.ui.tool = Tool::Pencil;
    crate::paint_mouse::sync_tool_brush(&mut app);
    let mut h = Harness::builder().with_size(vec2(1800.0, 400.0)).build_ui_state(|ui, app| crate::panels::options_bar(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h
}

fn x0(h: &Harness<'static, Box<PhotocraftApp>>, label: &str) -> f64 {
    h.query_all_by_label(label).next().unwrap_or_else(|| panic!("{label}")).accesskit_node().bounding_box().expect(label).x0
}

fn open_gear(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    h.get_by_label(GEAR).click();
    h.run_steps(3);
}

fn smoothing(app: &mut PhotocraftApp) -> serde_json::Value {
    app.run("brush.get", json!({})).unwrap()["smoothing"].clone()
}

#[test]
fn the_gear_sits_after_smoothing_and_before_auto_erase() {
    {
        let h = bar();
        let gear = x0(&h, GEAR);
        // After the Smoothing label and its field, before Auto Erase.
        let smoothing = h.query_all_by_label("Smoothing").map(|n| n.accesskit_node().bounding_box().unwrap().x1).fold(0.0, f64::max);
        assert!(smoothing <= gear && gear < x0(&h, "Auto Erase"), "Smoothing ({smoothing}) < gear ({gear}) < Auto Erase");
    }
}

#[test]
fn it_opens_the_four_options_in_order_with_the_reset_values() {
    let mut h = bar();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "tool.reset", json!({})).unwrap();
    h.run_steps(2);
    open_gear(&mut h);
    assert!(h.query_all_by_label("Smoothing options").count() >= 2, "the popup's title");
    let ys: Vec<f64> = OPTIONS.iter().map(|o| h.get_by_label(o).accesskit_node().bounding_box().unwrap().y0).collect();
    assert!(ys.windows(2).all(|w| w[0] < w[1]), "in the reference order: {ys:?}");
    let s = h.state().session.tools.brush.smoothing.clone();
    assert_eq!((s.amount, s.pulled_string, s.catch_up, s.catch_up_on_end, s.adjust_for_zoom), (0.1, false, true, false, true), "after Reset Tool");
    for o in OPTIONS {
        assert!(!h.get_by_label(o).accesskit_node().is_disabled(), "{o} enabled at 10 %");
    }
}

#[test]
fn the_options_are_the_pencils_own() {
    let mut h = bar();
    open_gear(&mut h);
    let before = h.state().session.tools.brush.smoothing.pulled_string;
    h.get_by_label("Pulled String Mode").click();
    h.run_steps(2);
    assert_eq!(smoothing(h.state_mut())["pulledString"], json!(!before), "brush.get reads the Pencil's");
    // The Brush keeps its own; back on the Pencil its value is there again.
    h.state_mut().ui.tool = Tool::Brush;
    crate::paint_mouse::sync_tool_brush(h.state_mut());
    assert_eq!(h.state().session.tools.brush.smoothing.pulled_string, before, "the Brush's unchanged");
    h.state_mut().ui.tool = Tool::Pencil;
    crate::paint_mouse::sync_tool_brush(h.state_mut());
    assert_eq!(h.state().session.tools.brush.smoothing.pulled_string, !before, "the Pencil's back");
}

/// #13163: Pulled String Mode never catches up, so it greys the two catch-up options; they keep their values.
#[test]
fn pulled_string_mode_greys_the_catch_up_options() {
    let mut h = bar();
    let s = &mut h.state_mut().session.tools.brush.smoothing;
    (s.enabled, s.amount, s.pulled_string, s.catch_up, s.catch_up_on_end) = (true, 0.5, false, true, true);
    h.run_steps(2);
    open_gear(&mut h);
    // Opposite values: each box shows its own setting.
    for (catch_up, on_end) in [(true, false), (false, true)] {
        let s = &mut h.state_mut().session.tools.brush.smoothing;
        (s.catch_up, s.catch_up_on_end) = (catch_up, on_end);
        h.run_steps(2);
        for pulled in [true, false] {
            h.get_by_label("Pulled String Mode").click();
            h.run_steps(3);
            for (o, checked) in [("Stroke Catch-up", catch_up), ("Catch-up on Stroke End", on_end)] {
                let toggled = if checked { egui::accesskit::Toggled::True } else { egui::accesskit::Toggled::False };
                let node = h.get_by_label(o).accesskit_node();
                assert_eq!(node.is_disabled(), pulled, "{o} with pulled string {pulled}");
                assert_eq!(node.toggled(), Some(toggled), "{o} keeps its check state ({checked}) with pulled string {pulled}");
            }
            assert!(!h.get_by_label("Adjust for Zoom").accesskit_node().is_disabled(), "Adjust for Zoom works in both");
            let s = &h.state().session.tools.brush.smoothing;
            assert_eq!((s.pulled_string, s.catch_up, s.catch_up_on_end), (pulled, catch_up, on_end), "the values are kept");
        }
    }
}

#[test]
fn at_zero_smoothing_the_four_are_greyed() {
    let mut h = bar();
    h.state_mut().session.tools.brush.smoothing.amount = 0.0;
    h.run_steps(2);
    open_gear(&mut h);
    for o in OPTIONS {
        assert!(h.get_by_label(o).accesskit_node().is_disabled(), "{o} greyed at 0 %");
    }
}
