//! #14164: Render Video scales the output to another size and samples the timeline at another
//! frame rate.

use super::render_video_range_tests::{distinct_frames, grey, grey_of_png};
use super::*;
use serde_json::json;

/// An 8 × 6 document with a timeline of `frames` frames at 30 fps.
fn session(frames: usize) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 6, "name": "rv", "background": "white"})).unwrap();
    s.execute("timeline.create", json!({"duration": frames, "fps": 30})).unwrap();
    s
}

fn render(s: &Session, params: Value) -> Result<Vec<(String, Vec<u8>)>> {
    let mut written = Vec::new();
    render_video_with(
        s,
        &params,
        |name, bytes| {
            written.push((name.to_owned(), bytes.to_vec()));
            Ok(())
        },
        |_, _| true,
    )?;
    Ok(written)
}

/// The size of a written PNG.
fn png_size(bytes: &[u8]) -> (u32, u32) {
    let doc = photocraft_io::import("f.png", bytes).unwrap().document;
    (doc.size.width, doc.size.height)
}

#[test]
fn another_rate_samples_the_same_span_of_time() {
    let s = session(150);
    assert_eq!(render(&s, json!({"format": "png", "fps": 15})).unwrap().len(), 75, "150 frames at 30 fps are 75 at 15");
    assert_eq!(render(&s, json!({"format": "png", "fps": 60})).unwrap().len(), 300);
    assert_eq!(render(&s, json!({"format": "png", "fps": 12.5, "range": {"start": 0, "end": 11}})).unwrap().len(), 5, "12 frames are 0.4 s");
}

#[test]
fn the_plan_shows_the_frame_on_screen_at_each_output_time() {
    let plan = render_plan(&json!({"fps": 15}), 10..=19, 30.0, (8, 6)).unwrap();
    assert_eq!(plan.frames, [10, 12, 14, 16, 18], "every other frame at half the rate");
    let plan = render_plan(&json!({"fps": 60}), 0..=2, 30.0, (8, 6)).unwrap();
    assert_eq!(plan.frames, [0, 0, 1, 1, 2, 2], "each frame twice at double the rate");
    let plan = render_plan(&json!({}), 3..=5, 30.0, (8, 6)).unwrap();
    assert_eq!(plan.frames, [3, 4, 5], "the document's rate keeps the frames");
}

#[test]
fn another_size_resamples_every_frame_to_exactly_that_size() {
    let s = session(3);
    let files = render(&s, json!({"format": "png", "width": 17, "height": 5})).unwrap();
    assert_eq!(files.len(), 3);
    assert!(files.iter().all(|(_, bytes)| png_size(bytes) == (17, 5)), "every frame is 17 × 5");
    let gif = render(&s, json!({"format": "gif", "width": 4, "height": 3})).unwrap();
    let mut sizes = Vec::new();
    photocraft_io::import_gif_frames("rv.gif", &gif[0].1, &mut |doc, _| {
        sizes.push((doc.size.width, doc.size.height));
        Ok(())
    })
    .unwrap();
    assert_eq!(sizes, [(4, 3); 3]);
}

#[test]
fn without_size_or_rate_the_output_is_as_before() {
    let s = session(4);
    let plain = render(&s, json!({"format": "png"})).unwrap();
    let same = render(&s, json!({"format": "png", "width": 8, "height": 6, "fps": 30})).unwrap();
    assert_eq!(plain, same, "the document's own size and rate change nothing");
    assert!(plain.iter().all(|(_, bytes)| png_size(bytes) == (8, 6)));
}

#[test]
fn bad_sizes_and_rates_are_refused() {
    let s = session(4);
    for (params, says) in [
        (json!({"width": 0}), "An integer between 1 and 5000 is required."),
        (json!({"height": 5001}), "An integer between 1 and 5000 is required."),
        (json!({"width": "8"}), "An integer between 1 and 5000 is required."),
        (json!({"width": 7.5}), "An integer between 1 and 5000 is required."),
        (json!({"fps": 0}), "A number between 1.000 and 5000.000 is required."),
        (json!({"fps": 5000.5}), "A number between 1.000 and 5000.000 is required."),
        (json!({"fps": "fast"}), "A number between 1.000 and 5000.000 is required."),
    ] {
        let mut p = params.clone();
        p["format"] = json!("png");
        let err = render(&s, p).expect_err(&format!("{params} is refused")).to_string();
        assert!(err.contains(says), "{params}: {err}");
    }
}

/// The frames rendered at another rate are the timeline's frames at those times, not the first
/// ones of the timeline: frames 10..19 at half the rate are 10, 12, 14, 16 and 18.
#[test]
fn a_half_rate_render_shows_every_other_frame() {
    let s = distinct_frames(30);
    let files = render(&s, json!({"format": "png", "fps": 15, "range": {"start": 10, "end": 19}})).unwrap();
    assert_eq!(files.len(), 5);
    for (k, (name, bytes)) in files.iter().enumerate() {
        let want = grey(10 + 2 * k);
        assert!((grey_of_png(bytes) - want).abs() < 1.5 / 255.0, "{name} is timeline frame {}", 10 + 2 * k);
    }
}

/// Asking for the timeline's own fractional rate keeps its frames: the request (an f64) and the
/// timeline's rate (an f32) are compared at the same precision.
#[test]
fn the_timelines_own_fractional_rate_keeps_every_frame() {
    let plan = render_plan(&json!({"fps": 29.97}), 0..=9, 29.97, (8, 6)).unwrap();
    assert_eq!(plan.frames, (0..=9).collect::<Vec<_>>());
}

/// The delays (in milliseconds) of a rendered GIF's frames.
fn gif_delays(s: &Session, params: Value) -> Vec<u32> {
    let gif = render(s, params).unwrap();
    let mut delays = Vec::new();
    photocraft_io::import_gif_frames("rv.gif", &gif[0].1, &mut |_, ms| {
        delays.push(ms);
        Ok(())
    })
    .unwrap();
    delays
}

/// GIF delays are whole hundredths of a second: a GIF lasts as long as its frames at any rate,
/// not one hundredth a frame at rates over 100 fps, nor 3/100 s a frame at 30 fps.
#[test]
fn a_gif_lasts_as_long_as_its_frames() {
    let s = session(30);
    for fps in [30.0, 50.0, 1000.0] {
        let delays = gif_delays(&s, json!({"format": "gif", "fps": fps}));
        let total: u32 = delays.iter().sum();
        assert_eq!(total, 1000, "30 frames at 30 fps last one second at {fps} fps: {delays:?}");
        assert!(delays.len() <= 100, "no frame shows for less than a hundredth at {fps} fps");
    }
    assert!(gif_delays(&s, json!({"format": "gif", "fps": 50})).iter().all(|&ms| ms == 20), "50 fps is 2/100 s a frame");
}

/// The four quadrant colours of [`quadrants`]: top left, top right, bottom left, bottom right.
const QUADRANTS: [[f32; 3]; 4] = [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.0]];

/// A 40 × 30 document, no timeline, whose quadrants are [`QUADRANTS`].
fn quadrants() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "name": "rv", "background": "white"})).unwrap();
    s.edit("quadrants", |doc, active| {
        let id = (*active).ok_or(EngineError::NoDocument)?;
        let surf = crate::pixels_mut(doc.layer_mut(id).ok_or(EngineError::NoDocument)?)?;
        for (i, [r, g, b]) in QUADRANTS.into_iter().enumerate() {
            let px = photocraft_raster::from_rgba(&surf.format(), [r, g, b, 1.0]);
            surf.fill_rect(Rect::from_xywh(20 * (i as i32 % 2), 15 * (i as i32 / 2), 20, 15), &px);
        }
        Ok(())
    })
    .unwrap();
    s
}

/// Whether `doc`, `w` × `h`, shows [`QUADRANTS`] at the middle of each of its quarters: the whole
/// frame scaled to that size, not the frame cropped or padded to it.
fn shows_the_whole_frame(doc: &Document, w: u32, h: u32) -> bool {
    let flat = photocraft_compose::flatten_to_surface(doc, doc.pixel_format(), None);
    let (w, h) = (w as i32, h as i32);
    QUADRANTS.iter().enumerate().all(|(i, want)| {
        let (x, y) = (w / 4 + (w / 2) * (i as i32 % 2), h / 4 + (h / 2) * (i as i32 / 2));
        let got = flat.pixel(x, y);
        want.iter().zip(&got).all(|(a, b)| (a - b).abs() < 0.1)
    })
}

/// eliets2's review of #16706: a frame rendered at another size is the whole frame resampled to
/// that size, whether it grows or shrinks, in a sequence and in a GIF.
#[test]
fn another_size_shows_the_whole_frame_scaled() {
    let s = quadrants();
    for (w, h) in [(80, 60), (20, 15), (33, 11)] {
        let files = render(&s, json!({"format": "png", "width": w, "height": h})).unwrap();
        let doc = photocraft_io::import("f.png", &files[0].1).unwrap().document;
        assert_eq!((doc.size.width, doc.size.height), (w, h));
        assert!(shows_the_whole_frame(&doc, w, h), "the PNG at {w} × {h} shows the whole frame");
        let gif = render(&s, json!({"format": "gif", "width": w, "height": h})).unwrap();
        let mut whole = Vec::new();
        photocraft_io::import_gif_frames("rv.gif", &gif[0].1, &mut |doc, _| {
            whole.push(shows_the_whole_frame(&doc, w, h));
            Ok(())
        })
        .unwrap();
        assert_eq!(whole, [true], "the GIF at {w} × {h} shows the whole frame");
    }
}

/// A frame at another size takes the Alpha Channel choice (#14163) as one at the document's size
/// does: kept, or composited over black.
#[test]
fn another_size_keeps_the_alpha_choice() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "transparent"})).unwrap();
    s.edit("red", |doc, active| {
        let id = (*active).ok_or(EngineError::NoDocument)?;
        let surf = crate::pixels_mut(doc.layer_mut(id).ok_or(EngineError::NoDocument)?)?;
        let red = photocraft_raster::from_rgba(&surf.format(), [1.0, 0.0, 0.0, 1.0]);
        surf.fill_rect(Rect::from_xywh(0, 0, 20, 30), &red);
        Ok(())
    })
    .unwrap();
    // The left quarter's middle and the right quarter's middle of an 80 × 60 frame, each channel
    // in 0..1, with alpha when the file has it.
    let ends = |alpha: &str| {
        let files = render(&s, json!({"format": "png", "width": 80, "height": 60, "alpha": alpha})).unwrap();
        let img = photocraft_codecs::decode(&files[0].1).unwrap();
        assert_eq!((img.width(), img.height()), (80, 60));
        let at = |x| (0..img.layout().channels()).map(|c| img.get(x, 30, c)).collect::<Vec<f32>>();
        (at(20), at(60))
    };
    let (left, right) = ends("straight");
    assert_eq!(left.len(), 4, "the alpha is kept");
    assert!(left[0] > 0.9 && left[3] > 0.9, "the red half stays red and opaque: {left:?}");
    assert!(right[3] < 0.1, "the clear half stays clear: {right:?}");
    let (left, right) = ends("none");
    assert_eq!(left.len(), 3, "no alpha");
    assert!(left[0] > 0.9 && left[1] < 0.1, "{left:?}");
    assert!(right.iter().all(|c| *c < 0.1), "without alpha the clear half is black: {right:?}");
}
