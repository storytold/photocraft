use photocraft_color::{BlendMode, Color, ColorMode, SampleType};
use photocraft_doc::{Bevel, BevelStyle, BevelTechnique, Contour, Document, Effect, FxCommon, FxPaint, Layer, StrokeFx, StrokePosition};
use photocraft_geom::{Rect, Size};

use super::{BevelPaint, GlobalLight, TextureCtx, build_maps};

fn stroke_fx(size: f32, position: StrokePosition, color: Color, opacity: f32) -> Effect {
    Effect::Stroke(StrokeFx { common: FxCommon::new(BlendMode::Normal, opacity), size, position, paint: FxPaint::Color(color), overprint: false })
}

fn stroke_emboss(technique: BevelTechnique, size: f32, angle: f32) -> Effect {
    Effect::BevelEmboss(Bevel {
        enabled: true,
        style: BevelStyle::StrokeEmboss,
        technique,
        depth: 1.0,
        up: true,
        size,
        soften: 0.0,
        angle,
        altitude: 30.0,
        use_global_light: false,
        gloss_contour: Contour::Linear,
        gloss_anti_alias: false,
        highlight: FxCommon::new(BlendMode::Screen, 0.75),
        highlight_color: Color::WHITE,
        shadow: FxCommon::new(BlendMode::Multiply, 0.75),
        shadow_color: Color::BLACK,
        contour: None,
        texture: None,
    })
}

fn disc_layer(doc: &Document, cx: f32, cy: f32, radius: f32, fill: [f32; 3]) -> Layer {
    let mut layer = Layer::raster("disc", doc.pixel_format());
    let surface = layer.surface_mut().unwrap();
    let w = doc.size.width as i32;
    let h = doc.size.height as i32;
    for y in 0..h {
        for x in 0..w {
            let d = ((x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy) - radius).clamp(-0.5, 0.5);
            let a = (0.5 - d).clamp(0.0, 1.0);
            if a > 0.0 {
                surface.fill_rect(Rect::from_xywh(x, y, 1, 1), &[fill[0], fill[1], fill[2], a]);
            }
        }
    }
    layer
}

/// Regression test for #24006: an outside stroke with Stroke Emboss must emboss outward from the
/// shape's own edge across the stroke band, not inward from the stroke's outer edge.
#[test]
fn outside_stroke_emboss_ramps_outward_from_shape_not_inward_from_outer_edge() {
    let red = Color::rgb(200.0 / 255.0, 60.0 / 255.0, 40.0 / 255.0);
    for technique in [BevelTechnique::Smooth, BevelTechnique::ChiselHard, BevelTechnique::ChiselSoft] {
        let mut doc = Document::with_background("Stroke Emboss direction", Size::new(100, 100), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        let mut layer = Layer::raster("square", doc.pixel_format());
        layer.surface_mut().unwrap().fill_rect(Rect::new(30, 30, 70, 70), &[0.3, 0.45, 0.65, 1.0]);
        layer.effects.items.push(stroke_fx(12.0, StrokePosition::Outside, red, 1.0));
        layer.effects.items.push(stroke_emboss(technique, 5.0, 90.0));
        doc.layers.push(layer);

        let buf = crate::render(&doc, doc.bounds());
        let unshaded_r = 200.0 / 255.0;
        let unshaded_g = 60.0 / 255.0;

        // Top side (light from 90°): bevel size 5 reaches outward from y=30 into y=25..29;
        // outer half of the 12 px stroke (y=20) stays near unshaded red.
        let near_shape_top = buf.get(50, 28);
        let near_outer_top = buf.get(50, 20);
        assert!(near_shape_top[1] > unshaded_g + 0.15, "{technique:?}: top stroke near shape edge should be highlighted, got {near_shape_top:?}");
        assert!(
            (near_outer_top[0] - unshaded_r).abs() < 0.03 && (near_outer_top[1] - unshaded_g).abs() < 0.03,
            "{technique:?}: outer half of 12 px stroke should be unshaded for size-5 bevel, got {near_outer_top:?}"
        );

        // Bottom side (shadowed): near the shape edge (y=72) is darkened; outer half (y=79) stays near unshaded red.
        let near_shape_bot = buf.get(50, 72);
        let near_outer_bot = buf.get(50, 79);
        assert!(near_shape_bot[0] < unshaded_r - 0.25, "{technique:?}: bottom stroke near shape edge should be shadowed, got {near_shape_bot:?}");
        assert!(
            (near_outer_bot[0] - unshaded_r).abs() < 0.03 && (near_outer_bot[1] - unshaded_g).abs() < 0.03,
            "{technique:?}: outer half of bottom 12 px stroke should stay unshaded, got {near_outer_bot:?}"
        );
    }
}

/// Regression test for #24006: along an anti-aliased curved shape edge, an outside stroke's shadow
/// must extend across the shape's anti-aliased edge pixels without leaving a bright unshaded rim.
#[test]
fn outside_stroke_emboss_has_no_bright_rim_along_anti_aliased_shape_edge() {
    let red = Color::rgb(200.0 / 255.0, 60.0 / 255.0, 40.0 / 255.0);
    let blue = [85.0 / 255.0, 115.0 / 255.0, 165.0 / 255.0];
    let mut doc = Document::with_background("AA rim", Size::new(100, 100), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    // Radius 24.5 places exact 50% anti-aliased edge pixels at (50, 25) and (50, 74).
    let mut layer = disc_layer(&doc, 50.0, 50.0, 24.5, blue);
    layer.effects.items.push(stroke_fx(6.0, StrokePosition::Outside, red, 1.0));
    layer.effects.items.push(stroke_emboss(BevelTechnique::Smooth, 10.0, 90.0));
    doc.layers.push(layer);

    let buf = crate::render(&doc, doc.bounds());
    // At the 50% anti-aliased bottom edge (50, 74), the stroke half must be shadowed like (50, 75),
    // not unshaded red: its red channel must stay below the blue fill's red channel (no bright rim).
    let aa_bottom = buf.get(50, 74);
    let shadowed_stroke = buf.get(50, 75);
    assert!(aa_bottom[0] <= blue[0] + 0.02, "anti-aliased bottom edge pixel should not have an unshaded red rim: aa={aa_bottom:?}, stroke={shadowed_stroke:?}");
    assert!(shadowed_stroke[0] < 0.35, "expected strong shadow on bottom outside stroke, got {shadowed_stroke:?}");
    // Opposite (top) side facing the 90° light is clearly highlighted right up to the shape edge.
    let lit_stroke = buf.get(50, 24);
    assert!(lit_stroke[1] > 0.50, "expected strong highlight on top outside stroke, got {lit_stroke:?}");
}

/// Regression test for #24006: shading the stroke colour before its anti-aliased outer-edge
/// coverage composites keeps the exact stroke alpha over a transparent backdrop (no inflated
/// alpha halo).
#[test]
fn outside_stroke_emboss_preserves_outer_edge_alpha_over_transparency() {
    let red = Color::rgb(200.0 / 255.0, 60.0 / 255.0, 40.0 / 255.0);
    let mut plain_doc = Document::new("plain", Size::new(100, 100), ColorMode::Rgb, SampleType::U8);
    let mut plain_layer = disc_layer(&plain_doc, 50.0, 50.0, 24.0, [0.3, 0.45, 0.65]);
    plain_layer.effects.items.push(stroke_fx(6.0, StrokePosition::Outside, red, 1.0));
    plain_doc.layers.push(plain_layer);

    let mut emboss_doc = plain_doc.clone();
    emboss_doc.layers[0].effects.items.push(stroke_emboss(BevelTechnique::Smooth, 10.0, 120.0));

    let plain = crate::render(&plain_doc, plain_doc.bounds());
    let embossed = crate::render(&emboss_doc, emboss_doc.bounds());
    let mut partial_edge_pixels = 0usize;
    for y in 0..100 {
        for x in 0..100 {
            let a_plain = plain.get(x, y)[3];
            let a_emboss = embossed.get(x, y)[3];
            if a_plain > 0.05 && a_plain < 0.95 {
                partial_edge_pixels += 1;
            }
            assert!((a_emboss - a_plain).abs() < 1e-4, "alpha drifted at ({x}, {y}): plain={a_plain}, embossed={a_emboss}");
        }
    }
    assert!(partial_edge_pixels > 20, "expected anti-aliased outer stroke edge pixels, found {partial_edge_pixels}");
}

/// A 0 % opacity outside stroke still embosses its band over the backdrop, and multiple outside
/// strokes emboss across their union (#8639 + #24006).
#[test]
fn outside_stroke_emboss_shades_zero_opacity_and_stacked_outside_strokes() {
    let mid = 128.0 / 255.0;
    let gray = Color::rgb(mid, mid, mid);
    let mut doc = Document::with_background("Zero opacity stroke", Size::new(80, 80), ColorMode::Rgb, SampleType::U8, gray);
    let mut layer = Layer::raster("square", doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(Rect::new(25, 25, 55, 55), &[0.2, 0.3, 0.6, 1.0]);
    layer.effects.items.push(stroke_fx(10.0, StrokePosition::Outside, Color::BLACK, 0.0));
    layer.effects.items.push(stroke_emboss(BevelTechnique::Smooth, 10.0, 90.0));
    doc.layers.push(layer);

    let buf = crate::render(&doc, doc.bounds());
    // 3 px above and below the square: backdrop is visibly highlighted above and darkened below.
    assert!(buf.get(40, 22)[0] > 0.65, "top band of 0% stroke should lighten backdrop: {:?}", buf.get(40, 22));
    assert!(buf.get(40, 58)[0] < 0.35, "bottom band of 0% stroke should darken backdrop: {:?}", buf.get(40, 58));
    // Outside the 10 px stroke band: backdrop stays untouched.
    assert!((buf.get(40, 10)[0] - mid).abs() < 1e-3, "outside stroke band must stay neutral: {:?}", buf.get(40, 10));
}

/// Center and Inside strokes stay separate from the outside-only path (#24006 regression note).
#[test]
fn center_and_inside_stroke_emboss_keep_their_paint_paths() {
    let rect = Rect::new(0, 0, 60, 60);
    let mut shape = vec![0.0f32; 60 * 60];
    for y in 20..40 {
        for x in 20..40 {
            shape[y * 60 + x] = 1.0;
        }
    }
    let tex = TextureCtx { rect, patterns: &[], anchor: (0.0, 0.0) };
    let build = |position: StrokePosition| {
        let mut l = Layer::raster("L", photocraft_color::PixelFormat::RGBA8);
        l.effects.items.push(stroke_fx(8.0, position, Color::BLACK, 1.0));
        l.effects.items.push(stroke_emboss(BevelTechnique::Smooth, 6.0, 90.0));
        let maps = build_maps(&l, shape.clone(), rect, &GlobalLight::default(), &tex);
        (maps.per[1].clone(), maps.bevel_paint[1])
    };

    let (inside_maps, inside_paint) = build(StrokePosition::Inside);
    assert_eq!(inside_paint, BevelPaint::Inner);
    assert!(inside_maps[0].v[21 * 60 + 30] > 0.1, "Inside stroke emboss shades inside top edge");
    assert_eq!(inside_maps[0].v[18 * 60 + 30], 0.0, "Inside stroke emboss does not shade outside");

    let (center_maps, center_paint) = build(StrokePosition::Center);
    assert_eq!(center_paint, BevelPaint::Both);
    // Center stroke extends 4 px inside and 4 px outside; both sides must remain shaded.
    assert!(center_maps[0].v[21 * 60 + 30] > 0.05, "Center stroke emboss keeps inside shading");
    assert!(center_maps[0].v[18 * 60 + 30] > 0.1, "Center stroke emboss keeps outside shading");

    let (outside_maps, outside_paint) = build(StrokePosition::Outside);
    assert_eq!(outside_paint, BevelPaint::Outer);
    assert_eq!(outside_maps[0].v[21 * 60 + 30], 0.0, "Outside stroke emboss does not shade opaque interior");
    assert!(outside_maps[0].v[18 * 60 + 30] > 0.1, "Outside stroke emboss shades outside top edge");
}
