//! #27007: Export Contents wants exactly one selected embedded smart object, as in the reference
//! application. A linked one or several smart objects grey it, and the command refuses both with the
//! reason and writes no file. A call that names its `layer` is judged on that layer alone.

use std::sync::Arc;

use photocraft_doc::{Document, LayerContent, LayerId, SmartSource};
use photocraft_geom::Rect;
use photocraft_io::linked::{LibraryLink, encode_library_linked_file, rebuild_block};
use serde_json::{Value, json};

use crate::Session;

const EXPORT: &str = "layer.smartObjects.exportContents";

fn session() -> (Session, tempfile::TempDir) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
    (s, tempfile::tempdir().unwrap())
}

/// Adds a painted pixel layer on top.
fn pixel_layer(s: &mut Session) -> LayerId {
    let id = LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.edit("setup", |doc, _| {
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::new(2, 2, 10, 10), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    id
}

/// Adds an embedded smart object on top.
fn embedded(s: &mut Session) -> LayerId {
    pixel_layer(s);
    LayerId(s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap())
}

/// Adds a smart object on top that is linked to a file in `dir`.
fn linked(s: &mut Session, dir: &tempfile::TempDir) -> LayerId {
    let id = embedded(s);
    let path = dir.path().join("linked.pcraft");
    s.execute("layer.smartObjects.convertToLinked", json!({"layer": id.0, "path": path.to_str().unwrap()})).unwrap();
    id
}

/// Selects `ids`, the last one as the active layer.
fn select(s: &mut Session, ids: &[LayerId]) {
    for (i, id) in ids.iter().enumerate() {
        s.execute("layer.select", if i == 0 { json!({"layer": id.0}) } else { json!({"layer": id.0, "mode": "add"}) }).unwrap();
    }
    assert_eq!(s.active().unwrap().selected_layers().len(), ids.len(), "the fixture selects {ids:?}");
}

/// The call fails with a reason that holds `why`, and writes no file.
#[track_caller]
fn refused(s: &mut Session, dir: &tempfile::TempDir, mut p: Value, why: &str) {
    let out = dir.path().join("refused.pcraft");
    p["path"] = json!(out.to_str().unwrap());
    let err = s.execute(EXPORT, p).unwrap_err().to_string();
    assert!(err.contains(why), "the error says why: {err}");
    assert!(!out.exists(), "no file is written");
}

/// The menu item is greyed with the same reason, and so is the call without `layer`.
#[track_caller]
fn greyed(s: &mut Session, dir: &tempfile::TempDir, why: &str) {
    let reason = s.disabled_reason(EXPORT).unwrap_or_default();
    assert!(reason.contains(why), "greyed with the reason: {reason:?}");
    refused(s, dir, json!({}), why);
}

/// The call succeeds and writes the contents of smart object `id`.
#[track_caller]
fn exports(s: &mut Session, dir: &tempfile::TempDir, mut p: Value, id: LayerId) {
    let (_, bytes) = super::contents_of(&s.active().unwrap().doc, id).unwrap();
    let out = dir.path().join("out.pcraft");
    p["path"] = json!(out.to_str().unwrap());
    s.execute(EXPORT, p).unwrap();
    assert!(std::fs::read(&out).unwrap() == *bytes, "the file holds the contents of {id:?}");
    std::fs::remove_file(&out).unwrap();
}

#[test]
fn one_embedded_smart_object_exports_also_when_locked_hidden_or_in_a_group() {
    let (mut s, dir) = session();
    let id = embedded(&mut s);
    assert!(s.is_enabled(EXPORT));
    exports(&mut s, &dir, json!({}), id);
    for props in [("layer.lockLayers", json!({"all": true})), ("layer.setProps", json!({"visible": false})), ("layer.groupLayers", json!({}))] {
        s.execute(props.0, props.1).unwrap();
        select(&mut s, &[id]);
        assert!(s.is_enabled(EXPORT), "after {}: {:?}", props.0, s.disabled_reason(EXPORT));
        exports(&mut s, &dir, json!({}), id);
    }
}

#[test]
fn a_linked_smart_object_greys_it_and_is_refused_by_name_too() {
    let (mut s, dir) = session();
    let id = linked(&mut s, &dir);
    greyed(&mut s, &dir, "is linked");
    let other = embedded(&mut s);
    assert_eq!(s.active().unwrap().active_layer, Some(other));
    refused(&mut s, &dir, json!({"layer": id.0}), "is linked");
    assert!(!s.is_enabled_with(EXPORT, &json!({"layer": id.0})), "a query that names it says the same");
}

#[test]
fn two_selected_smart_objects_grey_it_while_edit_contents_stays_enabled() {
    let (mut s, dir) = session();
    let (a, b) = (embedded(&mut s), embedded(&mut s));
    select(&mut s, &[a, b]);
    greyed(&mut s, &dir, "several");
    assert!(s.is_enabled("layer.smartObjects.editContents"));
}

#[test]
fn a_named_embedded_smart_object_exports_whatever_is_selected() {
    let (mut s, dir) = session();
    let link = linked(&mut s, &dir);
    let (a, b) = (embedded(&mut s), embedded(&mut s));
    for selection in [&[a, b][..], &[b, a], &[b], &[link]] {
        select(&mut s, selection);
        assert!(s.is_enabled_with(EXPORT, &json!({"layer": a.0})), "{selection:?}");
        exports(&mut s, &dir, json!({"layer": a.0}), a);
        assert_eq!(s.active().unwrap().selected_layers().len(), selection.len(), "the selection stays");
    }
}

#[test]
fn a_layer_that_names_nothing_is_refused_not_judged_on_the_selection() {
    let (mut s, dir) = session();
    let id = embedded(&mut s);
    assert!(s.is_enabled(EXPORT));
    for named in [json!({"layer": 999_999}), json!({"layer": "No such layer"})] {
        assert!(!s.is_enabled_with(EXPORT, &named), "{named}");
        assert!(s.disabled_reason_with(EXPORT, &named).is_some_and(|why| !why.is_empty()), "{named}");
        refused(&mut s, &dir, named, "");
    }
    assert!(s.is_enabled_with(EXPORT, &json!({"layer": id.0})));
}

/// The document of a session with one embedded smart object, saved as PSD and opened again.
fn reopened_psd() -> Document {
    let (mut s, _) = session();
    embedded(&mut s);
    let out = photocraft_io::export(&s.active().unwrap().doc, "psd", &Default::default()).unwrap();
    photocraft_io::import("reopened.psd", &out.bytes).unwrap().document
}

/// Opens `doc` with its smart object active; the smart object and the uuid the import keeps as its link.
fn open(doc: Document) -> (Session, LayerId, String) {
    let mut s = crate::session();
    s.add_document(doc, None);
    let found = s.active().unwrap().doc.walk().into_iter().find_map(|(_, _, l)| match &l.content {
        LayerContent::Smart(sm) => match &sm.source {
            SmartSource::Linked { path } => Some((l.id, path.clone())),
            SmartSource::Embedded { .. } => None,
        },
        _ => None,
    });
    let (id, uuid) = found.expect("the import keeps the uuid of the embedded file as a link");
    select(&mut s, &[id]);
    (s, id, uuid)
}

#[test]
fn a_file_embedded_in_an_opened_psd_counts_as_embedded() {
    let (mut s, id, _) = open(reopened_psd());
    let dir = tempfile::tempdir().unwrap();
    assert!(s.is_enabled(EXPORT), "{:?}", s.disabled_reason(EXPORT));
    let (name, bytes) = super::contents_of(&s.active().unwrap().doc, id).unwrap();
    let out = dir.path().join(name);
    for p in [json!({}), json!({"layer": id.0})] {
        let mut p = p;
        p["path"] = json!(out.to_str().unwrap());
        s.execute(EXPORT, p).unwrap();
        assert!(std::fs::read(&out).unwrap() == *bytes, "the file embedded in the PSD");
        std::fs::remove_file(&out).unwrap();
    }
}

/// Not measured in the reference application, so it stays as it was.
#[test]
fn a_smart_object_from_a_library_stays_enabled() {
    let mut doc = reopened_psd();
    let (_, _, uuid) = open(doc.clone());
    let graphic =
        LibraryLink { element_reference: "cloud-asset://library.example/a".into(), name: "Logo".into(), library_name: "Assets".into(), date_modified: None };
    let (_, _, data) = doc.metadata.psd_global_blocks.iter_mut().find(|(_, k, _)| k == b"lnk2").unwrap();
    let mut rebuilt = rebuild_block(data.as_slice(), &|u: &str| u != uuid.as_str(), &[]).unwrap();
    rebuilt.extend(encode_library_linked_file(&uuid, "Logo.png", &graphic));
    *data = Arc::new(rebuilt);
    let (s, id, _) = open(doc);
    assert!(
        photocraft_io::linked::is_library_linked(&s.active().unwrap().doc.metadata, &SmartSource::Linked { path: uuid }),
        "the fixture is a library graphic"
    );
    assert!(s.is_enabled(EXPORT) && s.is_enabled_with(EXPORT, &json!({"layer": id.0})), "{:?}", s.disabled_reason(EXPORT));
}

#[test]
fn pixel_layers_groups_and_mixed_selections_stay_greyed() {
    let (mut s, dir) = session();
    let smart = embedded(&mut s);
    let pixels = pixel_layer(&mut s);
    greyed(&mut s, &dir, "not a smart object");
    refused(&mut s, &dir, json!({"layer": pixels.0}), "not a smart object");
    for selection in [[smart, pixels], [pixels, smart]] {
        select(&mut s, &selection);
        greyed(&mut s, &dir, "mixes smart objects with other layers");
    }
    select(&mut s, &[pixels]);
    s.execute("layer.groupLayers", json!({})).unwrap();
    greyed(&mut s, &dir, "not a smart object");
}
