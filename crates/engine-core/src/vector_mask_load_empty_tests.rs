//! #31394: a vector mask without a path loads as the whole canvas, both when it reveals all and
//! when it hides all, as measured in the reference application. A mask with a path, and an empty
//! one combined with a selection or read by Calculations, keep their values.

use serde_json::{Value, json};

use crate::Session;

/// An 80 x 60 document with a layer that has the vector mask `command` makes.
fn session(command: &str, p: Value) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 60})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute(command, p).unwrap();
    s
}

fn load(s: &mut Session, operation: &str, invert: bool) {
    s.execute("select.loadSelection", json!({"channel": "vectorMask", "operation": operation, "invert": invert})).unwrap();
}

fn select_left_half(s: &mut Session) {
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 40, "height": 60, "mode": "replace"})).unwrap();
}

/// How much is selected in the left and in the right half.
fn halves(s: &Session) -> [f32; 2] {
    let selection = s.active().unwrap().doc.selection.as_ref();
    [(20, 30), (60, 30)].map(|(x, y)| selection.map_or(0.0, |m| m.sample_channel(x, y, 0)))
}

fn assert_all_selected(s: &Session, what: &str) {
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.selection.as_ref().map(|m| m.content_bounds()), Some(doc.bounds()), "{what}");
    assert_eq!(halves(s), [1.0, 1.0], "{what}");
}

#[test]
fn an_empty_vector_mask_selects_the_whole_canvas() {
    for command in ["layer.vectorMask.hideAll", "layer.vectorMask.revealAll"] {
        // With nothing selected every operation makes a new selection.
        for operation in ["new", "add", "subtract", "intersect"] {
            let mut s = session(command, json!({}));
            load(&mut s, operation, false);
            assert_all_selected(&s, &format!("{command}, {operation}, nothing selected"));
        }
        let mut s = session(command, json!({}));
        select_left_half(&mut s);
        load(&mut s, "new", false);
        assert_all_selected(&s, &format!("{command} replaces the selection"));
    }
}

/// These are not measured, so they stay as they were: the mask counts with the values it hides with.
#[test]
fn an_empty_hide_all_mask_combined_or_inverted_keeps_its_values() {
    for (operation, expected) in [("add", [1.0, 0.0]), ("subtract", [1.0, 0.0]), ("intersect", [0.0, 0.0])] {
        let mut s = session("layer.vectorMask.hideAll", json!({}));
        select_left_half(&mut s);
        load(&mut s, operation, false);
        assert_eq!(halves(&s), expected, "{operation}");
    }
    let mut s = session("layer.vectorMask.hideAll", json!({}));
    load(&mut s, "new", true);
    assert_eq!(halves(&s), [1.0, 1.0], "inverted");
}

#[test]
fn a_vector_mask_with_a_path_selects_its_shape() {
    for (inverted, expected) in [(false, [1.0, 0.0]), (true, [0.0, 1.0])] {
        let mut s = session("layer.vectorMask.revealAll", json!({}));
        let layer = s.active().unwrap().active_layer.unwrap();
        s.edit("Mask", |doc, _| {
            let mask = doc.layer_mut(layer).unwrap().vector_mask.as_mut().unwrap();
            mask.path = photocraft_doc::Path::new(vec![photocraft_doc::Subpath::polygon(&[(0.0, 0.0), (40.0, 0.0), (40.0, 60.0), (0.0, 60.0)])]);
            mask.path.inverted = inverted;
            Ok(())
        })
        .unwrap();
        load(&mut s, "new", false);
        assert_eq!(halves(&s), expected, "inverted {inverted}");
    }
}

#[test]
fn calculations_and_apply_image_read_an_empty_hide_all_mask_as_black() {
    let mut s = session("layer.vectorMask.hideAll", json!({}));
    let layer = s.active().unwrap().active_layer.unwrap().0;
    let source = json!({"channel": "vectorMask", "layer": layer});
    s.execute("image.calculations", json!({"source1": source, "source2": source, "blending": "normal", "result": "newChannel"})).unwrap();
    let last = |s: &Session| s.active().unwrap().doc.channels.last().expect("a new channel").surface.sample_channel(20, 30, 0);
    assert_eq!(last(&s), 0.0, "Calculations");

    let white = s.execute("channel.new", json!({"fill": "white", "indicates": "selected"})).unwrap()["channel"].clone();
    assert_eq!(last(&s), 1.0);
    s.execute("image.applyImage", json!({"source": source, "blending": "normal", "target": {"channel": white}})).unwrap();
    assert_eq!(last(&s), 0.0, "Apply Image");
}
