//! Leading plus is absolute in the measured Options-bar Feather and Opacity fields.

use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

fn bar(tool: Tool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    app.ui.tool = tool;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.ui.tool_options.set_feather(Tool::RectMarquee, 10.0);
    app.ui.tool_options.bucket_tolerance = 10.0;
    app.ui.tool_options.fill_opacity = 50.0;
    app.ui.tool_options.bucket_opacity = 50.0;
    app.session.tools.brush.opacity = 0.5;
    app.session.tools.brush.flow = 0.5;
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(2400.0, 300.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

fn field<'a>(h: &'a H, caption: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::SpinButton)
        .find(|node| node.accesskit_node().label().is_some_and(|label| label.trim_end_matches(':') == caption))
        .expect("the options field")
}

fn select_field(h: &mut H, caption: &str) {
    let at = field(h, caption).rect().center();
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
}

fn enter_text(h: &mut H, caption: &str, event: egui::Event) {
    select_field(h, caption);
    h.event(event);
    h.run_steps(1);
    h.key_press(Key::Enter);
    h.run_steps(3);
}

fn type_into(h: &mut H, caption: &str, text: &str) {
    enter_text(h, caption, egui::Event::Text(text.into()));
}

fn paste_into(h: &mut H, caption: &str, text: &str) {
    enter_text(h, caption, egui::Event::Paste(text.into()));
}

#[test]
fn an_opacity_plus_reaches_the_typed_draft_before_the_number() {
    let mut h = bar(Tool::Brush);
    select_field(&mut h, "Opacity");
    h.event(egui::Event::Text("+".into()));
    h.run_steps(1);
    assert_eq!(field(&h, "Opacity").accesskit_node().value().as_deref(), Some("+ %"), "the sign must reach the draft before the percent unit");
    h.event(egui::Event::Text("4".into()));
    h.run_steps(1);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!((h.state().session.tools.brush.opacity * 100.0 - 4.0).abs() < 1e-5, "typed +4 commits absolute Opacity");
}

#[test]
fn leading_plus_sets_feather_and_opacity_instead_of_adding() {
    let mut feather = bar(Tool::RectMarquee);
    type_into(&mut feather, "Feather", "+4");
    assert_eq!(feather.state().ui.tool_options.feather(Tool::RectMarquee), 4.0);
    for tool in [Tool::Brush, Tool::PaintBucket] {
        let mut h = bar(tool);
        type_into(&mut h, "Opacity", "+4");
        assert_eq!(field(&h, "Opacity").accesskit_node().numeric_value(), Some(4.0));
        let stored = if tool == Tool::PaintBucket { h.state().ui.tool_options.bucket_opacity } else { h.state().session.tools.brush.opacity * 100.0 };
        assert!((stored - 4.0).abs() < 1e-5);
    }
}

#[test]
fn feather_typed_arithmetic_and_leading_products_keep_working() {
    for (text, expected) in [("10+5", 15.0), ("2*3", 6.0), ("70-3", 67.0), ("100/4", 25.0), ("*2", 20.0), ("/2", 5.0)] {
        let mut h = bar(Tool::RectMarquee);
        type_into(&mut h, "Feather", text);
        assert_eq!(h.state().ui.tool_options.feather(Tool::RectMarquee), expected, "Feather {text}");
    }
}

#[test]
fn pasted_opacity_arithmetic_and_absolute_flow_and_smoothing_plus_work() {
    for (text, expected) in [("10+5", 15.0), ("100/4", 25.0), ("70-3", 67.0), ("*2", 100.0), ("/2", 25.0)] {
        let mut h = bar(Tool::Brush);
        paste_into(&mut h, "Opacity", text);
        assert!((h.state().session.tools.brush.opacity * 100.0 - expected).abs() < 1e-5, "Opacity {text}");
    }
    let mut h = bar(Tool::Brush);
    h.state_mut().session.tools.brush.smoothing.amount = 0.5;
    paste_into(&mut h, "Smoothing", "+4");
    assert!((h.state().session.tools.brush.smoothing.amount * 100.0 - 4.0).abs() < 1e-5, "as in Flow");
    paste_into(&mut h, "Flow", "+4");
    assert!((h.state().session.tools.brush.flow * 100.0 - 4.0).abs() < 1e-5, "a pasted leading plus is a sign, as a typed one is (#28392)");
}

#[test]
fn pasted_opacity_arithmetic_and_absolute_flow_plus_work() {
    let mut h = bar(Tool::Brush);
    paste_into(&mut h, "Flow", "+4");
    assert!((h.state().session.tools.brush.flow * 100.0 - 4.0).abs() < 1e-5, "a pasted leading plus is a sign, as a typed one is (#28392)");
}

#[test]
fn bucket_tolerance_still_adds_to_the_previous_value() {
    let mut h = bar(Tool::PaintBucket);
    type_into(&mut h, "Tolerance", "+4");
    assert_eq!(h.state().ui.tool_options.bucket_tolerance, 14.0);
}
