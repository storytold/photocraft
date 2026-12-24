//! #28391: the Brush's Opacity and Flow fields keep the region's own decimal separator as it is typed and
//! drop only the other one, as in the reference application: with a decimal comma "5,5" gives 6 % and
//! "5.5" 55 %, with a decimal point the two swap. Neither opens an alert.

use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const START: f32 = 0.5;

/// The Brush's options bar with Opacity and Flow at 50 %, reading numbers as `region` does.
fn bar(region: &str) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    app.ui.tool = Tool::Brush;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.run("tools.setBrush", json!({"brush": {"opacity": START, "flow": START}})).unwrap();
    app.framework.use_number_region(region);
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder()
        .with_size(vec2(2400.0, 300.0))
        .with_step_dt(1.0 / 60.0)
        .build_app(|ui, app: &mut PhotocraftApp| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

/// Types `text` key by key over the whole text of the field named `name`; returns what the field then
/// reads, and commits it with Enter.
fn type_into(h: &mut H, name: &str, text: &str) -> String {
    let label = |n: &egui_kittest::Node<'_>| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == name);
    let field = |h: &H| h.query_all_by_role(Role::SpinButton).find(label).and_then(|n| n.accesskit_node().value());
    h.query_all_by_role(Role::SpinButton).find(label).unwrap_or_else(|| panic!("the {name} field")).click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    for c in text.chars() {
        h.event(egui::Event::Text(c.to_string()));
        h.run_steps(1);
    }
    let shown = field(h).unwrap_or_default();
    h.key_press(Key::Enter);
    h.run_steps(4);
    shown
}

/// The Brush's value of the field `name`.
fn value(h: &H, name: &str) -> f32 {
    let brush = &h.state().session.tools.brush;
    if name == "Opacity" { brush.opacity } else { brush.flow }
}

#[test]
fn only_the_separator_the_region_does_not_use_is_dropped() {
    for (region, own, other) in [("de-DE", "5,5", "5.5"), ("en-US", "5.5", "5,5")] {
        for name in ["Opacity", "Flow"] {
            for (typed, kept) in [(own, 0.06), (other, 0.55), ("a7b", 0.07)] {
                let mut h = bar(region);
                type_into(&mut h, name, typed);
                let got = value(&h, name);
                assert!((got - kept).abs() < 1e-4, "{region} {name} {typed:?}: keeps {kept}, got {got}");
                assert!(h.state().framework.dialogs.open_dialogs().is_empty(), "{region} {name} {typed:?}: no alert");
            }
        }
    }
}

#[test]
fn text_of_letters_alone_leaves_the_field_as_it_was() {
    for region in ["de-DE", "en-US"] {
        for name in ["Opacity", "Flow"] {
            let mut h = bar(region);
            let shown = type_into(&mut h, name, "abc");
            assert!(shown.contains("50") && !shown.contains('a'), "{region} {name}: the text stays, got {shown:?}");
            assert!((value(&h, name) - START).abs() < 1e-4, "{region} {name}: the value stays");
        }
    }
}
