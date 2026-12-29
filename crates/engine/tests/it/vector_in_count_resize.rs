//! Tests that run vector commands, moved from the engine-core `count_resize` tests: 4 test(s).

use serde_json::{Value, json};

use photocraft_engine::Session;
use photocraft_geom::Rect;

const POINT: [f64; 2] = [99.3, 99.7];

fn doc() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 600, "height": 400})).unwrap();
    s.execute("count.add", json!({"x": POINT[0], "y": POINT[1]})).unwrap();
    s.execute("notes.add", json!({"x": 100, "y": 100})).unwrap();
    s
}

fn count_point(s: &Session) -> [f64; 2] {
    s.active().unwrap().doc.measurement.count_groups[0].points[0]
}

fn note(s: &Session) -> [f64; 2] {
    s.active().unwrap().doc.notes[0].position
}

/// Where the note at [100, 100] lands when the 600 by 400 canvas turns 30 degrees: the new canvas is the
/// unrounded bounding box of the turned canvas (#14471), and the note keeps its place in the image.
fn turned_30() -> [f64; 2] {
    let (sin, cos) = 30f64.to_radians().sin_cos();
    let (dx, dy) = (100.0 - 300.0, 100.0 - 200.0);
    let (w, h) = (600.0 * cos + 400.0 * sin, 600.0 * sin + 400.0 * cos);
    [w / 2.0 + dx * cos - dy * sin, h / 2.0 + dx * sin + dy * cos]
}

#[test]
fn count_points_keep_their_coordinates() {
    // The note at [100, 100] on the 600×400 canvas, where each command moves it.
    let steps: [(&str, Value, [f64; 2]); 10] = [
        ("image.imageSize", json!({"width": 300, "height": 200}), [50.0, 50.0]),
        ("image.canvasSize", json!({"width": 400, "height": 300, "anchor": "center"}), [0.0, 50.0]),
        ("image.imageRotation.90cw", json!({}), [300.0, 100.0]),
        ("image.imageRotation.90ccw", json!({}), [100.0, 500.0]),
        ("image.imageRotation.180", json!({}), [500.0, 300.0]),
        ("image.imageRotation.flipCanvasHorizontal", json!({}), [500.0, 100.0]),
        ("image.imageRotation.flipCanvasVertical", json!({}), [100.0, 300.0]),
        ("image.rotation.arbitrary", json!({"angle": 30}), turned_30()),
        // #33353: Crop, also resampled to a target size.
        ("image.crop", json!({"x": 50, "y": 50, "width": 300, "height": 200}), [50.0, 50.0]),
        ("image.crop", json!({"x": 50, "y": 50, "width": 300, "height": 200, "targetWidth": 150, "targetHeight": 100}), [25.0, 25.0]),
    ];
    for (cmd, p, moved) in steps {
        let mut s = doc();
        let before = note(&s);
        s.execute(cmd, p).unwrap();
        assert_eq!(count_point(&s), POINT, "{cmd}");
        let n = note(&s);
        assert!((n[0] - moved[0]).abs() < 1e-6 && (n[1] - moved[1]).abs() < 1e-6, "{cmd}: note at {n:?}, expected {moved:?}");
        s.undo();
        assert_eq!((count_point(&s), note(&s)), (POINT, before), "{cmd}: undo");
    }
}

#[test]
fn all_three_in_a_row_leave_the_point_where_it_was() {
    let mut s = doc();
    s.execute("image.imageSize", json!({"width": 300, "height": 200})).unwrap();
    s.execute("image.canvasSize", json!({"width": 400, "height": 300, "anchor": "center"})).unwrap();
    s.execute("image.imageRotation.90cw", json!({})).unwrap();
    assert_eq!(count_point(&s), POINT);
}

/// #33353: a turned Crop frame, Trim and Reveal All move the note, not the count point.
#[test]
fn turned_crop_trim_and_reveal_all_keep_count_points() {
    let steps = [
        ("image.crop", json!({"x": 150, "y": 100, "width": 300, "height": 200, "angle": 10}), 50),
        ("image.trim", json!({}), 50),
        ("image.revealAll", json!({}), -50),
    ];
    for (cmd, p, left) in steps {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 600, "height": 400, "background": "transparent"})).unwrap();
        s.execute("count.add", json!({"x": POINT[0], "y": POINT[1]})).unwrap();
        s.execute("notes.add", json!({"x": 100, "y": 100})).unwrap();
        s.edit("Paint", |doc, _| {
            doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(left, 50, 300, 300), &[0.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
        let before = note(&s);
        s.execute(cmd, p).unwrap();
        assert_ne!(note(&s), before, "{cmd}: the note follows the image");
        assert_eq!(count_point(&s), POINT, "{cmd}");
        s.undo();
        assert_eq!((count_point(&s), note(&s)), (POINT, before), "{cmd}: one undo");
    }
}

/// Straighten is a turn and a crop, and both keep the count points (#11762, #33353).
#[test]
fn ruler_straighten_with_crop_keeps_count_points() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 600, "height": 400})).unwrap();
    s.execute("count.add", json!({"x": 250, "y": 150})).unwrap();
    s.execute("notes.add", json!({"x": 250, "y": 150})).unwrap();
    // Straighten Layer is off for the Background (#12033).
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("image.analysis.rulerTool", json!({"start": [0, 0], "end": [100, 10]})).unwrap();
    s.execute("image.analysis.straightenLayer", json!({"crop": true})).unwrap();
    assert_eq!(count_point(&s), [250.0, 150.0]);
    assert_ne!(note(&s), [250.0, 150.0], "the note follows the image");
}
