//! Apply Image script references the reference application accepts or refuses differently from
//! a plain lookup (#14506): a mask of another size is ignored, an unknown source layer is a step
//! that changes nothing, "RGB" or a colour channel of a Grayscale source reads its Gray, and
//! Transparency of Merged with a Background is refused. Calculations keeps its old rules.

use crate::Session;
use serde_json::{Value, json};

const OTHER: u64 = 0;
const GRAY: u64 = 1;
const SOURCE: u64 = 2;
const CLEAR: u64 = 3;

/// The issue's documents, smaller: "other" (another size, black), "gray" (Grayscale), "source"
/// (Background 128/128/128 plus layer "S1"), "clear" (no Background), and the active "target".
fn fixture() -> Session {
    let mut s = crate::session();
    let gray = |v: f64| json!([v, v, v]);
    s.execute("file.new", json!({"name": "other", "width": 30, "height": 20, "background": "black"})).unwrap();
    s.execute("file.new", json!({"name": "gray", "width": 40, "height": 30, "mode": "gray", "background": "backgroundColor", "backgroundColor": gray(0.4)}))
        .unwrap();
    s.execute("file.new", json!({"name": "source", "width": 40, "height": 30, "background": "backgroundColor", "backgroundColor": gray(128.0 / 255.0)}))
        .unwrap();
    s.execute("layer.new.layer", json!({"name": "S1"})).unwrap();
    s.execute("file.new", json!({"name": "clear", "width": 40, "height": 30, "background": "transparent"})).unwrap();
    s.execute("file.new", json!({"name": "target", "width": 40, "height": 30, "background": "white"})).unwrap();
    assert_eq!(s.active().unwrap().doc.name, "target");
    s
}

fn pixels(s: &Session) -> Vec<f32> {
    let doc = &s.active().unwrap().doc;
    doc.layers[0].surface().unwrap().read_region(doc.bounds())
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn apply(p: Value) -> Vec<f32> {
    let mut s = fixture();
    s.execute("image.applyImage", p).unwrap();
    pixels(&s)
}

#[test]
fn a_mask_of_another_size_is_ignored() {
    let source = json!({"document": SOURCE});
    let plain = apply(json!({"source": source, "blending": "multiply"}));
    let masked = apply(json!({"source": source, "blending": "multiply", "mask": {"document": OTHER, "channel": "composite"}}));
    assert_eq!(masked, plain);
    assert_ne!(plain, pixels(&fixture()), "the source darkens the white target");

    // Calculations keeps refusing it.
    let mut s = fixture();
    let e = s.execute("image.calculations", json!({"mask": {"document": OTHER, "channel": "composite"}})).unwrap_err().to_string();
    assert!(e.contains("must match the target size"), "{e}");
}

#[test]
fn an_unknown_source_layer_is_one_step_that_changes_nothing() {
    for layer in [json!("Nope"), json!({"name": "Nope"})] {
        let mut s = fixture();
        let before = (steps(&s), pixels(&s));
        s.execute("image.applyImage", json!({"source": {"document": SOURCE, "layer": layer}})).unwrap();
        assert_eq!(steps(&s), before.0 + 1, "{layer}");
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Apply Image"));
        assert_eq!(pixels(&s), before.1, "{layer}");
    }

    // The rest of the source is still checked: another size and an unknown channel are refused.
    let mut s = fixture();
    let before = steps(&s);
    assert!(s.execute("image.applyImage", json!({"source": {"document": OTHER, "layer": "Nope"}})).is_err());
    assert!(s.execute("image.applyImage", json!({"source": {"document": SOURCE, "layer": "Nope", "channel": "nope"}})).is_err());
    assert!(s.execute("image.applyImage", json!({"source": {"document": SOURCE, "layer": "Nope", "channel": 5}})).is_err());
    assert!(s.execute("image.applyImage", json!({"source": {"document": SOURCE, "layer": "Nope", "channel": "quickMask"}})).is_err());
    assert_eq!(steps(&s), before);

    // Calculations keeps its error (on a Grayscale source, a case nobody reads as the top layer).
    let e = s.execute("image.calculations", json!({"source1": {"document": GRAY, "layer": "Nope"}})).unwrap_err().to_string();
    assert!(e.contains("Nope"), "{e}");
}

#[test]
fn rgb_names_on_a_grayscale_source_read_its_gray() {
    let gray = apply(json!({"source": {"document": GRAY, "channel": "Gray"}}));
    assert_ne!(gray, pixels(&fixture()), "the gray source darkens the white target");
    for channel in [json!("composite"), json!("RGB"), json!("red"), json!("Blue"), json!({"color": "green"})] {
        assert_eq!(apply(json!({"source": {"document": GRAY, "channel": channel}})), gray, "{channel}");
    }

    // Other names stay unknown, and Calculations keeps refusing the colour names.
    let mut s = fixture();
    let e = s.execute("image.applyImage", json!({"source": {"document": GRAY, "channel": "cyan"}})).unwrap_err().to_string();
    assert!(e.contains("unknown `channel`"), "{e}");
    let e = s.execute("image.calculations", json!({"source1": {"document": GRAY, "channel": "red"}})).unwrap_err().to_string();
    assert!(e.contains("unknown `channel`"), "{e}");
}

#[test]
fn merged_transparency_with_a_background_is_refused() {
    let mut s = fixture();
    let before = (steps(&s), pixels(&s));
    let e = s.execute("image.applyImage", json!({"source": {"document": SOURCE, "layer": "merged", "channel": "transparency"}})).unwrap_err().to_string();
    assert!(e.contains("a required channel reference was not provided"), "{e}");
    assert_eq!((steps(&s), pixels(&s)), before);

    // Not measured, kept: without a Background it still applies, and Calculations still reads it.
    s.execute("image.applyImage", json!({"source": {"document": CLEAR, "layer": "merged", "channel": "transparency"}})).unwrap();
    assert_eq!(steps(&s), before.0 + 1);
    s.execute("image.calculations", json!({"source1": {"document": SOURCE, "layer": "merged", "channel": "transparency"}})).unwrap();
}

#[test]
fn a_source_of_another_size_is_still_refused() {
    let mut s = fixture();
    let e = s.execute("image.applyImage", json!({"source": {"document": OTHER}})).unwrap_err().to_string();
    assert!(e.contains("must match the target size"), "{e}");
}

#[test]
fn a_merged_transparency_mask_with_a_background_keeps_working() {
    // The refusal is for the source only: a mask keeps today's behaviour, where the solid merged
    // alpha of a document with a Background masks nothing.
    let source = json!({"document": GRAY});
    let plain = apply(json!({"source": source, "blending": "multiply"}));
    let mut s = fixture();
    let before = steps(&s);
    s.execute(
        "image.applyImage",
        json!({"source": source, "blending": "multiply", "mask": {"document": SOURCE, "layer": "merged", "channel": "transparency"}}),
    )
    .unwrap();
    assert_eq!(steps(&s), before + 1);
    assert_eq!(pixels(&s), plain);
}

#[test]
fn an_unknown_source_layer_still_checks_the_mask() {
    let mut s = fixture();
    let before = (steps(&s), pixels(&s));
    let e = s
        .execute("image.applyImage", json!({"source": {"document": SOURCE, "layer": "Nope"}, "mask": {"document": SOURCE, "channel": "nope"}}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("unknown `channel`"), "{e}");
    assert_eq!((steps(&s), pixels(&s)), before);

    // A valid mask keeps the step that changes nothing.
    s.execute("image.applyImage", json!({"source": {"document": SOURCE, "layer": "Nope"}, "mask": {"document": SOURCE, "channel": "composite"}})).unwrap();
    assert_eq!((steps(&s), pixels(&s)), (before.0 + 1, before.1));
}

#[test]
fn rgb_names_for_a_grayscale_mask_stay_unknown() {
    // The Gray fallback is the source's: a mask is not measured and keeps today's error.
    let mut s = fixture();
    let before = (steps(&s), pixels(&s));
    for channel in [json!("RGB"), json!("red"), json!({"color": "green"})] {
        let e = s.execute("image.applyImage", json!({"source": {"document": SOURCE}, "mask": {"document": GRAY, "channel": channel}})).unwrap_err().to_string();
        assert!(e.contains("unknown `channel`"), "{channel}: {e}");
    }
    assert_eq!((steps(&s), pixels(&s)), before);
    // Its own name still masks.
    s.execute("image.applyImage", json!({"source": {"document": SOURCE}, "mask": {"document": GRAY, "channel": "Gray"}})).unwrap();
}
