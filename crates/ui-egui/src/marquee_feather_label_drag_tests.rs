//! #27212: a drag of the marquees' Feather label changes the value by 1 px for each point of travel, ten times as much
//! with Shift and a tenth with Alt. Typed tenths and the arrow keys keep their finer step.

use egui::accesskit::Role;
use egui::{Key, Modifiers, Pos2, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type Bar = Harness<'static, Box<PhotocraftApp>>;

/// The options bar of `tool` over a new document, Feather at `feather` px.
fn bar(tool: Tool, feather: f32) -> Bar {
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

fn field(h: &Bar) -> Node<'_> {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Feather")).expect("the Feather field")
}

/// Drags the caption by `by` points, one a pass, with `held` down from the press to the release; the Feather after.
fn drag(tool: Tool, from: f32, held: Modifiers, by: i32) -> f32 {
    let mut h = bar(tool, from);
    let at = caption(&h);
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
    feather(&h)
}

const NONE: Modifiers = Modifiers::NONE;

#[test]
fn feather_label_drag_changes_one_pixel_per_point() {
    for (by, expected) in [(10, 20.0), (50, 60.0), (-5, 5.0)] {
        assert_eq!(drag(Tool::RectMarquee, 10.0, NONE, by), expected, "{by} points from 10 px");
    }
}

#[test]
fn feather_label_drag_with_shift_is_ten_times_as_fast_and_with_alt_a_tenth() {
    assert_eq!(drag(Tool::RectMarquee, 10.0, Modifiers::SHIFT, 50), 510.0, "Shift");
    assert_eq!(drag(Tool::RectMarquee, 10.0, Modifiers::ALT, 50), 15.0, "Alt");
}

#[test]
fn feather_label_drag_stops_at_zero_and_a_thousand() {
    assert_eq!(drag(Tool::RectMarquee, 10.0, NONE, -30), 0.0);
    assert_eq!(drag(Tool::RectMarquee, 980.0, NONE, 40), 1000.0);
}

#[test]
fn feather_label_drag_is_the_same_for_every_marquee() {
    for tool in [Tool::EllipseMarquee, Tool::SingleRowMarquee, Tool::SingleColumnMarquee] {
        assert_eq!(drag(tool, 10.0, NONE, 20), 30.0, "{tool:?}");
    }
}

#[test]
fn feather_label_drag_of_the_lassos_keeps_a_tenth_per_point() {
    for tool in [Tool::Lasso, Tool::PolygonLasso, Tool::MagneticLasso] {
        assert_eq!(drag(tool, 10.0, NONE, 50), 15.0, "{tool:?}");
    }
}

#[test]
fn typed_feather_tenths_and_arrow_steps_stay_fine() {
    let mut h = bar(Tool::RectMarquee, 10.0);
    field(&h).click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    let mark = craft::i18n::Region::system().decimal.filter(|mark| *mark == ',').unwrap_or('.');
    h.event(egui::Event::Text(format!("12{mark}3")));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(feather(&h), 12.3, "a typed tenth is kept");
    for (modifiers, key, expected) in [(NONE, Key::ArrowUp, 12.4), (Modifiers::SHIFT, Key::ArrowUp, 13.4), (NONE, Key::ArrowDown, 13.3)] {
        field(&h).click();
        h.run_steps(1);
        h.key_press_modifiers(modifiers, key);
        h.run_steps(3);
        assert!((feather(&h) - expected).abs() < 1e-4, "{modifiers:?} {key:?}: {} for {expected}", feather(&h));
    }
}
