//! #27187: Color Decontaminate on an opaque layer cut out with a layer mask gives every pixel the mask does not fully
//! reveal the colour of the revealed pixels nearest to it, out to the edge of the mask's non-zero box. The measured
//! document is a 200x200 layer of colour bars, masked by a rectangle feathered by 8 px.

use photocraft_doc::LayerMask;
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::Session;

const RED: [f32; 3] = [1.0, 0.0, 0.0];
const GREEN: [f32; 3] = [0.0, 1.0, 0.0];
const BLUE: [f32; 3] = [0.0, 0.0, 1.0];
/// Red to x 69, green to x 129, blue from there on.
const BARS: &[(i32, [f32; 3])] = &[(0, RED), (70, GREEN), (130, BLUE)];

fn session(mode: &str, depth: u32, bars: &[(i32, [f32; 3])]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 200, "mode": mode, "depth": depth, "background": "transparent"})).unwrap();
    s.edit("bars", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for (x, [r, g, b]) in bars {
            let px = photocraft_raster::from_rgba(&surf.format(), [*r, *g, *b, 1.0]);
            surf.fill_rect(Rect::new(*x, 0, 200, 200), &px);
        }
        Ok(())
    })
    .unwrap();
    s
}

/// [`session`] with the issue's mask: Reveal Selection of x 60..140, y 40..160 feathered by 8 px.
fn masked(mode: &str, depth: u32, bars: &[(i32, [f32; 3])]) -> Session {
    let mut s = session(mode, depth, bars);
    s.execute("select.rect", json!({"x": 60, "y": 40, "width": 80, "height": 120})).unwrap();
    s.execute("select.modify.feather", json!({"radius": 8})).unwrap();
    s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    s
}

/// [`session`] with a Reveal All mask: the command is greyed without an enabled layer mask (#27198), and a mask that
/// reveals everything has no shape to drive it.
fn revealed(mode: &str, depth: u32, bars: &[(i32, [f32; 3])]) -> Session {
    let mut s = session(mode, depth, bars);
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s
}

fn layer(s: &Session) -> &photocraft_doc::Layer {
    let st = s.active().unwrap();
    st.active_layer.and_then(|id| st.doc.layer(id)).unwrap()
}

fn pixels(s: &Session) -> &Surface {
    layer(s).surface().unwrap()
}

fn mask(s: &Session) -> &LayerMask {
    layer(s).mask.as_ref().unwrap()
}

fn clean(s: &mut Session, params: Value) {
    s.execute("layer.matting.colorDecontaminate", params).unwrap();
}

/// How far the straight RGB of two pixels is apart, as the largest channel difference.
fn apart(a: [f32; 4], b: [f32; 4]) -> f32 {
    (0..3).map(|c| (a[c] - b[c]).abs()).fold(0.0, f32::max)
}

#[test]
fn full_amount_spreads_the_revealed_colour_to_the_edge_of_the_masks_box() {
    let mut s = masked("rgb", 8, BARS);
    let (before, cover) = (pixels(&s).clone(), mask(&s).surface.clone());
    let area = cover.content_bounds();
    assert!(area.x0 <= 45 && area.x1 >= 155, "the feather reaches out: {area:?}");
    clean(&mut s, json!({"amount": 100}));
    let after = pixels(&s);
    for y in 0..200 {
        for x in 0..200 {
            let hidden = cover.sample_channel(x, y, 0) < 1.0;
            let inside = (area.x0..area.x1).contains(&x) && (area.y0..area.y1).contains(&y);
            if hidden && inside {
                assert!(apart(after.rgba(x, y), [0.0, 1.0, 0.0, 1.0]) < 0.06, "{x},{y}: {:?} is not the revealed green", after.rgba(x, y));
            } else {
                assert_eq!(after.pixel(x, y), before.pixel(x, y), "{x},{y} is revealed or outside the box");
            }
        }
    }
    // The corner of the box lies at mask value 0, more than 40 px from the revealed pixels.
    assert_eq!(cover.sample_channel(area.x0, area.y0, 0), 0.0);
}

#[test]
fn the_mask_and_the_layer_bounds_stay() {
    let mut s = masked("rgb", 8, BARS);
    let (cover, bounds) = (mask(&s).clone(), pixels(&s).content_bounds());
    clean(&mut s, json!({"amount": 100}));
    assert_eq!(mask(&s), &cover);
    assert_eq!(pixels(&s).content_bounds(), bounds);
}

#[test]
fn a_higher_amount_changes_more() {
    let changed = |amount: u32, x: i32| {
        let mut s = masked("rgb", 8, BARS);
        let before = pixels(&s).rgba(x, 100);
        clean(&mut s, json!({"amount": amount}));
        apart(pixels(&s).rgba(x, 100), before)
    };
    for x in [45, 56, 64, 132, 140] {
        let row: Vec<f32> = [1, 25, 50, 75, 100].map(|a| changed(a, x)).to_vec();
        assert!(row[0] > 0.0 && row.windows(2).all(|w| w[0] < w[1]), "x {x}: {row:?}");
    }
}

#[test]
fn each_side_spreads_its_own_colour() {
    let mut s = masked("rgb", 8, &[(0, RED), (100, GREEN)]);
    // Paint over what the mask hides, so the revealed colours have something to replace.
    let cover = mask(&s).surface.clone();
    s.edit("hidden blue", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for y in 0..200 {
            for x in (0..200).filter(|x| cover.sample_channel(*x, y, 0) < 1.0) {
                surf.write_pixel(x, y, &[0.0, 0.0, 1.0, 1.0]);
            }
        }
        Ok(())
    })
    .unwrap();
    clean(&mut s, json!({"amount": 100}));
    for (x, want) in [(45, RED), (60, RED), (140, GREEN), (154, GREEN)] {
        let got = pixels(&s).rgba(x, 100);
        assert!(apart(got, [want[0], want[1], want[2], 1.0]) < 0.02, "x {x}: {got:?}, its side reveals {want:?}");
    }
}

#[test]
fn every_colour_mode_and_depth_takes_the_revealed_colour() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("cmyk", 8), ("lab", 8), ("gray", 8)] {
        let mut s = masked(mode, depth, BARS);
        let green = pixels(&s).rgba(100, 100);
        clean(&mut s, json!({"amount": 100}));
        for x in [45, 56, 140, 154] {
            let got = pixels(&s).rgba(x, 100);
            assert!(apart(got, green) < 0.02, "{mode} {depth} x {x}: {got:?}, revealed {green:?}");
            assert_eq!(got[3], 1.0, "{mode} {depth}: alpha stays");
        }
    }
}

#[test]
fn a_mask_that_reveals_nothing_fully_changes_nothing() {
    let mut s = session("rgb", 8, BARS);
    s.edit("half mask", |doc, active| {
        let mut half = LayerMask::hide_all();
        half.surface.fill_rect(Rect::new(40, 40, 160, 160), &[0.5]);
        doc.layer_mut(active.unwrap()).unwrap().mask = Some(half);
        Ok(())
    })
    .unwrap();
    let before = pixels(&s).clone();
    clean(&mut s, json!({"amount": 100}));
    assert_eq!(pixels(&s), &before);
}

#[test]
fn a_mask_with_its_own_feather_or_density_changes_nothing() {
    // Not measured: Properties' Feather and Density change what the mask reveals without changing its pixels.
    for (feather, density) in [(5.0, 1.0), (0.0, 0.6)] {
        let mut s = masked("rgb", 8, BARS);
        s.edit("properties", |doc, active| {
            let mask = doc.layer_mut(active.unwrap()).unwrap().mask.as_mut().unwrap();
            (mask.feather, mask.density) = (feather, density);
            Ok(())
        })
        .unwrap();
        let before = pixels(&s).clone();
        clean(&mut s, json!({"amount": 100}));
        assert_eq!(pixels(&s), &before, "feather {feather}, density {density}");
    }
}

#[test]
fn a_mask_with_a_hard_edge_changes_nothing() {
    // Not measured: everything the mask doesn't reveal is hidden anyway.
    let mut s = session("rgb", 8, BARS);
    s.edit("ellipse", |doc, active| {
        let mut mask = LayerMask::hide_all();
        for y in 40..160 {
            for x in 60..140 {
                let (dx, dy) = ((x as f32 - 99.5) / 40.0, (y as f32 - 99.5) / 60.0);
                if dx * dx + dy * dy <= 1.0 {
                    mask.surface.write_pixel(x, y, &[1.0]);
                }
            }
        }
        doc.layer_mut(active.unwrap()).unwrap().mask = Some(mask);
        Ok(())
    })
    .unwrap();
    let before = pixels(&s).clone();
    clean(&mut s, json!({"amount": 100}));
    assert_eq!(pixels(&s), &before);
}

#[test]
fn too_little_memory_is_an_error_and_changes_nothing() {
    let mut s = masked("rgb", 8, BARS);
    let (before, steps) = (pixels(&s).clone(), s.active().unwrap().history.past_len());
    crate::allocation::fail_next_for_test();
    let refused = s.execute("layer.matting.colorDecontaminate", json!({"amount": 100}));
    assert!(refused.is_err_and(|e| e.to_string().contains("not enough memory for decontaminating a masked layer")));
    assert_eq!((pixels(&s), s.active().unwrap().history.past_len()), (&before, steps));
}

#[test]
fn a_disabled_mask_refuses_it_and_changes_nothing_on_an_opaque_layer() {
    let mut s = masked("rgb", 8, BARS);
    s.edit("mask off", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().mask.as_mut().unwrap().enabled = false;
        Ok(())
    })
    .unwrap();
    let before = pixels(&s).clone();
    // Greyed with the mask disabled (#27198).
    assert!(s.execute("layer.matting.colorDecontaminate", json!({"amount": 100})).is_err());
    assert_eq!(pixels(&s), &before);
}

/// In 8 bits an alpha of 65534 of 65535 would read as opaque, and the mask would drive the command.
#[test]
fn a_16_bit_layer_with_one_almost_opaque_pixel_keeps_to_its_own_transparency() {
    let run = |mut s: Session| {
        s.edit("almost opaque", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().write_pixel(10, 10, &[1.0, 0.0, 0.0, 65534.0 / 65535.0]);
            Ok(())
        })
        .unwrap();
        let before = pixels(&s).clone();
        clean(&mut s, json!({"amount": 100}));
        (before, pixels(&s).clone())
    };
    let (before, with) = run(masked("rgb", 16, BARS));
    assert_eq!(with, run(revealed("rgb", 16, BARS)).1, "the same as without the mask's shape");
    assert_eq!(with.pixel(50, 100), before.pixel(50, 100), "the mask's soft edge is left alone");
}

/// The mask's box reaches past the layer, and its far part costs no copy of it: only the layer's part is converted.
#[test]
fn a_deeper_mask_that_reaches_far_past_the_layer_gives_the_result_of_an_8_bit_one() {
    let cleaned = |sample: photocraft_color::SampleType, untouched: f32| {
        let mut s = session("rgb", 8, BARS);
        s.edit("mask", |doc, active| {
            let mut mask = LayerMask::hide_all();
            let format = photocraft_color::PixelFormat::new(photocraft_color::ColorMode::Grayscale, sample, false);
            mask.surface = Surface::with_default(format, &[untouched]);
            mask.surface.fill_rect(Rect::new(80, 40, 120, 160), &[1.0]);
            mask.surface.fill_rect(Rect::new(120, 40, 150, 160), &[0.5]);
            // Too faint for 8 bits, so it is no part of the box; then a far part that is.
            mask.surface.fill_rect(Rect::new(20, 20, 30, 30), &[0.001]);
            mask.surface.fill_rect(Rect::new(5000, 100, 5010, 110), &[1.0]);
            doc.layer_mut(active.unwrap()).unwrap().mask = Some(mask);
            Ok(())
        })
        .unwrap();
        clean(&mut s, json!({"amount": 100}));
        pixels(&s).clone()
    };
    let eight = cleaned(photocraft_color::SampleType::U8, 0.0);
    assert_eq!(cleaned(photocraft_color::SampleType::U16, 0.0), eight);
    // Where the mask was never touched, a value too faint for 8 bits makes no difference either.
    assert_eq!(cleaned(photocraft_color::SampleType::U16, 0.001), eight);
    assert!(apart(eight.rgba(199, 100), [0.0, 1.0, 0.0, 1.0]) < 0.02, "the box goes on to the layer's edge: {:?}", eight.rgba(199, 100));
    assert_eq!(eight.rgba(25, 100), [1.0, 0.0, 0.0, 1.0], "left of the box nothing changes");
}

#[test]
fn a_layer_with_transparent_pixels_of_its_own_gives_the_same_result_with_and_without_the_masks_shape() {
    // Not measured: such a layer keeps cleaning its own transparency edge only.
    let soft_edge = |s: &mut Session| {
        s.edit("soft edge", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surf.fill_rect(Rect::new(0, 0, 60, 200), &[0.0; 4]);
            surf.fill_rect(Rect::new(60, 0, 66, 200), &[1.0, 0.0, 1.0, 0.5]);
            Ok(())
        })
        .unwrap();
    };
    let mut with = masked("rgb", 8, BARS);
    let mut without = revealed("rgb", 8, BARS);
    for s in [&mut with, &mut without] {
        soft_edge(s);
        let before = pixels(s).rgba(63, 100);
        clean(s, json!({"amount": 100}));
        assert_ne!(pixels(s).rgba(63, 100), before, "the layer's own edge is cleaned");
    }
    assert_eq!(pixels(&with), pixels(&without));
}
