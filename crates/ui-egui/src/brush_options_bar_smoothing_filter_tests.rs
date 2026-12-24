//! #28392: the Brush's Smoothing field drops letters and the decimal separator the region does not use
//! as they are typed, as Opacity and Flow do: with a decimal comma "a3" gives 3 %, "5,5" 6 %, "5.5"
//! 55 % and "abc" changes nothing, with no alert; "-1,5%" keeps 0 % and opens the range alert. With a
//! decimal point the two separators swap. Typed arithmetic is no letter: "50/2" still gives 25 %.

use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The Brush's options bar with Smoothing at 50 %, reading numbers as `region` does.
fn bar(region: &str) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    app.ui.tool = Tool::Brush;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.run("tools.setBrush", json!({"brush": {"smoothing": {"enabled": true, "amount": 0.5}}})).unwrap();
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

/// Types `text` key by key over the whole Smoothing text and commits it with Enter; returns what the
/// field read before Enter.
fn type_smoothing(h: &mut H, text: &str) -> String {
    let named = |n: &egui_kittest::Node<'_>| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Smoothing");
    h.query_all_by_role(Role::SpinButton).find(named).expect("the Smoothing field").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    for c in text.chars() {
        h.event(egui::Event::Text(c.to_string()));
        h.run_steps(1);
    }
    let shown = h.query_all_by_role(Role::SpinButton).find(named).and_then(|n| n.accesskit_node().value()).unwrap_or_default();
    h.key_press(Key::Enter);
    h.run_steps(4);
    shown
}

#[test]
fn smoothing_keeps_typed_arithmetic() {
    for (typed, kept) in [("50/2", 0.25), ("50÷2", 0.25), ("50+10", 0.6), ("30*2", 0.6), ("30×2", 0.6), ("(20)", 0.2), ("+5", 0.05)] {
        let mut h = bar("en-US");
        type_smoothing(&mut h, typed);
        let got = h.state().session.tools.brush.smoothing.amount;
        assert!((got - kept).abs() < 1e-4, "{typed:?}: keeps {kept}, got {got}");
        assert!(h.state().framework.dialogs.open_dialogs().is_empty(), "{typed:?}: no alert");
    }
}

#[test]
fn smoothing_drops_letters_and_the_other_separator_as_typed() {
    for (region, own, other, below) in [("de-DE", "5,5", "5.5", "-1,5%"), ("en-US", "5.5", "5,5", "-1.5%")] {
        for (typed, kept, alerts) in [("a3", 0.03, 0), (own, 0.06, 0), (other, 0.55, 0), ("abc", 0.5, 0), (below, 0.0, 1)] {
            let mut h = bar(region);
            let shown = type_smoothing(&mut h, typed);
            let got = h.state().session.tools.brush.smoothing.amount;
            assert!((got - kept).abs() < 1e-4, "{region} {typed:?}: keeps {kept}, got {got}");
            assert_eq!(h.state().framework.dialogs.open_dialogs().len(), alerts, "{region} {typed:?}: alerts");
            if typed == "abc" {
                assert!(shown.contains("50") && !shown.contains('a'), "{region}: the text stays, got {shown:?}");
            }
        }
    }
}
