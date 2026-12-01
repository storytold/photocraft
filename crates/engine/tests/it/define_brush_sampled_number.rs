//! #18228 (Edit › Define Brush Preset runs the brush command of `photocraft-engine-paint`, so this runs here): Define Brush Preset's "Sampled Brush N" default counts the defaults stored in this session. Deleting or
//! renaming presets does not lower N, and a preset with such a name from elsewhere (a typed name, an imported set) does
//! not raise it. A call that stores nothing leaves N as it is.

use serde_json::{Value, json};

use photocraft_engine::Session;

const DEFINE: &str = "edit.defineBrushPreset";

/// Opens a new white document with a black rectangle on a layer, ready for Define Brush Preset.
fn new_document(s: &mut Session) {
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "#ffffff"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("BrushSrc", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(5, 5, 20, 15), &[0.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
}

/// Defines a brush with `params` and returns the name it was stored under.
fn define(s: &mut Session, params: Value) -> String {
    s.execute(DEFINE, params).unwrap();
    s.tools.current_preset.clone().expect("the new preset is the current brush")
}

fn session() -> Session {
    let mut s = Session::new();
    new_document(&mut s);
    s
}

#[test]
fn each_stored_default_raises_the_number() {
    let mut s = session();
    let mut names = vec![define(&mut s, json!({}))];
    for _ in 0..2 {
        new_document(&mut s);
        names.push(define(&mut s, json!({})));
    }
    assert_eq!(names, ["Sampled Brush 1", "Sampled Brush 2", "Sampled Brush 3"]);
}

#[test]
fn deleting_or_renaming_the_presets_does_not_lower_it() {
    let mut s = session();
    let names: Vec<String> = (0..3).map(|_| define(&mut s, json!({}))).collect();
    for name in &names {
        s.execute("brush.presets.delete", json!({"name": name})).unwrap();
    }
    assert_eq!(define(&mut s, json!({})), "Sampled Brush 4", "after deleting presets 1-3");

    let mut s = session();
    let first = define(&mut s, json!({}));
    s.execute("brush.presets.rename", json!({"name": first, "newName": "Renamed"})).unwrap();
    assert_eq!(define(&mut s, json!({})), "Sampled Brush 2", "after renaming preset 1");
}

/// A preset named "Sampled Brush …" that the default did not make, such as a typed name, does not count.
#[test]
fn a_typed_sampled_brush_name_does_not_move_it() {
    let mut s = session();
    assert_eq!(define(&mut s, json!({"name": "Sampled Brush 7"})), "Sampled Brush 7");
    assert_eq!(define(&mut s, json!({"name": "Sampled Brush 1"})), "Sampled Brush 1");
    assert_eq!(define(&mut s, json!({})), "Sampled Brush 1", "the first default");
}

/// A call that stores no preset leaves the number as it is.
#[test]
fn a_refused_call_does_not_raise_it() {
    let mut s = Session::new();
    assert!(s.execute(DEFINE, json!({})).is_err(), "no document");
    new_document(&mut s);
    assert_eq!(define(&mut s, json!({})), "Sampled Brush 1");
}
