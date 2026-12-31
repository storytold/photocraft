//! #27006: saving the edited contents of an embedded PNG keeps them a PNG, so Export Contents gives one. Contents a PNG
//! can't hold and every other source are stored in PhotoCraft's own format.

use std::sync::Arc;

use photocraft_doc::{AlphaChannel, Color, ColorMode, Document, Layer, LayerId, SampleType, Size};
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;
use crate::smart_cmds::{contents_of, decode_source};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

/// The measured source: 100 × 60 px of (200, 30, 30) at 72 ppi.
fn red() -> Document {
    let colour = Color::rgb(200.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0);
    Document::with_background("red", Size::new(100, 60), ColorMode::Rgb, SampleType::U8, colour)
}

/// Writes `doc` into `dir` under `name`, in the format of its extension.
fn write(dir: &tempfile::TempDir, name: &str, doc: &Document) -> String {
    let path = dir.path().join(name).to_str().unwrap().to_string();
    std::fs::write(&path, photocraft_io::export(doc, name, &Default::default()).unwrap().bytes).unwrap();
    path
}

/// A document with a file placed by `command`, and the placed layer.
fn placed(command: &str, params: serde_json::Value) -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 120})).unwrap();
    let id = s.execute(command, params).unwrap()["layer"].as_u64().unwrap();
    (s, LayerId(id))
}

fn embedded(doc: &Document) -> (Session, LayerId) {
    let dir = tempfile::tempdir().unwrap();
    let path = write(&dir, "a-red-100x60.png", doc);
    placed("file.placeEmbedded", json!({"path": path, "smartObject": true}))
}

/// Edit Contents of `id`, `edit`, Save Contents, and back to the parent document.
fn edit_contents(s: &mut Session, id: LayerId, edit: impl FnOnce(&mut Session)) {
    let parent = s.active_index().unwrap();
    s.execute("layer.smartObjects.editContents", json!({"layer": id.0})).unwrap();
    edit(s);
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    s.set_active(parent);
}

/// White, the background colour, from x 50 to 100.
fn paint_right_half(s: &mut Session) {
    s.execute("select.rect", json!({"x": 50, "y": 0, "width": 50, "height": 60})).unwrap();
    s.execute("edit.clear", json!({})).unwrap();
}

fn stored(s: &Session, id: LayerId) -> (String, Arc<Vec<u8>>) {
    contents_of(&s.active().unwrap().doc, id).unwrap()
}

/// The 8-bit colour of the document's picture at (x, y).
fn picture(doc: &Document, x: i32, y: i32) -> [i32; 3] {
    let px = photocraft_compose::render(doc, Rect::new(x, y, x + 1, y + 1)).px[0];
    [0, 1, 2].map(|c| (px[c] * 255.0).round() as i32)
}

#[test]
fn painting_on_an_embedded_png_keeps_it_a_png() {
    let (mut s, id) = embedded(&red());
    let original = stored(&s, id);
    let states = s.active().unwrap().history.past_len();
    edit_contents(&mut s, id, paint_right_half);
    let (name, bytes) = stored(&s, id);
    assert_eq!(name, "a-red-100x60.png");
    assert!(bytes.starts_with(PNG));
    let contents = decode_source(&name, &bytes, None).unwrap();
    assert_eq!((contents.size, contents.resolution_dpi), (Size::new(100, 60), 72.0));
    assert_eq!((picture(&contents, 75, 30), picture(&contents, 5, 5)), ([255, 255, 255], [200, 30, 30]));
    // The object is centred at (100, 60) of the parent, which shows the edit.
    assert_eq!((picture(&s.active().unwrap().doc, 125, 60), picture(&s.active().unwrap().doc, 75, 60)), ([255, 255, 255], [200, 30, 30]));
    assert_eq!(s.active().unwrap().history.past_len(), states + 1);
    assert!(s.undo());
    assert_eq!(stored(&s, id), original);
}

#[test]
fn export_contents_writes_the_same_png_for_the_object_and_its_instance() {
    let (mut s, id) = embedded(&red());
    let copy = LayerId(s.execute("layer.duplicate", json!({"layer": id.0})).unwrap()["layer"].as_u64().unwrap());
    edit_contents(&mut s, id, paint_right_half);
    let dir = tempfile::tempdir().unwrap();
    let [first, second] = [id, copy].map(|layer| {
        let path = dir.path().join(format!("{}.png", layer.0)).to_str().unwrap().to_string();
        let r = s.execute("layer.smartObjects.exportContents", json!({"layer": layer.0, "path": path})).unwrap();
        assert_eq!((&r["fileName"], &r["converted"]), (&json!("a-red-100x60.png"), &json!(false)));
        std::fs::read(path).unwrap()
    });
    assert!(first.starts_with(PNG));
    assert_eq!(first, second);
    assert_eq!(&first, stored(&s, id).1.as_ref());
}

#[test]
fn a_png_keeps_its_depth_profile_and_resolution() {
    let mut deep = Document::with_background("deep", Size::new(100, 60), ColorMode::Rgb, SampleType::U16, Color::rgb(0.5, 0.25, 0.75));
    deep.resolution_dpi = 300.0;
    deep.icc_profile = Some(Arc::new(craft_cms::Builtin::DisplayP3.profile().to_bytes().to_vec()));
    let (mut s, id) = embedded(&deep);
    let decoded = |s: &Session| {
        let (name, bytes) = stored(s, id);
        assert!(bytes.starts_with(PNG), "{name}");
        decode_source(&name, &bytes, None).unwrap()
    };
    let before = decoded(&s);
    edit_contents(&mut s, id, paint_right_half);
    let after = decoded(&s);
    assert_eq!((after.depth, after.resolution_dpi), (SampleType::U16, before.resolution_dpi));
    assert!(after.icc_profile.is_some() && after.icc_profile == before.icc_profile);
    let at = |doc: &Document| doc.layers[0].surface().unwrap().rgba(5, 5);
    assert_eq!(at(&after), at(&before), "an untouched pixel keeps its 16-bit value");
}

/// Selecting is how a part is painted, so the selection is not something the PNG has to hold.
#[test]
fn a_selection_left_active_keeps_the_contents_a_png() {
    let (mut s, id) = embedded(&red());
    edit_contents(&mut s, id, |s| {
        paint_right_half(s);
        assert!(s.active().unwrap().doc.selection.is_some());
    });
    let (name, bytes) = stored(&s, id);
    assert!(name == "a-red-100x60.png" && bytes.starts_with(PNG), "{name}");
}

/// The `sTER` mark is part of the file, not something the edit lost: the PNG keeps it, in either eye order.
#[test]
fn a_stereo_png_stays_a_png_with_its_ster_mark() {
    for view in [photocraft_codecs::PngStereo::CrossFuse, photocraft_codecs::PngStereo::DivergingFuse] {
        let mut opts = photocraft_io::ExportOptions::default();
        opts.encode.png_stereo = Some(view);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a-red-100x60.png").to_str().unwrap().to_string();
        std::fs::write(&path, photocraft_io::export(&red(), "a-red-100x60.png", &opts).unwrap().bytes).unwrap();
        let (mut s, id) = placed("file.placeEmbedded", json!({"path": path, "smartObject": true}));
        assert_eq!(photocraft_codecs::png_stereo(&stored(&s, id).1), Some(view));
        edit_contents(&mut s, id, paint_right_half);
        let (name, bytes) = stored(&s, id);
        assert!(name == "a-red-100x60.png" && bytes.starts_with(PNG), "{view:?}: {name}");
        assert_eq!(photocraft_codecs::png_stereo(&bytes), Some(view));
        let contents = decode_source(&name, &bytes, None).unwrap();
        assert_eq!((picture(&contents, 75, 30), picture(&contents, 5, 5)), ([255, 255, 255], [200, 30, 30]));
    }
}

/// Erasing to transparency starts by turning the Background into a normal layer, which renames and unlocks it.
#[test]
fn a_part_erased_from_the_former_background_stays_transparent_in_the_png() {
    let (mut s, id) = embedded(&red());
    edit_contents(&mut s, id, |s| {
        s.execute("layer.new.layerFromBackground", json!({})).unwrap();
        s.execute("select.rect", json!({"x": 50, "y": 0, "width": 50, "height": 60})).unwrap();
        s.execute("edit.clear", json!({})).unwrap();
    });
    let (name, bytes) = stored(&s, id);
    assert!(name == "a-red-100x60.png" && bytes.starts_with(PNG), "{name}");
    let contents = decode_source(&name, &bytes, None).unwrap();
    let alpha = |x| contents.layers[0].surface().unwrap().rgba(x, 30)[3];
    assert_eq!((alpha(75), alpha(5)), (0.0, 1.0));
}

/// The PNG of contents without a profile gets the one they are shown in, so they look the same when read back.
#[test]
fn grayscale_contents_without_a_profile_read_back_with_the_same_picture() {
    let gray = Document::with_background("gray", Size::new(100, 60), ColorMode::Grayscale, SampleType::U8, Color::rgb(0.5, 0.5, 0.5));
    let (mut s, id) = embedded(&gray);
    let mut shown = None;
    edit_contents(&mut s, id, |s| {
        s.edit("untag", |doc, _| {
            doc.icc_profile = None;
            Ok(())
        })
        .unwrap();
        paint_right_half(s);
        let doc = &s.active().unwrap().doc;
        shown = Some((doc.mode, picture(doc, 5, 5), picture(doc, 75, 30)));
    });
    let (name, bytes) = stored(&s, id);
    assert!(bytes.starts_with(PNG), "{name}");
    let contents = decode_source(&name, &bytes, None).unwrap();
    assert_eq!(Some((contents.mode, picture(&contents, 5, 5), picture(&contents, 75, 30))), shown);
}

/// One thing a PNG can't hold, set in the open contents.
type Change = fn(&mut Document);

#[test]
fn contents_a_png_cannot_hold_are_stored_whole() {
    let changes: [(&str, Change); 9] = [
        // Opaque beyond the canvas, though every pixel inside it differs from that default.
        ("an opaque default beyond the canvas", |doc| {
            let mut pixels = photocraft_raster::Surface::with_default(doc.pixel_format(), &[0.0, 0.0, 1.0, 1.0]);
            pixels.fill_rect(doc.bounds(), &[1.0, 0.0, 0.0, 1.0]);
            doc.layers[0].content = photocraft_doc::LayerContent::Raster(pixels);
        }),
        ("a layer", |doc| {
            let layer = Layer::raster("added", doc.pixel_format());
            doc.layers.push(layer);
        }),
        ("opacity", |doc| doc.layers[0].opacity = 0.5),
        ("a hidden layer", |doc| doc.layers[0].visible = false),
        ("a layer link", |doc| doc.layers[0].link_group = Some(1)),
        ("a guide", |doc| doc.guides.vertical.push(10.0)),
        ("a channel", |doc| {
            let pixels = photocraft_raster::Surface::new(photocraft_color::PixelFormat::GRAY8);
            doc.channels.push(AlphaChannel::new("Alpha 1", pixels));
        }),
        ("a note", |doc| doc.notes.push(photocraft_doc::Note::default())),
        ("pixels outside the canvas", |doc| doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(90, 10, 120, 20), &[0.0, 0.0, 1.0, 1.0])),
    ];
    for (what, change) in changes {
        let (mut s, id) = embedded(&red());
        let mut edited = None;
        edit_contents(&mut s, id, |s| {
            s.edit("change", |doc, _| {
                change(doc);
                Ok(())
            })
            .unwrap();
            edited = s.active().map(|st| st.doc.clone());
        });
        let (name, bytes) = stored(&s, id);
        assert_eq!(name, "a-red-100x60.pcraft", "{what}");
        let contents = decode_source(&name, &bytes, None).unwrap();
        let edited = edited.unwrap();
        assert_eq!((&contents.layers, &contents.guides, &contents.notes), (&edited.layers, &edited.guides, &edited.notes), "{what}");
        assert_eq!(contents.channels.len(), edited.channels.len(), "{what}");
    }
}

#[test]
fn other_sources_are_stored_in_the_native_format() {
    let dir = tempfile::tempdir().unwrap();
    let (jpeg, png) = (write(&dir, "red.jpg", &red()), write(&dir, "red.png", &red()));
    let mut sources = vec![placed("file.placeEmbedded", json!({"path": jpeg, "smartObject": true})), placed("file.placeLinked", json!({"path": png}))];
    let mut layers = crate::session();
    layers.execute("file.new", json!({"width": 100, "height": 60})).unwrap();
    let id = layers.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap();
    sources.push((layers, LayerId(id)));
    for (mut s, id) in sources {
        edit_contents(&mut s, id, paint_right_half);
        let (name, bytes) = stored(&s, id);
        assert!(name.ends_with(".pcraft") && photocraft_format::is_pcraft(&bytes), "{name}");
    }
}

/// A PSD keeps the PNG in its own block, and the opened layer names it by id: that is an embedded PNG too.
#[test]
fn a_png_embedded_in_a_reopened_psd_stays_a_png() {
    let (s, _) = embedded(&red());
    let file = photocraft_io::export(&s.active().unwrap().doc, "psd", &Default::default()).unwrap().bytes;
    let mut s = crate::session();
    s.add_document(photocraft_io::import("reopened.psd", &file).unwrap().document, None);
    let id = s.active().unwrap().doc.layers.last().unwrap().id;
    let before = stored(&s, id).0;
    edit_contents(&mut s, id, paint_right_half);
    let (name, bytes) = stored(&s, id);
    assert_eq!(name, before);
    assert!(bytes.starts_with(PNG));
    assert_eq!(picture(&decode_source(&name, &bytes, None).unwrap(), 75, 30), [255, 255, 255]);
}
