//! #24006: Stroke Emboss with an Outside stroke embosses outward from the shape's own edge
//! across the stroke (an Outer Bevel of the shape masked to the band), not inward from the
//! stroke's outer edge. With light from above (angle 90), the top of the band is lit strongest
//! next to the shape and fades outward; the old combined-outline Inner Bevel lit the band's
//! outer edge instead. The shading is independent of the stroke's paint opacity (a 0 % stroke
//! still embosses its band) and is applied once at full coverage, then composited by the band's
//! anti-aliased coverage.

use super::{Bevel, BevelStyle, BevelTechnique, Contour, Effect};
use photocraft_color::{BlendMode, Color, ColorMode, SampleType};
use photocraft_doc::{Document, FxCommon, FxPaint, Layer, StrokeFx, StrokePosition};
use photocraft_geom::{Rect, Size};

fn emboss() -> Effect {
    Effect::BevelEmboss(Bevel {
        enabled: true,
        style: BevelStyle::StrokeEmboss,
        technique: BevelTechnique::Smooth,
        depth: 1.0,
        up: true,
        size: 5.0,
        soften: 0.0,
        angle: 90.0,
        altitude: 30.0,
        use_global_light: false,
        gloss_contour: Contour::Linear,
        gloss_anti_alias: false,
        highlight: FxCommon::new(BlendMode::Normal, 1.0),
        highlight_color: Color::WHITE,
        shadow: FxCommon::new(BlendMode::Normal, 1.0),
        shadow_color: Color::BLACK,
        contour: None,
        texture: None,
    })
}

/// The square with outside strokes `(blend, opacity, size)` over a grey backdrop (or transparent
/// when `backdrop` is false), optionally embossed.
fn render_strokes(strokes: &[(BlendMode, f32, f32)], embossed: bool, backdrop: bool) -> super::Buffer {
    let mut doc = if backdrop {
        Document::with_background("Stroke emboss", Size::new(120, 120), ColorMode::Rgb, SampleType::U8, Color::rgb(0.5, 0.5, 0.5))
    } else {
        Document::new("Stroke emboss", Size::new(120, 120), ColorMode::Rgb, SampleType::U8)
    };
    let mut layer = Layer::raster("Square", doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(Rect::new(40, 40, 80, 80), &[0.5, 0.5, 0.5, 1.0]);
    for &(blend, opacity, size) in strokes {
        layer.effects.items.push(Effect::Stroke(StrokeFx {
            common: FxCommon::new(blend, opacity),
            size,
            position: StrokePosition::Outside,
            paint: FxPaint::Color(Color::rgb(0.25, 0.5, 0.75)),
            fill: Default::default(),
            overprint: false,
        }));
    }
    if embossed {
        layer.effects.items.push(emboss());
    }
    doc.layers.push(layer);
    crate::flatten(&doc)
}

/// The square with an outside stroke (`size`, `opacity`), optionally embossed, over a grey
/// backdrop (or transparent when `backdrop` is false).
fn render(size: f32, opacity: f32, embossed: bool, backdrop: bool) -> super::Buffer {
    render_strokes(&[(BlendMode::Normal, opacity, size)], embossed, backdrop)
}

fn lum(img: &super::Buffer, x: i32, y: i32) -> f32 {
    let c = img.get(x, y);
    c[0] + c[1] + c[2]
}

#[test]
fn an_outside_stroke_emboss_fades_outward_from_the_shape_edge() {
    let px = render(10.0, 1.0, true, false);
    // Top side (light from above): next to the shape's edge is lit strongest, fading outward.
    let near = lum(&px, 60, 38);
    let far = lum(&px, 60, 34);
    assert!(near > far + 0.05, "top of the stroke band fades outward from the shape: near {near} vs far {far}");
    // Bottom side is shaded: next to the shape is darkest there.
    let near_b = lum(&px, 60, 81);
    let far_b = lum(&px, 60, 85);
    assert!(near_b < far_b - 0.05, "bottom of the band shades from the shape outward: near {near_b} vs far {far_b}");
}

/// #8639, #24034 review: a stroke at 0 % opacity has no paint, but its enabled band is still
/// embossed over the backdrop; a semi-transparent stroke keeps the same hard shading and is
/// blended by its opacity rather than having the shading multiplied down with it.
#[test]
fn a_transparent_outside_stroke_still_embosses_its_band() {
    let plain = render(10.0, 0.0, false, true);
    let embossed = render(10.0, 0.0, true, true);
    // The shape itself stays unchanged; the band above and below it gains light and shade.
    assert_eq!(lum(&plain, 60, 45), lum(&embossed, 60, 45), "the shape is untouched");
    let (lit, shaded) = (lum(&embossed, 60, 38), lum(&embossed, 60, 81));
    let flat = (lum(&plain, 60, 38) + lum(&plain, 60, 81)) / 2.0;
    assert!(lit > flat + 0.05, "the transparent stroke's top band is embossed: {lit} vs {flat}");
    assert!(shaded < flat - 0.05, "the transparent stroke's bottom band is embossed: {shaded} vs {flat}");

    // A 50 % stroke's shading is not diluted by its opacity twice: at the very edge the
    // highlight reaches the same strength as an opaque stroke's, while its paint stays faint.
    let half = render(10.0, 0.5, true, true);
    let full = render(10.0, 1.0, true, true);
    let (half_near, full_near) = (lum(&half, 60, 38), lum(&full, 60, 38));
    assert!((half_near - full_near).abs() < 0.05, "the highlight at the edge is not scaled by the stroke's opacity: {half_near} vs {full_near}");
}

/// #24034 review: along a fractional anti-aliased stroke edge the emboss is applied at full
/// coverage once, not weighted by the band coverage again; the outer edge stays anti-aliased.
#[test]
fn an_anti_aliased_outside_stroke_edge_keeps_its_coverage_once() {
    // A width-1.25 stroke around the square puts a fractional band pixel at (38, 58) with
    // coverage 0.25; the same pixel is full coverage under a width-10 stroke, and the bevel
    // geometry (an Outer Bevel of the shape) is the same either way. Over a transparent
    // backdrop the premultiplied shading must be the coverage × the full-coverage shading;
    // counting the band coverage twice would leave only the coverage squared of it.
    let render = |size: f32, embossed: bool| {
        let mut doc = Document::new("Stroke emboss", Size::new(120, 120), ColorMode::Rgb, SampleType::U8);
        let mut layer = Layer::raster("Square", doc.pixel_format());
        layer.surface_mut().unwrap().fill_rect(Rect::new(40, 40, 80, 80), &[0.0, 0.0, 0.0, 1.0]);
        layer.effects.items.push(Effect::Stroke(StrokeFx {
            common: FxCommon::new(BlendMode::Normal, 1.0),
            size,
            position: StrokePosition::Outside,
            paint: FxPaint::Color(Color::BLACK),
            fill: Default::default(),
            overprint: false,
        }));
        if embossed {
            layer.effects.items.push(emboss());
        }
        doc.layers.push(layer);
        crate::flatten(&doc)
    };
    let (x, y) = (60, 38);
    let plain = render(1.25, false);
    let frac = render(1.25, true);
    let full = render(10.0, true);
    let partial = plain.get(x, y)[3];
    assert!((partial - 0.25).abs() < 0.05, "the outer edge pixel is a quarter covered: alpha {partial}");
    // Premultiplied luminance (straight colour × alpha) so the coverage and the shading multiply once.
    let premul = |img: &super::Buffer| lum(img, x, y) * img.get(x, y)[3];
    let (l_frac, l_full) = (premul(&frac), premul(&full));
    assert!(l_full > 0.05, "the full band pixel is shaded: {l_full}");
    let ratio = l_frac / l_full;
    assert!((ratio - partial).abs() < 0.08, "the shading is composited once by the band coverage: ratio {ratio} vs coverage {partial}");
}

/// #24034 review: the band's geometric coverage is the widest stroke's, not a union that grows
/// when identical transparent strokes are stacked; their emboss stays as strong as one stroke's.
#[test]
fn duplicate_transparent_outside_strokes_do_not_strengthen_the_emboss() {
    let (x, y) = (60, 38);
    let one = render_strokes(&[(BlendMode::Normal, 0.0, 1.25)], true, true);
    let two = render_strokes(&[(BlendMode::Normal, 0.0, 1.25), (BlendMode::Normal, 0.0, 1.25)], true, true);
    let plain = render_strokes(&[(BlendMode::Normal, 0.0, 1.25), (BlendMode::Normal, 0.0, 1.25)], false, true);
    let (l_one, l_two, l_plain) = (lum(&one, x, y), lum(&two, x, y), lum(&plain, x, y));
    assert!(l_one > l_plain + 0.02, "one transparent stroke embosses its partial band pixel: {l_one} vs {l_plain}");
    assert!((l_two - l_one).abs() < 0.02, "a duplicate transparent stroke does not strengthen the emboss: {l_two} vs {l_one}");

    // Two opaque strokes still stack their paint coverage past the geometric band, so the
    // emboss weight is the larger of the two, not a max-only replacement (#24034 review).
    let opaque_one = render_strokes(&[(BlendMode::Normal, 1.0, 1.25)], true, true);
    let opaque_two = render_strokes(&[(BlendMode::Normal, 1.0, 1.25), (BlendMode::Normal, 1.0, 1.25)], true, true);
    assert!(lum(&opaque_two, x, y) > lum(&opaque_one, x, y) + 0.01, "stacked opaque coverage still weighs in");
}

/// #24034 review: a Dissolve outside stroke keeps the emboss coverage of its band at any opacity,
/// including 0 % and 50 % where the paint itself is sparse or absent.
#[test]
fn a_dissolve_outside_stroke_still_embosses_its_band() {
    for opacity in [0.0, 0.5] {
        let plain = render_strokes(&[(BlendMode::Dissolve, opacity, 10.0)], false, true);
        let embossed = render_strokes(&[(BlendMode::Dissolve, opacity, 10.0)], true, true);
        let mean = |img: &super::Buffer, y: i32| -> f32 { (45..75).map(|x| lum(img, x, y)).sum::<f32>() / 30.0 };
        let (top_plain, top_embossed) = (mean(&plain, 38), mean(&embossed, 38));
        let (bottom_plain, bottom_embossed) = (mean(&plain, 81), mean(&embossed, 81));
        assert!(top_embossed > top_plain + 0.05, "opacity {opacity}: the top band is embossed: {top_embossed} vs {top_plain}");
        assert!(bottom_embossed < bottom_plain - 0.05, "opacity {opacity}: the bottom band is embossed: {bottom_embossed} vs {bottom_plain}");
    }
}
