//! #26928: Convert to Linked suggests `.psb` for a smart object made from layers and exports
//! PhotoCraft contents in the target format. `.pcraft` targets and sources in other formats
//! keep their byte-for-byte behaviour.

use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{FilterLayer, Layer, LayerContent, LayerId, SmartObject, SmartSource};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const TO_LINKED: &str = "layer.smartObjects.convertToLinked";
const PSB_MAGIC: &[u8; 6] = b"8BPS\x00\x02";

fn temp_dir(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(&format!("pc-convert-to-linked-psb-{name}-")).tempdir().unwrap()
}

fn layer_id(r: &Value) -> LayerId {
    LayerId(r["layer"].as_u64().unwrap())
}

fn smart(s: &Session, id: LayerId) -> SmartObject {
    match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Smart(sm) => sm.clone(),
        other => panic!("not a smart object: {}", other.kind_name()),
    }
}

fn flat(s: &Session) -> Vec<[f32; 4]> {
    let doc = &s.active().unwrap().doc;
    photocraft_compose::render(doc, doc.bounds()).px.clone()
}

fn max_diff(a: &[[f32; 4]], b: &[[f32; 4]]) -> f32 {
    a.iter().zip(b).flat_map(|(p, q)| (0..4).map(move |c| (p[c] - q[c]).abs())).fold(0.0f32, f32::max)
}

fn make_converted_single(name: &str, mode: &str, depth: u32, dpi: f32) -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "mode": mode, "depth": depth, "resolution": dpi})).unwrap();
    let id = layer_id(&s.execute("layer.new.layer", json!({"name": name})).unwrap());
    s.edit("paint", |doc, _| {
        let fmt = doc.pixel_format();
        let px: Vec<f32> = match fmt.channels() {
            2 => vec![0.6, 1.0],
            4 => vec![0.8, 0.25, 0.1, 1.0],
            5 => vec![0.2, 0.6, 0.7, 0.1, 1.0],
            n => vec![0.5; n],
        };
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::new(4, 5, 28, 23), &px);
        Ok(())
    })
    .unwrap();
    let smart_id = layer_id(&s.execute("layer.smartObjects.convertToSmartObject", json!({"layer": id.0})).unwrap());
    (s, smart_id)
}

#[test]
fn converted_single_layer_suggests_psb_writes_real_psb_and_undoes_cleanly() {
    let dir = temp_dir("single");
    for (mode, expected_mode, depth, expected_depth, dpi) in [
        ("rgb", ColorMode::Rgb, 8, SampleType::U8, 72.0),
        ("rgb", ColorMode::Rgb, 16, SampleType::U16, 150.0),
        ("grayscale", ColorMode::Grayscale, 8, SampleType::U8, 300.0),
        ("cmyk", ColorMode::Cmyk, 8, SampleType::U8, 120.0),
    ] {
        let (mut s, id) = make_converted_single("SO-Pixel", mode, depth, dpi);
        let doc = &s.active().unwrap().doc;
        let (stored_name, stored_bytes) = super::contents_of(doc, id).unwrap();
        assert_eq!(super::suggested_file_name(doc, id, &stored_name, &stored_bytes), "SO-Pixel.psb", "{mode}/{depth}");
        assert!(smart(&s, id).from_layers, "converted layer is marked from_layers");

        let before_flat = flat(&s);
        let before_layer = s.active().unwrap().doc.layer(id).unwrap().clone();
        let before_transform = smart(&s, id).transform;
        let states_before = s.active().unwrap().history.past_len();

        let out = dir.path().join(format!("SO-Pixel-{mode}-{depth}.psb"));
        let out_str = out.to_str().unwrap().to_string();
        let r = s.execute(TO_LINKED, json!({"layer": id.0, "path": out_str})).unwrap();
        assert_eq!(r["layer"], json!(id.0));

        // Written file is a real PSB, not PhotoCraft's zip format.
        let disk = std::fs::read(&out).unwrap();
        assert!(disk.starts_with(PSB_MAGIC), "{mode}/{depth}: expected PSB header, got {:?}", &disk[..disk.len().min(8)]);
        assert!(!photocraft_format::is_pcraft(&disk), "{mode}/{depth}: .psb must not contain .pcraft");

        // Reopening the PSB preserves size, resolution, mode, depth and layers.
        let opened = super::decode_source("SO-Pixel.psb", &disk).unwrap();
        assert_eq!((opened.size.width, opened.size.height), (24, 18), "{mode}/{depth}");
        assert!((opened.resolution_dpi - dpi).abs() < 1e-2, "{mode}/{depth}: dpi {}", opened.resolution_dpi);
        assert_eq!(opened.mode, expected_mode, "{mode}/{depth}");
        assert_eq!(opened.depth, expected_depth, "{mode}/{depth}");
        assert_eq!(opened.layers.len(), 1, "{mode}/{depth}");
        assert_eq!(opened.layers[0].name, "SO-Pixel", "{mode}/{depth}");

        // Layer links to the PSB, looks the same, in one history state.
        let after_sm = smart(&s, id);
        assert_eq!(after_sm.source, SmartSource::Linked { path: out_str });
        assert_eq!(after_sm.transform, before_transform);
        assert!(!after_sm.from_layers, "linked smart object is no longer from_layers");
        assert!(max_diff(&flat(&s), &before_flat) <= 1.0 / 255.0 + 1e-5, "{mode}/{depth}: pixels changed");
        let after_layer = s.active().unwrap().doc.layer(id).unwrap();
        assert_eq!(after_layer.name, before_layer.name);
        assert_eq!(after_layer.visible, before_layer.visible);
        assert_eq!(after_layer.locks, before_layer.locks);
        assert_eq!(s.active().unwrap().history.past_len(), states_before + 1, "one history state");
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Convert Smart Object to Linked"));

        // Undo re-embeds the original contents and restores from_layers.
        s.execute("edit.undo", json!({})).unwrap();
        let undone_sm = smart(&s, id);
        assert!(matches!(undone_sm.source, SmartSource::Embedded { .. }));
        assert!(undone_sm.from_layers, "undo restores from_layers");
        let (_, undone_bytes) = super::contents_of(&s.active().unwrap().doc, id).unwrap();
        assert_eq!(undone_bytes, stored_bytes);
    }
}

#[test]
fn converted_multiple_layers_writes_layered_psb_and_survives_pcraft_roundtrip() {
    let dir = temp_dir("multi");
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 36, "resolution": 144.0})).unwrap();
    let bottom = layer_id(&s.execute("layer.new.layer", json!({"name": "Bottom"})).unwrap());
    let top = layer_id(&s.execute("layer.new.layer", json!({"name": "Top"})).unwrap());
    s.edit("paint", |doc, _| {
        doc.layer_mut(bottom).unwrap().surface_mut().unwrap().fill_rect(Rect::new(2, 2, 20, 20), &[1.0, 0.0, 0.0, 1.0]);
        doc.layer_mut(top).unwrap().surface_mut().unwrap().fill_rect(Rect::new(10, 10, 30, 28), &[0.0, 0.0, 1.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.select", json!({"layers": [bottom.0, top.0]})).unwrap();
    let id = layer_id(&s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap());

    // Save the parent document to .pcraft and reopen: from_layers survives the round trip.
    let saved = photocraft_format::save_to_bytes(&s.active().unwrap().doc, &Default::default()).unwrap();
    let reopened = photocraft_format::load_from_bytes(&saved).unwrap();
    let mut s2 = crate::session();
    s2.add_document(reopened, None);
    let doc = &s2.active().unwrap().doc;
    let (stored_name, stored_bytes) = super::contents_of(doc, id).unwrap();
    assert_eq!(super::suggested_file_name(doc, id, &stored_name, &stored_bytes), "Top.psb");

    let before = flat(&s2);
    let out = dir.path().join("Top.psb");
    s2.execute(TO_LINKED, json!({"layer": id.0, "path": out.to_str().unwrap()})).unwrap();
    let disk = std::fs::read(&out).unwrap();
    assert!(disk.starts_with(PSB_MAGIC));
    let opened = super::decode_source("Top.psb", &disk).unwrap();
    assert_eq!((opened.size.width, opened.size.height), (28, 26));
    assert!((opened.resolution_dpi - 144.0).abs() < 1e-2);
    let names: Vec<&str> = opened.layers.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, vec!["Bottom", "Top"]);
    assert!(max_diff(&flat(&s2), &before) <= 1.0 / 255.0 + 1e-5);
}

#[test]
fn psb_export_warnings_are_reported_in_command_result() {
    let dir = temp_dir("warnings");
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
    let px = layer_id(&s.execute("layer.new.layer", json!({"name": "Base"})).unwrap());
    let filter_id = s
        .edit("add layers", |doc, _| {
            doc.layer_mut(px).unwrap().surface_mut().unwrap().fill_rect(Rect::new(2, 2, 20, 18), &[0.2, 0.7, 0.3, 1.0]);
            let fl = Layer::new("MyFilter", LayerContent::Filter(FilterLayer { command: "filter.blur.gaussianBlur".into(), params: json!({"radius": 2.0}) }));
            let fid = fl.id;
            doc.layers.push(fl);
            Ok(fid)
        })
        .unwrap();
    s.execute("layer.select", json!({"layers": [px.0, filter_id.0]})).unwrap();
    let id = layer_id(&s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap());

    let out = dir.path().join("WithFilter.psb");
    let r = s.execute(TO_LINKED, json!({"layer": id.0, "path": out.to_str().unwrap()})).unwrap();
    let warnings: Vec<&str> = r["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(warnings.iter().any(|w| w.contains("filter layers are not saved in PSD")), "expected PSB export warning, got {warnings:?}");
    let disk = std::fs::read(&out).unwrap();
    assert!(disk.starts_with(PSB_MAGIC));
}

#[test]
fn placed_pcraft_suggests_pcraft_keeps_bytes_for_pcraft_and_converts_for_psb() {
    let dir = temp_dir("placed-pcraft");
    // Build a standalone .pcraft file on disk.
    let mut inner = crate::session();
    inner.execute("file.new", json!({"width": 20, "height": 16})).unwrap();
    inner.execute("layer.new.layer", json!({"name": "Art"})).unwrap();
    inner
        .edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 20, 16), &[0.1, 0.5, 0.9, 1.0]);
            Ok(())
        })
        .unwrap();
    let pcraft_bytes = photocraft_format::save_to_bytes(&inner.active().unwrap().doc, &Default::default()).unwrap();
    let src_path = dir.path().join("placed.pcraft");
    std::fs::write(&src_path, &pcraft_bytes).unwrap();

    // Place Embedded as a smart object: from_layers must be false, and suggested name stays .pcraft.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    let id = layer_id(&s.execute("file.placeEmbedded", json!({"path": src_path.to_str().unwrap(), "smartObject": true})).unwrap());
    assert!(!smart(&s, id).from_layers, "placed .pcraft is not from_layers");
    let (stored_name, stored_bytes) = super::contents_of(&s.active().unwrap().doc, id).unwrap();
    assert_eq!(super::suggested_file_name(&s.active().unwrap().doc, id, &stored_name, &stored_bytes), "placed.pcraft");

    // Saving a placed .pcraft as .pcraft writes it byte for byte.
    let out_pcraft = dir.path().join("out.pcraft");
    s.execute(TO_LINKED, json!({"layer": id.0, "path": out_pcraft.to_str().unwrap()})).unwrap();
    assert_eq!(std::fs::read(&out_pcraft).unwrap(), pcraft_bytes);

    // Undo and save the same placed .pcraft to a .PSB path: a .psb file never holds .pcraft bytes.
    s.execute("edit.undo", json!({})).unwrap();
    let out_psb = dir.path().join("out.PSB");
    s.execute(TO_LINKED, json!({"layer": id.0, "path": out_psb.to_str().unwrap()})).unwrap();
    let disk = std::fs::read(&out_psb).unwrap();
    assert!(disk.starts_with(PSB_MAGIC), ".PSB path must contain real PSB bytes");
    assert!(!photocraft_format::is_pcraft(&disk));
}

#[test]
fn placed_png_and_psd_are_still_written_byte_for_byte() {
    let dir = temp_dir("placed-raw");
    let px: Vec<u8> = (0..10 * 8).flat_map(|_| [200u8, 40, 20]).collect();
    let img = photocraft_codecs::Image::from_u8(10, 8, photocraft_codecs::ChannelLayout::Rgb, px).unwrap();
    let png_bytes = photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap();
    let png_src = dir.path().join("sample.png");
    std::fs::write(&png_src, &png_bytes).unwrap();

    let mut psd_doc = crate::session();
    psd_doc.execute("file.new", json!({"width": 12, "height": 10})).unwrap();
    let psd_bytes = photocraft_io::export(&psd_doc.active().unwrap().doc, "psd", &Default::default()).unwrap().bytes;
    let psd_src = dir.path().join("sample.psd");
    std::fs::write(&psd_src, &psd_bytes).unwrap();

    for (src, expected_bytes, out_names) in [(&png_src, &png_bytes, ["linked.png", "wrong.psb"]), (&psd_src, &psd_bytes, ["linked.psd", "wrong.png"])] {
        for out_name in out_names {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
            let id = layer_id(&s.execute("file.placeEmbedded", json!({"path": src.to_str().unwrap(), "smartObject": true})).unwrap());
            let out = dir.path().join(out_name);
            s.execute(TO_LINKED, json!({"layer": id.0, "path": out.to_str().unwrap()})).unwrap();
            assert_eq!(std::fs::read(&out).unwrap(), *expected_bytes, "{out_name} must be byte-for-byte identical");
        }
    }
}

#[test]
fn converted_layer_with_pcraft_path_still_writes_pcraft() {
    let dir = temp_dir("keep-pcraft");
    let dotted_dir = dir.path().join("project.v1");
    std::fs::create_dir(&dotted_dir).unwrap();
    let (mut s, id) = make_converted_single("SO-Pixel", "rgb", 8, 72.0);
    let (_, original_bytes) = super::contents_of(&s.active().unwrap().doc, id).unwrap();
    for name in ["SO-Pixel.PCRAFT", "SO-Pixel"] {
        let out = dotted_dir.join(name);
        s.execute(TO_LINKED, json!({"layer": id.0, "path": out.to_str().unwrap()})).unwrap();
        let disk = std::fs::read(&out).unwrap();
        assert!(photocraft_format::is_pcraft(&disk));
        assert_eq!(disk, *original_bytes);
        s.execute("edit.undo", json!({})).unwrap();
    }
}

#[test]
fn converted_layer_exports_psd_and_dotfile_psb() {
    let dir = temp_dir("target-format");
    let (mut s, id) = make_converted_single("SO-Pixel", "rgb", 8, 72.0);
    for (name, header) in [("x.psd", b"8BPS\x00\x01"), (".psb", PSB_MAGIC)] {
        let path = dir.path().join(name);
        s.execute(TO_LINKED, json!({"layer": id.0, "path": path.to_str().unwrap()})).unwrap();
        assert!(std::fs::read(&path).unwrap().starts_with(header), "wrong format for {name}");
        s.execute("edit.undo", json!({})).unwrap();
    }
}

#[test]
fn unfamiliar_extension_keeps_the_stored_bytes() {
    let dir = temp_dir("unknown-ext");
    let (mut s, id) = make_converted_single("SO-Pixel", "rgb", 8, 72.0);
    let (_, original_bytes) = super::contents_of(&s.active().unwrap().doc, id).unwrap();
    for name in ["layer.bak", "contents.zip", "Logo v1.2", "x.xcf"] {
        let path = dir.path().join(name);
        s.execute(TO_LINKED, json!({"layer": id.0, "path": path.to_str().unwrap()})).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), *original_bytes, "stored bytes for {name}");
        assert!(matches!(smart(&s, id).source, SmartSource::Linked { .. }), "linked for {name}");
        s.execute("edit.undo", json!({})).unwrap();
    }
}

#[test]
fn unwritable_psb_returns_error_and_leaves_layer_embedded() {
    let dir = temp_dir("err");
    let (mut s, id) = make_converted_single("SO-Pixel", "rgb", 8, 72.0);
    let before = s.active().unwrap().doc.layer(id).unwrap().clone();
    let states_before = s.active().unwrap().history.past_len();

    let blocker = dir.path().join("blocker");
    std::fs::write(&blocker, b"not a directory").unwrap();
    let unwritable = blocker.join("SO-Pixel.psb");
    let err = s.execute(TO_LINKED, json!({"layer": id.0, "path": unwritable.to_str().unwrap()}));
    assert!(err.is_err(), "writing under a regular file must fail");
    assert_eq!(s.active().unwrap().doc.layer(id).unwrap(), &before, "layer stays embedded and unchanged");
    assert_eq!(s.active().unwrap().history.past_len(), states_before, "no history state added on failure");
}

#[test]
fn converted_nested_relative_link_resolves_against_source_document() {
    let dir = temp_dir("rel-link");
    let doc_dir = dir.path().join("project");
    let out_dir = dir.path().join("export");
    std::fs::create_dir_all(&doc_dir).unwrap();
    std::fs::create_dir_all(&out_dir).unwrap();

    let px: Vec<u8> = (0..8 * 8).flat_map(|_| [220u8, 40, 30]).collect();
    let img = photocraft_codecs::Image::from_u8(8, 8, photocraft_codecs::ChannelLayout::Rgb, px).unwrap();
    let png_bytes = photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap();
    let art = doc_dir.join("nested.png");
    std::fs::write(&art, &png_bytes).unwrap();

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 24})).unwrap();
    let inner_id = layer_id(&s.execute("file.placeLinked", json!({"path": art.to_str().unwrap()})).unwrap());
    s.saved_to(doc_dir.join("parent.pcraft").to_string_lossy().into_owned());
    s.execute("layer.smartObjects.relinkToFile", json!({"layer": inner_id.0, "path": "nested.png"})).unwrap();

    let outer_id = layer_id(&s.execute("layer.smartObjects.convertToSmartObject", json!({"layer": inner_id.0})).unwrap());
    let out = out_dir.join("Outer.psb");
    let r = s.execute(TO_LINKED, json!({"layer": outer_id.0, "path": out.to_str().unwrap()})).unwrap();
    let warnings: Vec<&str> = r["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(!warnings.iter().any(|w| w.contains("written as pixels")), "nested relative link must not be rasterized: {warnings:?}");

    let disk = std::fs::read(&out).unwrap();
    assert!(disk.starts_with(PSB_MAGIC));
    let opened = super::decode_source("Outer.psb", &disk).unwrap();
    assert_eq!(opened.layers.len(), 1);
    assert!(matches!(opened.layers[0].content, LayerContent::Smart(_)), "nested smart object should remain editable in PSB");
}

#[test]
fn placed_nested_relative_link_without_origin_ignores_parent_document() {
    let dir = temp_dir("placed-no-origin");
    let source_dir = dir.path().join("source");
    let parent_dir = dir.path().join("parent");
    std::fs::create_dir(&source_dir).unwrap();
    std::fs::create_dir(&parent_dir).unwrap();
    let png = |color: [u8; 3]| {
        let img = photocraft_codecs::Image::from_u8(8, 8, photocraft_codecs::ChannelLayout::Rgb, color.repeat(64)).unwrap();
        photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap()
    };
    let art = source_dir.join("nested.png");
    std::fs::write(&art, png([220, 40, 30])).unwrap();
    let unrelated = png([30, 40, 220]);
    std::fs::write(parent_dir.join("nested.png"), &unrelated).unwrap();

    let mut inner = crate::session();
    inner.execute("file.new", json!({"width": 24, "height": 24})).unwrap();
    let inner_id = layer_id(&inner.execute("file.placeLinked", json!({"path": art.to_str().unwrap()})).unwrap());
    let source = source_dir.join("inner.pcraft");
    inner.saved_to(source.to_str().unwrap().to_owned());
    inner.execute("layer.smartObjects.relinkToFile", json!({"layer": inner_id.0, "path": "nested.png"})).unwrap();
    let contents = photocraft_format::save_to_bytes(&inner.active().unwrap().doc, &Default::default()).unwrap();
    std::fs::write(&source, contents).unwrap();

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 24})).unwrap();
    s.saved_to(parent_dir.join("parent.pcraft").to_str().unwrap().to_owned());
    let id = layer_id(&s.execute("file.placeEmbedded", json!({"path": source.to_str().unwrap(), "smartObject": true})).unwrap());
    // Origins last for the session only: a reopened parent has none.
    s.smart_origins.clear();
    for (command, name) in [(TO_LINKED, "linked.psb"), ("layer.smartObjects.exportContents", ".psb")] {
        let out = parent_dir.join(name);
        s.execute(command, json!({"layer": id.0, "path": out.to_str().unwrap()})).unwrap();
        let disk = std::fs::read(&out).unwrap();
        assert!(disk.starts_with(PSB_MAGIC), "{command} should export PSB");
        let opened = super::decode_source(name, &disk).unwrap();
        for layer in &opened.layers {
            if matches!(layer.content, LayerContent::Smart(_)) {
                let (_, embedded) = super::contents_of(&opened, layer.id).unwrap();
                assert_ne!(*embedded, unrelated, "{command} must not embed the parent's unrelated file");
            }
        }
        if command == TO_LINKED {
            s.execute("edit.undo", json!({})).unwrap();
        }
    }
}

#[test]
fn backslash_is_a_filename_character_on_unix() {
    // Only where `/` is the separator is a backslash part of the file name.
    if std::path::MAIN_SEPARATOR != '/' {
        return;
    }
    let dir = temp_dir("backslash-name");
    let (mut s, id) = make_converted_single("SO-Pixel", "rgb", 8, 72.0);
    // One file name with a dot and a backslash: the exporter still picks PNG from it.
    let out = dir.path().join("art.v1\\png");
    s.execute("layer.smartObjects.exportContents", json!({"layer": id.0, "path": out.to_str().unwrap()})).unwrap();
    assert!(std::fs::read(&out).unwrap().starts_with(b"\x89PNG"));
}

#[test]
fn placed_nested_relative_link_uses_recorded_origin_for_both_exports() {
    let dir = temp_dir("placed-rel-link");
    let source_dir = dir.path().join("source");
    let parent_dir = dir.path().join("parent");
    std::fs::create_dir(&source_dir).unwrap();
    std::fs::create_dir(&parent_dir).unwrap();
    let png = |color: [u8; 3]| {
        let img = photocraft_codecs::Image::from_u8(8, 8, photocraft_codecs::ChannelLayout::Rgb, color.repeat(64)).unwrap();
        photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap()
    };
    let art = source_dir.join("nested.png");
    let source_png = png([220, 40, 30]);
    std::fs::write(&art, &source_png).unwrap();
    std::fs::write(parent_dir.join("nested.png"), png([30, 40, 220])).unwrap();

    let mut inner = crate::session();
    inner.execute("file.new", json!({"width": 24, "height": 24})).unwrap();
    let inner_id = layer_id(&inner.execute("file.placeLinked", json!({"path": art.to_str().unwrap()})).unwrap());
    let source = source_dir.join("inner.pcraft");
    inner.saved_to(source.to_str().unwrap().to_owned());
    inner.execute("layer.smartObjects.relinkToFile", json!({"layer": inner_id.0, "path": "nested.png"})).unwrap();
    let contents = photocraft_format::save_to_bytes(&inner.active().unwrap().doc, &Default::default()).unwrap();
    std::fs::write(&source, contents).unwrap();

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 24})).unwrap();
    s.saved_to(parent_dir.join("parent.pcraft").to_str().unwrap().to_owned());
    let id = layer_id(&s.execute("file.placeEmbedded", json!({"path": source.to_str().unwrap(), "smartObject": true})).unwrap());
    for (command, name) in [(TO_LINKED, "linked.psb"), ("layer.smartObjects.exportContents", ".psb")] {
        let out = parent_dir.join(name);
        s.execute(command, json!({"layer": id.0, "path": out.to_str().unwrap()})).unwrap();
        let disk = std::fs::read(&out).unwrap();
        assert!(disk.starts_with(PSB_MAGIC), "{command} should export PSB");
        let opened = super::decode_source(name, &disk).unwrap();
        let nested = opened.layers.iter().find(|layer| matches!(layer.content, LayerContent::Smart(_))).expect("nested smart object should remain editable");
        let (_, embedded) = super::contents_of(&opened, nested.id).unwrap();
        assert_eq!(*embedded, source_png, "{command} should embed the file beside the placed document");
        if command == TO_LINKED {
            s.execute("edit.undo", json!({})).unwrap();
        }
    }
}
