//! #31938: a Shear curve that a script sends is refused when it is broken, and runs as given when it is not.

use photocraft_doc::LayerContent;
use serde_json::{Value, json};

use crate::Session;

const SHEAR: &str = "filter.distort.shear";

/// A 256 px square whose columns all differ.
fn session() -> Session {
    columns(256, 256)
}

fn columns(width: i32, height: i32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": width, "height": height, "depth": 16})).unwrap();
    s.edit("columns", |doc, _| {
        let surface = doc.background_mut().unwrap().surface_mut().unwrap();
        for x in 0..width {
            surface.fill_rect(photocraft_geom::Rect::new(x, 0, x + 1, height), &[x as f32 / (width - 1) as f32, 0.0, 0.0, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    s
}

/// The column of the original that the pixel at `(x, y)` shows.
fn column(s: &Session, x: i32, y: i32) -> f32 {
    s.active().unwrap().doc.background().unwrap().surface().unwrap().rgba(x, y)[0] * 255.0
}

#[test]
fn a_broken_curve_is_refused_and_changes_nothing() {
    let mut s = session();
    let states = s.active().unwrap().history.past_len();
    let broken = [
        json!([]),
        json!("abc"),
        json!(3),
        json!({}),
        json!([[0, 0.2], [1]]),
        json!([[0, 0.2], [1, "0.2"]]),
        json!([[0, 0.2, 3]]),
        json!([[0, 1e300]]),
        json!([null]),
    ];
    for points in broken {
        let error = s.execute(SHEAR, json!({"points": points})).expect_err(&points.to_string()).to_string();
        assert!(error.contains("points"), "{points}: {error}");
        assert_eq!((s.active().unwrap().history.past_len(), column(&s, 90, 40).round()), (states, 90.0), "{points}");
    }
}

#[test]
fn offsets_past_the_grid_count_as_they_are() {
    // 10000 half widths are 5000 whole ones, which change nothing.
    for (offset, moved) in [(1.5625, 200.0), (-1.5625, -200.0), (10000.0, 0.0)] {
        let mut s = session();
        s.execute(SHEAR, json!({"points": [[0, offset], [1, offset]]})).unwrap();
        for x in [0, 77, 255] {
            assert!((column(&s, x, 100) - (x as f32 - moved).rem_euclid(256.0)).abs() < 0.02, "offset {offset}, column {x}: {}", column(&s, x, 100));
        }
    }
    for points in [json!([[0, 1e30], [0.5, -1e30], [1, 1e30]]), json!([[1, 0.5], [0, -0.5], [0.5, 0]])] {
        for undefined in ["wrap", "repeat"] {
            let mut s = session();
            s.execute(SHEAR, json!({"points": points, "undefinedAreas": undefined})).unwrap();
            assert!((0..256).all(|y| column(&s, 128, y).is_finite()), "{points}");
        }
    }
}

/// From the middle down this picture moves by 5000 widths, more than 8 million pixels.
#[test]
fn whole_widths_change_nothing_in_a_part_of_the_curve_either() {
    let mut s = columns(1678, 1678);
    s.execute(SHEAR, json!({"points": [[0, 0], [0.5, 10000]]})).unwrap();
    for x in [0, 2, 839, 1677] {
        let shown = column(&s, x, 1400) / 255.0 * 1677.0;
        assert!((shown - x as f32).abs() < 0.1, "column {x} shows {shown}");
    }
}

#[test]
fn a_single_point_or_no_points_move_nothing_by_themselves() {
    let mut s = session();
    s.execute(SHEAR, json!({"points": [[0.5, 0.5]]})).unwrap();
    assert!([0, 128, 255].iter().all(|y| (column(&s, 90, *y) - 90.0).abs() < 0.01));
    for params in [json!({"amount": 50}), json!({"amount": 50, "points": Value::Null})] {
        let mut s = session();
        s.execute(SHEAR, params.clone()).unwrap();
        assert!((column(&s, 90, 128) - 90.0).abs() > 30.0, "{params}: the amount bends the image");
    }
}

/// Without a valid pair the amount bends the image; one that is left moves all of it, and an offset ends at the grid.
#[test]
fn a_smart_filter_saved_with_a_broken_curve_renders_as_before() {
    for (saved, same) in [
        (json!({"amount": 50, "points": ["abc"]}), json!({"amount": 50})),
        (json!({"points": [[0, 0.5], "abc"]}), json!({"points": [[0, 0.5], [1, 0.5]]})),
        (json!({"points": [[0, 3], [1, 0.2], [2]]}), json!({"points": [[0, 1], [1, 0.2]]})),
        (json!({"points": [[0, 1e300], [1, 1e300]]}), json!({"points": [[0, 1], [1, 1]]})),
    ] {
        let mut s = session();
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        s.execute(SHEAR, same).unwrap();
        let id = s.active().unwrap().active_layer.unwrap();
        s.edit("an old file", |doc, _| {
            let LayerContent::Smart(smart) = &mut doc.layer_mut(id).unwrap().content else { panic!("a smart object") };
            smart.smart_filters[0].params = saved.clone();
            Ok(())
        })
        .unwrap();
        let before = photocraft_compose::flatten(&s.active().unwrap().doc).into_px();
        for visible in [false, true] {
            s.execute("layer.smartFilter.setVisible", json!({"index": 0, "visible": visible})).unwrap();
        }
        assert!(photocraft_compose::flatten(&s.active().unwrap().doc).into_px() == before, "{saved}");
    }
}
