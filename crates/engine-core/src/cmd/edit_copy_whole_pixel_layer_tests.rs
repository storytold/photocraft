//! #29629: Copy without a selection takes a pixel layer whole, so Paste gives a copy of the layer, as in the reference.

use photocraft_doc::{BlendMode, Layer};
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

/// A 100 × 80 document: a white Background and the active pixel layer "Blue", blue in 60,30 to 80,50, at 50 %, Multiply.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 80, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Blue"})).unwrap();
    s.edit("paint", |doc, active| {
        let l = doc.layer_mut(active.unwrap()).unwrap();
        l.surface_mut().unwrap().fill_rect(Rect::new(60, 30, 80, 50), &[0.0, 0.0, 1.0, 1.0]);
        l.opacity = 0.5;
        l.blend = BlendMode::Multiply;
        Ok(())
    })
    .unwrap();
    s
}

fn active(s: &Session) -> &Layer {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap()
}

fn names(s: &Session) -> Vec<&str> {
    s.active().unwrap().doc.layers.iter().map(|l| l.name.as_str()).collect()
}

fn bounds(s: &Session) -> Rect {
    active(s).surface().unwrap().content_bounds()
}

#[test]
fn a_pixel_layer_pastes_as_a_copy_of_the_layer() {
    let mut s = session();
    s.execute("edit.copy", json!({})).unwrap();
    s.execute("edit.paste", json!({})).unwrap();
    assert_eq!(names(&s), ["Background", "Blue", "Blue"]);
    assert_eq!(s.active().unwrap().active_layer, s.active().unwrap().doc.layers.last().map(|l| l.id), "above the active layer");
    assert_eq!((active(&s).opacity, active(&s).blend, bounds(&s)), (0.5, BlendMode::Multiply, Rect::new(60, 30, 80, 50)));
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Duplicate Layer"));

    // In another document it is centred on the selection, as copied pixels are.
    s.execute("file.new", json!({"width": 90, "height": 60, "background": "white"})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 40, "height": 30})).unwrap();
    s.execute("edit.paste", json!({})).unwrap();
    assert_eq!(names(&s), ["Background", "Blue"]);
    assert_eq!((active(&s).opacity, active(&s).blend), (0.5, BlendMode::Multiply));
    assert_eq!(bounds(&s), Rect::new(10, 5, 30, 25));
}

#[test]
fn a_background_pastes_as_a_normal_layer_of_its_name() {
    let mut s = session();
    let background = s.active().unwrap().doc.layers[0].id;
    s.execute("layer.select", json!({"layer": background.0})).unwrap();
    s.execute("edit.copy", json!({})).unwrap();
    s.execute("edit.paste", json!({})).unwrap();
    assert_eq!(names(&s), ["Background", "Background", "Blue"]);
    assert_eq!(active(&s).locks, Default::default());
    let doc = &s.active().unwrap().doc;
    assert!(doc.is_background(background) && s.active().unwrap().active_layer != Some(background));
}

/// Paste Into takes the pixels of a layer copied whole, also of a locked one, which would refuse the mask. The
/// clipboard keeps the layer for the next Paste.
#[test]
fn paste_into_takes_the_pixels() {
    let mut s = session();
    s.execute("layer.setProps", json!({"locks": {"all": true}})).unwrap();
    s.execute("edit.copy", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    let revision = s.clipboard.revision();
    s.execute("edit.pasteSpecial.pasteInto", json!({})).unwrap();
    assert_eq!(s.clipboard.revision(), revision, "the clipboard is not written, so the pixels are not marked as copied anew");
    assert_ne!(active(&s).name, "Blue");
    assert_eq!(active(&s).opacity, 1.0);
    assert!(active(&s).mask.is_some());
    assert_eq!(bounds(&s), Rect::new(10, 10, 30, 30));
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Paste Into"));
    s.execute("edit.paste", json!({})).unwrap();
    assert!(active(&s).name == "Blue" && active(&s).locks.all, "the layer with its lock");
}

/// Paste Outside and a Paste Into of pixels copied with a selection leave the clipboard's revision alone too.
#[test]
fn paste_outside_and_plain_pixels_keep_the_clipboard_revision() {
    let mut s = session();
    s.execute("edit.copy", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    let revision = s.clipboard.revision();
    s.execute("edit.pasteSpecial.pasteOutside", json!({})).unwrap();
    assert_eq!(s.clipboard.revision(), revision);

    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 100, "height": 80})).unwrap();
    s.execute("edit.copy", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    let revision = s.clipboard.revision();
    s.execute("edit.pasteSpecial.pasteInto", json!({})).unwrap();
    assert_eq!(s.clipboard.revision(), revision);
}
