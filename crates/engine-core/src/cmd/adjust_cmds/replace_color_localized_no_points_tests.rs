//! Image > Adjustments > Replace Color with Localized Color Clusters ticked and no clicked
//! sample points applies the replacement using `color` (default: foreground) instead of
//! failing (#26047), while malformed `points` still return an error.

use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

const REPLACE_COLOR: &str = "image.adjustments.replaceColor";

/// A 16x12 RGB document with four colour quadrants: red (top-left), green (top-right),
/// blue (bottom-left), yellow (bottom-right).
fn color_grid() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 12, "mode": "rgb", "depth": 8})).unwrap();
    s.edit("paint grid", |doc, _| {
        let surf = doc.layers[0].surface_mut().unwrap();
        surf.fill_rect(Rect::new(0, 0, 8, 6), &[1.0, 0.0, 0.0, 1.0]);
        surf.fill_rect(Rect::new(8, 0, 16, 6), &[0.0, 1.0, 0.0, 1.0]);
        surf.fill_rect(Rect::new(0, 6, 8, 12), &[0.0, 0.0, 1.0, 1.0]);
        surf.fill_rect(Rect::new(8, 6, 16, 12), &[1.0, 1.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

fn pixel(s: &Session, x: i32, y: i32) -> Vec<f32> {
    s.active().unwrap().doc.layers[0].surface().unwrap().pixel(x, y)
}

#[test]
fn localized_without_points_uses_foreground_and_records_history() {
    let mut s = color_grid();
    s.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    let (green, blue, yellow) = (pixel(&s, 12, 3), pixel(&s, 4, 9), pixel(&s, 12, 9));
    let before = s.active().unwrap().history.past_len();

    s.execute(REPLACE_COLOR, json!({"localized": true, "fuzziness": 40, "lightness": -100})).unwrap();

    let st = s.active().unwrap();
    assert_eq!(st.history.past_len(), before + 1, "one Replace Color history state");
    assert_eq!(st.history.undo_label(), Some("Replace Color"));
    let red_after = pixel(&s, 4, 3);
    assert!(red_after[0] < 0.05 && red_after[1] < 0.05 && red_after[2] < 0.05, "red cell darkened to black: {red_after:?}");
    assert_eq!(pixel(&s, 12, 3), green, "green cell stays");
    assert_eq!(pixel(&s, 4, 9), blue, "blue cell stays");
    assert_eq!(pixel(&s, 12, 9), yellow, "yellow cell stays");
}

#[test]
fn localized_without_points_or_empty_points_uses_explicit_color() {
    let mut s = color_grid();
    s.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    let red = pixel(&s, 4, 3);

    for params in [
        json!({"localized": true, "color": "#00ff00", "fuzziness": 40, "lightness": -100}),
        json!({"localized": true, "color": "#00ff00", "points": [], "fuzziness": 40, "lightness": -100}),
    ] {
        s.execute(REPLACE_COLOR, params).unwrap();
        let green_after = pixel(&s, 12, 3);
        assert!(green_after[0] < 0.05 && green_after[1] < 0.05 && green_after[2] < 0.05, "green darkened: {green_after:?}");
        assert_eq!(pixel(&s, 4, 3), red, "red cell stays");
        s.execute("edit.undo", json!({})).unwrap();
    }
}

#[test]
fn localized_with_malformed_points_still_errors_without_history() {
    let mut s = color_grid();
    s.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    let before = s.active().unwrap().history.past_len();
    let red = pixel(&s, 4, 3);

    for bad_points in [json!([[1]]), json!("bad"), json!([[1, "x"]]), json!(null)] {
        assert!(
            s.execute(REPLACE_COLOR, json!({"localized": true, "points": bad_points, "lightness": -100})).is_err(),
            "malformed points {bad_points} must fail"
        );
    }

    assert_eq!(s.active().unwrap().history.past_len(), before, "no history state added on error");
    assert_eq!(pixel(&s, 4, 3), red, "pixels unchanged on error");
}
