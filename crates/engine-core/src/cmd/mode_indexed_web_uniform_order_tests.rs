//! #27172: Indexed Color's Web palette is the 216-colour cube and Uniform the largest cube that fits Colors, both from
//! white down to black with blue changing fastest. Forced colours play no part there; the other palettes keep theirs.

use serde_json::{Value, json};

use crate::Session;
use photocraft_algo::quantize;

/// An RGB document with one column per grey level of a 64-step ramp, plus red, green, blue and mid tones.
fn session() -> Session {
    let ramp = (0..64).map(|i| [(i * 4) as f32 / 255.0; 3]);
    session_with(&ramp.chain([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.2, 0.4, 0.6], [0.7, 0.3, 0.1]]).collect::<Vec<_>>())
}

fn convert(s: &mut Session, params: Value) -> Value {
    s.execute("image.mode.indexedColor", params).unwrap()
}

fn table(params: Value) -> Vec<[u8; 3]> {
    let mut s = session();
    convert(&mut s, params);
    s.active().unwrap().doc.color_table.as_ref().unwrap().colors.clone()
}

/// Strictly descending as (red, green, blue): red changes slowest and blue fastest, with no colour twice.
fn descends(colors: &[[u8; 3]]) -> bool {
    colors.windows(2).all(|w| w[0] > w[1])
}

#[test]
fn web_runs_from_white_to_black_whatever_forced_says() {
    for forced in [None, Some("none"), Some("blackWhite"), Some("primaries"), Some("web")] {
        let mut p = json!({"palette": "web"});
        if let Some(forced) = forced {
            p["forced"] = json!(forced);
        }
        let t = table(p);
        assert_eq!(t.len(), 216, "{forced:?}");
        let start = [[255, 255, 255], [255, 255, 204], [255, 255, 153], [255, 255, 102], [255, 255, 51], [255, 255, 0], [255, 204, 255]];
        assert_eq!(&t[..7], &start, "{forced:?}");
        assert!(descends(&t), "{forced:?}");
        assert_eq!(t[215], [0, 0, 0], "{forced:?}");
    }
}

#[test]
fn uniform_is_the_largest_cube_that_fits_colors() {
    for (colors, side) in [(8, 2), (26, 2), (27, 3), (64, 4), (125, 5), (216, 6), (256, 6)] {
        for forced in ["none", "blackWhite", "primaries"] {
            let t = table(json!({"palette": "uniform", "colors": colors, "forced": forced}));
            assert_eq!(t.len(), side * side * side, "{colors} {forced}");
            assert!(descends(&t), "{colors} {forced}");
            assert_eq!((t[0], t[t.len() - 1]), ([255, 255, 255], [0, 0, 0]), "{colors} {forced}");
        }
    }
}

#[test]
fn uniform_with_fewer_colours_than_a_cube_keeps_its_forced_black_and_white() {
    assert_eq!(table(json!({"palette": "uniform", "colors": 2})), [[0, 0, 0], [255, 255, 255]]);
}

#[test]
fn the_transparent_entry_follows_the_web_colours() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "transparent"})).unwrap();
    s.edit("half white", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surf.fill_rect(photocraft_geom::Rect::new(0, 0, 4, 8), &[1.0; 4]);
        Ok(())
    })
    .unwrap();
    let r = convert(&mut s, json!({"palette": "web", "dither": "none"}));
    assert_eq!(r, json!({"colors": 217, "transparentIndex": 216}));
    let table = s.active().unwrap().doc.color_table.as_ref().unwrap();
    assert!(descends(&table.colors[..216]));
    assert_eq!(table.transparent, Some(216));
    let doc = &s.active().unwrap().doc;
    let layer = &doc.layers[0];
    let known = doc.color_indices.as_ref().unwrap().known(layer.id, layer.surface().unwrap(), doc.bounds()).unwrap();
    assert_eq!(known[..8], [0, 0, 0, 0, 216, 216, 216, 216], "white, then clear");
}

#[test]
fn the_computed_palettes_keep_their_forced_colours_first() {
    for palette in ["exact", "selective", "perceptual", "adaptive"] {
        let t = table(json!({"palette": palette}));
        assert_eq!(&t[..2], &[[0, 0, 0], [255, 255, 255]], "{palette}");
    }
    assert_eq!(table(json!({"palette": "systemWindows", "forced": "none"}))[1], [128, 0, 0]);
    assert_eq!(table(json!({"palette": "systemMac", "forced": "none"}))[1], [255, 255, 204]);
}

/// An 8-bit RGB document holding `row` on each of its four lines.
fn session_with(row: &[[f32; 3]]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": row.len(), "height": 4, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
    s.edit("setup", |doc, active| {
        let data: Vec<f32> = (0..4).flat_map(|_| row.iter().flat_map(|c| [c[0], c[1], c[2], 1.0])).collect();
        let bounds = doc.bounds();
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().write_region(bounds, &data);
        Ok(())
    })
    .unwrap();
    s
}

/// The RGB8 pixels of the document's only layer, row by row.
fn pixels(s: &Session) -> Vec<[u8; 3]> {
    let doc = &s.active().unwrap().doc;
    let data = doc.layers[0].surface().unwrap().read_region(doc.bounds());
    data.as_chunks::<4>().0.iter().map(|p| [0, 1, 2].map(|c| (p[c] * 255.0).round() as u8)).collect()
}

/// The Web palette in the order conversions matched pixels in before #27172: the forced colours, then the rest of the
/// cube from black up.
fn former_order(forced: &str) -> Vec<[u8; 3]> {
    let cube = quantize::web_palette();
    let mut order: Vec<[u8; 3]> = match forced {
        "none" => vec![],
        "blackWhite" => vec![[0, 0, 0], [255, 255, 255]],
        "primaries" => {
            [0, 0xffffff, 0xff0000, 0x00ff00, 0x0000ff, 0x00ffff, 0xff00ff, 0xffff00].map(|c: u32| [(c >> 16) as u8, (c >> 8) as u8, c as u8]).to_vec()
        }
        _ => cube.clone(),
    };
    let rest: Vec<[u8; 3]> = cube.into_iter().filter(|c| !order.contains(c)).collect();
    order.extend(rest);
    order
}

#[test]
fn a_pixel_halfway_between_two_web_colours_keeps_the_one_it_took_before() {
    // Diffusion carries 8 * 7/16 = 3.5 levels to the second pixel: 25.5, halfway between red 0 and 51.
    let mut s = session_with(&[[8.0 / 255.0, 0.0, 0.0], [22.0 / 255.0, 0.0, 0.0]]);
    convert(&mut s, json!({"palette": "web", "dither": "diffusion", "amount": 100}));
    assert_eq!(pixels(&s)[..2], [[0, 0, 0], [0, 0, 0]]);
}

#[test]
fn a_web_conversion_changes_no_pixel_whatever_forced_and_dither_say() {
    // The two pixels above first, for a tie on the way, then every level of two ramps.
    let tie = [[8.0 / 255.0, 0.0, 0.0], [22.0 / 255.0, 0.0, 0.0]];
    let ramp = (0..256).map(|i| i as f32 / 255.0);
    let ramps = ramp.clone().map(|v| [v; 3]).chain(ramp.map(|v| [v, 0.3, 1.0 - v]));
    let row: Vec<[f32; 3]> = tie.into_iter().chain(ramps).collect();
    for (dither, method) in [
        ("none", quantize::Dither::None),
        ("diffusion", quantize::Dither::Diffusion),
        ("pattern", quantize::Dither::Pattern),
        ("noise", quantize::Dither::Noise),
    ] {
        for forced in ["none", "blackWhite", "primaries", "web"] {
            for amount in [75, 100] {
                let mut s = session_with(&row);
                let doc = &s.active().unwrap().doc;
                let source = doc.layers[0].surface().unwrap().read_region(doc.bounds());
                let mut px: Vec<[f32; 4]> = source.as_chunks::<4>().0.to_vec();
                let order = former_order(forced);
                let former = quantize::quantize(&mut px, row.len(), &order, method, amount as f32 / 100.0, None);
                let want: Vec<[u8; 3]> = former.iter().map(|i| order[usize::from(*i)]).collect();
                convert(&mut s, json!({"palette": "web", "dither": dither, "forced": forced, "amount": amount}));
                let got = pixels(&s);
                let moved = got.iter().zip(&want).filter(|(a, b)| a != b).count();
                assert_eq!(moved, 0, "{dither} {amount} %, forced {forced}: {moved} of {} pixels changed", got.len());
            }
        }
    }
}

#[test]
fn every_pixels_index_names_its_colour_in_the_sorted_table() {
    let mut s = session();
    convert(&mut s, json!({"palette": "web"}));
    let doc = &s.active().unwrap().doc;
    let layer = &doc.layers[0];
    let known = doc.color_indices.as_ref().unwrap().known(layer.id, layer.surface().unwrap(), doc.bounds()).unwrap();
    let table = &doc.color_table.as_ref().unwrap().colors;
    let named: Vec<[u8; 3]> = known.iter().map(|i| table[usize::from(*i)]).collect();
    assert_eq!(named, pixels(&s));
}
