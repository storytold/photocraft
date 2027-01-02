//! #19759: the Line tool's W and H take 1 to 300000 px, decimals kept. A value typed past the range
//! becomes the closest end and, once the field is left, the "Closest value inserted" alert says so.

use egui::Key;
use serde_json::json;

use super::testing::{bar, closest, enter, line_size, new_app};
use crate::state::Tool;

#[test]
fn w_and_h_keep_decimals_and_past_the_range_take_the_closest_end_with_an_alert() {
    let mut app = new_app(Tool::Line);
    app.run("shape.create", json!({"kind": "line", "from": [50, 300], "to": [250, 300], "weight": 4})).unwrap();
    let mut h = bar(app);
    for (label, typed, want, alerts) in [
        ("W", "2.5", (2.5, 4.0), false),
        ("W", "400000", (300_000.0, 4.0), true),
        ("W", "-5", (1.0, 4.0), true),
        ("W", "300000", (300_000.0, 4.0), false),
        ("H", "7.25", (300_000.0, 7.25), false),
        ("H", "0", (300_000.0, 1.0), true),
        ("H", "400000", (300_000.0, 300_000.0), true),
        ("H", "1", (300_000.0, 1.0), false),
    ] {
        assert_eq!(closest(enter(&mut h, label, typed, Key::Tab), ["1", "300000"]), alerts, "{label} {typed}");
        let got = line_size(h.state());
        assert!((got.0 - want.0).abs() <= 1e-6 && (got.1 - want.1).abs() <= 1e-6, "{label} {typed}: {got:?}, want {want:?}");
    }
}
