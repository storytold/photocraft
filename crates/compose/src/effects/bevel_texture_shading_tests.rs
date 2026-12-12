//! #14841: how strongly an Inner Smooth bevel's texture shades a pattern edge.
//!
//! Photoshop 27.11, 400 x 300 document, rectangle x 100..300, y 75..225, Inner Bevel Smooth,
//! Depth 100 %, Size 7, Angle 120, Altitude 30, texture "checker 16" (16 px, 8 px black squares
//! top-left and bottom-right) tiled from the document origin. Row y = 150 (x 192..215) flattened
//! over orange: the dark side of a vertical pattern edge (x 199, 200) takes the full Multiply
//! shadow, the other side (x 207, 208) a weak highlight; Depth +1000 % turns that highlight into
//! a slight shadow; Depth -100 % swaps the sides; Scale 200 doubles the pattern.
use super::{Bevel, BevelStyle, BevelTechnique, GlobalLight, Map, Pattern, PreparedPatterns, Rect, TextureCtx, bevel_maps};
use photocraft_color::{BlendMode, Color};
use photocraft_doc::{BevelTexture, Contour, FxCommon};

const PREPARED_BYTES: usize = 64 << 20;

fn checker16() -> Pattern {
    let mut s = photocraft_raster::Surface::new(photocraft_color::PixelFormat::RGBA8);
    s.fill_rect(Rect::new(0, 0, 16, 16), &[1.0, 1.0, 1.0, 1.0]);
    s.fill_rect(Rect::new(0, 0, 8, 8), &[0.0, 0.0, 0.0, 1.0]);
    s.fill_rect(Rect::new(8, 8, 16, 16), &[0.0, 0.0, 0.0, 1.0]);
    Pattern::new("BE checker 16", s, 16, 16)
}

fn bevel(depth: f32, scale: f32, invert: bool) -> Bevel {
    Bevel {
        enabled: true,
        style: BevelStyle::InnerBevel,
        technique: BevelTechnique::Smooth,
        depth: 1.0,
        up: true,
        size: 7.0,
        soften: 0.0,
        angle: 120.0,
        altitude: 30.0,
        use_global_light: false,
        gloss_contour: Contour::Linear,
        gloss_anti_alias: false,
        highlight: FxCommon::new(BlendMode::LinearDodge, 0.5),
        highlight_color: Color::WHITE,
        shadow: FxCommon::new(BlendMode::Multiply, 0.5),
        shadow_color: Color::BLACK,
        contour: None,
        texture: Some(BevelTexture { name: "BE checker 16".into(), id: String::new(), scale, depth, invert, link: false, phase: (0.0, 0.0) }),
    }
}

/// `(highlight, shadow)` amounts along row 150, x 192..216.
fn row(b: &Bevel) -> Vec<(f32, f32)> {
    let mut shape = Map::new(400, 300, 0.0);
    for y in 75..225 {
        shape.v[y * 400 + 100..y * 400 + 300].fill(1.0);
    }
    let pats = [checker16()];
    let tex = TextureCtx { rect: Rect::new(0, 0, 400, 300), patterns: &pats, anchor: (0.0, 0.0) };
    let (maps, _) = bevel_maps(&shape, b, &GlobalLight::default(), &tex, &PreparedPatterns::new(&pats, PREPARED_BYTES));
    (192..216).map(|x| (maps[0].get(x, 150), maps[1].get(x, 150))).collect()
}

#[test]
fn texture_shadow_side_takes_the_full_shadow_and_the_other_a_weak_highlight() {
    let r = row(&bevel(1.0, 1.0, false));
    // x 199 and 200 (indices 7, 8): the dark side of the edge reaches the full shadow.
    assert!(r[7].1 > 0.95 && r[8].1 > 0.95, "{:?}", &r[6..10]);
    // x 207 and 208 (indices 15, 16): a weak highlight, not a shadow.
    assert!(r[15].0 > 0.04 && r[15].0 < 0.2 && r[15].1 == 0.0, "{:?}", r[15]);
    // Flat pattern areas between the edges stay unlit.
    assert!(r[3] == (0.0, 0.0) && r[11] == (0.0, 0.0), "{:?} {:?}", r[3], r[11]);
}

#[test]
fn texture_depth_ten_times_higher_shades_the_highlight_side_dark() {
    let r = row(&bevel(10.0, 1.0, false));
    assert!(r[7].1 > 0.95, "{:?}", r[7]);
    // The steep slope tips the lit side below the flat shading: a slight shadow, no highlight.
    assert!(r[15].0 == 0.0 && r[15].1 > 0.05 && r[15].1 < 0.25, "{:?}", r[15]);
}

#[test]
fn texture_invert_equals_negative_depth_and_swaps_the_sides() {
    let neg = row(&bevel(-1.0, 1.0, false));
    let inv = row(&bevel(1.0, 1.0, true));
    for (i, (a, b)) in neg.iter().zip(&inv).enumerate() {
        assert!((a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4, "x {}: {a:?} vs {b:?}", 192 + i);
    }
    // x 207, 208 now take the shadow; x 199, 200 the highlight.
    assert!(neg[15].1 > 0.95 && neg[7].1 == 0.0 && neg[7].0 > 0.04, "{:?} {:?}", neg[7], neg[15]);
}

#[test]
fn texture_scale_two_doubles_the_pattern() {
    let r = row(&bevel(1.0, 2.0, false));
    // Scale 200: the light-to-dark edge moves to x 208 (a highlight beside it), the dark-to-light
    // one stays at x 192 (full shadow) and nothing is left of the scale-100 edge at x 199 / 200.
    assert!(r[0].1 > 0.95, "{:?}", r[0]);
    assert!(r[15].0 > 0.05 && r[16].0 > 0.05, "{:?}", &r[14..18]);
    assert!(r[7] == (0.0, 0.0) && r[8] == (0.0, 0.0), "{:?} {:?}", r[7], r[8]);
}

#[test]
fn stroke_emboss_keeps_the_older_texture_gain() {
    // A Stroke Emboss band covering the whole shape shades as the bevel it is built on does: its
    // texture is not measured, so the gain stays the older scale, not the Inner Bevel's.
    use super::{Effect, FxPaint, GlobalLight, Layer, StrokePosition, build_maps};
    let stroke = Effect::Stroke(photocraft_doc::StrokeFx {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        size: 40.0,
        position: StrokePosition::Inside,
        paint: FxPaint::Color(Color::BLACK),
        overprint: false,
    });
    let mut b = bevel(1.0, 1.0, false);
    b.style = BevelStyle::StrokeEmboss;
    let mut layer = Layer::new("L", photocraft_doc::LayerContent::Raster(photocraft_raster::Surface::new(photocraft_color::PixelFormat::RGBA8)));
    layer.effects.items = vec![stroke, Effect::BevelEmboss(b.clone())];
    let (n, rect) = (100usize, Rect::new(0, 0, 100, 100));
    let mut shape = Map::new(n, n, 0.0);
    for y in 20..80 {
        shape.v[y * n + 20..y * n + 80].fill(1.0);
    }
    let pats = [checker16()];
    let tex = TextureCtx { rect, patterns: &pats, anchor: (0.0, 0.0) };
    let built = build_maps(&layer, shape.v.clone(), rect, &GlobalLight::default(), &tex);
    let direct = bevel_maps(&shape, &b, &GlobalLight::default(), &tex, &PreparedPatterns::new(&pats, PREPARED_BYTES)).0;
    let mut shaded = 0;
    for (a, d) in built.per[1].iter().zip(&direct) {
        for y in 22..78 {
            for x in 22..78 {
                let (got, want) = (a.get(x, y), d.get(x, y));
                assert!((got - want).abs() < 1e-5, "({x}, {y}): {got} against {want}");
                shaded += usize::from(want > 0.0);
            }
        }
    }
    assert!(shaded > 0, "the texture shades something");
}

#[test]
fn only_an_inner_bevel_takes_the_measured_gain() {
    let gain = |style| {
        let b = Bevel { style, ..bevel(1.0, 1.0, false) };
        super::bevel_texture_gain(&b, &super::bevel_geom(&b))
    };
    assert!(gain(BevelStyle::InnerBevel) < 0.0);
    assert!(gain(BevelStyle::StrokeEmboss) > 0.0);
}

#[test]
fn contour_or_soften_with_a_texture_keeps_the_older_gain() {
    // #14841 leaves Soften with a texture and the Contour element with a texture unmeasured, so
    // they keep the older scale: a positive Depth raises the light areas.
    let gain = |b: Bevel| super::bevel_texture_gain(&b, &super::bevel_geom(&b));
    let contoured = Bevel { contour: Some(photocraft_doc::BevelContour::default()), ..bevel(1.0, 1.0, false) };
    let softened = Bevel { soften: 1.0, ..bevel(1.0, 1.0, false) };
    assert!(gain(contoured) > 0.0);
    assert!(gain(softened) > 0.0);
}
