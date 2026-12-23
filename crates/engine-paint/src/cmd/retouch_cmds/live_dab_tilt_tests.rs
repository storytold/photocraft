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
            assert_eq!(live.push(&[next]).is_ok(), fits, "{cmd} to {end}, tilt {tilt}");
            // A fitting commit this large needs a dense working copy, so only the refusal runs here.
            if !fits {
                let whole = p(json!([[1000, 1000, 1.0, tilt, 0], [end, end, 1.0, tilt, 0]]));
                let err = s.execute(cmd, whole).unwrap_err().to_string();
                assert!(err.contains("stroke too large"), "{cmd}: {err}");
            }
        }
    }
}
