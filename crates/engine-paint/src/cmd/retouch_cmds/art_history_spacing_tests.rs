//! #31192: Art History Brush strokes follow the tip's Spacing: smooth lines with the reset tip,
//! separate dabs at a wide one, and never stronger than the Opacity.

use super::*;

const W: i32 = 400;
const H: i32 = 300;

/// How much white (the history source) one Loose Long click paints over red, per pixel, with a
/// 21 px soft tip at 25 % spacing and `extra` params.
fn painted(session_spacing: f32, extra: Value) -> Vec<f32> {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H, "depth": 8, "mode": "rgb", "background": "white"})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": [1, 0, 0]})).unwrap();
    s.execute("tools.setBrush", json!({"size": 21, "hardness": 0.0, "spacing": session_spacing})).unwrap();
    let mut p = json!({"points": [[200, 150]], "style": "looseLong", "area": 0, "state": 0});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s.execute("paint.artHistoryBrush", p).unwrap();
    let d = s.active().unwrap();
    let surf = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
    (0..H).flat_map(|y| (0..W).map(move |x| (x, y))).map(|(x, y)| surf.rgba(x, y)[1]).collect()
}

/// The strongest paint on each ring around the click, a pixel wide: the stroke's middle line.
fn along(px: &[f32]) -> Vec<f32> {
    let mut rings = vec![0.0f32; 80];
    for (i, &v) in px.iter().enumerate() {
        let (x, y) = ((i as i32 % W) as f32 + 0.5, (i as i32 / W) as f32 + 0.5);
        if let Some(r) = rings.get_mut((x - 200.0).hypot(y - 150.0) as usize) {
            *r = r.max(v);
        }
    }
    rings
}

#[test]
fn the_reset_tip_paints_a_smooth_line() {
    let line = along(&painted(0.25, json!({})));
    assert!(line.iter().all(|&v| v > 0.9), "no gaps along the stroke: {line:?}");
}

#[test]
fn a_wide_spacing_of_the_tip_or_the_command_paints_separate_dabs() {
    for (session, extra) in [(3.0, json!({})), (0.25, json!({"spacing": 300}))] {
        let line = along(&painted(session, extra.clone()));
        assert!(line[..3].iter().all(|&v| v > 0.8), "{extra}: a dab at the click");
        assert!(line[20..45].iter().all(|&v| v == 0.0), "{extra}: nothing between the dabs: {line:?}");
        assert!(line[58..68].iter().any(|&v| v > 0.8), "{extra}: the next dab three diameters on: {line:?}");
    }
}

/// Measured: 50 % of white over red is an even half mix, also where the stroke's dabs overlap.
#[test]
fn overlapping_dabs_stay_at_the_opacity() {
    let (full, half) = (painted(0.25, json!({})), painted(0.25, json!({"opacity": 50})));
    assert!(half.iter().any(|&v| v > 0.45));
    for (f, h) in full.iter().zip(&half) {
        assert!((h - f * 0.5).abs() < 0.01, "{h} is half of {f}");
    }
}
