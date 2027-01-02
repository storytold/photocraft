//! #26919: Convert to Linked with several layers selected writes one linked file per selected
//! embedded smart object into a chosen folder in one history step, without overwriting existing
//! files, and refuses invalid layer names atomically before writing anything.

use std::path::Path;

use photocraft_doc::{Layer, LayerContent, LayerId, SmartObject, SmartSource};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::{EngineError, Session};

const TO_LINKED: &str = "layer.smartObjects.convertToLinked";

fn new_session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 32})).unwrap();
    s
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

fn add_pixel(s: &mut Session, name: &str, color: [f32; 4]) -> LayerId {
    let id = layer_id(&s.execute("layer.new.layer", json!({"name": name})).unwrap());
    paint_active(s, Rect::new(4, 4, 24, 16), color);
    id
}

fn add_embedded_smart(s: &mut Session, name: &str, color: [f32; 4]) -> LayerId {
    add_pixel(s, name, color);
    let id = layer_id(&s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap());
    rename_layer_direct(s, id, name);
    id
}

fn rename_layer_direct(s: &mut Session, id: LayerId, name: &str) {
    s.edit("rename", |doc, _| {
        doc.layer_mut(id).unwrap().name = name.to_string();
        Ok(())
    })
    .unwrap();
}

fn select_layers(s: &mut Session, ids: &[LayerId]) {
    for (i, id) in ids.iter().enumerate() {
        let params = if i == 0 { json!({"layer": id.0, "mode": "replace"}) } else { json!({"layer": id.0, "mode": "add"}) };
        s.execute("layer.select", params).unwrap();
    }
    let st = s.active().unwrap();
    assert_eq!(st.selected_layers().len(), ids.len());
    assert_eq!(st.active_layer, ids.last().copied());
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

fn history_count(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn make_png(dir: &Path, name: &str, colour: [u8; 3]) -> String {
    let px: Vec<u8> = (0..8 * 8).flat_map(|_| colour).collect();
    let img = photocraft_codecs::Image::from_u8(8, 8, photocraft_codecs::ChannelLayout::Rgb, px).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap()).unwrap();
    path.to_str().unwrap().to_string()
}

#[test]
fn several_embedded_smart_objects_link_to_separate_files_skipping_pixel_and_linked_layers() {
    let mut s = new_session();
    let src_dir = tempfile::tempdir().unwrap();
    let out_dir = tempfile::tempdir().unwrap();

    // Embedded .pcraft smart object
    let so_pixel = add_embedded_smart(&mut s, "SO-Pixel", [0.9, 0.2, 0.1, 1.0]);

    // Embedded .png smart object (via Replace Contents)
    let so_png = add_embedded_smart(&mut s, "SO-PNG", [0.1, 0.8, 0.2, 1.0]);
    let png_src = make_png(src_dir.path(), "small.png", [0, 180, 40]);
    s.execute("layer.smartObjects.replaceContents", json!({"layer": so_png.0, "path": png_src})).unwrap();
    rename_layer_direct(&mut s, so_png, "SO-PNG");

    // Already-linked smart object
    let already_linked = add_embedded_smart(&mut s, "Already-Linked", [0.2, 0.2, 0.9, 1.0]);
    let pre_linked_path = src_dir.path().join("pre-linked.pcraft");
    s.execute(TO_LINKED, json!({"layer": already_linked.0, "path": pre_linked_path.to_str().unwrap()})).unwrap();
    let pre_linked_before = layer(&s, already_linked);

    // Pixel layer (will be the active layer in the mixed selection)
    let pixel = add_pixel(&mut s, "Paint", [0.5, 0.5, 0.5, 1.0]);
    let pixel_before = layer(&s, pixel);

    // Select all 4 with the pixel layer active
    select_layers(&mut s, &[so_pixel, so_png, already_linked, pixel]);
    assert!(s.is_enabled(TO_LINKED), "Convert to Linked is enabled for a mixed selection with a pixel layer active");

    let before_steps = history_count(&s);
    let reply = s.execute(TO_LINKED, json!({"folder": out_dir.path().to_str().unwrap()})).unwrap();

    assert_eq!(history_count(&s), before_steps + 1, "one history state for all converted layers");
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Convert Smart Object to Linked"));

    let expected_pixel = out_dir.path().join("SO-Pixel.pcraft");
    let expected_png = out_dir.path().join("SO-PNG.png");
    assert!(expected_pixel.is_file(), "SO-Pixel.pcraft written");
    assert!(expected_png.is_file(), "SO-PNG.png written");
    assert!(!out_dir.path().join("Already-Linked.pcraft").exists(), "already-linked smart object skipped");
    assert!(!out_dir.path().join("Paint.pcraft").exists(), "pixel layer skipped");

    assert_eq!(linked_path(&s, so_pixel).as_deref(), Some(expected_pixel.to_str().unwrap()));
    assert_eq!(linked_path(&s, so_png).as_deref(), Some(expected_png.to_str().unwrap()));
    assert_eq!(layer(&s, already_linked), pre_linked_before, "already-linked layer unchanged");
    assert_eq!(layer(&s, pixel), pixel_before, "pixel layer unchanged");

    let instances = reply["instances"].as_array().unwrap();
    assert_eq!(instances.len(), 2);
}

#[test]
fn shared_copies_selected_together_get_separate_files_and_independent_contents() {
    let mut s = new_session();
    let out_dir = tempfile::tempdir().unwrap();

    let first = add_embedded_smart(&mut s, "SO-Pixel", [0.8, 0.3, 0.1, 1.0]);
    let second = layer_id(&s.execute("layer.duplicate", json!({})).unwrap());
    rename_layer_direct(&mut s, second, "SO-Pixel copy");
    let third_unselected = layer_id(&s.execute("layer.duplicate", json!({})).unwrap());
    rename_layer_direct(&mut s, third_unselected, "SO-Pixel third");

    let shared_cid = smart(&s, first).contents_id;
    assert_eq!(smart(&s, second).contents_id, shared_cid);
    assert_eq!(smart(&s, third_unselected).contents_id, shared_cid);

    // Open Edit Contents from `first` before converting `first` and `second`.
    s.execute("layer.smartObjects.editContents", json!({"layer": first.0})).unwrap();
    s.set_active(0);

    select_layers(&mut s, &[first, second]);
    s.execute(TO_LINKED, json!({"folder": out_dir.path().to_str().unwrap()})).unwrap();

    let path_a = out_dir.path().join("SO-Pixel.pcraft");
    let path_b = out_dir.path().join("SO-Pixel copy.pcraft");
    assert!(path_a.is_file());
    assert!(path_b.is_file());
    assert_eq!(linked_path(&s, first).as_deref(), Some(path_a.to_str().unwrap()));
    assert_eq!(linked_path(&s, second).as_deref(), Some(path_b.to_str().unwrap()));

    // No longer share contents with each other or with the unselected copy.
    let cid_a = smart(&s, first).contents_id;
    let cid_b = smart(&s, second).contents_id;
    assert_ne!(cid_a, cid_b);
    assert_ne!(cid_a, shared_cid);
    assert_ne!(cid_b, shared_cid);
    assert_eq!(smart(&s, third_unselected).contents_id, shared_cid);
    assert!(linked_path(&s, third_unselected).is_none(), "unselected copy stays embedded");

    // The open editor was re-pointed to the remaining embedded copy.
    assert_eq!(s.smart_links.len(), 1);
    assert_eq!(s.smart_links[0].layer, third_unselected);
}

#[test]
fn existing_files_are_never_overwritten_and_duplicate_names_deduplicate() {
    let mut s = new_session();
    let out_dir = tempfile::tempdir().unwrap();

    // Pre-populate existing files that must not be overwritten.
    let existing = out_dir.path().join("SO-Pixel.pcraft");
    let existing_1 = out_dir.path().join("SO-Pixel-1.pcraft");
    std::fs::write(&existing, b"original-0").unwrap();
    std::fs::write(&existing_1, b"original-1").unwrap();

    let a = add_embedded_smart(&mut s, "SO-Pixel", [1.0, 0.0, 0.0, 1.0]);
    let b = add_embedded_smart(&mut s, "SO-Pixel", [0.0, 0.0, 1.0, 1.0]);
    select_layers(&mut s, &[a, b]);

    s.execute(TO_LINKED, json!({"folder": out_dir.path().to_str().unwrap()})).unwrap();

    assert_eq!(std::fs::read(&existing).unwrap(), b"original-0", "existing file untouched");
    assert_eq!(std::fs::read(&existing_1).unwrap(), b"original-1", "existing -1 file untouched");

    let p_a = linked_path(&s, a).unwrap();
    let p_b = linked_path(&s, b).unwrap();
    assert_ne!(p_a, p_b, "duplicate layer names get distinct files");
    assert!(out_dir.path().join("SO-Pixel-2.pcraft").is_file());
    assert!(out_dir.path().join("SO-Pixel-3.pcraft").is_file());
}

#[test]
fn single_collision_writes_dash_one_without_overwriting() {
    let mut s = new_session();
    let out_dir = tempfile::tempdir().unwrap();
    let existing = out_dir.path().join("SO-Pixel.pcraft");
    std::fs::write(&existing, b"keep-existing").unwrap();

    let a = add_embedded_smart(&mut s, "SO-Pixel", [1.0, 0.0, 0.0, 1.0]);
    let b = add_embedded_smart(&mut s, "Other", [0.0, 1.0, 0.0, 1.0]);
    select_layers(&mut s, &[a, b]);

    s.execute(TO_LINKED, json!({"folder": out_dir.path().to_str().unwrap()})).unwrap();

    assert_eq!(std::fs::read(&existing).unwrap(), b"keep-existing");
    let dash_one = out_dir.path().join("SO-Pixel-1.pcraft");
    assert!(dash_one.is_file());
    assert_eq!(linked_path(&s, a).as_deref(), Some(dash_one.to_str().unwrap()));
    assert_eq!(linked_path(&s, b).as_deref(), Some(out_dir.path().join("Other.pcraft").to_str().unwrap()));
}

#[test]
fn one_undo_restores_all_layers_to_embedded_and_leaves_files_on_disk() {
    let mut s = new_session();
    let out_dir = tempfile::tempdir().unwrap();

    let first = add_embedded_smart(&mut s, "CopyA", [0.9, 0.1, 0.1, 1.0]);
    let second = layer_id(&s.execute("layer.duplicate", json!({})).unwrap());
    rename_layer_direct(&mut s, second, "CopyB");
    let third = add_embedded_smart(&mut s, "Solo", [0.1, 0.1, 0.9, 1.0]);

    let shared_before = smart(&s, first).contents_id;
    let doc_before = s.active().unwrap().doc.clone();
    let steps_before = history_count(&s);

    select_layers(&mut s, &[first, second, third]);
    s.execute(TO_LINKED, json!({"folder": out_dir.path().to_str().unwrap()})).unwrap();
    assert_eq!(history_count(&s), steps_before + 1);
    assert!(linked_path(&s, first).is_some() && linked_path(&s, second).is_some() && linked_path(&s, third).is_some());

    s.execute("edit.undo", json!({})).unwrap();
    assert!(linked_path(&s, first).is_none());
    assert!(linked_path(&s, second).is_none());
    assert!(linked_path(&s, third).is_none());
    assert_eq!(smart(&s, first).contents_id, shared_before);
    assert_eq!(smart(&s, second).contents_id, shared_before, "copies share contents again after undo");
    assert_eq!(s.active().unwrap().doc.layers, doc_before.layers);

    // Written files stay on disk after undo.
    assert!(out_dir.path().join("CopyA.pcraft").is_file());
    assert!(out_dir.path().join("CopyB.pcraft").is_file());
    assert!(out_dir.path().join("Solo.pcraft").is_file());

    // Redo links all three again.
    s.execute("edit.redo", json!({})).unwrap();
    assert!(linked_path(&s, first).is_some() && linked_path(&s, second).is_some() && linked_path(&s, third).is_some());
}

#[test]
fn invalid_layer_names_fail_atomically_and_write_nothing_anywhere() {
    let invalid_names = [
        "../escape",
        "sub/name",
        "sub\\name",
        "bad:name",
        "bad*name",
        "bad?name",
        "bad\"name",
        "bad<name",
        "bad>name",
        "bad|name",
        ".",
        "..",
        "",
        "   ",
        "CON",
        "nul",
        "bad\0name",
    ];

    for bad_name in invalid_names {
        for invalid_first in [false, true] {
            let mut s = new_session();
            let parent_dir = tempfile::tempdir().unwrap();
            let out_dir = parent_dir.path().join("chosen");
            std::fs::create_dir(&out_dir).unwrap();

            let lower = add_embedded_smart(&mut s, "Lower", [0.2, 0.7, 0.3, 1.0]);
            let upper = add_embedded_smart(&mut s, "Upper", [0.7, 0.2, 0.3, 1.0]);
            // Conversion validates from the top of the stack, regardless of click order.
            rename_layer_direct(&mut s, if invalid_first { upper } else { lower }, bad_name);
            select_layers(&mut s, &[lower, upper]);
            assert_eq!(s.active().unwrap().selected_layers(), &[lower, upper]);

            let doc_before = s.active().unwrap().doc.clone();
            let steps_before = history_count(&s);

            let err = s.execute(TO_LINKED, json!({"folder": out_dir.to_str().unwrap()})).unwrap_err().to_string();
            if !bad_name.is_empty() {
                assert!(err.contains(bad_name), "error must name the layer ({bad_name:?}): {err}");
            }
            assert_eq!(history_count(&s), steps_before, "no history state added for {bad_name:?}");
            assert_eq!(s.active().unwrap().doc.layers, doc_before.layers, "no layer changed for {bad_name:?}");
            assert_eq!(std::fs::read_dir(&out_dir).unwrap().count(), 0, "no file written in chosen folder for {bad_name:?}");
            assert_eq!(std::fs::read_dir(parent_dir.path()).unwrap().count(), 1, "nothing written outside chosen folder for {bad_name:?}");
        }
    }
}

#[test]
fn a_selected_group_with_a_smart_object_refuses_folder_conversion_of_the_selection() {
    let mut s = new_session();
    let out = tempfile::tempdir().unwrap();
    let a = add_embedded_smart(&mut s, "A", [0.8, 0.2, 0.1, 1.0]);
    let b = add_embedded_smart(&mut s, "B", [0.1, 0.2, 0.8, 1.0]);
    let inner = add_embedded_smart(&mut s, "Inner", [0.2, 0.8, 0.1, 1.0]);
    let group = layer_id(&s.execute("layer.groupLayers", json!({"layer": inner.0})).unwrap());

    let before = s.active().unwrap().doc.layers.clone();
    let steps_before = history_count(&s);
    for selection in [[a, b, group], [group, b, a]] {
        select_layers(&mut s, &selection);
        assert!(super::convert_to_linked_folder_targets(&s).is_none());
        let err = s.execute(TO_LINKED, json!({"folder": out.path().to_str().unwrap()})).unwrap_err().to_string();
        assert!(err.contains("a selected group holds Smart Objects"), "{err}");
        assert_eq!(s.active().unwrap().doc.layers, before);
        assert_eq!(history_count(&s), steps_before);
        assert_eq!(std::fs::read_dir(out.path()).unwrap().count(), 0);
    }

    let reply = s.execute(TO_LINKED, json!({"layer": a.0, "folder": out.path().to_str().unwrap()})).unwrap();
    assert_eq!(reply["instances"], json!([a.0]));
    assert!(linked_path(&s, a).is_some());
    assert!(linked_path(&s, b).is_none() && linked_path(&s, inner).is_none());
}

#[test]
fn bad_parameters_and_missing_embedded_layers_are_refused() {
    let mut s = new_session();
    let out_dir = tempfile::tempdir().unwrap();
    let so = add_embedded_smart(&mut s, "LayerA", [0.3, 0.3, 0.8, 1.0]);
    let steps_before = history_count(&s);

    // Passing both path and folder is refused.
    let both = s.execute(TO_LINKED, json!({"path": out_dir.path().join("a.pcraft").to_str().unwrap(), "folder": out_dir.path().to_str().unwrap()}));
    assert!(matches!(both, Err(EngineError::BadParams { .. })));

    // Empty folder is refused.
    assert!(matches!(s.execute(TO_LINKED, json!({"folder": ""})), Err(EngineError::BadParams { .. })));

    // Non-existent folder is refused without changing anything.
    let missing = out_dir.path().join("does-not-exist");
    assert!(s.execute(TO_LINKED, json!({"folder": missing.to_str().unwrap()})).is_err());
    assert_eq!(history_count(&s), steps_before);
    assert!(linked_path(&s, so).is_none());

    // Selection with only already-linked smart objects + pixel layer refuses folder conversion.
    let linked_file = out_dir.path().join("already.pcraft");
    s.execute(TO_LINKED, json!({"layer": so.0, "path": linked_file.to_str().unwrap()})).unwrap();
    let pixel = add_pixel(&mut s, "Pixel", [0.1, 0.1, 0.1, 1.0]);
    select_layers(&mut s, &[so, pixel]);
    let steps_after_link = history_count(&s);
    assert!(s.execute(TO_LINKED, json!({"folder": out_dir.path().to_str().unwrap()})).is_err());
    assert_eq!(history_count(&s), steps_after_link);
}

#[test]
fn a_relative_folder_is_linked_by_the_absolute_path_of_the_files_written() {
    for saved_elsewhere in [false, true] {
        let mut s = new_session();
        // Under the working directory, so the request can name the folder relatively whatever
        // drive the system temporary directory is on; removed when `base` drops.
        let cwd = std::env::current_dir().unwrap();
        let base = tempfile::tempdir_in(&cwd).unwrap();
        let out_dir = base.path().join("out");
        std::fs::create_dir(&out_dir).unwrap();
        if saved_elsewhere {
            let doc_dir = base.path().join("doc");
            std::fs::create_dir(&doc_dir).unwrap();
            s.active_mut().unwrap().path = Some(doc_dir.join("doc.pcraft").to_string_lossy().into_owned());
        }
        let a = add_embedded_smart(&mut s, "RelA", [0.9, 0.2, 0.1, 1.0]);
        let b = add_embedded_smart(&mut s, "RelB", [0.1, 0.2, 0.9, 1.0]);
        select_layers(&mut s, &[a, b]);

        let relative = out_dir.strip_prefix(&cwd).unwrap().to_str().unwrap().to_owned();
        assert!(Path::new(&relative).is_relative(), "{relative}");
        let reply = s.execute(TO_LINKED, json!({"folder": relative})).unwrap();

        for (id, name) in [(a, "RelA.pcraft"), (b, "RelB.pcraft")] {
            let written = out_dir.join(name);
            assert!(written.is_file(), "{name} written (saved elsewhere: {saved_elsewhere})");
            let stored = linked_path(&s, id).unwrap();
            assert!(Path::new(&stored).is_absolute(), "stored link is absolute: {stored}");
            assert_eq!(std::fs::canonicalize(&stored).unwrap(), std::fs::canonicalize(&written).unwrap(), "the link names the file just written");
            // The layer reads back the file just written, wherever the document is.
            let (_, bytes) = super::contents::contents_of(&s.active().unwrap().doc, id).unwrap();
            assert_eq!(bytes.as_slice(), std::fs::read(&written).unwrap());
        }
        assert!(reply["paths"].as_array().unwrap().iter().all(|p| Path::new(p.as_str().unwrap()).is_absolute()), "{reply}");
    }
}

#[test]
fn a_folder_check_accepts_a_unicode_folder_and_refuses_a_file() {
    let base = tempfile::tempdir().unwrap();
    let fine = base.path().join("fine");
    std::fs::create_dir(&fine).unwrap();
    assert_eq!(super::contents::require_unicode_folder(fine.clone(), "fine").unwrap(), fine);
    let file = base.path().join("file.txt");
    std::fs::write(&file, b"x").unwrap();
    assert!(super::contents::require_unicode_folder(file, "file.txt").is_err());
}

#[test]
fn rollback_removes_only_the_files_this_conversion_still_owns() {
    let dir = tempfile::tempdir().unwrap();
    let mut files = Vec::new();
    for name in ["kept.png", "replaced.png", "gone.png"] {
        let path = dir.path().join(name);
        photocraft_format::write_export_noreplace(&path, b"first").unwrap();
        files.push(super::contents::PublishedFile::new(path));
    }
    // A sync client or another editor puts a file of the same size and name in place of one output.
    let replaced = dir.path().join("replaced.png");
    let other = dir.path().join("replacement.tmp");
    std::fs::write(&other, b"other").unwrap();
    std::fs::rename(&other, &replaced).unwrap();
    std::fs::remove_file(dir.path().join("gone.png")).unwrap();

    let left = super::contents::rollback_published(&files);

    assert!(!dir.path().join("kept.png").exists(), "an untouched output is removed");
    assert_eq!(std::fs::read(&replaced).unwrap(), b"other", "the replacement is preserved");
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(left[0].contains("replaced.png"), "the file left is reported: {left:?}");
}

#[test]
fn a_refused_folder_conversion_leaves_a_floating_selection_floating() {
    let mut s = new_session();
    let out_dir = tempfile::tempdir().unwrap();
    let so = add_embedded_smart(&mut s, "bad/name", [0.2, 0.7, 0.3, 1.0]);
    add_pixel(&mut s, "Paint", [0.5, 0.5, 0.5, 1.0]);
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 10, "height": 8})).unwrap();
    s.execute("select.float", json!({"dx": 3, "dy": 0})).unwrap();
    let steps_before = history_count(&s);
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some());

    // A name that can't be a file, a folder that isn't there, and a single file that can't be written.
    let missing = out_dir.path().join("missing");
    for params in [
        json!({"layer": so.0, "folder": out_dir.path().to_str().unwrap()}),
        json!({"layer": so.0, "folder": missing.to_str().unwrap()}),
        json!({"layer": so.0, "path": out_dir.path().to_str().unwrap()}),
    ] {
        assert!(s.execute(TO_LINKED, params.clone()).is_err(), "{params}");
        let st = s.active().unwrap();
        assert!(crate::float_cmds::floating(st).is_some(), "the piece is still floating after {params}");
        assert_eq!(st.history.past_len(), steps_before, "no history step after {params}");
    }
    assert!(linked_path(&s, so).is_none());
    assert_eq!(std::fs::read_dir(out_dir.path()).unwrap().count(), 0);
}

/// A document whose one smart object embeds a PhotoCraft document, saved as PSD and opened: the
/// contents stay in the PSD's linked-layer block, addressed by an identifier.
fn reopened_psd() -> photocraft_doc::Document {
    use photocraft_doc::{Affine, ColorMode, Document, SampleType, Surface};
    let mut contents = Document::new("contents", photocraft_geom::Size::new(2, 2), ColorMode::Rgb, SampleType::U8);
    let mut pixels = Surface::new(contents.pixel_format());
    pixels.fill_rect(contents.bounds(), &[0.5, 0.5, 0.5, 1.0]);
    contents.layers.push(Layer::new("pixels", LayerContent::Raster(pixels.clone())));
    let bytes = photocraft_format::save_to_bytes(&contents, &Default::default()).unwrap();
    let source = SmartSource::Embedded { file_name: "contents.pcraft".into(), bytes: std::sync::Arc::new(bytes) };
    let mut doc = Document::new("smart", photocraft_geom::Size::new(4, 4), ColorMode::Rgb, SampleType::U8);
    doc.layers.push(Layer::new("Smart", LayerContent::Smart(SmartObject::new(source, Affine::IDENTITY, Some(pixels)))));
    let out = photocraft_io::export(&doc, "psd", &photocraft_io::ExportOptions::default()).unwrap();
    photocraft_io::import("reopened.psd", &out.bytes).unwrap().document
}

fn psd_uuid(doc: &photocraft_doc::Document) -> String {
    match &doc.layers[0].content {
        LayerContent::Smart(sm) => match &sm.source {
            SmartSource::Linked { path } => path.clone(),
            SmartSource::Embedded { .. } => panic!("PSD import keeps the identifier as the path"),
        },
        _ => panic!("not a smart object"),
    }
}

/// Makes the embedded item declare more payload than the block holds, as a cut-off file does.
fn declare_missing_payload(doc: &mut photocraft_doc::Document, uuid: &str) {
    let mut pascal = vec![u8::try_from(uuid.len()).unwrap()];
    pascal.extend(uuid.as_bytes());
    let (_, _, data) = doc.metadata.psd_global_blocks.iter_mut().find(|(_, k, _)| k == b"lnk2").unwrap();
    let mut bytes = data.as_ref().clone();
    let item = bytes.windows(pascal.len()).position(|w| w == pascal.as_slice()).unwrap() - 8;
    assert_eq!(&bytes[item..item + 4], b"liFD");
    let name_at = item + 8 + pascal.len();
    let units = u32::from_be_bytes(bytes[name_at..name_at + 4].try_into().unwrap()) as usize;
    let len_at = name_at + 4 + units * 2 + 8;
    let declared = u64::from_be_bytes(bytes[len_at..len_at + 8].try_into().unwrap());
    bytes[len_at..len_at + 8].copy_from_slice(&(declared + 1_000_000).to_be_bytes());
    *data = std::sync::Arc::new(bytes);
}

#[test]
fn an_embedded_psd_source_with_missing_contents_never_reads_its_identifier_from_disk() {
    let mut doc = reopened_psd();
    let uuid = psd_uuid(&doc);
    declare_missing_payload(&mut doc, &uuid);
    assert!(photocraft_io::linked::embedded_file_name(&doc.metadata, &uuid).is_some(), "the header is there");
    assert!(photocraft_io::linked::embedded_payload(&doc.metadata, &uuid).is_none(), "the payload is not");

    let base = tempfile::tempdir().unwrap();
    let out_dir = base.path().join("out");
    std::fs::create_dir(&out_dir).unwrap();
    // A readable local file named like the identifier, where a relative path would be looked up.
    make_png(base.path(), &uuid, [10, 20, 30]);

    let mut s = crate::session();
    s.add_document(doc, Some(base.path().join("doc.psd").to_string_lossy().into_owned()));
    let id = s.active().unwrap().doc.layers[0].id;
    let before = s.active().unwrap().doc.layers.clone();
    let steps_before = history_count(&s);

    let err = s.execute(TO_LINKED, json!({"layer": id.0, "folder": out_dir.to_str().unwrap()})).unwrap_err().to_string();
    assert!(err.contains("Smart"), "the error names the layer: {err}");
    assert_eq!(std::fs::read_dir(&out_dir).unwrap().count(), 0, "no local file was copied");
    assert_eq!(s.active().unwrap().doc.layers, before);
    assert_eq!(history_count(&s), steps_before);
}

#[test]
fn copies_of_one_embedded_psd_source_are_written_from_the_document_as_separate_files() {
    let mut s = crate::session();
    s.add_document(reopened_psd(), None);
    let first = s.active().unwrap().doc.layers[0].id;
    let second = layer_id(&s.execute("layer.duplicate", json!({"layer": first.0})).unwrap());
    let uuid = psd_uuid(&s.active().unwrap().doc);
    let payload = photocraft_io::linked::embedded_payload(&s.active().unwrap().doc.metadata, &uuid).unwrap().1.to_vec();
    select_layers(&mut s, &[first, second]);
    let out_dir = tempfile::tempdir().unwrap();

    s.execute(TO_LINKED, json!({"folder": out_dir.path().to_str().unwrap()})).unwrap();

    let files: Vec<_> = std::fs::read_dir(out_dir.path()).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(files.len(), 2, "one file per copy: {files:?}");
    assert!(files.iter().all(|f| std::fs::read(f).unwrap() == payload), "each file holds the embedded contents");
    assert_ne!(smart(&s, first).contents_id, smart(&s, second).contents_id, "each copy has contents of its own");
    assert_ne!(linked_path(&s, first), linked_path(&s, second));
}
