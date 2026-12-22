//! A first-line indent moves the first line of each point-type paragraph, as on paragraph type
//! (#11111).

use photocraft_engine::Session;
use serde_json::{Value, json};

fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 600, "height": 900, "resolution": 72, "background": "white"})).unwrap();
    s
}

fn create(s: &mut Session, params: Value) -> u64 {
    s.execute("type.create", params).unwrap()["layer"].as_u64().unwrap()
}

/// The start point of the caret before character `index`.
fn caret(s: &mut Session, id: u64, index: usize) -> (f64, f64) {
    let c = s.execute("type.caret", json!({"layer": id, "index": index})).unwrap();
    (c["segment"][0][0].as_f64().unwrap(), c["segment"][0][1].as_f64().unwrap())
}

fn indent(s: &mut Session, id: u64, pt: f64) {
    s.execute("type.setStyle", json!({"layer": id, "firstLineIndent": pt})).unwrap();
}

#[test]
fn point_type_first_line_indent_moves_each_paragraph_start_like_paragraph_type() {
    let mut s = session();
    let text = "Ab cd\nEf gh";
    let point = create(&mut s, json!({"x": 100, "y": 200, "text": text, "size": 24}));
    let boxed = create(&mut s, json!({"box": [100, 400, 400, 200], "text": text, "size": 24}));
    let before = [caret(&mut s, point, 0), caret(&mut s, point, 6), caret(&mut s, point, 2)];
    let box_before = caret(&mut s, boxed, 0);
    indent(&mut s, point, 36.0);
    indent(&mut s, boxed, 36.0);
    let after = [caret(&mut s, point, 0), caret(&mut s, point, 6), caret(&mut s, point, 2)];
    let box_shift = caret(&mut s, boxed, 0).0 - box_before.0;

    assert!(box_shift > 30.0, "paragraph type moves by the indent: {box_shift}");
    for (i, (b, a)) in before.iter().zip(&after).enumerate() {
        assert!((a.0 - b.0 - box_shift).abs() < 0.5, "caret {i} moves as on paragraph type: {b:?} -> {a:?}, box {box_shift}");
        assert!((a.1 - b.1).abs() < 0.01, "caret {i} keeps its baseline: {b:?} -> {a:?}");
    }
}

#[test]
fn vertical_point_type_first_line_indent_moves_the_column_start_down() {
    let mut s = session();
    let id = create(&mut s, json!({"x": 450, "y": 50, "text": "山田太郎\n鈴木一郎", "size": 36, "orientation": "vertical"}));
    let before = [caret(&mut s, id, 0), caret(&mut s, id, 5)];
    indent(&mut s, id, 108.0);
    let after = [caret(&mut s, id, 0), caret(&mut s, id, 5)];

    for (b, a) in before.iter().zip(&after) {
        assert!((a.1 - b.1 - 108.0).abs() < 0.5, "the column starts 108 px lower at 72 ppi: {b:?} -> {a:?}");
        assert!((a.0 - b.0).abs() < 0.01, "the column stays in place: {b:?} -> {a:?}");
    }
}

#[test]
fn end_aligned_point_type_keeps_its_end_at_the_anchor_with_a_first_line_indent() {
    let mut s = session();
    let id = create(&mut s, json!({"x": 500, "y": 200, "text": "Ab cd", "size": 24, "align": "right"}));
    let before = caret(&mut s, id, 5);
    indent(&mut s, id, 36.0);
    let after = caret(&mut s, id, 5);

    assert!((after.0 - before.0).abs() < 0.01, "the line end stays at the anchor: {before:?} -> {after:?}");
}

#[test]
fn right_to_left_point_type_first_line_indent_moves_like_paragraph_type_for_each_alignment() {
    let text = "שלום עולם";
    for align in ["left", "center", "right"] {
        let mut s = session();
        let point = create(&mut s, json!({"x": 300, "y": 200, "text": text, "size": 24, "align": align}));
        let boxed = create(&mut s, json!({"box": [100, 400, 400, 200], "text": text, "size": 24, "align": align}));
        let (p0, b0) = (caret(&mut s, point, 0), caret(&mut s, boxed, 0));
        indent(&mut s, point, 36.0);
        indent(&mut s, boxed, 36.0);
        let (p1, b1) = (caret(&mut s, point, 0), caret(&mut s, boxed, 0));
        let (point_shift, box_shift) = (p1.0 - p0.0, b1.0 - b0.0);

        assert!((point_shift - box_shift).abs() < 0.5, "{align}: point type moves {point_shift} px, paragraph type {box_shift} px");
        assert!((p1.1 - p0.1).abs() < 0.01, "{align}: the baseline stays: {p0:?} -> {p1:?}");
    }
}
