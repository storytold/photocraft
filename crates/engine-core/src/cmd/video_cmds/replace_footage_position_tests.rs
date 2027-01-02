//! #31784: Replace Footage keeps the place of a moved video layer's top-left corner, at the new footage's own size.

use photocraft_doc::VideoData;
use photocraft_geom::Rect;
use serde_json::json;

use super::*;

const REPLACE: &str = "layer.videoLayers.replaceFootage";

/// An animated GIF of two opaque frames in `dir`.
fn footage(dir: &std::path::Path, width: u16, height: u16) -> String {
    footage_gray(dir, width, height, [40, 90])
}

/// The same file name as [`footage`] of that size, with the two frames in these grays: writing it again changes the file on disk.
fn footage_gray(dir: &std::path::Path, width: u16, height: u16, grays: [u8; 2]) -> String {
    use photocraft_codecs::web::{GifFrame, encode_gif_animated};
    let frame = |gray: u8| GifFrame { indices: vec![0; usize::from(width) * usize::from(height)], palette: vec![[gray; 3]], transparent: None, delay_cs: 10 };
    let path = dir.join(format!("{width}x{height}.gif"));
    std::fs::write(&path, encode_gif_animated(width.into(), height.into(), &[frame(grays[0]), frame(grays[1])], true).unwrap()).unwrap();
    path.to_string_lossy().into_owned()
}

/// The pixel at the corner of each of the clip's two frames, as imported on a layer that was not moved.
fn corner_pixels(clip: &str) -> [[f32; 4]; 2] {
    let s = session(clip);
    let mut out = [[0.0; 4]; 2];
    for (frame, px) in video(&s).frames.iter().zip(&mut out) {
        frame.read_pixel(0, 0, px);
    }
    out
}

/// The pixel at the moved corner (100, 80) of a frame.
fn moved_corner(frame: &photocraft_raster::Surface) -> [f32; 4] {
    let mut px = [0.0; 4];
    frame.read_pixel(100, 80, &mut px);
    px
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

/// Reload Frame reads the file again: its frame, and on a layer without stored footage every footage frame, lands at the place.
#[test]
fn a_reloaded_frame_lands_at_the_moved_place() {
    let dir = tempfile::tempdir().unwrap();
    let clip = footage(dir.path(), 160, 120);
    let old = corner_pixels(&clip);
    footage_gray(dir.path(), 160, 120, [200, 230]);
    let new = corner_pixels(&clip);
    assert!(old[0] != new[0] && old[1] != new[1], "the file changed on disk");
    for stored in [true, false] {
        // The footage on disk is the old one while the layer is imported and moved.
        footage_gray(dir.path(), 160, 120, [40, 90]);
        let mut s = session(&clip);
        s.execute("layer.translate", json!({"dx": 100, "dy": 80})).unwrap();
        if !stored {
            s.edit("legacy", |doc, active| {
                doc.layer_mut(active.unwrap()).unwrap().video.as_mut().unwrap().original_frames = None;
                Ok(())
            })
            .unwrap();
        }
        footage_gray(dir.path(), 160, 120, [200, 230]);
        s.execute("layer.videoLayers.reloadFrame", json!({})).unwrap();
        assert_eq!(covers(&s), Rect::new(100, 80, 260, 200), "stored footage: {stored}");
        let v = video(&s);
        let footage_now = |i: usize| moved_corner(&v.original_frames.as_ref().unwrap()[i]);
        let shown_now = |i: usize| moved_corner(&v.frames[i]);
        if stored {
            // The current frame is the file's new frame, at the moved place; the other frame keeps its footage.
            assert_eq!((footage_now(0), shown_now(0)), (new[0], new[0]), "the reloaded frame");
            assert_eq!((footage_now(1), shown_now(1)), (old[1], old[1]), "the other frame is not reloaded");
        } else {
            // Without stored footage every footage frame comes from the file, at the moved place; the frames shown stay.
            assert_eq!((footage_now(0), footage_now(1)), (new[0], new[1]), "every footage frame");
            assert_eq!((shown_now(0), shown_now(1)), (old[0], old[1]), "the frames shown stay");
        }
        // Restore needs paint.
        super::tests::paint(&mut s);
        s.execute("layer.videoLayers.restoreAllFrames", json!({})).unwrap();
        assert_eq!(covers(&s), Rect::new(100, 80, 260, 200), "restored, stored footage: {stored}");
        assert_eq!(moved_corner(&video(&s).frames[0]), new[0], "restored, stored footage: {stored}");
    }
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

/// A Trim that finds nothing to cut is a history step, but the canvas and the footage stay where they are.
#[test]
fn a_trim_that_cuts_nothing_keeps_the_place() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&footage(dir.path(), 160, 120));
    s.execute("layer.translate", json!({"dx": 100, "dy": 80})).unwrap();
    let clip = s.active().unwrap().active_layer;
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("cover", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 400, 300), &[0.5, 0.5, 0.5, 1.0]);
        // Trim has no Transparent pixels while the Background shows.
        doc.background_mut().unwrap().visible = false;
        Ok(())
    })
    .unwrap();
    let steps = s.active().unwrap().history.past_len();
    s.execute("image.trim", json!({"basedOn": "transparent"})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "the Trim ran");
    s.set_active_layer(clip);
    replace(&mut s, &footage(dir.path(), 200, 100));
    assert_eq!(covers(&s), Rect::new(100, 80, 300, 180));
}

/// Frames away from the origin can need more tiles than they were imported with: the import's limit holds for them too.
#[test]
fn moved_frames_stay_within_the_import_limit() {
    let dir = tempfile::tempdir().unwrap();
    let (first, second) = (footage(dir.path(), 160, 120), footage(dir.path(), 200, 100));
    // Two frames of one tile each, and of two tiles each beside a tile's edge.
    let tile = 256 * 256 * 4;
    for (dx, fits) in [(0, true), (10, true), (100, false)] {
        let mut s = session(&first);
        s.execute("layer.translate", json!({"dx": dx, "dy": 0})).unwrap();
        let before = s.active().unwrap().doc.clone();
        let _limit = limits::Scoped::max_footage_bytes(3 * tile);
        let replaced = s.execute(REPLACE, json!({"path": second}));
        assert_eq!(replaced.is_ok(), fits, "{dx}: {replaced:?}");
        assert_eq!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &before), !fits, "{dx}");
    }
}

/// Past the last tile a saved document can hold, wider footage is refused and nothing changes.
#[test]
fn footage_that_would_leave_the_coordinate_range_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&footage(dir.path(), 160, 120));
    s.edit("far", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().video.as_mut().unwrap().moved = (i32::MAX - 511, 0);
        Ok(())
    })
    .unwrap();
    let before = s.active().unwrap().doc.clone();
    assert!(s.execute(REPLACE, json!({"path": footage(dir.path(), 300, 100)})).is_err());
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &before));
    replace(&mut s, &footage(dir.path(), 200, 100));
    assert_eq!(covers(&s).x0, i32::MAX - 511);
}

/// Footage that ends exactly at the last tile a saved document can hold is still replaced there.
#[test]
fn footage_ending_at_the_last_tile_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&footage(dir.path(), 160, 120));
    s.edit("far", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().video.as_mut().unwrap().moved = (i32::MAX - 511, 0);
        Ok(())
    })
    .unwrap();
    replace(&mut s, &footage(dir.path(), 256, 100));
    assert_eq!(covers(&s).x1, i32::MAX - 255);
    let wider = footage(dir.path(), 257, 100);
    assert!(s.execute(REPLACE, json!({"path": wider})).is_err());
}
