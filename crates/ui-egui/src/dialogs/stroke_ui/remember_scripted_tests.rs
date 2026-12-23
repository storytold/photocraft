//! #26647: only Width carries over from a successful scripted Stroke.

use super::color_source_tests::{app, confirm_outside, fields};
use super::*;

#[test]
fn a_script_changes_only_width_and_a_failed_step_does_not_replace_it() {
    let mut app = app();
    confirm_outside(&mut app);

    app.run(
        COMMAND,
        json!({
            "width": 7, "color": "#0000ff", "location": "inside",
            "mode": "normal", "opacity": 90, "preserveTransparency": false
        }),
    )
    .unwrap();
    assert!(app.run(COMMAND, json!({"width": 3, "mode": "unknown"})).is_err());
    let id = open(&mut app);
    let f = fields(&app, id);
    assert_eq!(f.number("width"), Some(7.0));
    assert_eq!(f.color("color"), Some([1.0, 0.0, 0.0]));
    assert_eq!(app.session.tools.foreground, [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(f.text("location"), Some("outside"));
    assert_eq!(f.text("mode"), Some("multiply"));
    assert_eq!(f.number("opacity"), Some(40.0));
    assert_eq!(f.bool("preserveTransparency"), Some(true));
}

#[test]
fn a_fractional_width_reopens_at_the_stroked_whole_pixels() {
    let mut app = app();
    app.run(COMMAND, json!({"width": 3.1})).unwrap();
    app.run(COMMAND, json!({"color": "#00ff00"})).unwrap();
    let id = open(&mut app);
    assert_eq!(fields(&app, id).number("width"), Some(4.0));
}
