//! #17734: with All Layers on, the Paint Bucket matches the composite with its own rule, as a
//! single-layer fill matches its pixels: a seed of alpha 0 matches only alpha-0 pixels, and a seed
//! of alpha 1..255 never matches alpha-0 pixels. Anti-alias on, a transparency-locked target and
//! the documents that were not measured keep the Magic Wand's rule.

use super::*;
use photocraft_geom::Rect;

const WIDTH: i32 = 121;
const HEIGHT: i32 = 256;

/// The issue's image on the active layer: pixel (x, y) is grey 100 + (x − 60) at alpha y.
fn image(s: &mut Session) {
    s.edit("setup", |doc, active| {
        let mut px = Vec::with_capacity((WIDTH * HEIGHT * 4) as usize);
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let grey = (100 + x - 60) as f32 / 255.0;
                px.extend_from_slice(&[grey, grey, grey, y as f32 / 255.0]);
            }
        }
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().write_region(Rect::new(0, 0, WIDTH, HEIGHT), &px);
        Ok(())
    })
    .unwrap();
}

fn new_document(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": WIDTH, "height": HEIGHT, "depth": depth, "background": "transparent"})).unwrap();
    image(&mut s);
    s
}

/// The image with a new empty layer over it, active: the target of the All Layers fill.
fn document(depth: u32) -> Session {
    let mut s = new_document(depth);
    s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
    s
}

fn bucket(all_layers: bool) -> Value {
    json!({"x": 60, "y": 128, "tolerance": 32, "contiguous": false, "antiAlias": false, "sampleAllLayers": all_layers, "color": "#00ff00"})
}

/// The pixels of the active layer that are green of at least `alpha`, as (x, y).
fn green(s: &Session, alpha: f32) -> Vec<(i32, i32)> {
    let d = s.active().unwrap();
    let px = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().read_region(d.doc.bounds());
    px.chunks(4)
        .enumerate()
        .filter(|(_, p)| p[..3].iter().zip([0.0, 1.0, 0.0]).all(|(a, b)| (a - b).abs() < 1e-3) && p[3] >= alpha)
        .map(|(i, _)| ((i % WIDTH as usize) as i32, (i / WIDTH as usize) as i32))
        .collect()
}

/// The opaque green pixels of the active layer.
fn filled(s: &Session) -> Vec<(i32, i32)> {
    green(s, 0.999)
}

/// Colour and alpha each within Tolerance of the seed at (60, 128): the Magic Wand's fill of the
/// image, rows 96..160 and dv −32..32.
fn wand() -> Vec<(i32, i32)> {
    (96..=160).flat_map(|y| (28..=92).map(move |x| (x, y))).collect()
}

/// The issue's fill at (60, 128), Tolerance 32: every pixel of alpha 1..255 whose grey is within 32
/// of the seed's, rows 1..255 and dv −32..32.
fn measured() -> Vec<(i32, i32)> {
    (1..HEIGHT).flat_map(|y| (28..=92).map(move |x| (x, y))).collect()
}

/// The bottom layer's pixels, which no All Layers fill touches.
fn image_pixels(s: &Session) -> Vec<f32> {
    let d = s.active().unwrap();
    let under = d.doc.layers.iter().find(|l| l.name != "Top").unwrap().id;
    d.doc.layer(under).unwrap().surface().unwrap().read_region(d.doc.bounds())
}

#[test]
fn all_layers_fills_what_the_single_layer_fill_of_the_image_fills() {
    for depth in [8, 16] {
        // The single-layer fill of the image itself.
        let mut single = new_document(depth);
        single.execute("paint.bucket", bucket(false)).unwrap();
        let single = filled(&single);

        let mut s = document(depth);
        let under = image_pixels(&s);
        s.execute("paint.bucket", bucket(true)).unwrap();
        assert_eq!(filled(&s), single, "depth {depth}: All Layers fills the set the single-layer fill does");
        assert_eq!(filled(&s), measured(), "depth {depth}: rows 1..255, dv −32..32");
        assert_eq!(image_pixels(&s), under, "depth {depth}: the fill goes into the target layer only");
    }
}

#[test]
fn a_visible_seed_at_full_tolerance_leaves_the_composite_s_transparent_pixels_alone() {
    for depth in [8, 16] {
        let mut s = document(depth);
        let mut p = bucket(true);
        p["tolerance"] = json!(255);
        s.execute("paint.bucket", p).unwrap();
        let got = filled(&s);
        assert_eq!(got.len(), ((HEIGHT - 1) * WIDTH) as usize, "depth {depth}: rows 1..255, every column");
        assert!(got.iter().all(|&(_, y)| y != 0), "depth {depth}: the alpha-0 row is not filled");
    }
}

/// Row 128 with stored 16-bit alphas off the exact 8-bit steps, over the image: the seed at (60, 128)
/// with alpha 32769, and candidates beside it.
fn off_the_steps(s: &mut Session) {
    let stored = |levels: u32| levels as f32 / 65535.0;
    let px = |grey: u32, alpha: u32| [grey as f32 / 255.0, grey as f32 / 255.0, grey as f32 / 255.0, stored(alpha)];
    s.edit("setup", |doc, active| {
        let row = [px(100, 32_769), px(110, 257), px(110, 25_701), px(90, 32_769)].concat();
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().write_region(Rect::new(60, 128, 64, 129), &row);
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_16_bit_document_s_all_layers_fill_matches_as_its_single_layer_fill_does_between_the_8_bit_alpha_steps() {
    // The seed's stored alpha is not an exact 8-bit step, so the single-layer rule keeps its alpha
    // band: the grey 110 at alpha 1 is too far from the seed's alpha, the grey 90 at it is not.
    let mut single = new_document(16);
    off_the_steps(&mut single);
    single.execute("paint.bucket", bucket(false)).unwrap();
    let single = filled(&single);
    assert!(!single.contains(&(61, 128)) && single.contains(&(63, 128)), "the single-layer fill: {single:?}");

    let mut s = new_document(16);
    off_the_steps(&mut s);
    s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
    s.execute("paint.bucket", bucket(true)).unwrap();
    assert_eq!(filled(&s), single, "All Layers fills the set the single-layer fill does");
}

#[test]
fn anti_alias_on_and_the_documents_that_were_not_measured_keep_the_magic_wand_s_rule() {
    // Colour and alpha each within Tolerance, so rows 96..160 only: Anti-alias on in the measured
    // documents, and 32-bit RGB.
    let mut s = document(32);
    s.execute("paint.bucket", bucket(true)).unwrap();
    assert_eq!(filled(&s), wand(), "32-bit RGB");
    for depth in [8, 16] {
        let mut s = document(depth);
        let mut p = bucket(true);
        p["antiAlias"] = json!(true);
        s.execute("paint.bucket", p).unwrap();
        assert_eq!(filled(&s), wand(), "depth {depth}, Anti-alias on");
    }
}

#[test]
fn a_transparency_locked_target_keeps_the_magic_wand_s_rule_with_all_layers() {
    // No All Layers fill into a locked layer was measured, so it keeps today's rule. The locked
    // image layer itself is the target, so the composite is the image: the grey 110 at alpha 255 is
    // within Tolerance of the seed's grey and far from its alpha 128, and stays as it is.
    for depth in [8, 16] {
        let mut s = new_document(depth);
        s.execute("layer.lockLayers", json!({"transparency": true})).unwrap();
        s.execute("paint.bucket", bucket(true)).unwrap();
        // A locked fill keeps each pixel's own alpha, so every green pixel counts, at any alpha.
        assert_eq!(green(&s, 0.5 / 255.0), wand(), "depth {depth}: a locked target");
    }
}
