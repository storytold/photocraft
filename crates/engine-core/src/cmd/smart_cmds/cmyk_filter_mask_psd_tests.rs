//! #31730: where a smart filter's mask hides the filter, a CMYK document saved as PSD reopens with the same inks.

use photocraft_doc::{LayerContent, SmartObject};
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

/// Inks that a trip through RGB splits in another way: 20 % cyan, 10 % magenta, 5 % yellow, 60 % black.
const INKS: [f32; 5] = [0.2, 0.1, 0.05, 0.6, 1.0];
/// The object after [`scale`], and its left half, where the filter mask is black.
const PLACED: Rect = Rect::new(16, 8, 48, 40);
const HIDDEN: Rect = Rect::new(18, 10, 30, 38);

/// A 64 x 48 document in `mode` and `depth` with a blurred 16 x 16 smart object of `colour`.
fn blurred(mode: &str, depth: u32, colour: &[f32]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48, "mode": mode, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("Paint", |doc, _| {
        doc.layers.last_mut().unwrap().surface_mut().unwrap().fill_rect(Rect::new(24, 16, 40, 32), colour);
        Ok(())
    })
    .unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    masked(&mut s);
    s
}

/// Blurs the active smart object in the right half of the document only.
fn masked(s: &mut Session) {
    s.execute("select.rect", json!({"x": 32, "y": 0, "width": 32, "height": 48})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
}

fn scale(s: &mut Session) {
    s.execute("edit.transform", json!({"scaleX": 200, "scaleY": 200})).unwrap();
}

fn smart(s: &Session) -> &SmartObject {
    let st = s.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        LayerContent::Smart(smart) => smart,
        other => panic!("not a smart object: {}", other.kind_name()),
    }
}

fn pixels(s: &Session, rect: Rect) -> Vec<f32> {
    smart(s).cache.as_ref().unwrap().read_region(rect)
}

/// Saves the document as PSD and opens the file with the smart object active.
fn reopened(s: &Session) -> Session {
    let file = photocraft_io::export(&s.active().unwrap().doc, "psd", &Default::default()).unwrap().bytes;
    let doc = photocraft_io::import("reopened.psd", &file).unwrap().document;
    let object = doc.walk().iter().find(|(_, _, l)| matches!(l.content, LayerContent::Smart(_))).unwrap().2.id;
    let mut opened = crate::session();
    opened.add_document(doc, None);
    opened.execute("layer.select", json!({"layer": object.0})).unwrap();
    opened
}

/// The largest difference of the hidden area in two documents, in steps of 1/255.
fn difference(a: &Session, b: &Session) -> f32 {
    let (a, b) = (pixels(a, HIDDEN), pixels(b, HIDDEN));
    assert_eq!(a.len(), b.len());
    a.iter().zip(&b).map(|(a, b)| (a - b).abs() * 255.0).fold(0.0, f32::max)
}

#[test]
fn a_transformed_object_keeps_its_inks_under_the_mask() {
    for depth in [8, 16] {
        let mut s = blurred("cmyk", depth, &INKS);
        scale(&mut s);
        assert_eq!(pixels(&s, HIDDEN)[..5], pixels(&s, Rect::new(20, 20, 21, 21))[..], "{depth}: flat inks");
        assert!((pixels(&s, HIDDEN)[3] - 0.6).abs() < 0.003, "{depth}: {:?}", &pixels(&s, HIDDEN)[..5]);
        let back = reopened(&s);
        assert!(difference(&s, &back) <= 1.0, "{depth}: {:?} became {:?}", &pixels(&s, HIDDEN)[..5], &pixels(&back, HIDDEN)[..5]);
    }
}

/// The file is opened, drawn with another method, moved away and back, and saved again.
#[test]
fn the_inks_stay_after_a_new_interpolation_and_a_move() {
    let mut s = blurred("cmyk", 8, &INKS);
    scale(&mut s);
    let mut opened = reopened(&s);
    opened.execute("layer.smartObjects.setInterpolation", json!({"interpolation": "nearest"})).unwrap();
    for x in [7, -7] {
        opened.execute("edit.transform", json!({"dx": x})).unwrap();
    }
    let back = reopened(&opened);
    assert!(difference(&s, &back) <= 1.0, "{:?} became {:?}", &pixels(&s, HIDDEN)[..5], &pixels(&back, HIDDEN)[..5]);
}

/// An RGB picture placed into the document is separated with the document's profile, not with the plain formula.
#[test]
fn a_placed_rgb_picture_keeps_the_inks_of_the_profile() {
    let temp = tempfile::tempdir().unwrap();
    let image = photocraft_codecs::Image::from_u8(16, 16, photocraft_codecs::ChannelLayout::Rgb, [210, 65, 40].repeat(256)).unwrap();
    let path = temp.path().join("art.png");
    std::fs::write(&path, photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap()).unwrap();
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48, "mode": "cmyk", "depth": 8})).unwrap();
    s.execute("file.placeEmbedded", json!({"path": path, "scale": 100, "center": [32, 24], "smartObject": true})).unwrap();
    masked(&mut s);
    scale(&mut s);
    let back = reopened(&s);
    assert!(difference(&s, &back) <= 1.0, "{:?} became {:?}", &pixels(&s, HIDDEN)[..5], &pixels(&back, HIDDEN)[..5]);
}

/// Contents made with another CMYK profile than the document's are converted between the two, as the canvas does it.
#[test]
fn contents_in_another_cmyk_profile_are_converted() {
    let mut s = blurred("cmyk", 8, &INKS);
    let other = craft_cms::Builtin::CoatedFogra39.profile().to_bytes();
    s.edit("Assign", |doc, _| {
        doc.icc_profile = Some(other.clone());
        Ok(())
    })
    .unwrap();
    scale(&mut s);
    let before = pixels(&s, HIDDEN)[..5].to_vec();
    assert!((before[3] - INKS[3]).abs() > 0.01, "the two profiles split the colour differently: {before:?}");
    let back = reopened(&s);
    assert!(difference(&s, &back) <= 1.0, "{before:?} became {:?}", &pixels(&back, HIDDEN)[..5]);
}

/// Saving and opening once more, with nothing changed in between, keeps the exact values, in every mode.
#[test]
fn an_unchanged_object_keeps_its_picture() {
    for (mode, colour) in [("cmyk", &INKS[..]), ("rgb", &[0.8, 0.2, 0.1, 1.0]), ("grayscale", &[0.4, 1.0])] {
        let mut s = blurred(mode, 8, colour);
        scale(&mut s);
        let opened = reopened(&s);
        assert!(difference(&s, &opened) <= 1.0, "{mode}: {:?} became {:?}", &pixels(&s, HIDDEN)[..2], &pixels(&opened, HIDDEN)[..2]);
        assert_eq!(pixels(&reopened(&opened), PLACED), pixels(&opened, PLACED), "{mode}");
    }
}
