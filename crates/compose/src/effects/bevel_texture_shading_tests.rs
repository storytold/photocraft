//! #14841: how strongly an Inner Smooth bevel's texture shades a pattern edge.
//!
//! Photoshop 27.11, 400 x 300 document, rectangle x 100..300, y 75..225, Inner Bevel Smooth,
//! Depth 100 %, Size 7, Angle 120, Altitude 30, texture "checker 16" (16 px, 8 px black squares
//! top-left and bottom-right) tiled from the document origin. Row y = 150 (x 192..215) flattened
//! over orange: the dark side of a vertical pattern edge (x 199, 200) takes the full Multiply
//! shadow, the other side (x 207, 208) a weak highlight; Depth +1000 % turns that highlight into
//! a slight shadow; Depth -100 % swaps the sides; Scale 200 doubles the pattern. Column x = 200
//! (y 70..95) runs along the dark-to-light and light-to-dark pattern edges: the shadow covers the
//! whole 8 px edge (y 80..86 at full strength), and the pixels where a horizontal edge meets it
//! shade less than the straight edge.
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
        fill: Default::default(),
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

/// The highlight and shadow maps of the reference document (rectangle x 100..300, y 75..225).
fn maps_of(b: &Bevel) -> Vec<Map> {
    let mut shape = Map::new(400, 300, 0.0);
    for y in 75..225 {
        shape.v[y * 400 + 100..y * 400 + 300].fill(1.0);
    }
    let pats = [checker16()];
    let tex = TextureCtx { rect: Rect::new(0, 0, 400, 300), patterns: &pats, anchor: (0.0, 0.0) };
    bevel_maps(&shape, b, &GlobalLight::default(), &tex, &PreparedPatterns::new(&pats, PREPARED_BYTES)).0
}

/// `(highlight, shadow)` along column x = 200, y 70..96.
fn column(b: &Bevel) -> Vec<(f32, f32)> {
    let m = maps_of(b);
    (70..96).map(|y| (m[0].get(200, y), m[1].get(200, y))).collect()
}

#[test]
fn texture_shadow_band_on_the_column_covers_the_whole_edge() {
    let c = column(&bevel(1.0, 1.0, false));
    // The black-to-white edge at x 199 | 200 runs y 80..87: full shadow over y 80..86 (indices
    // 10..16), not the two pixels of the row.
    assert!(c[10..17].iter().all(|p| p.1 > 0.95 && p.0 == 0.0), "{:?}", &c[9..18]);
    // Where the horizontal edge above (y 79) and below (y 87) crosses it, the pixel shades less
    // than the straight edge: the slope of two crossing edges is a third of a single one.
    assert!(c[9].1 > 0.3 && c[9].1 < 0.8, "y 79: {:?}", c[9]);
    assert!(c[17].1 > 0.0 && c[17].1 < 0.3, "y 87: {:?}", c[17]);
    // Below it the light-to-dark edge gives the weak highlight the row has, over y 89..94, with
    // the crossing pixel y 88 lit much more strongly.
    assert!(c[18].0 > 0.8, "y 88: {:?}", c[18]);
    assert!(c[19..25].iter().all(|p| p.0 > 0.04 && p.0 < 0.2 && p.1 == 0.0), "{:?}", &c[19..25]);
}

/// `b` with its texture linked with the layer (the default) or not. The tests set the anchor at
/// the document origin, so both give the same pixels.
fn with_link(mut b: Bevel, link: bool) -> Bevel {
    if let Some(t) = &mut b.texture {
        t.link = link;
    }
    b
}

#[test]
fn texture_scale_two_highlight_profile_is_three_pixels() {
    for link in [false, true] {
        let r = row(&with_link(bevel(1.0, 2.0, false), link));
        // Scale 200 reads the tile at pixel indices, so the light-to-dark edge spans three height
        // steps: a highlight on x 206, 207 and 208 only, the middle one weaker than its neighbours
        // (the steepest slope sits on the weak side of the shading curve), and nothing at x 205 or
        // 209. A centre-sampled edge would give four pixels.
        let lit: Vec<usize> = (0..r.len()).filter(|&i| r[i].0 > 0.0 && i > 4).collect();
        assert_eq!(lit, vec![14, 15, 16], "link {link}: {:?}", &r[12..19]);
        assert!(r[14].0 > r[15].0 + 0.05 && (r[14].0 - r[16].0).abs() < 1e-3, "link {link}: {:?}", &r[14..17]);
        // The dark-to-light edge at x 192 is one shadow pixel, not two.
        assert!(r[0].1 > 0.95 && r[1] == (0.0, 0.0), "link {link}: {:?} {:?}", r[0], r[1]);
    }
}

#[test]
fn a_linked_texture_samples_at_the_same_origin_as_an_unlinked_one_from_the_document_origin() {
    use super::{bevel_geom, bevel_texture_placement};
    let origin = |link: bool, scale: f32| {
        let b = with_link(bevel(1.0, scale, false), link);
        bevel_texture_placement(&b, &bevel_geom(&b), (0.0, 0.0), b.texture.as_ref().unwrap()).parts()
    };
    for scale in [1.0, 1.1, 2.0] {
        assert_eq!(origin(true, scale), origin(false, scale), "scale {scale}");
    }
    // Moved anchor: a linked origin shifts by the anchor, with the same half-texel shift.
    let b = with_link(bevel(1.0, 2.0, false), true);
    let at = |a: f64| bevel_texture_placement(&b, &bevel_geom(&b), (a, a), b.texture.as_ref().unwrap()).parts().0;
    assert_eq!(at(30.0), (29.5, 29.5));
}

/// Photoshop 27.11 rows of #14841 (R.G.B of the flattened document over orange): row y = 150,
/// x 192..215, and column x = 200, y 75..95 (the layer starts at y 75).
#[test]
fn the_four_configs_match_the_issue_rows_within_five_levels() {
    let rows: [(&str, f32, f32, &str, &str); 4] = [
        (
            "tex",
            1.0,
            1.0,
            "255.141.13 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 127.64.0 127.64.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.141.13 255.141.13 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 127.64.0",
            "255.184.56 255.179.51 255.172.44 255.166.38 186.93.0 127.64.0 127.64.0 127.64.0 127.64.0 127.64.0 127.64.0 127.64.0 242.121.0 255.249.121 255.141.13 255.141.13 255.141.13 255.141.13 255.141.13 255.141.13 145.73.0",
        ),
        (
            "texNeg",
            -1.0,
            1.0,
            "127.64.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.141.13 255.141.13 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 127.64.0 127.64.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.141.13",
            "127.64.0 127.64.0 127.64.0 127.64.0 255.135.7 255.252.124 255.145.17 255.141.13 255.141.13 255.141.13 255.141.13 255.141.13 145.73.0 127.64.0 127.64.0 127.64.0 127.64.0 127.64.0 127.64.0 127.64.0 242.121.0",
        ),
        (
            "texS200",
            1.0,
            2.0,
            "127.64.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.159.31 255.141.13 255.159.31 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0",
            "255.224.96 255.219.91 255.212.84 127.64.0 127.64.0 127.64.0 255.142.14 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.230.102 255.219.91",
        ),
        (
            "texD1000",
            10.0,
            1.0,
            "240.120.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 127.64.0 127.64.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 240.120.0 240.120.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 255.128.0 127.64.0",
            "245.123.0 245.123.0 244.122.0 243.122.0 127.64.0 127.64.0 127.64.0 127.64.0 127.64.0 127.64.0 127.64.0 127.64.0 192.96.0 255.221.93 240.120.0 240.120.0 240.120.0 240.120.0 240.120.0 240.120.0 127.64.0",
        ),
    ];
    // The document is an orange (255, 128, 0) layer; Linear Dodge 50 % white adds half the
    // highlight amount, Multiply 50 % black halves the colour by the shadow amount.
    let flat = |h: f32, s: f32| [255.0, 128.0, 0.0].map(|c: f32| (c * (1.0 - 0.5 * s) + 255.0 * 0.5 * h).clamp(0.0, 255.0));
    // Linked with the layer (the default) and not: from the document origin they tile alike.
    for link in [false, true] {
        for (name, depth, scale, row_px, col_px) in rows {
            let m = maps_of(&with_link(bevel(depth, scale, false), link));
            let columns = (0..).map(|i| (200i64, 75 + i));
            let cells = [(row_px, (192..216i64).map(|x| (x, 150i64)).collect::<Vec<_>>()), (col_px, columns.take(21).collect())];
            for (text, points) in cells {
                let want: Vec<Vec<f32>> = text.split(' ').map(|t| t.split('.').map(|n| n.parse().unwrap()).collect()).collect();
                assert_eq!(want.len(), points.len(), "{name}");
                for ((x, y), w) in points.iter().zip(&want) {
                    let got = flat(m[0].get(*x, *y), m[1].get(*x, *y));
                    for c in 0..3 {
                        assert!((got[c] - w[c]).abs() <= 5.0, "{name} link {link} ({x}, {y}) channel {c}: {got:?} against {w:?}");
                    }
                }
            }
        }
    }
}
