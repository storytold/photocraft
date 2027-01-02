//! #28397: a Brush or shape field of the options bar, emptied and committed, keeps its value and says so in one alert.
//! Flow, Smoothing, the stroke width, the Rectangle's Radius and the Line's Weight show their range alert; the Polygon's
//! Sides show the one that says the previous value is back. The fields that were not measured stay silent.

use egui::{Key, Modifiers};
use serde_json::json;

use super::testing::{answer, bar, field, messages, new_app, numbers, pick, shown};
use crate::PhotocraftApp;
use crate::state::Tool;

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

#[test]
fn an_emptied_field_keeps_its_value_and_a_measured_one_shows_its_alert_once() {
    let mut app = new_app(Tool::Brush);
    app.run("tools.setBrush", json!({"brush": {"opacity": 0.5, "flow": 0.5, "smoothing": {"enabled": true, "amount": 0.5}}})).unwrap();
    let o = &mut app.ui.tool_options;
    (o.stroke_width, o.corner_radius, o.line_weight, o.polygon_sides) = (10.0, 10.0, 10.0, 50);
    (o.triangle_corner_radius, o.polygon_corner_radius, o.star_points) = (10.0, 10.0, 7);
    let mut h = bar(app);

    let closest = "Closest value inserted.";
    for (tool, label, alert) in [
        (Tool::Brush, "Flow", Some(("An integer between ", ["1", "100"], closest))),
        (Tool::Brush, "Smoothing", Some(("An integer between ", ["0", "100"], closest))),
        (Tool::Brush, "Opacity", None),
        (Tool::Pencil, "Smoothing", None),
        (Tool::Eraser, "Flow", None),
        (Tool::Rectangle, "Stroke width", Some(("A value between ", ["0", "288"], closest))),
        (Tool::Rectangle, "Radius", Some(("A value between ", ["0", "150000"], closest))),
        (Tool::Line, "Weight", Some(("A value between ", ["0", "1000"], closest))),
        (Tool::Polygon, "Sides", Some(("Invalid numeric entry. An integer between ", ["3", "100"], "Previous value inserted."))),
        (Tool::Polygon, "Radius", None),
        (Tool::Triangle, "Radius", None),
        (Tool::Star, "Sides", None),
    ] {
        let what = format!("{tool:?} {label}");
        pick(&mut h, tool);
        let (before, text) = (stored(h.state()), shown(&h, label));
        field(&h, label).click();
        h.run_steps(1);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.key_press(Key::Backspace);
        h.run_steps(1);
        assert_eq!(shown(&h, label), "", "{what}: the field is empty");
        assert!(messages(&h).is_empty(), "{what}: no alert before the commit");
        h.key_press(Key::Enter);
        h.run_steps(3);
        let got = answer(&mut h);
        assert_eq!(stored(h.state()), before, "{what}: the value stays");
        let Some((start, range, end)) = alert else {
            assert_eq!(got, None, "{what}");
            continue;
        };
        assert_eq!(shown(&h, label), text, "{what}: the field shows its value again");
        let got = got.unwrap_or_else(|| panic!("{what}: an alert"));
        assert!(got.starts_with(start) && got.ends_with(end), "{what}: {got}");
        assert_eq!(numbers(&got), range, "{what}: the field's range, {got}");
    }
}
