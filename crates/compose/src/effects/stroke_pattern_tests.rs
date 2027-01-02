//! #14998: a pattern stroke places its pattern like a Pattern Overlay, with angle, scale, Link
//! with Layer and phase. The measured rows are on the issue's test document: 400 x 300 RGB, grey
//! (128,128,128) Background, an orange layer rectangle at x 100..300, y 75..225, a 20 px stroke and
//! a 16 x 16 pattern (white, black 8 x 8 squares top-left and bottom-right). Row y = 60 from x 76 to
//! 135: `#` black, `.` white, `g` the grey Background; `?` (edge anti-alias) is free.

use photocraft_color::{BlendMode, Color, ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Effect, FxCommon, FxPaint, Layer, Pattern, StrokeFill, StrokeFx, StrokePosition};
use photocraft_geom::{Rect, Size};
use photocraft_raster::Surface;

const GREY: f32 = 128.0 / 255.0;

fn checker() -> Pattern {
    let mut tile = Surface::new(PixelFormat::RGBA8);
    tile.fill_rect(Rect::new(0, 0, 16, 16), &[1.0, 1.0, 1.0, 1.0]);
    tile.fill_rect(Rect::new(0, 0, 8, 8), &[0.0, 0.0, 0.0, 1.0]);
    tile.fill_rect(Rect::new(8, 8, 16, 16), &[0.0, 0.0, 0.0, 1.0]);
    Pattern::new("Checker", tile, 16, 16)
}

struct Setup {
    position: StrokePosition,
    scale: f32,
    angle: f32,
    link: bool,
    phase: (f32, f32),
    /// How far the layer moved after the stroke was set (its reference point moves with it).
    moved: (i32, i32),
    /// The layer's effects reference point before the move; `layer.layerStyle.stroke` gives a
    /// layer without one 0 / 0.
    reference: Option<(f64, f64)>,
}

const BASE: Setup =
    Setup { position: StrokePosition::Outside, scale: 1.0, angle: 0.0, link: true, phase: (0.0, 0.0), moved: (0, 0), reference: Some((0.0, 0.0)) };

fn doc(s: &Setup) -> Document {
    let pat = checker();
    let mut d = Document::with_background("Stroke pattern", Size::new(400, 300), ColorMode::Rgb, SampleType::U8, Color::rgb(GREY, GREY, GREY));
    let mut l = Layer::raster("Shape", d.pixel_format());
    l.surface_mut().unwrap().fill_rect(Rect::from_xywh(100 + s.moved.0, 75 + s.moved.1, 200, 150), &[1.0, 128.0 / 255.0, 0.0, 1.0]);
    let paint = FxPaint::Pattern { name: pat.name.clone(), id: pat.id.clone(), scale: s.scale };
    let fill = StrokeFill { angle: s.angle, link: s.link, phase: s.phase, ..StrokeFill::default() };
    l.effects.items.push(Effect::Stroke(StrokeFx {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        size: 20.0,
        position: s.position,
        paint,
        overprint: false,
        fill,
    }));
    l.effects.reference = s.reference.map(|(x, y)| (x + f64::from(s.moved.0), y + f64::from(s.moved.1)));
    d.patterns.push(pat);
    d.layers.push(l);
    d
}

fn letter(p: [f32; 4]) -> char {
    let close = |v: f32, t: f32| (v - t).abs() <= 2.0 / 255.0;
    if p[..3].iter().all(|v| close(*v, 0.0)) {
        '#'
    } else if p[..3].iter().all(|v| close(*v, 1.0)) {
        '.'
    } else if p[..3].iter().all(|v| close(*v, GREY)) {
        'g'
    } else {
        '?'
    }
}

fn row60(d: &Document) -> String {
    let buf = crate::render(d, d.bounds());
    (76..136).map(|x| letter(buf.get(x, 60))).collect()
}

/// `actual` matches `expected` everywhere `expected` isn't `?`.
fn assert_row(d: &Document, expected: &str, what: &str) {
    let actual = row60(d);
    assert_eq!(actual.len(), expected.len());
    let ok = actual.chars().zip(expected.chars()).all(|(a, e)| e == '?' || a == e);
    assert!(ok, "{what}\n  got      {actual}\n  expected {expected}");
}

#[test]
fn p_base_tiles_from_the_document_origin() {
    assert_row(&doc(&BASE), "gggggggggg??########........########........########........", "pBase");
}

#[test]
fn p_link_mv_moves_the_pattern_with_the_layer() {
    let d = doc(&Setup { moved: (5, 3), ..BASE });
    assert_row(&d, "ggggggggggggggggggg??####........########........########...", "pLinkMv");
}

#[test]
fn p_no_link_mv_keeps_the_pattern_on_the_document_grid() {
    let d = doc(&Setup { moved: (5, 3), link: false, ..BASE });
    assert_row(&d, "ggggggggggggggggggg??.......########........########........", "pNoLinkMv");
}

#[test]
fn an_unlinked_stroke_ignores_the_layer_corner_too() {
    // No reference point: a linked stroke tiles from the layer's corner as before, an unlinked
    // one from the document origin.
    let d = doc(&Setup { moved: (5, 3), link: false, reference: None, ..BASE });
    assert_row(&d, "ggggggggggggggggggg??.......########........########........", "pNoLinkMv without fxrp");
}

#[test]
fn p_scale_50_halves_the_period() {
    let d = doc(&Setup { scale: 0.5, ..BASE });
    assert_row(&d, "gggggggggg??....####....####....####....####....####....####", "pScale50");
}

#[test]
fn p_phase_shifts_the_pattern_by_its_pixels() {
    let d = doc(&Setup { phase: (4.0, 0.0), ..BASE });
    assert_row(&d, "gggggggggg??....########........########........########....", "pPhase");
}

#[test]
fn p_in_shows_the_pattern_only_inside_the_shape() {
    let d = doc(&Setup { position: StrokePosition::Inside, ..BASE });
    assert_row(&d, &"g".repeat(60), "pIn");
    // Inside the shape the band carries the pattern on the document grid: row 80 (80 mod 16 = 0,
    // top half of the tile) is black at x mod 16 in 0..8.
    let buf = crate::render(&d, d.bounds());
    let inside: String = (112..128).map(|x| letter(buf.get(x, 80))).collect();
    assert_eq!(inside, "########........");
}

#[test]
fn a_45_degree_stroke_pattern_is_rotated() {
    // pAngle45's resampling is not measured; the grid must differ from the unrotated one.
    let d = doc(&Setup { angle: 45.0, ..BASE });
    assert_ne!(row60(&d), row60(&doc(&BASE)));
}

#[test]
fn non_finite_placement_values_do_not_panic() {
    for (scale, angle, phase) in [(f32::NAN, f32::INFINITY, (f32::NAN, f32::NEG_INFINITY)), (0.0, 1e30, (1e30, -1e30)), (-1.0, -720.0, (0.0, 0.0))] {
        let _ = row60(&doc(&Setup { scale, angle, phase, ..BASE }));
    }
}
