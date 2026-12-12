//! #16813: a number typed with a leading `+` into an options-bar field sets that number; it does not add to the old value.
//! Arithmetic keeps working, and a field that did not opt in keeps reading a leading `+` as relative.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

fn bar(tool: Tool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    app.ui.tool = tool;
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1800.0, 300.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            crate::panels::options_bar(app, ui);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

/// Selects the text of the field named `label`, types `text` and commits it with Enter.
fn type_into(h: &mut H, label: &str, text: &str) {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("the {label} field"))
        .click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.to_string()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

#[test]
fn feather_reads_a_leading_plus_as_the_number() {
    let mut h = bar(Tool::RectMarquee);
    for (text, expected) in [("+4", 4.0), ("10+5", 15.0), ("2*3", 6.0), ("70-3", 67.0)] {
        type_into(&mut h, "Feather", "10");
        type_into(&mut h, "Feather", text);
        let got = h.state().ui.tool_options.feather;
        assert!((got - expected).abs() < 1e-4, "Feather 10, typed {text}: got {got}, expected {expected}");
    }
}

#[test]
fn paint_bucket_opacity_reads_a_leading_plus_as_the_number() {
    let mut h = bar(Tool::PaintBucket);
    for (text, expected) in [("+4", 4.0), ("10+5", 15.0), ("100/4", 25.0), ("70-3", 67.0)] {
        type_into(&mut h, "Opacity", "50");
        type_into(&mut h, "Opacity", text);
        let got = h.state().ui.tool_options.fill_opacity;
        assert!((got - expected).abs() < 1e-4, "Opacity 50, typed {text}: got {got}, expected {expected}");
    }
}

/// The opt-in is the Opacity cell's own: the Paint Bucket's Tolerance, a whole-number cell too, still adds a leading `+`.
#[test]
fn paint_bucket_tolerance_keeps_a_relative_leading_plus() {
    let mut h = bar(Tool::PaintBucket);
    type_into(&mut h, "Tolerance", "10");
    type_into(&mut h, "Tolerance", "+4");
    let got = h.state().ui.tool_options.tolerance;
    assert!(got > 10.0, "Tolerance 10, typed +4: got {got}, expected more than 10");
}
