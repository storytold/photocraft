//! #27881: Convert to Shape, Rasterize Type Layer and Convert to Paragraph/Point Text change every
//! selected type layer in one history step, whichever layer is active.

use photocraft_doc::{LayerContent, LayerId, text::TextShape};
use serde_json::{Value, json};

use crate::Session;

/// Two point type layers and a pixel layer.
fn scene() -> (Session, [LayerId; 2], LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
    let id = |r: Value| LayerId(r["layer"].as_u64().unwrap());
    let alpha = id(s.execute("type.create", json!({"x": 20, "y": 60, "text": "Alpha", "size": 24})).unwrap());
    let beta = id(s.execute("type.create", json!({"x": 20, "y": 120, "text": "Beta", "size": 24})).unwrap());
    let pixels = id(s.execute("layer.new.layer", json!({})).unwrap());
    (s, [alpha, beta], pixels)
}

/// Selects `ids`; the last one is active.
fn select(s: &mut Session, ids: &[LayerId]) {
    for (i, id) in ids.iter().enumerate() {
        s.execute("layer.select", json!({"layer": id.0, "mode": if i == 0 { "replace" } else { "add" }})).unwrap();
    }
    assert_eq!(s.active().unwrap().active_layer, ids.last().copied());
}

fn kind(s: &Session, id: LayerId) -> &'static str {
    match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Text(t) => match t.shape {
            TextShape::Point => "point",
            TextShape::Box { .. } => "box",
            _ => "path",
        },
        LayerContent::Shape(_) => "shape",
        LayerContent::Raster(_) => "pixels",
        _ => "other",
    }
}

fn kinds(s: &Session, ids: &[LayerId]) -> Vec<&'static str> {
    ids.iter().map(|id| kind(s, *id)).collect()
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

/// Every convert command with the shape its layers start in and the kind it makes.
const CONVERTS: [(&str, &str, &str, &str); 6] = [
    ("type.convertToShape", "point", "shape", "Convert to Shape"),
    ("type.rasterizeTypeLayer", "point", "pixels", "Rasterize Type"),
    ("type.convertToParagraphText", "point", "box", "Convert to Paragraph Text"),
    ("type.convertToPointText", "box", "point", "Convert to Point Text"),
    ("type.togglePointParagraph", "point", "box", "Convert to Paragraph Text"),
    ("type.togglePointParagraph", "box", "point", "Convert to Point Text"),
];

fn scene_in(start: &str) -> (Session, [LayerId; 2], LayerId) {
    let (mut s, text, pixels) = scene();
    if start == "box" {
        for id in text {
            s.execute("type.convertToParagraphText", json!({"layer": id.0})).unwrap();
        }
    }
    (s, text, pixels)
}

#[test]
fn every_selected_type_layer_converts_in_one_step() {
    for (command, start, result, label) in CONVERTS {
        let (mut s, text, _) = scene_in(start);
        select(&mut s, &text);
        let before = steps(&s);
        s.execute(command, json!({})).unwrap();
        assert_eq!(kinds(&s, &text), [result; 2], "{command}");
        assert_eq!(steps(&s), before + 1, "{command}");
        assert_eq!(s.active().unwrap().history.undo_label(), Some(label), "{command}");
        assert_eq!(s.active().unwrap().selected_layers(), text, "{command}: the selection stays");
        assert!(s.undo());
        assert_eq!(kinds(&s, &text), [start; 2], "{command}: one Undo restores both");
    }
}

#[test]
fn a_selected_pixel_layer_is_left_alone_whichever_layer_is_active() {
    for (command, start, result, _) in CONVERTS {
        for pixels_active in [true, false] {
            let (mut s, [alpha, beta], pixels) = scene_in(start);
            select(&mut s, &if pixels_active { [alpha, pixels] } else { [pixels, alpha] });
            assert!(s.is_enabled(command) && s.is_enabled("type.createWorkPath"), "{command}, pixels active: {pixels_active}");
            s.execute("type.createWorkPath", json!({})).unwrap();
            assert!(s.active().unwrap().doc.work_path.as_ref().is_some_and(|p| !p.subpaths.is_empty()));
            s.execute(command, json!({})).unwrap();
            assert_eq!(kinds(&s, &[alpha, pixels, beta]), [result, "pixels", start], "{command}, pixels active: {pixels_active}");
        }
    }
}

#[test]
fn a_named_layer_converts_alone() {
    for (command, start, result, _) in CONVERTS {
        let (mut s, text, pixels) = scene_in(start);
        select(&mut s, &text);
        s.execute(command, json!({"layer": text[0].0})).unwrap();
        assert_eq!(kinds(&s, &text), [result, start], "{command}");
        let revision = s.active().unwrap().revision;
        assert!(s.execute(command, json!({"layer": pixels.0})).is_err(), "{command}: a pixel layer");
        assert!(s.execute(command, json!({"layer": u64::MAX})).is_err(), "{command}: a missing layer");
        assert_eq!(s.active().unwrap().revision, revision, "{command}: a refused call changes nothing");
    }
}

/// A null `"layer"` is no layer, so it means the selection; and calls sharing a `"coalesce"` key share one step.
#[test]
fn null_layer_means_the_selection_and_coalesced_calls_share_a_step() {
    for (command, start, result, _) in CONVERTS {
        let (mut s, text, pixels) = scene_in(start);
        select(&mut s, &[text[0], text[1], pixels]);
        s.execute(command, json!({"layer": null})).unwrap();
        assert_eq!(kinds(&s, &text), [result; 2], "{command}");
        assert!(s.undo());
        for id in text {
            s.execute(command, json!({"layer": id.0, "coalesce": "k"})).unwrap();
        }
        assert_eq!(kinds(&s, &text), [result; 2], "{command}");
        assert!(s.undo());
        assert_eq!(kinds(&s, &text), [start; 2], "{command}: one Undo for both calls");
    }
}

#[test]
fn create_work_path_takes_exactly_one_type_layer() {
    let (mut s, text, _) = scene();
    select(&mut s, &text);
    assert!(!s.is_enabled("type.createWorkPath"));
    assert!(s.execute("type.createWorkPath", json!({})).is_err());
    assert!(s.active().unwrap().doc.work_path.is_none());
    s.execute("type.createWorkPath", json!({"layer": text[0].0})).unwrap();
    assert!(s.active().unwrap().doc.work_path.is_some(), "a named layer needs no single selection");
}

#[test]
fn a_locked_layer_among_the_selected_ones_converts_none() {
    let (mut s, text, _) = scene();
    s.execute("layer.setProps", json!({"layer": text[0].0, "locks": {"all": true}})).unwrap();
    assert!(s.active().unwrap().doc.effective_locks(text[0]).all);
    select(&mut s, &text);
    let before = steps(&s);
    // #27912: every command that would change the locked layer is greyed, as running it converts none.
    for command in ["type.convertToParagraphText", "type.togglePointParagraph", "type.convertToShape", "type.rasterizeTypeLayer"] {
        assert!(!s.is_enabled(command), "{command}");
        assert!(s.execute(command, json!({})).is_err(), "{command}");
        assert_eq!((kinds(&s, &text), steps(&s)), (vec!["point"; 2], before), "{command}");
    }
}

/// #32899: a layer converted before its first commit takes the name the commit would have given it, in the convert's
/// own step. A name the user gave stays, also one that reads like the provisional one.
#[test]
fn new_text_converted_before_its_first_commit_is_named_after_the_text() {
    for command in ["type.convertToShape", "type.rasterizeTypeLayer", "layer.rasterize.type"] {
        for (renamed, expected) in [(None, "Brand new"), (Some("Logo"), "Logo"), (Some("Layer 1"), "Layer 1")] {
            let (mut s, _, _) = scene();
            let new = json!({"x": 20, "y": 90, "text": "Brand new", "size": 24, "name": "Layer 1", "provisionalName": true, "coalesce": "k"});
            let id = LayerId(s.execute("type.create", new).unwrap()["layer"].as_u64().unwrap());
            if let Some(name) = renamed {
                s.execute("layer.renameLayer", json!({"layer": id.0, "name": name})).unwrap();
            }
            let before = steps(&s);
            s.execute(command, json!({})).unwrap();
            assert_ne!(kind(&s, id), "point", "{command}");
            assert_eq!(s.active().unwrap().doc.layer(id).unwrap().name, expected, "{command}");
            assert_eq!(steps(&s), before + 1, "{command}");
        }
    }
}

/// A later step that fails takes the rasterize back with the layer's provisional name, so the text still typed into it
/// doesn't rename it before the commit.
#[test]
fn a_rasterize_taken_back_leaves_the_new_text_under_its_provisional_name() {
    let (mut s, _, _) = scene();
    let new = json!({"x": 20, "y": 90, "text": "Brand new", "size": 24, "name": "Layer 1", "provisionalName": true, "coalesce": "k"});
    let id = LayerId(s.execute("type.create", new).unwrap()["layer"].as_u64().unwrap());
    let failed: crate::Result<()> = crate::analysis_cmds::compound(&mut s, "Failing", |s| {
        s.execute("layer.rasterize.type", json!({}))?;
        Err(crate::EngineError::Other("a later step fails".into()))
    });
    assert!(failed.is_err());
    s.execute("type.edit", json!({"layer": id.0, "text": "Brand newer", "coalesce": "k"})).unwrap();
    assert_eq!(s.active().unwrap().doc.layer(id).unwrap().name, "Layer 1");
}
