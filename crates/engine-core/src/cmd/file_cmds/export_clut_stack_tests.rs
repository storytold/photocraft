//! #13742: an exported colour lookup table holds the whole visible stack above the Background,
//! pixel layers and masks included, with the lattice laid out over the canvas in place of the
//! Background's pixels. Values from the issue's measurements, within 1/4096.

use super::*;
use photocraft_doc::LayerMask;
use serde_json::json;

const RED: [f32; 4] = [200.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 1.0];
const GREEN: [f32; 4] = [0.0, 160.0 / 255.0, 0.0, 1.0];

/// The issue's document: 200 x 150 RGB/8, Background red on the left half and white on the
/// right, an Invert adjustment layer on top. Returns the session and the Invert's id.
fn session() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 150})).unwrap();
    {
        let st = s.active_mut().unwrap();
        let doc = std::sync::Arc::make_mut(st.doc_mut());
        let surface = doc.layers[0].surface_mut().unwrap();
        let red = photocraft_raster::from_rgba(&surface.format(), RED);
        surface.fill_rect(Rect::new(0, 0, 100, 150), &red);
    }
    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    let invert = s.active().unwrap().active_layer.unwrap();
    (s, invert)
}

fn edit(s: &mut Session, f: impl FnOnce(&mut Document)) {
    let st = s.active_mut().unwrap();
    f(std::sync::Arc::make_mut(st.doc_mut()));
}

/// A filled 200 x 150 green pixel layer at `opacity`.
fn green(doc: &Document, opacity: f32) -> Layer {
    let fmt = doc.pixel_format();
    let mut l = Layer::raster("Green", fmt);
    l.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 200, 150), &photocraft_raster::from_rgba(&fmt, GREEN));
    l.opacity = opacity;
    l
}

/// The table's entries, indexed `b·n² + g·n + r`.
fn entries(s: &mut Session) -> Vec<[f32; 3]> {
    let r = s.execute("file.export.colorLookupTables", json!({"size": 7})).unwrap();
    parse(r["cube"].as_str().unwrap())
}

fn parse(cube: &str) -> Vec<[f32; 3]> {
    cube.lines()
        .filter(|l| l.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .map(|l| {
            let v: Vec<f32> = l.split(' ').map(|x| x.parse().unwrap()).collect();
            [v[0], v[1], v[2]]
        })
        .collect()
}

fn at(e: &[[f32; 3]], r: usize, g: usize, b: usize) -> [f32; 3] {
    e[b * 49 + g * 7 + r]
}

fn near(got: [f32; 3], want: [f32; 3]) -> bool {
    got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 1.0 / 4096.0)
}

fn input(r: usize, g: usize, b: usize) -> [f32; 3] {
    [r as f32 / 6.0, g as f32 / 6.0, b as f32 / 6.0]
}

#[test]
fn an_invert_over_the_background_is_the_exact_inverse_whatever_the_backgrounds_pixels() {
    let (mut s, _) = session();
    let e = entries(&mut s);
    assert_eq!(e.len(), 343);
    assert!(near(at(&e, 0, 0, 0), [1.0; 3]) && near(at(&e, 6, 6, 6), [0.0; 3]));
    for b in 0..7 {
        for g in 0..7 {
            for r in 0..7 {
                let i = input(r, g, b);
                assert!(near(at(&e, r, g, b), i.map(|v| 1.0 - v)), "({r},{g},{b})");
            }
        }
    }
}

#[test]
fn a_hidden_invert_gives_the_identity_with_no_error() {
    let (mut s, invert) = session();
    edit(&mut s, |d| d.layer_mut(invert).unwrap().visible = false);
    // The command itself stays disabled without a visible adjustment layer (its menu rules are
    // #13743's); the table it bakes is the identity, not an error.
    let doc = s.active().unwrap().doc.clone();
    let e = parse(&bake_cube_stack(7, "t", &doc).unwrap());
    assert!(near(at(&e, 0, 0, 0), [0.0; 3]) && near(at(&e, 3, 3, 3), [0.5; 3]) && near(at(&e, 6, 6, 6), [1.0; 3]));
}

/// A PSD's 50 % opacity is 128/255.
#[test]
fn pixel_layers_above_and_below_the_invert_count() {
    let (mut s, _) = session();
    edit(&mut s, |d| {
        let l = green(d, 128.0 / 255.0);
        d.layers.push(l);
    });
    let e = entries(&mut s);
    assert!(near(at(&e, 0, 0, 0), [0.498047, 0.812988, 0.498047]), "{:?}", at(&e, 0, 0, 0));
    assert!(near(at(&e, 6, 6, 6), [0.0, 0.314941, 0.0]), "{:?}", at(&e, 6, 6, 6));

    let (mut s, _) = session();
    edit(&mut s, |d| {
        let l = green(d, 1.0);
        d.layers.push(l);
    });
    assert!(entries(&mut s).iter().all(|v| near(*v, [0.0, 0.627441, 0.0])), "opaque green on top: a constant");

    let (mut s, _) = session();
    edit(&mut s, |d| {
        let l = green(d, 1.0);
        d.layers.insert(1, l);
    });
    assert!(entries(&mut s).iter().all(|v| near(*v, [1.0, 0.372559, 1.0])), "opaque green under the Invert: a constant");
}

#[test]
fn a_half_masked_invert_inverts_the_entries_laid_on_its_revealed_half() {
    let (mut s, invert) = session();
    edit(&mut s, |d| {
        let mut mask = LayerMask::reveal_all();
        mask.surface.fill_rect(Rect::new(0, 0, 100, 150), &[0.0]);
        d.layer_mut(invert).unwrap().mask = Some(mask);
    });
    let e = entries(&mut s);
    let (mut inverted, mut identity) = (0, 0);
    for b in 0..7 {
        for g in 0..7 {
            for r in 0..7 {
                let (v, i) = (at(&e, r, g, b), input(r, g, b));
                if near(v, i.map(|x| 1.0 - x)) {
                    inverted += 1;
                } else if near(v, i) {
                    identity += 1;
                }
            }
        }
    }
    assert_eq!((inverted, identity), (169, 174), "as measured (the grey centre counts as inverted)");
}

#[test]
fn explicit_layers_and_the_selection_keep_the_adjustment_only_table() {
    let (mut s, invert) = session();
    edit(&mut s, |d| {
        let l = green(d, 1.0);
        d.layers.push(l);
    });
    let r = s.execute("file.export.colorLookupTables", json!({"size": 7, "layers": [invert.0]})).unwrap();
    assert_eq!(r["layerCount"], 1);
    assert!(r["cube"].as_str().unwrap().contains("1.000000 1.000000 1.000000"), "the Invert alone, as before");
    let r = s.execute("file.export.colorLookupTables", json!({"size": 7, "scope": "selected"}));
    assert!(r.is_ok() || r.unwrap_err().to_string().contains("adjustment"), "the selection path is unchanged");
}

#[test]
fn small_and_large_canvases_never_panic() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1, "height": 1})).unwrap();
    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    let err = s.execute("file.export.colorLookupTables", json!({"size": 129})).unwrap_err();
    assert!(err.to_string().contains("too small"), "{err}");
    let e = entries(&mut s);
    assert!(near(at(&e, 2, 4, 5), input(2, 4, 5).map(|v| 1.0 - v)), "a 1 x 1 canvas takes one pass per entry");
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 12000, "height": 9000})).unwrap();
    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    let e = entries(&mut s);
    assert!(near(at(&e, 0, 0, 0), [1.0; 3]), "only the lattice rows are rendered");
}

/// CodeRabbit on #15045: the column is computed in 64 bits (`c * w` overflows a 32-bit `usize`: with
/// 129 points and a 300000 px canvas the last column's product is 4,992,000,000).
#[test]
fn a_wide_canvas_reads_the_right_column() {
    assert_eq!(lattice_pos(129, 300_000, 300_000, 16_640, 128), (299_981, 297_674));
    assert_eq!(lattice_pos(33, 200, 150, 0, 0), (0, 0));
    assert_eq!(lattice_pos(33, 200, 150, 1088, 32), (199, 145));
}

/// CodeRabbit on #15045: the work limit comes from counts alone, so a 1 x 1 canvas at 129 points is
/// refused without a pass per entry (2146689 of them) being allocated.
#[test]
fn the_work_limit_is_known_before_any_pass_is_built() {
    assert!(stack_render_rows(129, 1, 1) > MAX_STACK_RENDERS, "2146689 entries share one pixel");
    assert_eq!(stack_render_rows(33, 1, 1), 33 * 33 * 33);
    assert!(stack_render_rows(33, 12_000, 9_000) <= MAX_STACK_RENDERS);
}

/// CodeRabbit on #15045: no render's lattice holds more than 64 tiles, however large the canvas (35937
/// samples in tiles of their own would be 35 GiB), and every entry is still in exactly one chunk.
#[test]
fn a_huge_canvas_is_rendered_in_bounded_chunks() {
    let (n, w, h) = (33usize, 300_000usize, 300_000usize);
    let mut pass = Vec::new();
    for g in 0..n {
        for c in 0..n * n {
            pass.push((c, g, lattice_pos(n, w, h, c, g)));
        }
    }
    let total = pass.len();
    let chunks = split_by_tiles(vec![pass]);
    assert_eq!(chunks.iter().map(Vec::len).sum::<usize>(), total, "no entry lost or repeated");
    let tile = photocraft_geom::TILE_SIZE as usize;
    for chunk in &chunks {
        let tiles: std::collections::HashSet<_> = chunk.iter().map(|e| (e.2.0 / tile, e.2.1 / tile)).collect();
        assert!(tiles.len() <= MAX_LATTICE_TILES, "{} tiles", tiles.len());
    }
    assert!(chunks.len() > 100, "{} chunks", chunks.len());
}

/// The bake itself on a canvas that needed 35 GiB of lattice tiles: it finishes and is still the
/// inverse, with only chunked renders.
#[test]
fn a_huge_canvas_still_bakes_the_stack() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200_000, "height": 150_000})).unwrap();
    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    // 17 points: 4913 entries, each in a tile of its own at this size, still exercising chunked baking.
    let cube = s.execute("file.export.colorLookupTables", json!({"size": 17})).unwrap();
    let e = parse(cube["cube"].as_str().unwrap());
    assert_eq!(e.len(), 17 * 17 * 17);
    assert!(near(e[0], [1.0; 3]) && near(e[e.len() - 1], [0.0; 3]), "the inverse at both corners");
    assert!(near(e[17 * 17 * 8 + 17 * 8 + 8], [0.5; 3]), "and the middle");
}

/// CodeRabbit on #15045: the lattice that replaces the Background keeps its locks, so a deep-knockout layer above it
/// (0 % fill: the knocked-out area shows bare) knocks out to the lattice, not to transparency: the Invert on top still
/// gives the exact inverse of every entry.
#[test]
fn a_deep_knockout_layer_knocks_out_to_the_lattice() {
    let (mut s, _) = session();
    edit(&mut s, |d| {
        let mut l = green(d, 1.0);
        l.advanced.knockout = photocraft_doc::Knockout::Deep;
        l.fill_opacity = 0.0;
        d.layers.insert(1, l);
    });
    let e = entries(&mut s);
    for (r, g, b) in [(0, 0, 0), (6, 0, 3), (2, 5, 1), (6, 6, 6)] {
        assert!(near(at(&e, r, g, b), input(r, g, b).map(|v| 1.0 - v)), "({r},{g},{b}): {:?}", at(&e, r, g, b));
    }
}

/// CodeRabbit on #15045: the public helper keeps the earlier adjustment table only for a canvas too small for the
/// lattice (and other modes); it returns a table, not a hidden failure.
#[test]
fn bake_cube_keeps_the_adjustment_table_on_a_canvas_too_small_for_the_lattice() {
    let (mut s, _) = session();
    // 1 x 1 at 41 points needs more renders than the limit: the stack bake refuses, the helper keeps the earlier table.
    s.execute("image.canvasSize", json!({"width": 1, "height": 1, "anchor": "center"})).unwrap();
    let doc = s.active().unwrap().doc.clone();
    assert!(bake_cube_stack(41, "t", &doc).is_err(), "the stack bake refuses a canvas this small");
    let cube = bake_cube(&doc, 41, "t").expect("the earlier table");
    let adjustments: Vec<&Layer> = doc.layers.iter().filter(|l| l.visible && matches!(l.content, LayerContent::Adjustment(_))).collect();
    assert_eq!(cube, bake_cube_layers(41, "t", &adjustments, doc.depth, true), "the adjustment-only table");
}

/// #22746: Clarity and dehaze reads other pixels, which a table of colours can't express.
#[test]
fn a_visible_clarity_and_dehaze_layer_is_refused() {
    let (mut s, invert) = session();
    s.execute("layer.newAdjustmentLayer.clarityDehaze", json!({"clarity": 80})).unwrap();
    let clarity = s.active().unwrap().active_layer.unwrap();
    let mut export = |p: serde_json::Value| s.execute("file.export.colorLookupTables", p);
    assert!(export(json!({"size": 7})).is_err(), "the whole stack");
    assert!(export(json!({"size": 7, "layers": [clarity.0]})).is_err(), "the layer itself");
    assert!(export(json!({"size": 7, "layers": [invert.0]})).is_ok(), "another layer alone");
    edit(&mut s, |d| d.layer_mut(clarity).unwrap().visible = false);
    assert!(s.execute("file.export.colorLookupTables", json!({"size": 7})).is_ok(), "hidden");
}

/// A Light layer's Contrast, Highlights, Shadows and Whites follow the image (#6543); Exposure alone maps each
/// colour by itself.
#[test]
fn a_light_layer_is_refused_unless_it_maps_colours_alone() {
    let (mut s, _) = session();
    s.execute("layer.newAdjustmentLayer.light", json!({"shadows": 40})).unwrap();
    let e = s.execute("file.export.colorLookupTables", json!({"size": 7})).unwrap_err().to_string();
    assert!(e.contains("Light 1"), "{e}");
    s.execute("layer.setAdjustment", json!({"shadows": 0, "exposure": 1})).unwrap();
    s.execute("file.export.colorLookupTables", json!({"size": 7})).unwrap();
}

/// The table holds a Light layer's Exposure as the document shows it, in the stack's export and the layer's own.
#[test]
fn a_light_layers_exposure_is_in_the_table() {
    let (mut s, invert) = session();
    edit(&mut s, |d| {
        d.remove(invert);
        let grey = photocraft_raster::from_rgba(&d.layers[0].surface().unwrap().format(), [51.0 / 255.0, 102.0 / 255.0, 153.0 / 255.0, 1.0]);
        d.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 200, 150), &grey);
    });
    s.execute("layer.newAdjustmentLayer.light", json!({"exposure": 1})).unwrap();
    let light = s.active().unwrap().active_layer.unwrap();
    let shown = photocraft_compose::flatten(&s.active().unwrap().doc).get(50, 50);
    // With 11 points the colour 0.2, 0.4, 0.6 is an entry; the document shows it in whole 8-bit levels.
    for params in [json!({"size": 11}), json!({"size": 11, "layers": [light.0]})] {
        let r = s.execute("file.export.colorLookupTables", params.clone()).unwrap();
        let entry = parse(r["cube"].as_str().unwrap())[6 * 121 + 4 * 11 + 2];
        assert!(entry.iter().zip(shown).all(|(a, b)| (a - b).abs() < 1.0 / 255.0), "{params}: {entry:?}, shown {shown:?}");
    }
}

/// A 32-bit document does not hold Light: it shows the layer as Brightness/Contrast with the layer's Contrast, so
/// the table does too (Exposure and the image-following settings left out), and nothing in it reads the neighbours.
#[test]
fn a_light_layer_in_a_32_bit_document_is_baked_as_the_document_shows_it() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 150, "depth": 32})).unwrap();
    let light = Layer::new(
        "Light 1",
        LayerContent::Adjustment(photocraft_doc::Adjustment::Light { exposure: 2.0, contrast: 0.0, highlights: 0.0, shadows: 40.0, whites: 0.0, blacks: 0.0 }),
    );
    let id = light.id;
    edit(&mut s, |d| d.layers.push(light));
    assert!(s.active().unwrap().doc.depth == photocraft_color::SampleType::F32);
    for params in [json!({"size": 7}), json!({"size": 7, "layers": [id.0]})] {
        let r = s.execute("file.export.colorLookupTables", params.clone()).unwrap();
        let e = parse(r["cube"].as_str().unwrap());
        assert_eq!(e.len(), 343, "{params}");
        for (r, g, b) in [(0, 0, 0), (6, 0, 3), (2, 5, 1), (3, 3, 3), (6, 6, 6)] {
            assert!(near(at(&e, r, g, b), input(r, g, b)), "{params}: ({r},{g},{b}): {:?}", at(&e, r, g, b));
        }
    }
}

/// Grain follows the pixel position, so a table with it would be speckled: both exports leave it out and say so.
#[test]
fn a_grain_layer_is_left_out_of_the_table_and_named() {
    let (mut s, invert) = session();
    let plain = entries(&mut s);
    let made = s.execute("layer.newAdjustmentLayer.grain", json!({"amount": 80})).unwrap();
    let grain = made["layer"].as_u64().unwrap();
    for params in [json!({"size": 7}), json!({"size": 7, "layers": [invert.0, grain]})] {
        let r = s.execute("file.export.colorLookupTables", params.clone()).unwrap();
        let table = parse(r["cube"].as_str().unwrap());
        assert_eq!(table.len(), plain.len(), "{params}: the table lost or gained entries");
        assert!(table.iter().flatten().zip(plain.iter().flatten()).all(|(a, b)| (a - b).abs() < 1.0 / 4096.0), "{params}: grain reached the table");
        assert_eq!(r["layerCount"], 1, "{params}");
        assert!(r["warnings"][0].as_str().unwrap().contains("Grain 1"), "{params}: {}", r["warnings"]);
    }
    assert!(s.execute("file.export.colorLookupTables", json!({"size": 7, "layers": [grain]})).is_err());
}

/// An adjustment clipped to a Grain layer stays in the table when the grain is left out.
#[test]
fn a_layer_clipped_to_a_grain_layer_stays_in_the_table() {
    let (mut s, _) = session();
    let plain = entries(&mut s);
    s.execute("layer.newAdjustmentLayer.grain", json!({"amount": 80})).unwrap();
    edit(&mut s, |d| {
        d.layers.swap(1, 2);
        d.layers[2].clipped = true;
        assert!(adds_grain(&d.layers[1]), "the Grain layer is the clipping base");
    });
    let r = s.execute("file.export.colorLookupTables", json!({"size": 7})).unwrap();
    let table = parse(r["cube"].as_str().unwrap());
    assert_eq!(table.len(), plain.len());
    assert!(table.iter().zip(&plain).all(|(a, b)| near(*a, *b)), "the clipped Invert is missing or grain reached the table");
    assert_eq!(r["layerCount"], 1);
    assert!(r["warnings"][0].as_str().unwrap().contains("Grain 1"), "{}", r["warnings"]);
}

/// Only the noise is left out: a Grain layer's blend mode changes colours evenly, so the table keeps it.
#[test]
fn a_grain_layers_blend_mode_stays_in_the_table() {
    let (mut s, _) = session();
    s.execute("layer.newAdjustmentLayer.grain", json!({"amount": 80})).unwrap();
    edit(&mut s, |d| d.layers[2].blend = photocraft_color::BlendMode::Multiply);
    let e = entries(&mut s);
    for (r, g, b) in [(0, 0, 0), (3, 3, 3), (1, 4, 6)] {
        assert!(near(at(&e, r, g, b), input(r, g, b).map(|v| (1.0 - v) * (1.0 - v))), "({r},{g},{b}): {:?}", at(&e, r, g, b));
    }
}
