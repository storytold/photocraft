//! #30024: File › Scripts › Delete All Empty Layers deletes an embedded smart object whose rendered contents have no
//! pixels. A missing render is "unknown" and stays, and so do linked smart objects and ones with smart filters.

use photocraft_doc::{Layer, LayerContent, LayerId, SmartFilter, SmartObject, SmartSource};
use photocraft_geom::{Affine, Rect};
use photocraft_raster::Surface;
use serde_json::json;

use crate::Session;

const DELETE_EMPTY: &str = "file.scripts.deleteAllEmptyLayers";

/// A document whose Background has pixels, so deleting every other layer is allowed.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    s
}

fn embedded() -> SmartSource {
    SmartSource::Embedded { file_name: "contents.png".into(), bytes: std::sync::Arc::new(vec![0]) }
}

/// An empty render in the document's format.
fn render(s: &Session, pixels: bool) -> Surface {
    let fmt = s.active().unwrap().doc.layers[0].surface().unwrap().format();
    let mut surface = Surface::new(fmt);
    if pixels {
        surface.fill_rect(Rect::new(1, 1, 3, 3), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
    }
    surface
}

fn add(s: &mut Session, name: &str, so: SmartObject) -> LayerId {
    let layer = Layer::new(name, LayerContent::Smart(so));
    let id = layer.id;
    s.edit("test setup", |doc, _| {
        doc.layers.push(layer);
        Ok(())
    })
    .unwrap();
    id
}

fn has(s: &Session, id: LayerId) -> bool {
    s.active().unwrap().doc.layer(id).is_some()
}

fn delete_empty(s: &mut Session) -> u64 {
    s.execute(DELETE_EMPTY, json!({})).unwrap()["deleted"].as_u64().unwrap()
}

#[test]
fn an_embedded_smart_object_without_pixels_is_deleted_and_one_with_pixels_stays() {
    let mut s = session();
    let cache = render(&s, false);
    let empty = add(&mut s, "empty", SmartObject::new(embedded(), Affine::IDENTITY, Some(cache)));
    let cache = render(&s, true);
    let full = add(&mut s, "full", SmartObject::new(embedded(), Affine::IDENTITY, Some(cache)));
    assert_eq!(delete_empty(&mut s), 1);
    assert!(!has(&s, empty) && has(&s, full));
}

#[test]
fn a_group_that_holds_only_an_empty_smart_object_goes_with_it() {
    let mut s = session();
    let cache = render(&s, false);
    let empty = add(&mut s, "empty", SmartObject::new(embedded(), Affine::IDENTITY, Some(cache)));
    s.edit("group", |doc, _| {
        let at = doc.layers.iter().position(|l| l.id == empty).unwrap();
        let l = doc.layers.remove(at);
        doc.layers.push(Layer::group("group", vec![l]));
        Ok(())
    })
    .unwrap();
    // The group and the smart object in it.
    assert_eq!(delete_empty(&mut s), 2);
    assert!(!has(&s, empty));
    assert_eq!(s.active().unwrap().doc.layers.len(), 1);
}

#[test]
fn a_smart_object_without_a_render_is_unknown_and_stays() {
    let mut s = session();
    let id = add(&mut s, "no render", SmartObject::new(embedded(), Affine::IDENTITY, None));
    assert_eq!(delete_empty(&mut s), 0);
    assert!(has(&s, id));
}

#[test]
fn a_linked_smart_object_stays() {
    let mut s = session();
    let cache = render(&s, false);
    let id = add(&mut s, "linked", SmartObject::new(SmartSource::Linked { path: "photo.psd".into() }, Affine::IDENTITY, Some(cache)));
    assert_eq!(delete_empty(&mut s), 0);
    assert!(has(&s, id));
}

#[test]
fn an_empty_smart_object_with_smart_filters_stays() {
    let mut s = session();
    let cache = render(&s, false);
    let mut so = SmartObject::new(embedded(), Affine::IDENTITY, Some(cache));
    so.smart_filters.push(SmartFilter {
        command: "filter.blur.gaussianBlur".into(),
        params: json!({"radius": 2.0}),
        blend: photocraft_color::BlendMode::Normal,
        opacity: 1.0,
        visible: true,
    });
    let id = add(&mut s, "filtered", so);
    assert_eq!(delete_empty(&mut s), 0);
    assert!(has(&s, id));
}

#[test]
fn a_locked_empty_smart_object_stays() {
    let mut s = session();
    let cache = render(&s, false);
    let id = add(&mut s, "locked", SmartObject::new(embedded(), Affine::IDENTITY, Some(cache)));
    s.edit("lock", |doc, _| {
        assert!(doc.layer_mut(id).unwrap().locks.set("all", true));
        Ok(())
    })
    .unwrap();
    assert_eq!(delete_empty(&mut s), 0);
    assert!(has(&s, id));
}
