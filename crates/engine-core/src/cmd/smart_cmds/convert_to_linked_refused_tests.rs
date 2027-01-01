//! #26924: Convert to Linked is enabled in a document that contains a smart object when a measured
//! case is selected (a single linked smart object, pixel layer, Background or group without a smart
//! object), refuses those with a reason and without writing a file or adding a history state,
//! keeps PSD embedded placed layers convertible, and still converts the embedded smart object in a
//! mixed selection. Unmeasured selections keep today's greyed state.

use std::sync::Arc;

use photocraft_doc::{Affine, ColorMode, Document, Layer, LayerContent, LayerId, SampleType, SmartObject, SmartSource, Surface};
use photocraft_geom::{Rect, Size};
use serde_json::{Value, json};

use super::{ConvertToLinkedRefusal, convert_to_linked_selection};
use crate::Session;

const TO_LINKED: &str = "layer.smartObjects.convertToLinked";

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
    s
}

fn painted_layer(s: &mut Session) -> LayerId {
    let id = LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.edit("setup", |doc, _| {
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::new(2, 2, 10, 10), &[0.8, 0.2, 0.1, 1.0]);
        Ok(())
    })
    .unwrap();
    id
}

fn embedded_smart(s: &mut Session) -> LayerId {
    painted_layer(s);
    LayerId(s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap())
}

fn linked_smart(s: &mut Session, dir: &tempfile::TempDir, name: &str) -> (LayerId, std::path::PathBuf) {
    let id = embedded_smart(s);
    let path = dir.path().join(name);
    s.execute(TO_LINKED, json!({"layer": id.0, "path": path.to_str().unwrap()})).unwrap();
    assert!(path.exists(), "fixture linked file exists on disk");
    (id, path)
}

fn select(s: &mut Session, ids: &[LayerId]) {
    for (i, id) in ids.iter().enumerate() {
        let params = if i == 0 { json!({"layer": id.0}) } else { json!({"layer": id.0, "mode": "add"}) };
        s.execute("layer.select", params).unwrap();
    }
}

fn history_len(s: &Session) -> usize {
    s.active().unwrap().history.entries().len()
}

fn assert_refused(s: &mut Session, params: Value, out_path: &std::path::Path, expected_reason: &str) {
    let before_doc = s.active().unwrap().doc.clone();
    let before_history = history_len(s);
    let err = s.execute(TO_LINKED, params).unwrap_err().to_string();
    assert!(err.contains(expected_reason), "expected {expected_reason:?} in error, got: {err:?}");
    assert!(!out_path.exists(), "refused Convert to Linked must not write a file at {out_path:?}");
    assert_eq!(history_len(s), before_history, "refused Convert to Linked must not add a history state");
    assert!(s.active().unwrap().doc == before_doc, "refused Convert to Linked must leave the document unchanged");
}

#[test]
fn disabled_without_a_document_or_without_any_smart_object() {
    let mut s = crate::session();
    assert!(!s.is_enabled(TO_LINKED), "disabled when no document is open");
    assert!(s.execute(TO_LINKED, json!({})).is_err());

    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("nope.pcraft");
    s.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
    let bg = s.active().unwrap().active_layer.unwrap();
    let pixel = painted_layer(&mut s);
    s.execute("layer.new.group", json!({})).unwrap();
    let group = s.active().unwrap().active_layer.unwrap();

    for (label, target) in [("background", bg), ("pixel", pixel), ("group", group)] {
        select(&mut s, &[target]);
        assert!(!s.is_enabled(TO_LINKED), "greyed without any smart object ({label})");
        assert_refused(&mut s, json!({"path": out.to_str().unwrap()}), &out, "no smart object");
    }
}

#[test]
fn enabled_and_refused_for_linked_pixel_background_and_group_in_doc_with_smart_object() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session();
    let bg = s.active().unwrap().active_layer.unwrap();
    let (linked_id, original_linked_path) = linked_smart(&mut s, &dir, "original-linked.pcraft");
    let original_bytes = std::fs::read(&original_linked_path).unwrap();
    let pixel_id = painted_layer(&mut s);

    // Group holding only a pixel layer.
    let grouped_pixel = painted_layer(&mut s);
    select(&mut s, &[grouped_pixel]);
    let group_id = LayerId(s.execute("layer.groupLayers", json!({})).unwrap()["layer"].as_u64().unwrap());

    let single_cases = [("linked smart object", linked_id), ("pixel layer", pixel_id), ("background", bg)];
    for (label, target) in single_cases {
        select(&mut s, &[target]);
        assert!(s.is_enabled(TO_LINKED), "enabled in a doc with a smart object ({label} active)");
        assert_eq!(convert_to_linked_selection(&s), Some(Err(ConvertToLinkedRefusal::NotEmbedded)), "{label}");

        let out_sel = dir.path().join(format!("sel-{}.pcraft", target.0));
        assert_refused(&mut s, json!({"path": out_sel.to_str().unwrap()}), &out_sel, ConvertToLinkedRefusal::NotEmbedded.message());

        let out_named = dir.path().join(format!("named-{}.pcraft", target.0));
        assert_refused(&mut s, json!({"layer": target.0, "path": out_named.to_str().unwrap()}), &out_named, ConvertToLinkedRefusal::NotEmbedded.message());
    }

    // Group without smart objects: enabled, refuses with the plural message, writes no file.
    select(&mut s, &[group_id]);
    assert!(s.is_enabled(TO_LINKED), "enabled with group active in a doc with a smart object");
    assert_eq!(convert_to_linked_selection(&s), Some(Err(ConvertToLinkedRefusal::NoneEmbedded)));
    let out_group = dir.path().join("group.pcraft");
    assert_refused(&mut s, json!({"path": out_group.to_str().unwrap()}), &out_group, ConvertToLinkedRefusal::NoneEmbedded.message());
    let out_group_named = dir.path().join("group-named.pcraft");
    assert_refused(
        &mut s,
        json!({"layer": group_id.0, "path": out_group_named.to_str().unwrap()}),
        &out_group_named,
        ConvertToLinkedRefusal::NoneEmbedded.message(),
    );

    // The linked smart object still points at its original file, untouched.
    let LayerContent::Smart(sm) = &s.active().unwrap().doc.layer(linked_id).unwrap().content else {
        panic!("still a smart object");
    };
    assert_eq!(sm.source, SmartSource::Linked { path: original_linked_path.to_str().unwrap().into() });
    assert_eq!(std::fs::read(&original_linked_path).unwrap(), original_bytes);
}

#[test]
fn explicit_layer_param_refuses_non_embedded_even_when_embedded_smart_object_is_active() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session();
    let bg = s.active().unwrap().active_layer.unwrap();
    let (linked_id, _) = linked_smart(&mut s, &dir, "linked.pcraft");
    let pixel_id = painted_layer(&mut s);
    let embedded_id = embedded_smart(&mut s);
    select(&mut s, &[embedded_id]);

    for target in [linked_id, pixel_id, bg] {
        let out = dir.path().join(format!("explicit-{}.pcraft", target.0));
        assert_refused(&mut s, json!({"layer": target.0, "path": out.to_str().unwrap()}), &out, ConvertToLinkedRefusal::NotEmbedded.message());
    }
}

/// A document whose one smart object embeds a 2×2 PhotoCraft document, saved as PSD and reopened.
fn reopened_psd() -> Document {
    let mut contents = Document::new("contents", Size::new(2, 2), ColorMode::Rgb, SampleType::U8);
    let mut pixels = Surface::new(contents.pixel_format());
    pixels.fill_rect(contents.bounds(), &[0.5, 0.5, 0.5, 1.0]);
    contents.layers.push(Layer::new("pixels", LayerContent::Raster(pixels.clone())));
    let bytes = photocraft_format::save_to_bytes(&contents, &Default::default()).unwrap();
    let source = SmartSource::Embedded { file_name: "contents.pcraft".into(), bytes: Arc::new(bytes) };
    let mut doc = Document::new("smart", Size::new(4, 4), ColorMode::Rgb, SampleType::U8);
    doc.layers.push(Layer::new("Smart", LayerContent::Smart(SmartObject::new(source, Affine::IDENTITY, Some(pixels)))));
    let out = photocraft_io::export(&doc, "psd", &photocraft_io::ExportOptions::default()).unwrap();
    photocraft_io::import("reopened.psd", &out.bytes).unwrap().document
}

/// Turns the reopened smart object's embedded (`liFD`) item into an external (`liFE`) one.
fn make_external_psd_link(doc: &mut Document) {
    let LayerContent::Smart(sm) = &doc.layers[0].content else { panic!("not a smart object") };
    let SmartSource::Linked { path } = &sm.source else { panic!("PSD import keeps the uuid as the path") };
    let mut pascal = vec![u8::try_from(path.len()).unwrap()];
    pascal.extend(path.as_bytes());
    let (_, _, data) = doc.metadata.psd_global_blocks.iter_mut().find(|(_, k, _)| k == b"lnk2").unwrap();
    let at = data.windows(pascal.len()).position(|w| w == pascal.as_slice()).unwrap() - 8;
    let mut bytes = data.as_ref().clone();
    assert_eq!(&bytes[at..at + 4], b"liFD");
    bytes[at..at + 4].copy_from_slice(b"liFE");
    *data = Arc::new(bytes);
}

#[test]
fn psd_embedded_placed_layer_converts_and_external_psd_link_is_refused() {
    let dir = tempfile::tempdir().unwrap();

    // Embedded in PSD (liFD): counts as embedded and converts.
    let mut s = crate::session();
    s.add_document(reopened_psd(), None);
    let id = s.active().unwrap().doc.layers[0].id;
    select(&mut s, &[id]);
    assert!(s.is_enabled(TO_LINKED));
    assert_eq!(convert_to_linked_selection(&s), Some(Ok(id)));

    let out = dir.path().join("from-psd.psb");
    s.execute(TO_LINKED, json!({"path": out.to_str().unwrap()})).unwrap();
    assert!(out.exists(), "PSD-embedded smart object wrote its linked file");
    let LayerContent::Smart(sm) = &s.active().unwrap().doc.layer(id).unwrap().content else {
        panic!("still a smart object");
    };
    assert_eq!(sm.source, SmartSource::Linked { path: out.to_str().unwrap().into() });

    // External in PSD (liFE): refused as not embedded, writes no file.
    let mut external_doc = reopened_psd();
    make_external_psd_link(&mut external_doc);
    let mut s_ext = crate::session();
    s_ext.add_document(external_doc, None);
    let ext_id = s_ext.active().unwrap().doc.layers[0].id;
    select(&mut s_ext, &[ext_id]);
    assert!(s_ext.is_enabled(TO_LINKED));
    assert_eq!(convert_to_linked_selection(&s_ext), Some(Err(ConvertToLinkedRefusal::NotEmbedded)));
    let out_ext = dir.path().join("external-psd.psb");
    assert_refused(&mut s_ext, json!({"path": out_ext.to_str().unwrap()}), &out_ext, ConvertToLinkedRefusal::NotEmbedded.message());
}

#[test]
fn mixed_selection_with_embedded_smart_object_converts_the_embedded_one() {
    let dir = tempfile::tempdir().unwrap();

    // Embedded smart object + pixel layer (pixel active): converts the embedded smart object.
    let mut s = session();
    let embedded = embedded_smart(&mut s);
    let pixel = painted_layer(&mut s);
    select(&mut s, &[embedded, pixel]);
    assert!(s.is_enabled(TO_LINKED));
    assert_eq!(convert_to_linked_selection(&s), Some(Ok(embedded)));
    let out_a = dir.path().join("mixed-pixel.pcraft");
    s.execute(TO_LINKED, json!({"path": out_a.to_str().unwrap()})).unwrap();
    assert!(out_a.exists());
    assert!(matches!(&s.active().unwrap().doc.layer(embedded).unwrap().content, LayerContent::Smart(sm) if matches!(sm.source, SmartSource::Linked { .. })));
    assert!(matches!(&s.active().unwrap().doc.layer(pixel).unwrap().content, LayerContent::Raster(_)));

    // Embedded smart object + linked smart object (linked active): converts the embedded one, not the linked one.
    let mut s2 = session();
    let embedded2 = embedded_smart(&mut s2);
    let (linked2, linked2_path) = linked_smart(&mut s2, &dir, "already-linked.pcraft");
    select(&mut s2, &[embedded2, linked2]);
    assert!(s2.is_enabled(TO_LINKED));
    assert_eq!(convert_to_linked_selection(&s2), Some(Ok(embedded2)));
    let out_b = dir.path().join("mixed-linked.pcraft");
    s2.execute(TO_LINKED, json!({"path": out_b.to_str().unwrap()})).unwrap();
    assert!(out_b.exists());
    let LayerContent::Smart(sm_emb) = &s2.active().unwrap().doc.layer(embedded2).unwrap().content else { panic!("smart") };
    assert_eq!(sm_emb.source, SmartSource::Linked { path: out_b.to_str().unwrap().into() });
    let LayerContent::Smart(sm_lnk) = &s2.active().unwrap().doc.layer(linked2).unwrap().content else { panic!("smart") };
    assert_eq!(sm_lnk.source, SmartSource::Linked { path: linked2_path.to_str().unwrap().into() });
}

/// Not measured in the reference: a type layer, a group holding a smart object and several layers
/// none of them an embedded smart object keep today's greyed state (the active layer must be a smart
/// object), with a reason that does not claim the selection holds no smart object.
#[test]
fn unmeasured_selections_stay_greyed_in_a_document_with_a_smart_object() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("unmeasured.pcraft");
    let mut s = session();
    let embedded = embedded_smart(&mut s);

    let pixel_a = painted_layer(&mut s);
    let pixel_b = painted_layer(&mut s);
    select(&mut s, &[pixel_a, pixel_b]);
    assert!(!s.is_enabled(TO_LINKED), "two pixel layers selected");
    assert!(s.execute(TO_LINKED, json!({"path": out.to_str().unwrap()})).is_err());

    s.execute("type.create", json!({"text": "Hi", "size": 14, "x": 4, "y": 20})).unwrap();
    let text = s.active().unwrap().active_layer.unwrap();
    select(&mut s, &[text]);
    assert!(!s.is_enabled(TO_LINKED), "type layer active");

    select(&mut s, &[embedded]);
    let group = LayerId(s.execute("layer.groupLayers", json!({})).unwrap()["layer"].as_u64().unwrap());
    for selection in [vec![group], vec![group, pixel_a]] {
        select(&mut s, &selection);
        assert!(!s.is_enabled(TO_LINKED), "group holding a smart object active");
        let err = s.execute(TO_LINKED, json!({"path": out.to_str().unwrap()})).unwrap_err().to_string();
        assert!(!err.contains("none of the selected layers"), "{err}");
    }
    assert!(!out.exists());

    // Naming the group with `layer` while an embedded smart object is active: the gate judges that group, so it stays greyed too.
    let other_embedded = embedded_smart(&mut s);
    select(&mut s, &[other_embedded]);
    let err = s.execute(TO_LINKED, json!({"layer": group.0, "path": out.to_str().unwrap()})).unwrap_err().to_string();
    assert!(!err.contains("none of the selected layers"), "{err}");
    assert!(!out.exists());
}

#[test]
fn resolve_follows_the_named_layer_and_not_the_selection() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session();
    let (linked_id, _) = linked_smart(&mut s, &dir, "named-linked.pcraft");
    let embedded_id = embedded_smart(&mut s);
    select(&mut s, &[embedded_id]);

    // No layer named: the selection decides.
    assert_eq!(super::convert_to_linked_resolve(&s, &json!({})).unwrap(), Ok(embedded_id));
    assert_eq!(super::convert_to_linked_resolve(&s, &json!({"layer": null})).unwrap(), Ok(embedded_id));
    // A named linked smart object is refused, though the active layer is an embedded one.
    assert_eq!(super::convert_to_linked_resolve(&s, &json!({"layer": linked_id.0})).unwrap(), Err(ConvertToLinkedRefusal::NotEmbedded));
    // A named embedded smart object is the target whatever the selection.
    select(&mut s, &[linked_id]);
    assert_eq!(super::convert_to_linked_resolve(&s, &json!({"layer": embedded_id.0})).unwrap(), Ok(embedded_id));
    // An unknown layer is an error, not a refusal.
    assert!(super::convert_to_linked_resolve(&s, &json!({"layer": 999_999})).is_err());
}
