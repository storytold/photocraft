//! #12956: measured transport reaches both replay and live working tiles; other paths stay legacy.
use super::*;
use crate::retouch_cmds::LiveRetouchExt;

fn fixture(depth: u32, mode: &str, alpha: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":800,"height":600,"depth":depth,"mode":mode})).unwrap();
    s.execute("layer.new.layer", json!({"name":"Top"})).unwrap();
    s.edit("fixture", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        if alpha {
            surface.fill_rect(Rect::new(600, 100, 700, 200), &[1.0, 0.0, 0.0, 1.0]);
        } else {
            let mut black = vec![0.0; surface.channels()];
            if let Some(a) = alpha_index(&surface.format()) {
                black[a] = 1.0;
            }
            surface.fill_rect(Rect::new(0, 0, 800, 600), &vec![1.0; surface.channels()]);
            surface.fill_rect(Rect::new(0, 0, 400, 600), &black);
        }
        Ok(())
    })
    .unwrap();
    s.tools.foreground = [0.0, 160.0 / 255.0, 0.0, 1.0];
    s
}

fn params(x: u32, y: u32, finger: bool) -> Value {
    json!({"points":(0..=20).map(|i|[x+i*5,y]).collect::<Vec<_>>(),"size":20,"hardness":100,"spacing":25,"strength":50,"fingerPainting":finger})
}

fn pixels(s: &Session) -> Vec<f32> {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(st.doc.bounds())
}

/// Keep whole-image equality without dumping two 800x600 RGBA buffers on failure.
fn assert_pixels_equal(actual: &[f32], expected: &[f32], label: &str) {
    if actual == expected {
        return;
    }
    let mut extent = Rect::EMPTY;
    let mut first = None;
    let mut count = 0usize;
    for (i, (actual, expected)) in actual.iter().zip(expected).enumerate() {
        if actual != expected {
            let (x, y) = ((i / 4 % 800) as i32, (i / 3200) as i32);
            first.get_or_insert((x, y, i % 4, actual, expected));
            extent = extent.union(&Rect::new(x, y, x + 1, y + 1));
            count += 1;
        }
    }
    assert!(actual == expected, "{label}: lengths {}/{}, mismatched components={count}, extent={extent:?}, first={first:?}", actual.len(), expected.len());
}

#[test]
fn smudge_decay_live_preview_matches_replay_and_commits_one_undo_step() {
    for smoothing in [false, true] {
        for (x, y, finger, alpha) in [(350, 300, false, false), (500, 300, true, false), (650, 150, false, true)] {
            let mut s = fixture(8, "rgb", alpha);
            let mut replay = fixture(8, "rgb", alpha);
            for session in [&mut s, &mut replay] {
                assert!(session.tools.brush.smoothing.enabled, "the default smoothing route is covered");
                if !smoothing {
                    session.execute("tools.setBrush", json!({"brush":{"smoothing":{"enabled":false}}})).unwrap();
                }
                assert_eq!(session.tools.brush.smoothing.enabled, smoothing);
            }
            let p = params(x, y, finger);
            let mut first = p.clone();
            first["points"] = json!([[x, y]]);
            let before = pixels(&s);
            let history = s.active().unwrap().history.past_len();
            let id = s.active().unwrap().active_layer.unwrap();
            let mut live = LiveDab::begin(&s, "paint.smudge", &first).unwrap();
            for i in 1..=20 {
                live.push(&[StrokePoint::new(f64::from(x + i * 5), f64::from(y), 1.0)]).unwrap();
            }
            let preview = live.doc.layer(id).unwrap().surface().unwrap().read_region(Rect::new(0, 0, 800, 600));
            s.offer_live_dab(live).unwrap();
            let result = s.execute("paint.smudge", p.clone()).unwrap();
            assert_eq!(result["fromLive"], true);
            replay.execute("paint.smudge", p).unwrap();
            // Default smoothing keeps a final arc pending until into_commit finalizes it. Without
            // smoothing, every dab is already emitted and the shown pixels must match the commit.
            if !smoothing {
                assert_pixels_equal(&preview, &pixels(&s), &format!("preview is the committed image: finger={finger} alpha={alpha}"));
            }
            assert_pixels_equal(&pixels(&s), &pixels(&replay), &format!("finalized live and replay preserve all trailing writes: smoothing={smoothing}"));
            assert_eq!(s.active().unwrap().history.past_len(), history + 1);
            s.execute("edit.undo", json!({})).unwrap();
            assert_pixels_equal(&pixels(&s), &before, "undo restores every original pixel");
        }
    }
}

/// Smudge has no finishing preview, so with Direction on, a first dab held for the stroke's direction would
/// leave the Finger Painting colour out of the preview while the pointer rests after one move.
#[test]
fn smudge_finger_painting_shows_its_first_dab_while_the_pointer_rests() {
    let mut s = fixture(8, "rgb", false);
    s.execute(
        "tools.setBrush",
        json!({"brush":{"spacingEnabled":false,"smoothing":{"enabled":true,"amount":0.1},
            "shapeDynamics":{"enabled":true,"angle":{"control":"direction"}}}}),
    )
    .unwrap();
    let p = json!({"points":[[350, 300]],"size":20,"hardness":100,"spacing":25,"strength":50,"fingerPainting":true});
    let id = s.active().unwrap().active_layer.unwrap();
    let mut live = LiveDab::begin(&s, "paint.smudge", &p).unwrap();
    live.push(&[StrokePoint { time: 30.0, ..StrokePoint::new(355.0, 300.0, 1.0) }]).unwrap();
    let shown = live.doc.layer(id).unwrap().surface().unwrap().read_region(Rect::new(340, 290, 360, 310));
    assert!(shown.chunks(4).any(|px| px[1] > px[0] + 0.1), "the press dab's Finger Painting colour is in the preview");
}

fn assert_legacy(mut s: Session, p: Value) {
    let (stroke, id) = parse_brush(&s, &p, "paint.smudge").unwrap();
    let mut doc = (*s.active().unwrap().doc).clone();
    let (source, lock) = crate::channel_cmds::target_surface(&mut doc, id, &p).unwrap();
    let mut expected = source.clone();
    let mut smudge = Smudge::new(0.5, None, stroke.brush.size).with_alpha(alpha_index(&expected.format()));
    apply_dab_stroke_at_press(&mut expected, &stroke, None, lock, Smudge::sampling_radius(stroke.brush.size), |w, fp| smudge.dab(w, fp)).unwrap();
    s.execute("paint.smudge", p.clone()).unwrap();
    let mut actual = (*s.active().unwrap().doc).clone();
    let (surface, _) = crate::channel_cmds::target_surface(&mut actual, id, &p).unwrap();
    assert_pixels_equal(
        &surface.read_region(Rect::new(0, 0, 800, 600)),
        &expected.read_region(Rect::new(0, 0, 800, 600)),
        &format!("unmeasured path retains legacy pixels: {p}"),
    );
}

#[test]
fn smudge_decay_keeps_non_rgb8_and_pressure_sensitive_strokes_legacy() {
    for (depth, mode) in [(16, "rgb"), (32, "rgb"), (8, "gray")] {
        assert_legacy(fixture(depth, mode, false), params(350, 300, false));
    }
    for pressure in [json!({"pressureSize":true}), json!({"pressureOpacity":true})] {
        let mut s = fixture(8, "rgb", false);
        s.execute("tools.setBrush", json!({"brush":pressure})).unwrap();
        let mut p = params(350, 300, false);
        p["points"] = json!([[350, 300, 0.25], [400, 300, 0.6], [450, 300, 1.0]]);
        assert_legacy(s, p);
    }
    for brush in [
        json!({"angle":30.0}),
        json!({"roundness":0.5}),
        json!({"shapeDynamics":{"enabled":true}}),
        json!({"transfer":{"enabled":true}}),
        json!({"pose":{"enabled":true}}),
    ] {
        let mut s = fixture(8, "rgb", false);
        s.execute("tools.setBrush", json!({"brush":brush})).unwrap();
        assert_legacy(s, params(350, 300, false));
    }
    let mut s = fixture(8, "rgb", false);
    let brush = photocraft_paint::BrushSettings {
        tip: photocraft_paint::TipShape::Sampled(photocraft_paint::tile::GrayTile::from_fn(3, 3, |x, y| if x == y { 1.0 } else { 0.5 })).into(),
        ..Default::default()
    };
    s.execute("tools.setBrush", json!({"brush":brush})).unwrap();
    assert_legacy(s, params(350, 300, false));
}

#[test]
fn smudge_decay_keeps_masks_and_disjoint_dabs_legacy() {
    let mut s = fixture(8, "rgb", false);
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.edit("mask fixture", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().mask.as_mut().unwrap().surface.fill_rect(Rect::new(0, 0, 400, 600), &[0.0]);
        Ok(())
    })
    .unwrap();
    let mut p = params(350, 300, false);
    p["target"] = json!("mask");
    assert_legacy(s, p);
    let mut p = params(350, 300, false);
    p["points"] = json!([[350, 300], [550, 300]]);
    p["spacing"] = json!(1000);
    assert_legacy(fixture(8, "rgb", false), p);
}

fn diagonal_params() -> Value {
    let mut p = params(350, 300, false);
    p["points"] = json!([[350.25, 300.25], [450.75, 330.75]]);
    p
}

#[test]
fn smudge_decay_keeps_color_dynamics_on_the_legacy_path() {
    let mut s = fixture(8, "rgb", false);
    s.execute("tools.setBrush", json!({"brush":{"colorDynamics":{"enabled":true}}})).unwrap();
    assert!(s.tools.brush.color_dynamics.enabled, "the real command enabled Color Dynamics");
    assert_legacy(s, diagonal_params());
}

#[test]
fn smudge_decay_keeps_aliased_round_tips_on_the_legacy_path() {
    let mut s = fixture(8, "rgb", false);
    s.execute("tools.setBrush", json!({"brush":{"aliased":true,"square":false}})).unwrap();
    assert!(s.tools.brush.aliased && !s.tools.brush.square, "the real command selected the aliased round tip");
    assert_legacy(s, diagonal_params());
}
