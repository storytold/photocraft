//! #25694 – BUG-BEVEL-EMBOSS-OUTER-BAND-ONE-PIXEL-SHORT.
//!
//! Our rule: an outer Smooth bevel of Size 7 (the measured size, no Soften, Contour or Texture)
//! shades `size` pixels outside the shape, reaching one pixel past the last pixel the blur raised,
//! as an outer Chisel bevel does. Other sizes, anti-aliased edges and curved edges are not
//! measured and keep the band the blur raises.

use super::bevel::bevel_maps_for;
use super::*;

const N: usize = 40;
const SIZE: usize = 7;

fn shape() -> Map {
    let mut m = Map::new(N, N, 0.0);
    for y in 15..25 {
        for x in 15..25 {
            m.v[y * N + x] = 1.0;
        }
    }
    m
}

fn outer_smooth() -> Bevel {
    Bevel {
        enabled: true,
        style: BevelStyle::OuterBevel,
        technique: BevelTechnique::Smooth,
        depth: 1.0,
        up: true,
        size: SIZE as f32,
        soften: 0.0,
        angle: 90.0,
        altitude: 30.0,
        use_global_light: false,
        gloss_contour: Contour::Linear,
        gloss_anti_alias: false,
        highlight: photocraft_doc::FxCommon::new(BlendMode::Screen, 1.0),
        highlight_color: photocraft_color::Color::WHITE,
        shadow: photocraft_doc::FxCommon::new(BlendMode::Multiply, 1.0),
        shadow_color: photocraft_color::Color::BLACK,
        contour: None,
        texture: None,
    }
}

#[test]
fn outer_smooth_bevel_band_is_size_pixels_wide() {
    let tex = TextureCtx { rect: Rect::new(0, 0, 1, 1), patterns: &[], anchor: (0.0, 0.0) };
    let (maps, paint) = bevel_maps(&shape(), &outer_smooth(), &GlobalLight::default(), &tex, &PreparedPatterns::new(&[], PREPARED_PATTERN_BYTES));
    assert_eq!(paint, BevelPaint::Outer);
    let at = |m: &Map, x: usize, y: usize| m.v[y * N + x];
    // Light from the top: highlight above the shape, shadow below it, `SIZE` rows each.
    assert!(at(&maps[0], 20, 15 - SIZE) > 0.0, "highlight misses the outermost row");
    assert_eq!(at(&maps[0], 20, 14 - SIZE), 0.0);
    assert!(at(&maps[1], 20, 24 + SIZE) > 0.0, "shadow misses the outermost row");
    assert_eq!(at(&maps[1], 20, 25 + SIZE), 0.0);
}

/// Rows above the shape (top edge at y = 15) that the highlight shades.
fn highlight_rows(b: &Bevel, stroke_band: bool) -> usize {
    let tex = TextureCtx { rect: Rect::new(0, 0, 1, 1), patterns: &[], anchor: (0.0, 0.0) };
    let (maps, _) = bevel_maps_for(&shape(), b, &GlobalLight::default(), &tex, &PreparedPatterns::new(&[], PREPARED_PATTERN_BYTES), stroke_band);
    (0..15).filter(|y| maps[0].v[y * N + 20] > 0.0).count()
}

#[test]
fn outer_smooth_bevel_band_is_not_wider_than_size_for_even_sizes() {
    for size in [4.0, 6.0] {
        let b = Bevel { size, ..outer_smooth() };
        assert_eq!(highlight_rows(&b, false), size as usize, "size {size}");
    }
    assert_eq!(highlight_rows(&outer_smooth(), false), SIZE);
}

#[test]
fn softened_outer_smooth_bevel_does_not_reach_past() {
    let soft = Bevel { soften: 2.0, ..outer_smooth() };
    assert!(!bevel_geom(&soft).reach_past);
    assert!(bevel_geom(&outer_smooth()).reach_past);
}

#[test]
fn unmeasured_odd_sizes_keep_the_band_the_blur_raises() {
    // The blur raises `size - 1` rows of an odd size: those stay the band.
    for size in [5.0, 9.0] {
        let b = Bevel { size, ..outer_smooth() };
        assert!(!bevel_geom(&b).reach_past, "size {size}");
        assert_eq!(bevel_geom(&b).reach_hard_radius, 0, "size {size}");
        assert_eq!(highlight_rows(&b, false), size as usize - 1, "size {size}");
    }
}

#[test]
fn contour_and_texture_keep_the_band_the_blur_raises() {
    let contour = photocraft_doc::BevelContour { contour: Contour::Linear, range: 1.0, anti_alias: false };
    let texture = photocraft_doc::BevelTexture { name: "t".into(), id: String::new(), scale: 1.0, depth: 1.0, invert: false, link: true, phase: (0.0, 0.0) };
    let contoured = Bevel { contour: Some(contour), ..outer_smooth() };
    let textured = Bevel { texture: Some(texture), ..outer_smooth() };
    for b in [contoured, textured] {
        assert!(!bevel_geom(&b).reach_past);
        assert_eq!(bevel_geom(&b).reach_hard_radius, 0);
    }
}

#[test]
fn stroke_emboss_band_keeps_its_smooth_reach() {
    assert_eq!(highlight_rows(&outer_smooth(), true), SIZE - 1);
}

/// The test square with `(x, y)` set to `alpha`.
fn highlight_rows_with_partial(x: usize, y: usize, alpha: f32) -> usize {
    let tex = TextureCtx { rect: Rect::new(0, 0, 1, 1), patterns: &[], anchor: (0.0, 0.0) };
    let mut shape = shape();
    shape.v[y * N + x] = alpha;
    let (maps, _) = bevel_maps(&shape, &outer_smooth(), &GlobalLight::default(), &tex, &PreparedPatterns::new(&[], PREPARED_PATTERN_BYTES));
    (0..15).filter(|y| maps[0].v[y * N + 20] > 0.0).count()
}

#[test]
fn antialiased_edge_keeps_its_earlier_band() {
    // The top row at half coverage (an anti-aliased edge): the band is the 6 rows the blur raises.
    let tex = TextureCtx { rect: Rect::new(0, 0, 1, 1), patterns: &[], anchor: (0.0, 0.0) };
    let mut aa = shape();
    for x in 15..25 {
        aa.v[15 * N + x] = 0.5;
    }
    let (maps, _) = bevel_maps(&aa, &outer_smooth(), &GlobalLight::default(), &tex, &PreparedPatterns::new(&[], PREPARED_PATTERN_BYTES));
    let rows = (0..15).filter(|y| maps[0].v[y * N + 20] > 0.0).count();
    assert_eq!(rows, SIZE - 1);
    assert_eq!(maps[0].v[(14 - SIZE) * N + 20], 0.0);
    assert_eq!(maps[0].v[(15 - SIZE) * N + 20], 0.0, "the row past the blur stays unshaded");
}

#[test]
fn a_partial_pixel_withholds_the_reach_only_within_the_window() {
    // Size 7: the blur has radius 6, so the window is 7 px around the pixel in row 8, column 20.
    assert_eq!(bevel_geom(&outer_smooth()).reach_hard_radius, 7);
    // In row 15 (7 rows away, at the window's edge) it withholds the reach...
    assert_eq!(highlight_rows_with_partial(20, 15, 0.5), SIZE - 1);
    // ...in row 16 (8 rows away) it does not.
    assert_eq!(highlight_rows_with_partial(20, 16, 0.5), SIZE);
    // A pixel at the very edge of coverage (within INSIDE_EPS) is no partial pixel, even inside
    // the window.
    assert_eq!(highlight_rows_with_partial(20, 15, 1.0 - 1e-4), SIZE);
}

/// Highlight rows above the top of a fully opaque disc (centre column 30) of radius 12 centred on
/// (30, 30), without anti-aliasing.
fn disc_highlight_rows(stroke_band: bool) -> usize {
    let tex = TextureCtx { rect: Rect::new(0, 0, 1, 1), patterns: &[], anchor: (0.0, 0.0) };
    let mut disc = Map::new(60, 60, 0.0);
    for y in 0..60usize {
        for x in 0..60usize {
            let (dx, dy) = (x as f32 + 0.5 - 30.0, y as f32 + 0.5 - 30.0);
            if dx * dx + dy * dy <= 144.0 {
                disc.v[y * 60 + x] = 1.0;
            }
        }
    }
    assert_eq!(disc.v[18 * 60 + 30], 1.0, "the disc's top row is row 18");
    assert_eq!(disc.v[17 * 60 + 30], 0.0);
    let (maps, _) = bevel_maps_for(&disc, &outer_smooth(), &GlobalLight::default(), &tex, &PreparedPatterns::new(&[], PREPARED_PATTERN_BYTES), stroke_band);
    (0..18).filter(|y| maps[0].v[y * 60 + 30] > 0.0).count()
}

#[test]
fn binary_curved_edge_keeps_its_earlier_band() {
    // A disc without anti-aliasing has only 0/1 coverage, but its edge is curved: not measured,
    // so the band stays what the blur raises (what the Stroke Emboss band, which never reaches
    // past, gives), and is not widened by a pixel as the straight edge's is.
    let rows = disc_highlight_rows(false);
    assert_eq!(rows, disc_highlight_rows(true));
    assert!(rows < SIZE, "{rows} rows");
}

#[test]
fn reach_window_only_applies_to_outer_smooth_bevels() {
    let outer_chisel = Bevel { technique: BevelTechnique::ChiselHard, ..outer_smooth() };
    let emboss = Bevel { style: BevelStyle::Emboss, ..outer_smooth() };
    let even = Bevel { size: 6.0, ..outer_smooth() };
    for b in [outer_chisel, emboss, even] {
        assert_eq!(bevel_geom(&b).reach_hard_radius, 0, "{:?} {:?} {}", b.style, b.technique, b.size);
    }
}
