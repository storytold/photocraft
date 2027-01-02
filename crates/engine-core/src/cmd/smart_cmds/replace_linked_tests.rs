//! #31771: Replace Contents on a linked smart object links it, and the copies that share its contents, to the chosen
//! file. An embedded one stays embedded, and so does a linked one when only the new file's bytes are known.

use std::path::Path;

use photocraft_doc::{Layer, LayerContent, LayerId, SmartObject, SmartSource};
use serde_json::{Value, json};

use crate::Session;

const REPLACE: &str = "layer.smartObjects.replaceContents";

fn png(dir: &Path, name: &str, [w, h]: [u32; 2], colour: [u8; 3]) -> String {
    let px: Vec<u8> = (0..w * h).flat_map(|_| colour).collect();
    let img = photocraft_codecs::Image::from_u8(w, h, photocraft_codecs::ChannelLayout::Rgb, px).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap()).unwrap();
    path.to_str().unwrap().to_owned()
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

fn linked_path(s: &Session, id: LayerId) -> Option<String> {
    match smart(s, id).source {
        SmartSource::Linked { path } => Some(path),
        SmartSource::Embedded { .. } => None,
    }
}

fn embedded_name(s: &Session, id: LayerId) -> Option<String> {
    match smart(s, id).source {
        SmartSource::Embedded { file_name, .. } => Some(file_name),
        SmartSource::Linked { .. } => None,
    }
}

fn warnings(result: &Value) -> Vec<&str> {
    result["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).collect()
}

/// A 64 x 48 document with `first.png` placed as a smart object, linked or embedded, and a duplicate sharing its contents.
fn two_copies(dir: &Path, linked: bool) -> (Session, [LayerId; 2]) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    let place = if linked { "file.placeLinked" } else { "file.placeEmbedded" };
    s.execute(place, json!({"path": png(dir, "first.png", [20, 10], [200, 0, 0])})).unwrap();
    let first = s.active().unwrap().active_layer.unwrap();
    let second = LayerId(s.execute("layer.duplicate", json!({})).unwrap()["layer"].as_u64().unwrap());
    assert_eq!(smart(&s, first).contents_id, smart(&s, second).contents_id, "the fixture shares contents");
    assert_eq!(linked_path(&s, first).is_some(), linked);
    (s, [first, second])
}

#[test]
fn a_linked_object_and_its_copy_link_to_the_chosen_file() {
    for (fit, size) in [(None, [20, 10]), (None, [60, 30]), (Some("cover"), [30, 30]), (Some("contain"), [30, 30]), (Some("none"), [8, 8])] {
        // Either copy can be the one named.
        for named in [0, 1] {
            let dir = tempfile::tempdir().unwrap();
            let (mut s, ids) = two_copies(dir.path(), true);
            let green = png(dir.path(), "green.png", size, [0, 200, 0]);
            let old_file = std::fs::read(dir.path().join("first.png")).unwrap();
            let states = s.active().unwrap().history.entries().len();
            let result = s.execute(REPLACE, json!({"layer": ids[named].0, "path": green, "fit": fit})).unwrap();
            assert_eq!(result["instances"], json!([ids[0].0, ids[1].0]));
            for id in ids {
                assert_eq!(linked_path(&s, id).as_deref(), Some(green.as_str()), "{fit:?}");
                let cache = smart(&s, id).cache.expect("rendered");
                let bounds = cache.content_bounds();
                let middle = cache.pixel((bounds.x0 + bounds.x1) / 2, (bounds.y0 + bounds.y1) / 2);
                assert!(middle[1] > middle[0], "the layer shows the new file: {middle:?}");
                assert!(layer(&s, id).name.starts_with("green"), "{}", layer(&s, id).name);
            }
            assert_eq!(smart(&s, ids[0]).contents_id, smart(&s, ids[1]).contents_id, "they still share contents");
            assert!(!warnings(&result).iter().any(|w| w.contains("embedded")), "{result}");
            assert_eq!(s.active().unwrap().history.entries().len(), states + 1, "one history state");
            assert_eq!(std::fs::read(dir.path().join("first.png")).unwrap(), old_file, "the old file is as it was");
        }
    }
}

/// The layers look the same as those of an embedded object with the same replacement.
#[test]
fn a_linked_replacement_is_placed_like_an_embedded_one() {
    let dir = tempfile::tempdir().unwrap();
    for fit in ["contents", "cover", "contain", "none"] {
        let placed = [true, false].map(|linked| {
            let (mut s, [first, _]) = two_copies(dir.path(), linked);
            s.execute("edit.transform", json!({"layer": first.0, "matrix": [1.5, 0, 0, 1.5, 4, 3]})).unwrap();
            let file = png(dir.path(), "new.png", [33, 12], [0, 200, 0]);
            s.execute(REPLACE, json!({"layer": first.0, "path": file, "fit": fit})).unwrap();
            assert_eq!(linked_path(&s, first).is_some(), linked, "{fit}");
            let sm = smart(&s, first);
            (sm.transform, sm.cache.expect("rendered"))
        });
        assert_eq!(placed[0].0, placed[1].0, "{fit}");
        assert_eq!(placed[0].1.content_bounds(), placed[1].1.content_bounds(), "{fit}");
        assert!(placed[0].1 == placed[1].1, "{fit}: the same pixels");
    }
}

#[test]
fn one_undo_brings_the_old_link_back_and_redo_the_new_one() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, ids) = two_copies(dir.path(), true);
    let before = s.active().unwrap().doc.layers.clone();
    let green = png(dir.path(), "green.png", [20, 10], [0, 200, 0]);
    s.execute(REPLACE, json!({"layer": ids[0].0, "path": green})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    assert!(s.active().unwrap().doc.layers == before, "both layers are as they were");
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(ids.map(|id| linked_path(&s, id)), [Some(green.clone()), Some(green)]);
}

#[test]
fn an_embedded_object_stays_embedded() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, ids) = two_copies(dir.path(), false);
    let green = png(dir.path(), "green.png", [20, 10], [0, 200, 0]);
    let result = s.execute(REPLACE, json!({"layer": ids[0].0, "path": green})).unwrap();
    assert_eq!(ids.map(|id| embedded_name(&s, id)), [Some("green.png".into()), Some("green.png".into())]);
    assert!(warnings(&result).is_empty(), "{result}");
}

/// PSD import addresses a file kept inside the PSD like a link, by its uuid.
#[test]
fn an_object_whose_file_is_kept_in_the_psd_stays_embedded() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = two_copies(dir.path(), false);
    let psd = photocraft_io::export(&s.active().unwrap().doc, "psd", &Default::default()).unwrap().bytes;
    let green = png(dir.path(), "green.png", [20, 10], [0, 200, 0]);
    for bytes_only in [false, true] {
        let mut s = crate::session();
        s.add_document(photocraft_io::import("copies.psd", &psd).unwrap().document, None);
        let id = s.active().unwrap().doc.layers.last().unwrap().id;
        assert!(linked_path(&s, id).is_some(), "the fixture's file is addressed like a link");
        let result = if bytes_only {
            crate::smart_cmds::replace_contents_bytes(&mut s, id, "green.png", std::fs::read(&green).unwrap())
        } else {
            s.execute(REPLACE, json!({"layer": id.0, "path": green}))
        };
        let result = result.unwrap();
        assert_eq!(embedded_name(&s, id).as_deref(), Some("green.png"));
        assert!(!warnings(&result).iter().any(|w| w.contains("not linked")), "{result}");
    }
}

/// Not measured, so it is embedded as it was before #31771, and the result says so.
#[test]
fn an_object_whose_linked_file_does_not_open_is_embedded_with_a_warning() {
    for broken in ["missing", "a folder", "refused"] {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, ids) = two_copies(dir.path(), true);
        let old_file = dir.path().join("first.png");
        match broken {
            "missing" => std::fs::remove_file(&old_file).unwrap(),
            "a folder" => {
                std::fs::remove_file(&old_file).unwrap();
                std::fs::create_dir(&old_file).unwrap();
            }
            _ => s.authorize = Some(|cmd, _| Err(crate::EngineError::Other(format!("{cmd} is refused")))),
        }
        let green = png(dir.path(), "green.png", [20, 10], [0, 200, 0]);
        let bytes = std::fs::read(&green).unwrap();
        let result = crate::smart_cmds::replace_contents_with_file(&mut s, ids[0], &green, bytes, crate::smart_cmds::Fit::Contents).unwrap();
        assert_eq!(ids.map(|id| embedded_name(&s, id)), [Some("green.png".into()), Some("green.png".into())], "{broken}");
        let told = warnings(&result).iter().filter(|w| w.starts_with("green.png was embedded, not linked: the file it was linked to")).count();
        assert_eq!(told, 1, "{broken}: {result}");
    }
}

/// Contents opened from a linked file have no path of their own: their links are relative to that file's folder.
#[test]
fn a_relative_link_in_opened_contents_is_replaced_by_a_link() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, ids) = two_copies(dir.path(), true);
    s.edit("relative links", |doc, _| {
        for id in ids {
            if let LayerContent::Smart(sm) = &mut doc.layer_mut(id).unwrap().content {
                sm.source = SmartSource::Linked { path: "first.png".into() };
            }
        }
        Ok(())
    })
    .unwrap();
    s.active_mut().unwrap().link_base = Some(dir.path().join("inner.pcraft").to_str().unwrap().into());
    let green = png(dir.path(), "green.png", [20, 10], [0, 200, 0]);
    s.execute(REPLACE, json!({"layer": ids[0].0, "path": green})).unwrap();
    assert_eq!(ids.map(|id| linked_path(&s, id)), [Some(green.clone()), Some(green)]);
}

/// A document doesn't follow a link to such a file, or reads its `\` as a folder and would open another one.
#[cfg(unix)]
#[test]
fn a_file_a_document_cannot_link_to_is_embedded_with_a_warning() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    png(dir.path(), "sub/other.png", [20, 10], [0, 0, 200]);
    for name in ["aux.png", "a\u{ff0f}b.png", "a\\b.png", "sub\\other.png"] {
        let (mut s, ids) = two_copies(dir.path(), true);
        let green = png(dir.path(), name, [20, 10], [0, 200, 0]);
        let result = s.execute(REPLACE, json!({"layer": ids[0].0, "path": green})).unwrap();
        assert_eq!(ids.map(|id| embedded_name(&s, id)), [Some(name.into()), Some(name.into())]);
        assert!(warnings(&result).iter().any(|w| w.contains("embedded, not linked")), "{name}: {result}");
    }
}

/// The web's picker and `doc.replaceSmartObject` hand over the file's name and bytes, not its place on disk.
#[test]
fn a_linked_object_is_embedded_with_a_warning_when_only_the_bytes_are_known() {
    let dir = tempfile::tempdir().unwrap();
    let bytes = std::fs::read(png(dir.path(), "green.png", [20, 10], [0, 200, 0])).unwrap();
    for (linked, automation) in [(true, false), (true, true), (false, false), (false, true)] {
        let (mut s, ids) = two_copies(dir.path(), linked);
        let result = if automation {
            s.authorize = Some(|cmd, _| Err(crate::EngineError::Other(format!("{cmd} is refused"))));
            crate::smart_cmds::replace_contents_from_bytes(&mut s, &json!({"layer": ids[0].0}), "green.png", bytes.clone())
        } else {
            crate::smart_cmds::replace_contents_bytes(&mut s, ids[0], "green.png", bytes.clone())
        };
        let result = result.unwrap();
        assert_eq!(ids.map(|id| embedded_name(&s, id)), [Some("green.png".into()), Some("green.png".into())]);
        let told = warnings(&result).iter().any(|w| w.starts_with("green.png was embedded, not linked"));
        assert_eq!(told, linked, "automation: {automation}, {result}");
    }
}

/// A stored relative path would mean the document's folder.
#[cfg(unix)]
#[test]
fn a_path_from_the_working_directory_is_stored_in_full() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, ids) = two_copies(dir.path(), true);
    let green = png(dir.path(), "green.png", [20, 10], [0, 200, 0]);
    let up = "../".repeat(std::env::current_dir().unwrap().components().count() - 1);
    s.execute(REPLACE, json!({"layer": ids[0].0, "path": format!("{up}{}", green.trim_start_matches('/'))})).unwrap();
    let stored = linked_path(&s, ids[0]).unwrap();
    assert!(Path::new(&stored).is_absolute(), "{stored}");
    assert_eq!(std::fs::canonicalize(stored).unwrap(), std::fs::canonicalize(green).unwrap());
}

#[test]
fn a_file_that_cannot_be_read_as_an_image_and_a_locked_copy_keep_the_link() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, ids) = two_copies(dir.path(), true);
    let notes = dir.path().join("notes.png");
    std::fs::write(&notes, b"not an image").unwrap();
    let before = s.active().unwrap().doc.clone();
    assert!(s.execute(REPLACE, json!({"layer": ids[0].0, "path": notes.to_str().unwrap()})).is_err());
    assert!(s.active().unwrap().doc == before);
    s.execute("layer.setProps", json!({"layer": ids[1].0, "locks": {"all": true}})).unwrap();
    let green = png(dir.path(), "green.png", [20, 10], [0, 200, 0]);
    assert!(s.execute(REPLACE, json!({"layer": ids[0].0, "path": green})).is_err());
    assert!(ids.iter().all(|&id| linked_path(&s, id).unwrap().ends_with("first.png")));
}
