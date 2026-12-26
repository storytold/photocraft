//! #31043: a pixel layer remembers whether its name was typed or made for it, as the block `lnsr` of a PSD says.

use photocraft_doc::{Document, Layer, LayerId};
use serde_json::{Value, json};

use crate::Session;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    s
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn active(s: &Session) -> LayerId {
    s.active().unwrap().active_layer.unwrap()
}

/// The `lnsr` of a layer. A pixel layer that counts as named automatically has `layr`.
fn source(layer: &Layer) -> Option<&[u8]> {
    layer.psd_blocks.iter().find(|(key, _)| key == b"lnsr").map(|(_, value)| value.as_slice())
}

fn automatic(s: &Session, id: LayerId) -> bool {
    match source(doc(s).layer(id).unwrap()) {
        Some(value) => value == b"layr",
        None => false,
    }
}

/// Runs a command that makes a layer: its name, and whether it counts as named automatically.
fn made(s: &mut Session, id: &str, params: Value) -> (String, bool) {
    s.execute(id, params).unwrap();
    let layer = active(s);
    (doc(s).layer(layer).unwrap().name.clone(), automatic(s, layer))
}

#[test]
fn a_new_layer_is_marked_unless_its_name_was_typed() {
    let mut s = session();
    assert_eq!(made(&mut s, "layer.new.layer", json!({})), ("Layer 1".into(), true));
    // The dialog sends the name in its field.
    assert_eq!(made(&mut s, "layer.new.layer", json!({"name": "Layer 2"})), ("Layer 2".into(), true));
    assert_eq!(made(&mut s, "layer.new.layer", json!({"name": "Sky"})), ("Sky".into(), false));

    s.execute("select.rect", json!({"x": 5, "y": 5, "width": 10, "height": 10})).unwrap();
    let layer = active(&s);
    s.edit("paint", |doc, _| {
        let surface = doc.layer_mut(layer).unwrap().surface_mut().unwrap();
        surface.fill_rect(photocraft_geom::Rect::new(0, 0, 20, 20), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("edit.copy", json!({})).unwrap();
    for id in ["layer.new.layerViaCopy", "edit.paste"] {
        let (name, marked) = made(&mut s, id, json!({}));
        assert!(name.starts_with("Layer ") && marked, "{id}: {name}");
    }
}

#[test]
fn a_typed_name_takes_the_mark_away_and_undo_brings_it_back() {
    for (id, key) in [("layer.renameLayer", "name"), ("layer.setProps", "name")] {
        let mut s = session();
        s.execute("layer.new.layer", json!({})).unwrap();
        let layer = active(&s);
        s.execute(id, json!({"layer": layer.0, key: "Layer 1"})).unwrap();
        assert!(automatic(&s, layer), "{id}: the same name");
        s.execute(id, json!({"layer": layer.0, key: "Layer 20"})).unwrap();
        assert_eq!(source(doc(&s).layer(layer).unwrap()), None, "{id}: also when it looks automatic");
        s.execute(id, json!({"layer": layer.0, key: "Layer 1"})).unwrap();
        assert!(!automatic(&s, layer), "{id}: the first name again");
        for _ in 0..2 {
            s.execute("edit.undo", json!({})).unwrap();
        }
        assert!(automatic(&s, layer), "{id}: undone");
    }
}

#[test]
fn copies_keep_the_state_of_their_layer() {
    for typed in [false, true] {
        let mut s = session();
        s.execute("layer.new.layer", json!({})).unwrap();
        let layer = active(&s);
        if typed {
            s.execute("layer.renameLayer", json!({"layer": layer.0, "name": "Sky"})).unwrap();
        }
        for id in ["layer.duplicate", "layer.new.layerViaCopy"] {
            s.execute("layer.select", json!({"layer": layer.0})).unwrap();
            let (name, marked) = made(&mut s, id, json!({}));
            assert!(name.contains("copy") && marked != typed, "{id}: {name}");
        }
        assert!(!made(&mut s, "layer.duplicate", json!({"layer": layer.0, "name": "Clouds"})).1, "a copy with a typed name");
    }
}

/// A drag of the selected pixels to another document makes a layer with the name of the first.
#[test]
fn a_copy_of_selected_pixels_keeps_the_state_of_its_layer() {
    for typed in [false, true] {
        let mut s = session();
        s.execute("layer.new.layer", if typed { json!({"name": "Sky"}) } else { json!({}) }).unwrap();
        let layer = active(&s);
        s.edit("paint", |doc, _| {
            doc.layer_mut(layer).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 20, 20), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
        s.execute("select.rect", json!({"x": 5, "y": 5, "width": 10, "height": 10})).unwrap();
        s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
        s.execute("document.activate", json!({"document": 0})).unwrap();
        s.execute("layer.copyToDocument", json!({"document": 1, "selectionOnly": true})).unwrap();
        let copy = s.documents()[1].doc.layers.last().unwrap();
        assert_eq!((copy.name.as_str(), source(copy)), if typed { ("Sky", None) } else { ("Layer 1", Some(b"layr".as_slice())) });
    }
}

#[test]
fn the_state_is_in_both_file_formats() {
    let mut s = session();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Sky"})).unwrap();
    let psd = photocraft_io::export(doc(&s), "x.psd", &photocraft_io::ExportOptions::default()).unwrap().bytes;
    let native = photocraft_format::save_to_bytes(doc(&s), &Default::default()).unwrap();
    for opened in [photocraft_io::import("x.psd", &psd).unwrap().document, photocraft_format::load_from_bytes(&native).unwrap()] {
        let of = |name: &str| opened.layers.iter().find(|l| l.name == name).map(source);
        assert_eq!((of("Layer 1"), of("Sky")), (Some(Some(b"layr".as_slice())), Some(None)));
    }
}

/// Nobody measured the other kinds of layers, so what a file says about them stays.
#[test]
fn a_renamed_type_layer_keeps_what_its_file_said() {
    let mut s = session();
    s.execute("type.create", json!({"text": "Hello", "x": 5, "y": 20})).unwrap();
    let layer = active(&s);
    s.edit("lnsr", |doc, _| {
        doc.layer_mut(layer).unwrap().psd_blocks.push((*b"lnsr", std::sync::Arc::new(b"rend".to_vec())));
        Ok(())
    })
    .unwrap();
    s.execute("layer.renameLayer", json!({"layer": layer.0, "name": "Title"})).unwrap();
    assert_eq!(source(doc(&s).layer(layer).unwrap()), Some(b"rend".as_slice()));
}
