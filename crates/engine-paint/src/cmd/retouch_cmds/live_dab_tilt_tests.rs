//! Live dab strokes with the size on Pen Tilt, for the tools whose commit reads the pen's tilt:
//! Color Replacement and the Background Eraser (#16714).

use super::*;

/// A 64 x 64 red document and a hard brush of `size` that a leaning pen stretches.
fn session(size: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64, "depth": 8, "mode": "rgb", "background": "#dc1e1e"})).unwrap();
    s.execute("tools.setBrush", json!({"size": size, "hardness": 1.0, "shapeDynamics": {"enabled": true, "size": {"control": "penTilt"}, "tiltScale": 2.0}}))
        .unwrap();
    s
}

fn live(s: &Session, cmd: &str, p: &Value) -> LiveDab {
    if cmd == "paint.backgroundEraser" { crate::eraser_cmds::live_background_eraser(s, p) } else { crate::brush_cmds::live_color_replacement(s, p) }.unwrap()
}

#[test]
fn the_preview_paints_the_stretched_dab_its_commit_paints() {
    for cmd in ["paint.colorReplacement", "paint.backgroundEraser"] {
        let mut s = session(30);
        // Red pixels the dab turned blue or erased.
        let changed = |surf: &photocraft_raster::Surface| {
            let hit = |&(x, y): &(i32, i32)| surf.rgba(x, y)[2] > 0.5 || surf.rgba(x, y)[3] < 0.5;
            (0..64).flat_map(|y| (0..64).map(move |x| (x, y))).filter(hit).count()
        };
        let p = |tilt: f32| json!({"points": [[32, 32, 1.0, tilt, 0]], "color": [0.0, 0.0, 1.0, 1.0]});
        let previewed = |s: &Session, tilt| changed(live(s, cmd, &p(tilt)).doc.layers[0].surface().unwrap());
        let (upright, leaning) = (previewed(&s, 0.0), previewed(&s, 60.0));
        assert!(leaning > upright && upright > 0, "{cmd}: {leaning} after {upright}");
        s.execute(cmd, p(60.0)).unwrap();
        assert_eq!(leaning, changed(s.active().unwrap().doc.layers[0].surface().unwrap()), "{cmd}");
    }
}

/// The stretched height stops at the largest brush size, so one click of a large brush fits however
/// far the pen leans: the early estimate must not refuse it.
#[test]
fn one_click_of_a_large_leaning_brush_is_accepted() {
    let s = session(4000);
    let point = StrokePoint { tilt_x: 60.0, ..StrokePoint::new(32.0, 32.0, 1.0) };
    let stroke = Stroke { brush: (*s.tools.brush).clone(), points: vec![point] };
    reject_huge_stroke("paint.colorReplacement", &stroke).unwrap();
    reject_huge_extent("paint.backgroundEraser", &stroke, 0, MAX_STROKE_PIXELS).unwrap();
}

/// A stroke that only fits while its tips are not stretched is refused while it is drawn, not
/// shown and then refused at the release.
#[test]
fn a_stroke_too_large_once_stretched_is_refused_live_as_at_the_commit() {
    for cmd in ["paint.colorReplacement", "paint.backgroundEraser"] {
        let mut s = session(500);
        // The stretch adds to the height only, so the middle stroke still fits.
        for (end, tilt, fits) in [(8600.0, 0.0, true), (8150.0, 60.0, true), (8600.0, 60.0, false)] {
            let p = |points: Value| json!({"points": points, "color": [0.0, 0.0, 1.0, 1.0]});
            let mut live = live(&s, cmd, &p(json!([[1000, 1000, 1.0, tilt, 0]])));
            let next = StrokePoint { tilt_x: tilt, ..StrokePoint::new(end, end, 1.0) };
            // Painting a fitting stroke this large needs a dense working copy, so only its size is checked.
            let admitted = if fits { live.admit_extent(&[next]).is_ok() } else { live.push(&[next]).is_ok() };
            assert_eq!(admitted, fits, "{cmd} to {end}, tilt {tilt}");
            if !fits {
                let whole = p(json!([[1000, 1000, 1.0, tilt, 0], [end, end, 1.0, tilt, 0]]));
                let err = s.execute(cmd, whole).unwrap_err().to_string();
                assert!(err.contains("stroke too large"), "{cmd}: {err}");
            }
        }
    }
}

/// Brush Pose tilts the dabs of tools that take no tilt from the pen: their previews stop at the
/// extent the release refuses too.
#[test]
fn a_pose_stretched_stroke_too_large_for_the_commit_is_refused_live() {
    for cmd in ["paint.dodge", "paint.blur", "paint.smudge"] {
        let mut s = session(500);
        s.execute("tools.setBrush", json!({"smoothing": {"amount": 0.0}, "pose": {"enabled": true, "tiltX": 60.0, "overrideTiltX": true}})).unwrap();
        // Smudge also reads far around each dab, which counts too, so the fitting stroke is short.
        for (end, fits) in [(6000.0, true), (8600.0, false)] {
            let live = LiveDab::begin(&s, cmd, &json!({"points": [[1000, 1000, 1.0]]})).unwrap();
            assert_eq!(live.admit_extent(&[StrokePoint::new(end, end, 1.0)]).is_ok(), fits, "{cmd} to {end}");
            if !fits {
                let err = s.execute(cmd, json!({"points": [[1000, 1000, 1.0], [end, end, 1.0]]})).unwrap_err().to_string();
                assert!(err.contains("stroke too large"), "{cmd}: {err}");
            }
        }
    }
}

/// Color Replacement leaves the stroke's very end open, so a dab that is never painted there does
/// not count against the limit.
#[test]
fn a_color_replacement_stroke_is_measured_by_the_dabs_it_paints() {
    let mut s = session(500);
    s.execute("tools.setBrush", json!({"spacing": 1.0})).unwrap();
    // The 22nd 500 px step lands exactly on the end; tilt 45 doubles the height.
    let (dx, dy) = (6600.0, 8800.0);
    let p = json!({"points": [[0, 0, 1.0, 45.0, 0]]});
    let live = live(&s, "paint.colorReplacement", &p);
    let end = StrokePoint { tilt_x: 45.0, ..StrokePoint::new(dx, dy, 1.0) };
    assert!(live.admit_extent(&[end]).is_ok());
    // Two steps further the painted dabs alone are past the limit.
    let further = StrokePoint { tilt_x: 45.0, ..StrokePoint::new(7200.0, 9600.0, 1.0) };
    assert!(live.admit_extent(&[further]).is_err());
}
