//! #19759: the Line tool's W and H take 1 to 300000 px, decimals kept. A value typed past the range
//! becomes the closest end and, once the field is left, the "Closest value inserted" alert says so.

use egui::Key;
use serde_json::json;

use super::testing::{bar, enter, line_size, new_app, numbers};
use crate::state::Tool;

#[test]
fn w_and_h_keep_decimals_and_past_the_range_take_the_closest_end_with_an_alert() {
    let mut app = new_app(Tool::Line);
    app.run("shape.create", json!({"kind": "line", "from": [50, 300], "to": [250, 300], "weight": 4})).unwrap();
    let mut h = bar(app);
    for (label, typed, want, alerts) in
        [("W", "2.5", (2.5, 4.0), false), ("W", "0", (1.0, 4.0), true), ("H", "7.25", (1.0, 7.25), false), ("H", "400000", (1.0, 300_000.0), true)]
    {
        let alert = enter(&mut h, label, typed, Key::Tab);
        assert_eq!(alert.is_some(), alerts, "{label} {typed}");
        if let Some(alert) = alert {
            assert!(alert.ends_with("Closest value inserted."), "{label} {typed}: {alert}");
            assert_eq!(numbers(&alert), ["1", "300000"], "{label} {typed}: {alert}");
        }
        let got = line_size(h.state());
        assert!((got.0 - want.0).abs() <= 1e-6 && (got.1 - want.1).abs() <= 1e-6, "{label} {typed}: {got:?}, want {want:?}");
    }
}
