//! #28399: the Rectangle's Radius and the Line's Weight show a typed pixel length to three decimals and keep it whole;
//! the stroke width, W and H beside them show two.

use egui::Key;
use serde_json::json;

use super::testing::{bar, enter, new_app, pick, shown};
use crate::state::Tool;

#[test]
fn radius_and_weight_show_three_decimals_and_keep_the_typed_value_where_the_others_show_two() {
    let mut app = new_app(Tool::Line);
    app.run("shape.create", json!({"kind": "line", "from": [50, 300], "to": [170.3456, 300], "weight": 4.3456})).unwrap();
    let mut h = bar(app);
    assert_eq!((shown(&h, "W"), shown(&h, "H")), ("120.35".to_owned(), "4.35".to_owned()));
    enter(&mut h, "Stroke width", "2.3456", Key::Enter);
    assert_eq!(shown(&h, "Stroke width"), "2.35");
    enter(&mut h, "Weight", "2.3456", Key::Enter);
    assert_eq!(shown(&h, "Weight"), "2.346");
    assert_eq!(h.state().ui.tool_options.line_weight, 2.3456);
    pick(&mut h, Tool::Rectangle);
    enter(&mut h, "Radius", "2.3456", Key::Enter);
    assert_eq!(shown(&h, "Radius"), "2.346");
    assert_eq!(h.state().ui.tool_options.corner_radius, 2.3456);
}
