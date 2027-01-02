//! #13336: the Rectangle tool's Radius takes 0..150000 px, decimals included; a value typed past
//! the range becomes the closest end and, once the field is left, the reference's "Closest value
//! inserted" alert says so. Stepping at an end is the framework `NumberField`'s and raises none.

use egui::Key;

use super::testing::{bar, closest, enter, new_app};
use crate::state::Tool;

#[test]
fn a_radius_past_the_range_takes_the_closest_value_and_alerts() {
    let mut h = bar(new_app(Tool::Rectangle));
    for (typed, want, alerts) in [("12.5", 12.5, false), ("200000", 150_000.0, true), ("0", 0.0, false), ("150000", 150_000.0, false), ("-5", 0.0, true)] {
        assert_eq!(closest(enter(&mut h, "Radius", typed, Key::Tab), ["0", "150000"]), alerts, "{typed}");
        assert_eq!(h.state().ui.tool_options.corner_radius, want, "{typed}");
    }
}
