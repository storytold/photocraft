//! #28395: the shape tools' stroke width, Radius, Weight and W/H read the region's decimal mark only. Text they cannot
//! read (the other mark, a percentage, letters) keeps the number it begins with, or the old value when it begins with
//! none, and the "Invalid numeric entry ... Restored last valid value." alert opens once with the field's own range.

use egui::Key;
use serde_json::json;

use super::testing::{Bar, bar_in, enter_parts, line_size, new_app, numbers, pick};
use crate::PhotocraftApp;
use crate::state::Tool;

fn value(app: &PhotocraftApp, label: &str) -> f64 {
    let o = &app.ui.tool_options;
    match label {
        "Stroke width" => f64::from(o.stroke_width),
        "Radius" => f64::from(o.corner_radius),
        "Weight" => f64::from(o.line_weight),
        "W" => line_size(app).0,
        _ => line_size(app).1,
    }
}

/// Types `text`, key by key when Tab commits it, and checks the value kept, and that the invalid-entry alert opened with the field's range or, for
/// text the field reads, that no alert did.
fn check(h: &mut Bar, label: &str, text: &str, commit: Key, kept: f64, invalid: bool) {
    let keys: Vec<&str> = text.split("").filter(|key| !key.is_empty()).collect();
    let alert = enter_parts(h, label, if commit == Key::Tab { &keys } else { std::slice::from_ref(&text) }, commit);
    let got = value(h.state(), label);
    assert!((got - kept).abs() < 1e-4, "{label} {text:?}: kept {got}, want {kept}");
    assert_eq!(alert.is_some(), invalid, "{label} {text:?}: {alert:?}");
    let Some(alert) = alert else { return };
    assert!(alert.starts_with("Invalid numeric entry.") && alert.ends_with("Restored last valid value."), "{label} {text:?}: {alert}");
    let range = match label {
        "Stroke width" => ["0", "288"],
        "Radius" => ["0", "150000"],
        "Weight" => ["0", "1000"],
        _ => ["1", "300000"],
    };
    assert_eq!(numbers(&alert), range, "{label} {text:?}: the field's range");
}

#[test]
fn a_shape_field_reads_the_region_s_mark_and_keeps_the_leading_number_of_other_text_with_an_alert() {
    use Key::{Enter, Tab};
    let line = |h: &mut Bar| {
        h.state_mut().run("shape.create", json!({"kind": "line", "from": [50, 300], "to": [250, 300], "weight": 20})).unwrap();
        h.run_steps(2);
    };

    let mut h = bar_in(new_app(Tool::Rectangle), "de-DE");
    check(&mut h, "Stroke width", "12,5", Enter, 12.5, false);
    check(&mut h, "Stroke width", "12.5", Tab, 12.0, true);
    check(&mut h, "Stroke width", "abc", Enter, 12.0, true);
    check(&mut h, "Radius", "12,5", Tab, 12.5, false);
    // The other mark does not group thousands either.
    check(&mut h, "Radius", "1.000", Enter, 1.0, true);
    check(&mut h, "Radius", "abc", Enter, 1.0, true);
    pick(&mut h, Tool::Line);
    check(&mut h, "Weight", "12,5", Enter, 12.5, false);
    check(&mut h, "Weight", "2.5", Tab, 2.0, true);
    check(&mut h, "Weight", "abc", Enter, 2.0, true);
    line(&mut h);
    check(&mut h, "W", "100,5", Enter, 100.5, false);
    check(&mut h, "W", "100.5", Tab, 100.0, true);
    check(&mut h, "W", "30%", Enter, 30.0, true);
    check(&mut h, "W", "abc", Tab, 30.0, true);
    check(&mut h, "H", "12,5", Tab, 12.5, false);
    check(&mut h, "H", "2.000", Enter, 2.0, true);

    let mut h = bar_in(new_app(Tool::Rectangle), "en-US");
    check(&mut h, "Stroke width", "12.5", Enter, 12.5, false);
    check(&mut h, "Radius", "2,5", Tab, 2.0, true);
    pick(&mut h, Tool::Line);
    check(&mut h, "Weight", "2,000", Enter, 2.0, true);
    line(&mut h);
    // 1 in is 72 px in this 72 px/in document, not the 1 the text begins with.
    check(&mut h, "W", "1 in", Enter, 72.0, false);
    check(&mut h, "H", "2,5", Tab, 2.0, true);
}
