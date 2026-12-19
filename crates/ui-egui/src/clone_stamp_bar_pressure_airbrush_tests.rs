//! #16471: the Clone Stamp's options bar has the reference's Pressure for Opacity after Opacity,
//! Airbrush after Flow and Pressure for Size after Sample. Each is a toggle of the Clone Stamp's
//! own brush, off by default; the Healing Brush's bar doesn't gain them. A held Airbrush Clone
//! Stamp keeps the stroke's clock running and commits its points with their times, so the paint
//! builds up live and in the commit alike.

use egui::accesskit::Role;
use egui::{Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::options_bar_mode_wheel_tests::harness;
use crate::state::Tool;

const PRESSURE_OPACITY: &str = "Always use pressure for opacity";
const AIRBRUSH: &str = "Enable airbrush-style build-up effects";
const PRESSURE_SIZE: &str = "Always use pressure for size";

/// The options bar's control named `name` with `role` ("Opacity:" in the Photoshop-look themes).
fn control(h: &Harness<'_, Box<PhotocraftApp>>, role: Role, name: &str) -> Option<egui::Rect> {
    h.query_all_by_role(role).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == name)).map(|n| n.rect())
}

fn toggle(h: &Harness<'_, Box<PhotocraftApp>>, name: &str) -> Option<egui::Rect> {
    h.query_all_by_label(name).next().map(|n| n.rect())
}

/// The Sample dropdown: the one showing one of its choices.
fn sample(h: &Harness<'_, Box<PhotocraftApp>>) -> egui::Rect {
    let choices = ["Current Layer", "Current & Below", "All Layers"];
    h.query_all_by_role(Role::ComboBox).find(|n| n.value().is_some_and(|v| choices.contains(&v.as_str()))).expect("the Sample dropdown").rect()
}

#[test]
fn the_clone_stamp_bar_orders_the_three_toggles_as_the_reference() {
    let h = harness(Tool::CloneStamp);
    let opacity = control(&h, Role::SpinButton, "Opacity").expect("Opacity");
    let flow = control(&h, Role::SpinButton, "Flow").expect("Flow");
    let pressure_opacity = toggle(&h, PRESSURE_OPACITY).expect(PRESSURE_OPACITY);
    let airbrush = toggle(&h, AIRBRUSH).expect(AIRBRUSH);
    let pressure_size = toggle(&h, PRESSURE_SIZE).expect(PRESSURE_SIZE);
    let sample = sample(&h);
    let row = [opacity, pressure_opacity, flow, airbrush, sample, pressure_size];
    assert!(row.windows(2).all(|w| w[0].right() <= w[1].left()), "Opacity, Pressure for Opacity, Flow, Airbrush, Sample, Pressure for Size: {row:?}");
    assert!(row.iter().all(|r| (r.center().y - opacity.center().y).abs() < 8.0), "one row: {row:?}");
    let brush = &h.state().session.tools.brush;
    assert!(!brush.pressure_opacity && !brush.build_up && !brush.pressure_size, "all three start off");
    // The Airbrush's tooltip is its label, which the accessibility tree carries as the name only.
    for (name, tip) in [
        (PRESSURE_OPACITY, "Always use Pressure for Opacity. When off, Brush Preset controls pressure"),
        (PRESSURE_SIZE, "Always use Pressure for Size. When off, Brush Preset controls pressure"),
    ] {
        let node = h.get_by_label(name);
        assert_eq!(node.accesskit_node().description().as_deref(), Some(tip), "the {name} tooltip");
    }
}

#[test]
fn each_toggle_switches_its_brush_flag_on_and_off() {
    let mut h = harness(Tool::CloneStamp);
    type Flag = fn(&photocraft_engine::BrushSettings) -> bool;
    let flags: [(&str, Flag); 3] = [(PRESSURE_OPACITY, |b| b.pressure_opacity), (AIRBRUSH, |b| b.build_up), (PRESSURE_SIZE, |b| b.pressure_size)];
    for (name, flag) in flags {
        for want in [true, false] {
            h.get_by_label(name).click();
            h.run_steps(3);
            let brush = &h.state().session.tools.brush;
            assert_eq!(flag(brush), want, "a click on {name} turns it {want}");
        }
    }
    let got = h.state_mut().run("brush.get", json!({})).unwrap();
    assert_eq!((got["pressureOpacity"].clone(), got["buildUp"].clone(), got["pressureSize"].clone()), (json!(false), json!(false), json!(false)));
}

#[test]
fn the_toggles_edit_the_clone_stamps_own_brush() {
    let mut h = harness(Tool::CloneStamp);
    h.get_by_label(PRESSURE_SIZE).click();
    h.run_steps(3);
    assert!(h.state().session.tools.brush.pressure_size, "on for the Clone Stamp");
    h.state_mut().ui.tool = Tool::Brush;
    h.run_steps(4);
    assert!(!h.state().session.tools.brush.pressure_size, "the Brush keeps its own Pressure for Size");
    h.state_mut().ui.tool = Tool::CloneStamp;
    h.run_steps(4);
    assert!(h.state().session.tools.brush.pressure_size, "the Clone Stamp's stays on");
}

#[test]
fn the_healing_brush_bar_keeps_its_members() {
    // The Healing Brush has its own Pressure for Size since #12106; this PR adds nothing to its bar.
    let h = harness(Tool::Healing);
    for name in [PRESSURE_OPACITY, AIRBRUSH] {
        assert!(toggle(&h, name).is_none(), "no {name} on the Healing Brush bar");
    }
    assert!(toggle(&h, PRESSURE_SIZE).is_some(), "the Healing Brush keeps its Pressure for Size (#12106)");
}

#[test]
fn timed_points_carry_times_only_for_an_airbrush_clone_stamp() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    let pts = [[1.0, 2.0, 0.5], [3.0, 4.0, 0.5]];
    app.ui.tool = Tool::CloneStamp;
    crate::paint_mouse::sync_tool_brush(&mut app);
    assert_eq!(crate::retouch_ui::timed_points(&app, Tool::CloneStamp, &pts), json!(pts), "Airbrush off: [x, y, pressure]");
    app.run("tools.setBrush", json!({"brush": {"buildUp": true}})).unwrap();
    let timed = crate::retouch_ui::timed_points(&app, Tool::CloneStamp, &pts);
    assert!(timed.as_array().unwrap().iter().all(|p| p.as_array().map(Vec::len) == Some(7)), "Airbrush on: a time per point: {timed}");
    assert_eq!(timed[0][6], json!(0.0), "times count from the press");
    assert_eq!(crate::retouch_ui::timed_points(&app, Tool::Healing, &pts), json!(pts), "the Healing Brush takes no times");
}

/// The canvas with a 200 x 100 document, its left half black, the Clone Stamp sampling 50 px to
/// the left of where it paints.
fn canvas(build_up: bool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#000000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::CloneStamp;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.run("tools.setBrush", json!({"brush": {"buildUp": build_up, "flow": 0.1, "size": 10.0, "hardness": 1.0, "smoothing": {"amount": 0.0}}})).unwrap();
    app.run("cloneSource.set", json!({"source": [100, 50]})).unwrap();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(900.0, 600.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            let ctx = ui.ctx().clone();
            if !ctx.fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = 1.0;
    v.center = [100.0, 50.0];
    v.clear_pending();
    h.run_steps(2);
    h
}

fn screen(h: &Harness<'static, Box<PhotocraftApp>>, x: f32, y: f32) -> Pos2 {
    crate::canvas::testing::to_screen(h.state(), [f64::from(x), f64::from(y)])
}

fn button(h: &mut Harness<'static, Box<PhotocraftApp>>, x: f32, y: f32, down: bool) {
    let p = screen(h, x, y);
    h.event(egui::Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: down, modifiers: Modifiers::NONE });
    h.run_steps(1);
}

fn move_to(h: &mut Harness<'static, Box<PhotocraftApp>>, x: f32, y: f32) {
    let p = screen(h, x, y);
    h.event(egui::Event::PointerMoved(p));
    h.run_steps(1);
}

fn live_points(h: &Harness<'static, Box<PhotocraftApp>>) -> usize {
    crate::canvas::paint_tool::stroking(h.state()).map_or(0, |s| s.points.len())
}

/// Presses at 140,50, moves to 150,50, holds still and releases: the live points before and after
/// the hold, and the committed `paint.cloneStamp` params.
fn held_stroke(h: &mut Harness<'static, Box<PhotocraftApp>>) -> (usize, usize, Value) {
    move_to(h, 140.0, 50.0);
    button(h, 140.0, 50.0, true);
    move_to(h, 150.0, 50.0);
    let before = live_points(h);
    h.run_steps(12);
    let after = live_points(h);
    button(h, 150.0, 50.0, false);
    h.run_steps(2);
    let (id, p) = h.state().session.journal.last().cloned().expect("a committed stroke");
    assert_eq!(id, "paint.cloneStamp", "{}", h.state().ui.status);
    (before, after, p)
}

#[test]
fn a_held_airbrush_clone_stamp_builds_up_and_commits_its_live_pixels() {
    let mut h = canvas(true);
    let (before, after, p) = held_stroke(&mut h);
    assert!(after > before, "the held pointer adds timed repeats ({before} -> {after})");
    let pts = p["points"].as_array().expect("points");
    let last = pts.last().and_then(|q| q.get(6)).and_then(Value::as_f64).expect("a time on the last point");
    assert!(last > 0.0, "the commit carries the stroke's times: {p}");
    assert!(h.state().retouch_from_live, "the commit takes the live stroke's pixels");
}

#[test]
fn a_held_clone_stamp_without_airbrush_adds_nothing() {
    let mut h = canvas(false);
    let (before, after, p) = held_stroke(&mut h);
    assert_eq!(after, before, "nothing changes with time, so nothing is repeated");
    assert!(p["points"].as_array().expect("points").iter().all(|q| q.as_array().map(Vec::len) == Some(3)), "no times: {p}");
}
