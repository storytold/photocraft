//! #26917: Convert to Linked on one of several layers that share embedded contents links only that
//! layer. The others stay embedded, keep their file and no longer share contents with it. Relink to
//! File and Replace Contents still change every copy.

use photocraft_doc::{Layer, LayerContent, LayerId, SmartObject, SmartSource};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const TO_LINKED: &str = "layer.smartObjects.convertToLinked";

/// Two layers that share one embedded content: a smart object and its duplicate.
fn two_copies() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint_active(&mut s, Rect::new(8, 6, 40, 30), [0.8, 0.3, 0.1, 1.0]);
    let first = layer_id(&s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap());
    let second = layer_id(&s.execute("layer.duplicate", json!({})).unwrap());
    assert_eq!(smart(&s, first).contents_id, smart(&s, second).contents_id, "the fixture shares contents");
    (s, first, second)
}

fn layer_id(r: &Value) -> LayerId {
    LayerId(r["layer"].as_u64().unwrap())
}

fn paint_active(s: &mut Session, rect: Rect, color: [f32; 4]) {
    s.edit("setup", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(rect, &color);
        Ok(())
    })
    .unwrap();
}

fn layer(s: &Session, id: LayerId) -> Layer {
    s.active().unwrap().doc.layer(id).unwrap().clone()
}

fn smart(s: &Session, id: LayerId) -> SmartObject {
    match layer(s, id).content {
        LayerContent::Smart(sm) => sm,
        other => panic!("not a smart object: {}", other.kind_name()),
    }
}

fn is_linked(s: &Session, id: LayerId) -> bool {
    matches!(smart(s, id).source, SmartSource::Linked { .. })
}

fn states(s: &Session) -> usize {
    s.active().unwrap().history.entries().len()
}

fn png(dir: &tempfile::TempDir, name: &str, colour: [u8; 3]) -> String {
    let px: Vec<u8> = (0..8 * 8).flat_map(|_| colour).collect();
    let img = photocraft_codecs::Image::from_u8(8, 8, photocraft_codecs::ChannelLayout::Rgb, px).unwrap();
    let path = dir.path().join(name);
    std::fs::write(&path, photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap()).unwrap();
    path.to_str().unwrap().to_string()
}

#[test]
fn converting_one_copy_leaves_the_other_embedded_and_unchanged() {
    // Either copy can be the converted one, named or active.
    for (named, second_converts) in [(true, false), (true, true), (false, true)] {
        let (mut s, first, second) = two_copies();
        let (converted, kept) = if second_converts { (second, first) } else { (first, second) };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("linked.pcraft");
        let before = (layer(&s, kept), states(&s));
        let mut p = json!({"path": path.to_str().unwrap()});
        if named {
            p["layer"] = json!(converted.0);
        }
        let r = s.execute(TO_LINKED, p).unwrap();
        assert_eq!(r["instances"], json!([converted.0]), "only the target is reported as changed");
        assert!(is_linked(&s, converted), "the target is linked");
        assert_eq!(layer(&s, kept), before.0, "the other copy keeps its embedded file, contents id and pixels");
        assert_ne!(smart(&s, converted).contents_id, smart(&s, kept).contents_id, "they no longer share contents");
        assert_eq!(states(&s), before.1 + 1, "one history state");
    }
}

#[test]
fn editing_the_embedded_copy_afterwards_leaves_the_linked_one_and_its_file_alone() {
    let (mut s, converted, kept) = two_copies();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("linked.pcraft");
    s.execute(TO_LINKED, json!({"layer": converted.0, "path": path.to_str().unwrap()})).unwrap();
    let (linked, file, embedded) = (layer(&s, converted), std::fs::read(&path).unwrap(), smart(&s, kept));

    s.execute("layer.smartObjects.editContents", json!({"layer": kept.0})).unwrap();
    paint_active(&mut s, Rect::new(0, 0, 10, 10), [0.0, 0.0, 1.0, 1.0]);
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    s.set_active(0);

    assert_ne!(smart(&s, kept).cache, embedded.cache, "the edit reaches the embedded copy");
    assert_eq!(layer(&s, converted), linked, "the linked layer is as it was");
    assert_eq!(std::fs::read(&path).unwrap(), file, "its file too");
}

#[test]
fn one_undo_makes_them_copies_that_share_contents_again_and_redo_links_the_one() {
    let (mut s, converted, kept) = two_copies();
    let before = s.active().unwrap().doc.clone();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("linked.pcraft");
    s.execute(TO_LINKED, json!({"layer": converted.0, "path": path.to_str().unwrap()})).unwrap();

    s.execute("edit.undo", json!({})).unwrap();
    assert!(!is_linked(&s, converted) && !is_linked(&s, kept));
    assert_eq!(smart(&s, converted).contents_id, smart(&s, kept).contents_id, "they share contents again");
    assert!(s.active().unwrap().doc.layers == before.layers, "both layers are as they were");
    assert!(path.exists(), "the written file stays on disk");

    s.execute("edit.redo", json!({})).unwrap();
    assert!(is_linked(&s, converted) && !is_linked(&s, kept), "redo links the one layer");
}

#[test]
fn relink_and_replace_contents_still_change_every_copy() {
    let dir = tempfile::tempdir().unwrap();
    let green = png(&dir, "green.png", [0, 200, 0]);
    for cmd in ["layer.smartObjects.relinkToFile", "layer.smartObjects.replaceContents"] {
        let (mut s, first, second) = two_copies();
        let old = smart(&s, first).source;
        let r = s.execute(cmd, json!({"layer": first.0, "path": green})).unwrap();
        assert_eq!(r["instances"], json!([first.0, second.0]), "{cmd}");
        assert_ne!(smart(&s, second).source, old, "{cmd}: the copy follows");
        assert_eq!(smart(&s, first).source, smart(&s, second).source, "{cmd}");
        assert_eq!(smart(&s, first).contents_id, smart(&s, second).contents_id, "{cmd}: they still share contents");
    }
}

#[test]
fn an_open_contents_editor_keeps_saving_into_the_copies_that_stayed_embedded() {
    // The editor is opened from either copy; the converted one is the layer it was opened from or not.
    for from_converted in [true, false] {
        let (mut s, converted, kept) = two_copies();
        let opened_from = if from_converted { converted } else { kept };
        s.execute("layer.smartObjects.editContents", json!({"layer": opened_from.0})).unwrap();
        let editor = s.active_index().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("linked.pcraft");
        s.set_active(0);
        s.execute(TO_LINKED, json!({"layer": converted.0, "path": path.to_str().unwrap()})).unwrap();
        assert_eq!(s.smart_links.len(), 1, "the editor stays registered for the copy that kept the contents");
        assert_eq!(s.smart_links[0].layer, kept);

        let (linked, file, embedded) = (layer(&s, converted), std::fs::read(&path).unwrap(), smart(&s, kept));
        s.set_active(editor);
        paint_active(&mut s, Rect::new(0, 0, 10, 10), [0.0, 0.0, 1.0, 1.0]);
        s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
        s.set_active(0);
        assert_ne!(smart(&s, kept).cache, embedded.cache, "the editor's save reaches the embedded copy");
        assert_eq!(layer(&s, converted), linked, "and not the linked one");
        assert_eq!(std::fs::read(&path).unwrap(), file, "nor its file");
    }
}
