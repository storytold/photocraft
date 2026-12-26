//! #31974: where the history source is see-through, `paint.artHistoryBrush` takes its colour as it
//! looks over white.

use super::art_history_noop_state_tests::{pixels, steps};
use super::*;
use serde_json::json;

const W: i32 = 160;
const H: i32 = 96;

/// Fills the active layer with `f`, in native channels with alpha last.
fn fill(s: &mut Session, f: impl Fn(i32) -> Vec<f32>) {
    s.edit("setup", |doc, active| {
        let b = doc.bounds();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let data: Vec<f32> = (b.y0..b.y1).flat_map(|_| (b.x0..b.x1).flat_map(&f)).collect();
        surf.write_region(b, &data);
        Ok(())
    })
    .unwrap();
}

/// A new layer whose source state holds `source` (by column) and which now holds `current`, and
/// the source's row in the History panel.
fn layer(mode: &str, source: impl Fn(i32) -> Vec<f32>, current: &[f32]) -> (Session, usize) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H, "depth": 8, "mode": mode, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    fill(&mut s, source);
    let row = steps(&s);
    fill(&mut s, |_| current.to_vec());
    (s, row)
}

fn click(s: &mut Session, row: usize, x: i32, extra: Value) {
    let mut p = json!({"points": [[x, H / 2]], "size": 8, "hardness": 100, "area": 50, "style": "tightShort", "state": row});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    s.execute(CMD, p).unwrap();
}

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];

/// How many pixels hold `colour`.
fn count(px: &[f32], colour: [f32; 4]) -> usize {
    px.as_chunks::<4>().0.iter().filter(|p| p.iter().zip(colour).all(|(a, b)| (a - b).abs() < 0.01)).count()
}

/// A blue left half, the rest transparent.
fn half_blue(x: i32) -> Vec<f32> {
    if x < W / 2 { vec![0.0, 0.0, 1.0, 1.0] } else { vec![0.0; 4] }
}

#[test]
fn a_click_on_a_transparent_source_paints_opaque_white_and_adds_one_state() {
    let (mut s, row) = layer("rgb", half_blue, &RED);
    let n = steps(&s);
    click(&mut s, row, W - 30, json!({"area": 0}));
    let px = pixels(&s);
    assert!(count(&px, [1.0; 4]) > 0);
    // Only white was mixed into the red, and the layer stays opaque.
    assert!(px.as_chunks::<4>().0.iter().all(|p| p[0] > 0.99 && (p[1] - p[2]).abs() < 0.01 && p[3] > 0.99));
    assert_eq!(steps(&s), n + 1);
}

#[test]
fn a_click_on_the_edge_paints_blue_and_white_strokes() {
    let (mut s, row) = layer("rgb", half_blue, &RED);
    click(&mut s, row, W / 2, json!({}));
    let px = pixels(&s);
    assert!(count(&px, [0.0, 0.0, 1.0, 1.0]) > 0, "blue");
    assert!(count(&px, [1.0; 4]) > 0, "white");
}

#[test]
fn a_half_transparent_source_paints_its_colour_mixed_with_white() {
    let (mut s, row) = layer("rgb", |_| vec![0.0, 0.0, 1.0, 0.5], &RED);
    click(&mut s, row, W / 2, json!({"area": 0, "style": "dab"}));
    assert!(count(&pixels(&s), [0.5, 0.5, 1.0, 1.0]) > 0);
}

#[test]
fn each_mode_paints_its_own_white() {
    use photocraft_color::ColorMode;
    for (name, mode, current) in [
        ("gray", ColorMode::Grayscale, vec![0.5, 1.0]),
        ("cmyk", ColorMode::Cmyk, vec![0.5, 0.5, 0.5, 0.5, 1.0]),
        ("lab", ColorMode::Lab, vec![0.5, 0.7, 0.3, 1.0]),
    ] {
        let (mut s, row) = layer(name, |_| vec![0.0; current.len()], &current);
        click(&mut s, row, W / 2, json!({"area": 0, "style": "dab"}));
        let mut want = mode_white(mode).unwrap().to_vec();
        want.push(1.0);
        let painted = pixels(&s).chunks_exact(want.len()).any(|p| p.iter().zip(&want).all(|(a, b)| (a - b).abs() < 0.01));
        assert!(painted, "{name}");
    }
}
