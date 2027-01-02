//! #13304: the Polygon tool's Sides takes whole numbers 3..100; a value typed past the range becomes
//! the closest one and, once the field is left, the reference's "Closest value inserted" alert says
//! so. The field's own range behaviour (steps, scrubs and the wheel stop at an end without an alert)
//! is the framework `NumberField`'s.

use egui::Key;

use super::testing::{bar, closest, enter, new_app};
use crate::state::Tool;

#[test]
fn sides_past_3_to_100_take_the_closest_value_and_alert_and_other_text_keeps_the_value() {
    let mut h = bar(new_app(Tool::Polygon));
    for (typed, want, alerts) in [("7", 7, false), ("abc", 7, false), ("101", 100, true), ("2", 3, true), ("100", 100, false), ("3", 3, false)] {
        assert_eq!(closest(enter(&mut h, "Sides", typed, Key::Tab), ["3", "100"]), alerts, "{typed}");
        assert_eq!(h.state().ui.tool_options.polygon_sides, want, "{typed}");
    }
}
