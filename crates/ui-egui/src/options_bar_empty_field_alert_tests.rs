//! #28397: a Brush or shape field of the options bar, emptied and committed, keeps its value and says so in one alert.
//! Flow, Smoothing, the stroke width, the Rectangle's Radius and the Line's Weight show their range alert; the Polygon's
//! Sides show the one that says the previous value is back. The fields that were not measured stay silent.

use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The options bar of `tool` over an empty document.
fn bar(tool: Tool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"opacity": 0.5, "flow": 0.5, "smoothing": {"enabled": true, "amount": 0.5}}})).unwrap();
    let o = &mut app.ui.tool_options;
    (o.stroke_width, o.corner_radius, o.line_weight, o.polygon_sides) = (10.0, 10.0, 10.0, 50);
    (o.triangle_corner_radius, o.polygon_corner_radius, o.star_points) = (10.0, 10.0, 7);
    app.sync_views();
    app.ui.tool = tool;
    app.framework.use_number_region("en-US");
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder()
        .with_size(vec2(2400.0, 300.0))
        .with_step_dt(1.0 / 60.0)
        .build_app(|ui, app: &mut PhotocraftApp| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

fn field<'h>(h: &'h H, label: &str) -> egui_kittest::Node<'h> {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("the {label} field"))
}

/// What the field shows.
fn shown(h: &H, label: &str) -> String {
    field(h, label).accesskit_node().value().unwrap_or_default()
}

/// Every value the bars store for the fields under test.
fn stored(app: &PhotocraftApp) -> [f32; 10] {
    let (b, o) = (&app.session.tools.brush, &app.ui.tool_options);
    [
        b.opacity,
        b.flow,
        b.smoothing.amount,
        o.stroke_width,
        o.corner_radius,
        o.triangle_corner_radius,
        o.polygon_corner_radius,
        o.line_weight,
        o.polygon_sides as f32,
        o.star_points as f32,
    ]
}

/// The messages of the open dialogs.
fn messages(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

/// Empties the field and commits it with Enter; the stored value stays. Returns the alerts that opened.
fn empty(h: &mut H, tool: Tool, label: &str) -> Vec<String> {
    let before = stored(h.state());
    field(h, label).click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.key_press(Key::Backspace);
    h.run_steps(1);
    assert_eq!(shown(h, label), "", "{tool:?} {label}: the field is empty");
    assert!(messages(h).is_empty(), "{tool:?} {label}: no alert before the commit");
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert_eq!(stored(h.state()), before, "{tool:?} {label}: the value stays");
    messages(h)
}

#[test]
fn an_emptied_field_keeps_its_value_and_shows_its_alert_once() {
    let closest = "Closest value inserted.";
    for (tool, label, start, range, end) in [
        (Tool::Brush, "Flow", "An integer between ", ["1", "100"], closest),
        (Tool::Brush, "Smoothing", "An integer between ", ["0", "100"], closest),
        (Tool::Rectangle, "Stroke width", "A value between ", ["0", "288"], closest),
        (Tool::EllipseShape, "Stroke width", "A value between ", ["0", "288"], closest),
        (Tool::Rectangle, "Radius", "A value between ", ["0", "150000"], closest),
        (Tool::Line, "Weight", "A value between ", ["0", "1000"], closest),
        (Tool::Polygon, "Sides", "Invalid numeric entry. An integer between ", ["3", "100"], "Previous value inserted."),
    ] {
        let mut h = bar(tool);
        let text = shown(&h, label);
        let alerts = empty(&mut h, tool, label);
        assert_eq!(shown(&h, label), text, "{tool:?} {label}: the field shows its value again");
        assert_eq!(alerts.len(), 1, "{tool:?} {label}: one alert, {alerts:?}");
        assert!(alerts[0].starts_with(start) && alerts[0].ends_with(end), "{tool:?} {label}: {alerts:?}");
        let digits: String = alerts[0].chars().filter(|c| c.is_ascii_digit() || c.is_whitespace()).collect();
        assert_eq!(digits.split_whitespace().collect::<Vec<_>>(), range, "{tool:?} {label}: the field's range, {alerts:?}");

        let before = stored(h.state());
        let open = crate::dialogs::alerts::alerts(h.state());
        crate::dialogs::testing::confirm(h.state_mut(), open[0]).unwrap();
        h.run_steps(4);
        assert!(messages(&h).is_empty(), "{tool:?} {label}: OK closes the alert for good");
        assert_eq!(stored(h.state()), before, "{tool:?} {label}: OK keeps the value");
    }
}

#[test]
fn an_emptied_field_that_was_not_measured_keeps_its_value_without_an_alert() {
    for (tool, label) in [
        (Tool::Brush, "Opacity"),
        (Tool::Pencil, "Smoothing"),
        (Tool::Eraser, "Flow"),
        (Tool::Triangle, "Radius"),
        (Tool::Polygon, "Radius"),
        (Tool::Star, "Sides"),
    ] {
        let mut h = bar(tool);
        let alerts = empty(&mut h, tool, label);
        assert!(alerts.is_empty(), "{tool:?} {label}: {alerts:?}");
    }
}

/// A recording of the events (#29391) gets each alert under the title it shows.
#[test]
fn the_alerts_are_recorded_with_the_title_they_show() {
    use photocraft_engine::development_record_cmds::{RECORD_EVENTS, STOP};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Action.json");
    for (tool, label, title) in [(Tool::Brush, "Flow", "PhotoCraft"), (Tool::Rectangle, "Stroke width", "PhotoCraft"), (Tool::Polygon, "Sides", "Sides")] {
        let mut h = bar(tool);
        h.state_mut().run(RECORD_EVENTS, json!({"path": path.to_str().unwrap()})).unwrap();
        let shown = empty(&mut h, tool, label);
        h.state_mut().run(STOP, json!({})).unwrap();
        let events: Vec<serde_json::Value> = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let alerts: Vec<_> = events.iter().filter(|event| event["event"] == "alert").collect();
        assert_eq!(alerts.len(), 1, "{tool:?} {label}: {events:?}");
        assert_eq!((&alerts[0]["title"], &alerts[0]["message"]), (&json!(title), &json!(shown[0])), "{tool:?} {label}");
    }
}
