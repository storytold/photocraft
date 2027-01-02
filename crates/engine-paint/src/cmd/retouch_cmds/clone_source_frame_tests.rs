//! A clone source picked on one timeline frame and painted on another.

use super::*;
use crate::presets::PresetsExt;

/// The grey level a video frame is filled with, so a sampled pixel names its frame.
fn level(frame: usize) -> f32 {
    [0.2, 0.4, 0.6, 0.8][frame]
}

/// A video layer with four differently grey frames, the playhead on frame 0.
fn video() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64, "depth": 32})).unwrap();
    let id = LayerId(s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap()["layer"].as_u64().unwrap());
    for frame in 0..4 {
        go(&mut s, frame);
        s.edit("fill frame", |doc, _| {
            let rect = doc.bounds();
            let surf = doc.layer_mut(id).unwrap().surface_mut().unwrap();
            let px = photocraft_raster::from_rgba(&surf.format(), [level(frame), level(frame), level(frame), 1.0]);
            surf.write_region(rect, &px.repeat(64 * 64));
            Ok(())
        })
        .unwrap();
    }
    go(&mut s, 0);
    (s, id)
}

fn go(s: &mut Session, frame: usize) {
    s.execute("timeline.setFrame", json!({"frame": frame})).unwrap();
}

/// Paint one dab with `extra` params at (48, 48) and return the grey it left there.
fn dab(s: &mut Session, id: LayerId, cmd: &str, extra: Value) -> f32 {
    let mut p = json!({"points": [[48, 48]], "size": 12, "hardness": 100, "aligned": true});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let live = LiveRetouch::begin(s, cmd, &p).unwrap().doc.layer(id).unwrap().surface().unwrap().rgba(48, 48)[0];
    s.execute(cmd, p).unwrap();
    let painted = s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().rgba(48, 48)[0];
    assert!((live - painted).abs() < 1e-3, "{cmd}: the live stroke shows {live}, the commit paints {painted}");
    painted
}

fn is_frame(value: f32, frame: usize) -> bool {
    (value - level(frame)).abs() < 1e-3
}

#[test]
fn a_source_picked_on_one_frame_is_what_another_frame_previews_and_paints() {
    for which in ["current", "currentAndBelow", "all"] {
        for (cmd, mode) in [("paint.cloneStamp", "normal"), ("paint.healingBrush", "replace")] {
            let (mut s, id) = video();
            s.execute("cloneSource.set", json!({"source": [16, 16]})).unwrap();
            go(&mut s, 2);
            let (map, _) = crate::presets::clone_source::resolve(&s, &json!({}), (48.0, 48.0), "clone.preview").unwrap();
            let shown = clone_preview(&s, Rect::new(44, 44, 52, 52), &map, which).unwrap();
            assert!(is_frame(shown.px[0][0], 0), "{which}: the overlay shows {}", shown.px[0][0]);
            let painted = dab(&mut s, id, cmd, json!({"sampleLayer": which, "mode": mode}));
            assert!(is_frame(painted, 0), "{cmd} {which}: painted {painted}");
            go(&mut s, 0);
            assert!(is_frame(s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().rgba(48, 48)[0], 0), "the source frame is untouched");
        }
    }
}

/// The frame pairs as the point does: an aligned stroke fixes how far the source frame is from the
/// painted one, an unaligned one starts at the picked frame every time.
#[test]
fn the_first_aligned_stroke_pairs_the_frames() {
    let (mut s, id) = video();
    s.execute("cloneSource.set", json!({"source": [16, 16]})).unwrap();
    assert!(is_frame(dab(&mut s, id, "paint.cloneStamp", json!({})), 0));
    go(&mut s, 2);
    assert!(is_frame(dab(&mut s, id, "paint.cloneStamp", json!({})), 2), "picked and painted on one frame: each frame clones from itself");

    let (mut s, id) = video();
    s.execute("cloneSource.set", json!({"source": [16, 16]})).unwrap();
    go(&mut s, 1);
    assert!(is_frame(dab(&mut s, id, "paint.cloneStamp", json!({})), 0));
    go(&mut s, 3);
    assert!(is_frame(dab(&mut s, id, "paint.cloneStamp", json!({})), 2), "one frame behind, as the first stroke was");
    assert!(is_frame(dab(&mut s, id, "paint.cloneStamp", json!({"aligned": false})), 0), "unaligned: the picked frame");
    go(&mut s, 0);
    let (map, _) = crate::presets::clone_source::resolve(&s, &json!({}), (48.0, 48.0), "clone.preview").unwrap();
    assert!(clone_preview(&s, Rect::new(44, 44, 52, 52), &map, "current").is_ok(), "no frame before the first one: {:?}", s.presets().clone.active());
}
