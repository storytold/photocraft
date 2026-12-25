//! #28393: the Polygon tool's Sides drops letters and the decimal separator the region does not use as they are typed,
//! as the reference application does. The region's own separator types: Sides stays at the whole number typed so far
//! until Enter, which rounds it and opens the range alert.

use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The Polygon tool's options bar at 50 sides, reading numbers as `region` does.
fn bar(region: &str) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    app.ui.tool = Tool::Polygon;
    app.ui.tool_options.polygon_sides = 50;
    app.framework.use_number_region(region);
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder()
        .with_size(vec2(1800.0, 300.0))
        .with_step_dt(1.0 / 60.0)
        .build_app(|ui, app: &mut PhotocraftApp| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

/// What the Sides field and the tool hold after typing `text` key by key over the field, before and after Enter.
struct Entry {
    shown: String,
    typing: u32,
    kept: u32,
    alerts: usize,
}

fn enter(region: &str, text: &str) -> Entry {
    let mut h = bar(region);
    let is_sides = |n: &egui_kittest::Node<'_>| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Sides");
    h.query_all_by_role(Role::SpinButton).find(is_sides).expect("the Sides field").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    for c in text.chars() {
        h.event(egui::Event::Text(c.to_string()));
        h.run_steps(1);
    }
    let shown = h.query_all_by_role(Role::SpinButton).find(is_sides).and_then(|n| n.accesskit_node().value()).unwrap_or_default();
    let typing = h.state().ui.tool_options.polygon_sides;
    h.key_press(Key::Enter);
    h.run_steps(4);
    Entry { shown, typing, kept: h.state().ui.tool_options.polygon_sides, alerts: crate::dialogs::alerts::alerts(h.state()).len() }
}

#[test]
fn the_regions_own_separator_types_and_enter_rounds_it_with_the_range_alert() {
    for (region, typed) in [("de-DE", "5,5"), ("en-US", "5.5")] {
        let e = enter(region, typed);
        assert_eq!((e.typing, e.kept, e.alerts), (5, 6, 1), "{region} {typed}: sides while typing, after Enter, alerts");
    }
}

#[test]
fn letters_and_the_other_separator_never_reach_the_field() {
    for (region, other) in [("de-DE", "5.5"), ("en-US", "5,5")] {
        for (typed, shown, kept) in [(other, "55", 55), ("a7b", "7", 7), ("abc", "50", 50)] {
            let e = enter(region, typed);
            assert_eq!((e.shown.as_str(), e.kept, e.alerts), (shown, kept, 0), "{region} {typed}: text, sides, alerts");
        }
    }
}

#[test]
fn whole_numbers_past_the_range_still_take_the_closest_value_with_the_alert() {
    for region in ["de-DE", "en-US"] {
        for (typed, kept, alerts) in [("2", 3, 1), ("200", 100, 1), ("30", 30, 0)] {
            let e = enter(region, typed);
            assert_eq!((e.kept, e.alerts), (kept, alerts), "{region} {typed}: sides, alerts");
        }
    }
}
