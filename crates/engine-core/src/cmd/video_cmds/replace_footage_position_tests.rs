//! #31784: Replace Footage keeps the place of a moved video layer's top-left corner, at the new footage's own size.

use photocraft_doc::VideoData;
use photocraft_geom::Rect;
use serde_json::json;

use super::*;

const REPLACE: &str = "layer.videoLayers.replaceFootage";

/// An animated GIF of two opaque frames in `dir`.
fn footage(dir: &std::path::Path, width: u16, height: u16) -> String {
    use photocraft_codecs::web::{GifFrame, encode_gif_animated};
    let frame = |gray: u8| GifFrame { indices: vec![0; usize::from(width) * usize::from(height)], palette: vec![[gray; 3]], transparent: None, delay_cs: 10 };
    let path = dir.join(format!("{width}x{height}.gif"));
    std::fs::write(&path, encode_gif_animated(width.into(), height.into(), &[frame(40), frame(90)], true).unwrap()).unwrap();
    path.to_string_lossy().into_owned()
}

/// A 400 x 300 document with a video layer of a 160 x 120 clip.
fn session(clip: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("layer.videoLayers.newVideoLayerFromFile", json!({"path": clip})).unwrap();
    s
}

fn video(s: &Session) -> &VideoData {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().video.as_ref().unwrap()
}

/// What every frame, painted and original, and the layer itself cover.
fn covers(s: &Session) -> Rect {
    let st = s.active().unwrap();
    let shown = photocraft_compose::bounds::content_bounds(st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap());
    let v = video(s);
    for frame in v.frames.iter().chain(v.original_frames.iter().flatten()) {
        assert_eq!(photocraft_compose::bounds::content_bounds(frame), shown, "every frame lies where the layer shows");
    }
    shown
}

fn replace(s: &mut Session, clip: &str) {
    s.execute(REPLACE, json!({"path": clip})).unwrap();
}

#[test]
fn a_moved_layer_keeps_its_corner_and_takes_the_new_size() {
    let dir = tempfile::tempdir().unwrap();
    let (first, second) = (footage(dir.path(), 160, 120), footage(dir.path(), 200, 100));
    let mut s = session(&first);
    s.execute("layer.translate", json!({"dx": 100, "dy": 80})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    replace(&mut s, &second);
    assert_eq!(covers(&s), Rect::new(100, 80, 300, 180));
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
    replace(&mut s, &first);
    assert_eq!(covers(&s), Rect::new(100, 80, 260, 200));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(covers(&s), Rect::new(100, 80, 300, 180), "one undo brings the footage before back");
}

#[test]
fn a_layer_that_was_not_moved_stays_at_the_origin() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&footage(dir.path(), 160, 120));
    replace(&mut s, &footage(dir.path(), 200, 100));
    assert_eq!(covers(&s), Rect::new(0, 0, 200, 100));
}

#[test]
fn paint_outside_the_footage_does_not_change_the_place() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&footage(dir.path(), 160, 120));
    s.execute("layer.translate", json!({"dx": 100, "dy": 80})).unwrap();
    // `tests::paint` leaves a dot near the document's corner.
    super::tests::paint(&mut s);
    replace(&mut s, &footage(dir.path(), 200, 100));
    assert_eq!(covers(&s), Rect::new(100, 80, 300, 180));
    for command in ["layer.videoLayers.restoreFrame", "layer.videoLayers.restoreAllFrames"] {
        super::tests::paint(&mut s);
        s.execute(command, json!({})).unwrap();
        assert_eq!(covers(&s), Rect::new(100, 80, 300, 180), "{command}");
    }
}

/// The frames saved in the document hold the moved pixels, so the distance is saved beside them.
#[test]
fn the_place_is_kept_in_a_saved_document() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&footage(dir.path(), 160, 120));
    s.execute("layer.translate", json!({"dx": 100, "dy": 80})).unwrap();
    let bytes = photocraft_format::save_to_bytes(&s.active().unwrap().doc, &photocraft_format::SaveOptions::default()).unwrap();
    let active = s.active().unwrap().active_layer;
    s.add_document(photocraft_format::load_from_bytes(&bytes).unwrap(), None);
    s.set_active_layer(active);
    replace(&mut s, &footage(dir.path(), 200, 100));
    assert_eq!(covers(&s), Rect::new(100, 80, 300, 180));
}

/// Auto-Align and artboards move the origin under every layer: the footage goes with it.
#[test]
fn a_moved_document_origin_moves_the_place() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&footage(dir.path(), 160, 120));
    s.execute("layer.translate", json!({"dx": 100, "dy": 80})).unwrap();
    s.edit("Origin", |doc, _| crate::image_cmds::translate_doc(doc, "test", 64, 48)).unwrap();
    replace(&mut s, &footage(dir.path(), 200, 100));
    assert_eq!(covers(&s), Rect::new(164, 128, 364, 228));
}

/// Not measured in the reference application: the footage lands at the origin, as before.
#[test]
fn a_crop_or_resize_after_the_move_keeps_the_origin() {
    let dir = tempfile::tempdir().unwrap();
    let second = footage(dir.path(), 200, 100);
    for (command, params) in [
        ("image.crop", json!({"x": 50, "y": 40, "width": 300, "height": 200})),
        ("image.canvasSize", json!({"width": 500, "height": 400})),
        ("image.imageSize", json!({"width": 200, "height": 150})),
        ("image.imageRotation.180", json!({})),
    ] {
        let mut s = session(&footage(dir.path(), 160, 120));
        s.execute("layer.translate", json!({"dx": 100, "dy": 80})).unwrap();
        s.execute(command, params).unwrap();
        replace(&mut s, &second);
        assert_eq!(covers(&s), Rect::new(0, 0, 200, 100), "{command}");
    }
}
