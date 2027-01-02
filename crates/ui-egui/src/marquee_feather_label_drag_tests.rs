//! #27212: a drag of the marquees' Feather label changes the value by 1 px for each point of travel, ten times as much
//! with Shift and a tenth with Alt. The lassos' keeps a tenth of a pixel for each point.

use egui::accesskit::Role;
use egui::{Modifiers, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

pub(super) type Bar = Harness<'static, Box<PhotocraftApp>>;

/// The options bar of `tool` over a new document, Feather at `feather` px.
pub(super) fn bar(tool: Tool, feather: f32) -> Bar {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = tool;
    app.ui.tool_options.set_feather(tool, feather);
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(2400.0, 300.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            crate::panels::options_bar(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

fn feather(h: &Bar) -> f32 {
    h.state().ui.tool_options.feather(h.state().ui.tool)
}

/// The centre of the Feather field's caption, the part that scrubs.
fn caption(h: &Bar) -> Pos2 {
    h.query_all(egui_kittest::kittest::by().include_labels())
        .find(|n| n.accesskit_node().role() == Role::Label && n.accesskit_node().label().is_some_and(|l| l.starts_with("Feather")))
        .map(|n| n.rect().center())
        .expect("the Feather label")
}

/// Picks `tool` with a Feather of `from` and drags the caption by `by` points, one a pass, with `held` down from the press to the release; the Feather after.
fn drag(h: &mut Bar, tool: Tool, from: f32, held: Modifiers, by: i32) -> f32 {
    h.ctx.memory_mut(|memory| {
        if let Some(id) = memory.focused() {
            memory.surrender_focus(id);
        }
    });
    h.run_steps(1);
    let ui = &mut h.state_mut().ui;
    ui.tool = tool;
    ui.tool_options.set_feather(tool, from);
    h.run_steps(3);
    let at = caption(h);
    h.event(egui::Event::ModifiersChanged(held));
    h.hover_at(at);
    h.run_steps(1);
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: held };
    h.event(button(at, true));
    h.run_steps(1);
    for i in 1..=by.abs() {
        h.hover_at(at + vec2((by.signum() * i) as f32, 0.0));
        h.run_steps(1);
    }
    h.event(button(at + vec2(by as f32, 0.0), false));
    h.run_steps(2);
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(2);
    feather(h)
}

const NONE: Modifiers = Modifiers::NONE;

/// One bar for every drag; the short one shows that travel under the 6 points of a click counts too.
#[test]
fn a_feather_label_drag_moves_one_pixel_per_point_on_the_marquees_and_a_tenth_on_the_lassos() {
    let mut h = bar(Tool::RectMarquee, 10.0);
    for (tool, from, held, by, expected) in [
        (Tool::RectMarquee, 10.0, NONE, 15, 25.0),
        (Tool::RectMarquee, 10.0, Modifiers::SHIFT, 15, 160.0),
        (Tool::RectMarquee, 10.0, Modifiers::ALT, 20, 12.0),
        (Tool::RectMarquee, 10.0, NONE, -15, 0.0),
        (Tool::RectMarquee, 990.0, NONE, 15, 1000.0),
        (Tool::EllipseMarquee, 10.0, NONE, 10, 20.0),
        (Tool::SingleRowMarquee, 30.0, NONE, 10, 40.0),
        (Tool::SingleColumnMarquee, 50.0, NONE, 10, 60.0),
        (Tool::Lasso, 10.0, NONE, 10, 11.0),
        (Tool::PolygonLasso, 20.0, NONE, 10, 21.0),
        (Tool::MagneticLasso, 30.0, NONE, 10, 31.0),
        (Tool::RectMarquee, 30.0, NONE, -5, 25.0),
    ] {
        let got = drag(&mut h, tool, from, held, by);
        assert!((got - expected).abs() < 1e-3, "{tool:?}, {held:?}, {by} points from {from} px: {got}, expected {expected}");
    }
}
