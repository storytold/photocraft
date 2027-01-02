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
        let mut p = json!({"palette": "web", "transparency": false});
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
        for forced in ["none", "blackWhite", "primaries", "web"] {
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

/// Converts an image that is white on its left half and clear on its right with `params`, and gives the opaque colours of
/// its table and the entries that a white and a clear pixel are recorded on. The transparent entry must be the last one;
/// a clear pixel is recorded on the first entry instead (a black transparent entry could not be told from it otherwise).
fn half_clear(params: Value) -> (Vec<[u8; 3]>, [u8; 2]) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "transparent"})).unwrap();
    s.edit("half white", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surf.fill_rect(photocraft_geom::Rect::new(0, 0, 4, 8), &[1.0; 4]);
        Ok(())
    })
    .unwrap();
    let r = convert(&mut s, params);
    let doc = &s.active().unwrap().doc;
    let table = doc.color_table.as_ref().unwrap();
    let opaque = table.colors.len() - 1;
    assert_eq!(r, json!({"colors": opaque + 1, "transparentIndex": opaque}));
    assert_eq!(table.transparent.map(usize::from), Some(opaque));
    let layer = &doc.layers[0];
    let known = doc.color_indices.as_ref().unwrap().known(layer.id, layer.surface().unwrap(), doc.bounds()).unwrap();
    (table.colors[..opaque].to_vec(), [known[0], known[7]])
}

#[test]
fn the_transparent_entry_follows_the_colours() {
    let (colors, entries) = half_clear(json!({"palette": "web", "dither": "none"}));
    assert_eq!(colors.len(), 216);
    assert!(descends(&colors));
    assert_eq!(entries, [0, 0], "white, then clear (recorded on the first entry)");
}

/// Not measured, so it stays as it was: the forced colours come first, and they count, as the transparent entry does.
#[test]
fn uniform_keeps_its_table_on_an_image_with_clear_pixels() {
    for (colors, forced, side) in [(64, "blackWhite", 3), (66, "blackWhite", 3), (67, "blackWhite", 4), (65, "none", 4)] {
        let (table, entries) = half_clear(json!({"palette": "uniform", "colors": colors, "forced": forced, "dither": "none"}));
        assert_eq!(table, former_order(forced, quantize::uniform_palette(side * side * side)), "{colors} colours, forced {forced}");
        let white = table.iter().position(|c| *c == [255; 3]).unwrap();
        assert_eq!(entries.map(usize::from), [white, 0], "{colors} colours, forced {forced}: white, then clear (recorded on the first entry)");
    }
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

/// The colours of `cube` in the order conversions matched pixels in before #27172: the forced colours, then the rest of
/// the cube from black up.
fn former_order(forced: &str, cube: Vec<[u8; 3]>) -> Vec<[u8; 3]> {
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

/// Converts `row` with `params` for every dither at 75 and 100 % and names the settings that give a pixel another colour
/// than matching it against `order` does.
fn moved(row: &[[f32; 3]], order: &[[u8; 3]], params: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for (dither, method) in [
        ("none", quantize::Dither::None),
        ("diffusion", quantize::Dither::Diffusion),
        ("pattern", quantize::Dither::Pattern),
        ("noise", quantize::Dither::Noise),
    ] {
        for amount in [75, 100] {
            let mut s = session_with(row);
            let doc = &s.active().unwrap().doc;
            let source = doc.layers[0].surface().unwrap().read_region(doc.bounds());
            let mut px: Vec<[f32; 4]> = source.as_chunks::<4>().0.to_vec();
            let kind = quantize::PaletteKind::from_id(params["palette"].as_str().unwrap()).unwrap();
            let colors = params.get("colors").and_then(Value::as_u64).unwrap_or(256) as usize;
            let cube_step = quantize::measured_dither_step(kind, colors, order.len());
            let former = quantize::quantize_with_step(&mut px, row.len(), order, method, amount as f32 / 100.0, None, cube_step);
            let want: Vec<[u8; 3]> = former.iter().map(|i| order[usize::from(*i)]).collect();
            let mut p = params.clone();
            p["dither"] = json!(dither);
            p["amount"] = json!(amount);
            convert(&mut s, p);
            let got = pixels(&s);
            let changed = got.iter().zip(&want).filter(|(a, b)| a != b).count();
            if changed > 0 {
                out.push(format!("{dither} {amount} %: {changed} of {} pixels", got.len()));
            }
        }
    }
    out
}

/// Two pixels that meet halfway between two web colours under diffusion, then every level of two ramps.
fn ramps() -> Vec<[f32; 3]> {
    let tie = [[8.0 / 255.0, 0.0, 0.0], [22.0 / 255.0, 0.0, 0.0]];
    let ramp = (0..256).map(|i| i as f32 / 255.0);
    tie.into_iter().chain(ramp.clone().map(|v| [v; 3])).chain(ramp.map(|v| [v, 0.3, 1.0 - v])).collect()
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
    for forced in ["none", "blackWhite", "primaries", "web"] {
        let order = former_order(forced, quantize::web_palette());
        assert_eq!(moved(&ramps(), &order, &json!({"palette": "web", "forced": forced})), Vec::<String>::new(), "forced {forced}");
    }
}

#[test]
fn a_pixel_halfway_between_two_uniform_colours_keeps_the_one_it_took_before() {
    // The levels of 3 x 3 x 3 are 0, 127 and 255, those of 5 x 5 x 5 are 0, 64, 127, 191 and 255.
    for (colors, forced, level, kept) in [(27, "none", 191, 127), (125, "none", 159, 127), (128, "blackWhite", 32, 0), (128, "blackWhite", 223, 191)] {
        let mut s = session_with(&[[level as f32 / 255.0, 0.0, 0.0]; 2]);
        convert(&mut s, json!({"palette": "uniform", "colors": colors, "forced": forced, "dither": "none"}));
        assert_eq!(pixels(&s)[0], [kept, 0, 0], "red {level}, {colors} colours, forced {forced}");
    }
}

#[test]
fn a_uniform_conversion_changes_no_pixel_where_the_cube_had_this_size_before() {
    for (colors, forced, side) in
        [(27, "none", 3), (64, "none", 4), (125, "none", 5), (216, "none", 6), (128, "blackWhite", 5), (256, "blackWhite", 6), (256, "primaries", 6)]
    {
        let order = former_order(forced, quantize::uniform_palette(side * side * side));
        let changed = moved(&ramps(), &order, &json!({"palette": "uniform", "colors": colors, "forced": forced}));
        assert_eq!(changed, Vec::<String>::new(), "{colors} colours, forced {forced}");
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
