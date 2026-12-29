//! #13311: Sides or Star Ratio typed past its range in Create Polygon keeps the closest end and, once the field is
//! left, one "Closest value inserted" alert with OK says so, as Width and Height do.

use super::create_ellipse_range_alert_tests::{alert_titles, dialog, messages, ok_on_the_alert, size, type_into};
use crate::state::Tool;

#[test]
fn sides_or_a_star_ratio_typed_past_its_range_alerts_once_and_keeps_the_closest_end() {
    for (field, key, typed, end) in
        [("Sides", "sides", "2", 3.0), ("Sides", "sides", "101", 100.0), ("Star Ratio", "starRatio", "0", 1.0), ("Star Ratio", "starRatio", "101", 100.0)]
    {
        let what = format!("{field} {typed}");
        let mut h = dialog(Tool::Polygon);
        type_into(&mut h, field, typed);
        assert_eq!(size(&h, key), end, "{what}: the closest end is kept");
        assert_eq!(alert_titles(&h).len(), 1, "{what}: one alert");
        assert!(messages(&h).iter().any(|m| m.contains("Closest value inserted")), "{what}: {:?}", messages(&h));
        h.run_steps(4);
        assert_eq!(alert_titles(&h).len(), 1, "{what}: one alert, not one per frame");
        ok_on_the_alert(&mut h);
        assert!(alert_titles(&h).is_empty(), "{what}: OK closes the alert");
        assert_eq!(size(&h, key), end, "{what}: the closest end stays, with Create Polygon still open");
        type_into(&mut h, field, "50");
        assert_eq!(size(&h, key), 50.0, "{what}, then 50");
        assert!(alert_titles(&h).is_empty(), "{what}, then 50: a value in range raises no alert");
    }
}
