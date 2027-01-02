//! #19754: Up and Down in the Line tool's W and H fields step from the value as it is, keeping its
//! decimals (12.37 px Up gives 13.37, not 13), and a step past the end of the range stops at that end.

use egui::{Key, Modifiers};
use serde_json::json;

use super::testing::{bar, enter, line_size, new_app, step};
use crate::state::Tool;

fn fraction(v: f64) -> f64 {
    v - v.floor()
}

#[test]
fn up_and_down_keep_the_values_decimals_and_stop_at_the_end_of_the_range() {
    let mut app = new_app(Tool::Line);
    app.run("shape.create", json!({"kind": "line", "from": [50, 300], "to": [170.37, 300], "weight": 4.37})).unwrap();
    let mut h = bar(app);
    let before = line_size(h.state());
    assert_eq!(step(&mut h, "W", Modifiers::NONE, Key::ArrowUp), None);
    assert_eq!(step(&mut h, "H", Modifiers::NONE, Key::ArrowDown), None);
    let after = line_size(h.state());
    assert!(after.0 > before.0 && after.1 < before.1, "{before:?} to {after:?}");
    for (a, b) in [(after.0, before.0), (after.1, before.1)] {
        assert!((fraction(a) - fraction(b)).abs() < 1e-3, "the decimals stay: {before:?} to {after:?}");
    }

    assert_eq!(enter(&mut h, "W", "299999.5", Key::Enter), None);
    assert!((line_size(h.state()).0 - 299_999.5).abs() < 1e-6);
    assert_eq!(step(&mut h, "W", Modifiers::SHIFT, Key::ArrowUp), None);
    assert_eq!(enter(&mut h, "H", "1.5", Key::Enter), None);
    assert!((line_size(h.state()).1 - 1.5).abs() < 1e-6);
    assert_eq!(step(&mut h, "H", Modifiers::SHIFT, Key::ArrowDown), None);
    let end = line_size(h.state());
    assert!((end.0 - 300_000.0).abs() < 1e-6 && (end.1 - 1.0).abs() < 1e-6, "the steps stop at the ends: {end:?}");
}
