//! #28531: a fill converts its colour with the document's own CMYK profile whether it stays inside one
//! tile or covers many, whose tiles are painted on worker threads.

use super::*;
use photocraft_color::convert::{CmykSpace, cmyk_to_rgb, rgb_to_cmyk, with_cmyk_space};
use serde_json::json;
use std::sync::Arc;

fn fogra39() -> Arc<Vec<u8>> {
    Arc::new(craft_cms::Builtin::CoatedFogra39.profile().to_bytes().to_vec())
}

/// An 800x100 CMYK document with an empty layer, tagged with `icc`. No tile is ever covered whole, so every
/// tile goes through the per-pixel path.
fn session(depth: u32, icc: Arc<Vec<u8>>) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 100, "mode": "cmyk", "depth": depth, "background": "transparent"})).unwrap();
    Arc::make_mut(s.active_mut().unwrap().doc_mut()).icc_profile = Some(icc);
    s
}

fn row(s: &Session) -> Vec<Vec<f32>> {
    let st = s.active().unwrap();
    let surf = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    (0..800).map(|x| surf.pixel(x, 50).to_vec()).collect()
}

/// The row after `fills`, painted over the whole layer or only over a 20x20 square inside its first tile.
fn filled(depth: u32, icc: &Arc<Vec<u8>>, fills: &[Value], small: bool) -> Vec<Vec<f32>> {
    let mut s = session(depth, icc.clone());
    if small {
        s.execute("select.rect", json!({"x": 40, "y": 40, "width": 20, "height": 20})).unwrap();
    }
    for p in fills {
        s.execute(CMD, p.clone()).unwrap();
    }
    row(&s)
}

#[test]
fn a_whole_layer_gets_the_document_profiles_inks() {
    let icc = fogra39();
    let space = CmykSpace::for_profile(Some(&icc));
    for (depth, step) in [(8, 1.0 / 255.0), (16, 0.001)] {
        for (color, rgb) in [("#000000", [0.0; 3]), ("#ff0000", [1.0, 0.0, 0.0]), ("#0000ff", [0.0, 0.0, 1.0])] {
            let want = with_cmyk_space(space.as_ref(), || rgb_to_cmyk(rgb));
            let built_in = rgb_to_cmyk(rgb);
            assert!(want.iter().zip(built_in).any(|(a, b)| (a - b).abs() > 2.0 * step), "{color}: the profile must differ from the built-in one");
            for (x, got) in filled(depth, &icc, &[json!({"contents": "color", "color": color})], false).iter().enumerate() {
                assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() <= step), "{depth} bit {color} x {x}: {got:?}, want {want:?}");
            }
        }
    }
}

/// Opaque, over a colour at partial opacity, in a blend mode, and Behind (its own tile loop).
#[test]
fn one_tile_and_many_tiles_get_the_same_inks() {
    let icc = fogra39();
    let base = json!({"contents": "color", "color": "#ff8000", "opacity": 60});
    let fill = |mode: &str, opacity: u32| json!({"contents": "color", "color": "#0000ff", "mode": mode, "opacity": opacity});
    let cases =
        [vec![json!({"contents": "black"})], vec![base.clone(), fill("normal", 50)], vec![base.clone(), fill("overlay", 100)], vec![base, fill("behind", 100)]];
    for depth in [8, 16] {
        for fills in &cases {
            let (small, whole) = (filled(depth, &icc, fills, true), filled(depth, &icc, fills, false));
            for (x, got) in whole.iter().enumerate() {
                assert_eq!(got, &small[50], "{depth} bit {fills:?} at x {x}");
            }
        }
    }
}

#[test]
fn a_colour_picked_in_inks_is_written_exactly_over_many_tiles() {
    for depth in [8, 16] {
        let p = json!({"contents": "color", "color": "#1d1d1b", "colorCmyk": [0.0, 0.0, 0.0, 1.0]});
        assert!(filled(depth, &fogra39(), &[p], false).iter().all(|px| px[..] == [0.0, 0.0, 0.0, 1.0, 1.0]), "{depth} bit");
    }
}

/// Content-Aware reads the layer's inks and a pattern from a file holds the file's, both with the document's profile;
/// a pattern defined here holds inks of the built-in conversion, so it is read with that one. All of them keep the
/// colour, inside one tile and across a tile edge.
#[test]
fn contents_read_from_inks_keep_their_colour() {
    let icc = fogra39();
    let space = CmykSpace::for_profile(Some(&icc));
    let rgb = |px: &[f32]| with_cmyk_space(space.as_ref(), || cmyk_to_rgb([px[0], px[1], px[2], px[3]]));
    for depth in [8, 16] {
        for (x, width) in [(40, 20), (236, 40)] {
            let mut s = session(depth, icc.clone());
            s.execute(CMD, json!({"contents": "color", "color": "#336699"})).unwrap();
            let inks = row(&s)[x].clone();
            let around = rgb(&inks);
            let mut surface = photocraft_raster::Surface::new(s.active().unwrap().doc.pixel_format());
            surface.fill_rect(Rect::new(0, 0, 8, 8), &inks);
            let imported = photocraft_doc::pattern::Pattern::new("from a file", surface, 8, 8);
            let imported_id = imported.id.clone();
            s.patterns.upsert(imported);
            s.execute("select.rect", json!({"x": x, "y": 40, "width": width, "height": 20})).unwrap();
            let pattern = s.execute("edit.definePattern", json!({"name": "inks"})).unwrap()["pattern"].clone();
            for fill in [
                json!({"contents": "contentAware", "colorAdaptation": false}),
                json!({"contents": "pattern", "pattern": pattern}),
                json!({"contents": "pattern", "pattern": imported_id}),
            ] {
                s.execute(CMD, json!({"contents": "white"})).unwrap();
                s.execute(CMD, fill.clone()).unwrap();
                for (i, px) in row(&s)[x..x + width].iter().enumerate() {
                    let got = rgb(px);
                    assert!(
                        got.iter().zip(around).all(|(a, b)| (a - b).abs() <= 0.015),
                        "{depth} bit, {width} wide, {fill}, x {}: {got:?}, around it {around:?}",
                        x + i
                    );
                }
            }
        }
    }
}
