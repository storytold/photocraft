//! #28398: the Type size and the shape stroke width in the options bar are stored with the two decimals they show. The
//! size is rounded before its range is checked, so a typed 0.006 is the 0.01 pt minimum with no alert. Radius and
//! Weight keep every decimal typed.
//!
//! The cases run in a dot region and a comma region, whatever the machine's own.

use craft::draw::ui::VectorMode;
use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const REGIONS: [(&str, char); 2] = [("en-US", '.'), ("de-DE", ',')];

/// The options bar of `tool` over an 800 x 600 document, after `prepare`, reading numbers as `region` does.
fn bar(region: &str, tool: Tool, prepare: impl FnOnce(&mut PhotocraftApp)) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    prepare(&mut app);
    app.sync_views();
    app.ui.tool = tool;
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

/// Types `text` over the field named `label` (its caption's colon aside), one character a pass, and commits it with
/// Enter.
fn enter(h: &mut H, label: &str, text: &str) {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("the {label} field"))
        .click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    for c in text.chars() {
        h.event(egui::Event::Text(c.to_string()));
        h.run_steps(1);
    }
    h.key_press(Key::Enter);
    h.run_steps(4);
}

/// How many alerts are open.
fn alerts(h: &H) -> usize {
    crate::dialogs::alerts::alerts(h.state()).len()
}

/// Every tool in every region, each region with its decimal mark.
fn cases<const N: usize>(tools: [Tool; N]) -> impl Iterator<Item = (Tool, &'static str, char)> {
    tools.into_iter().flat_map(|tool| REGIONS.into_iter().map(move |(region, mark)| (tool, region, mark)))
}

/// Shows the bar of `tool` in Shape mode, reading numbers as `region` does.
fn show(h: &mut H, region: &str, tool: Tool) {
    let app = h.state_mut();
    app.framework.use_number_region(region);
    app.ui.tool = tool;
    let options = &mut app.ui.tool_options;
    options.vector_mode = VectorMode::Shape;
    (options.stroke_width, options.corner_radius, options.line_weight) = (10.0, 10.0, 10.0);
    h.run_steps(4);
}

#[test]
fn a_type_size_is_rounded_to_two_decimals_before_its_range_is_checked() {
    for (region, mark) in REGIONS {
        let mut h = bar(region, Tool::Type, |_| {});
        // (typed, stored, alerts); the alert last, it stays open.
        for (typed, stored, alert) in [("12.345", 12.35, 0), ("0.006", 0.01, 0), ("0", 0.01, 1)] {
            let typed = typed.replace('.', &mark.to_string());
            h.state_mut().ui.tool_options.type_size = 50.0;
            h.run_steps(2);
            enter(&mut h, "Set font size", &typed);
            assert_eq!(h.state().ui.tool_options.type_size, stored, "{typed}: the size stored");
            assert_eq!(alerts(&h), alert, "{typed}: alerts");
        }
    }
}

#[test]
fn a_stroke_width_in_pixels_is_stored_with_two_decimals() {
    let mut h = bar(REGIONS[0].0, Tool::Rectangle, |_| {});
    // The Pen's Shape mode shows the same field, which applies as it is typed.
    for (tool, region, mark) in cases([Tool::Rectangle, Tool::Line, Tool::Pen]) {
        show(&mut h, region, tool);
        let typed = format!("2{mark}345");
        enter(&mut h, "Stroke width", &typed);
        assert_eq!(h.state().ui.tool_options.stroke_width, 2.35, "{tool:?} {typed}: the width stored");
        assert_eq!(alerts(&h), 0, "{tool:?} {typed}: no alert");
    }
}

#[test]
fn a_radius_and_a_weight_keep_every_decimal_typed() {
    let mut h = bar(REGIONS[0].0, Tool::Rectangle, |_| {});
    for (tool, region, mark) in cases([Tool::Rectangle, Tool::Line]) {
        show(&mut h, region, tool);
        let typed = format!("2{mark}3456");
        enter(&mut h, if tool == Tool::Line { "Weight" } else { "Radius" }, &typed);
        let options = &h.state().ui.tool_options;
        let stored = if tool == Tool::Line { options.line_weight } else { options.corner_radius };
        assert_eq!(stored, 2.3456, "{tool:?} {typed}: the value stored");
        assert_eq!(alerts(&h), 0, "{tool:?} {typed}: no alert");
    }
}
