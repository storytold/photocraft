//! Regression tests for storytold/photocraft#36460: layer effects on adjustment layers.

use photocraft_color::{BlendMode, Color, ColorMode, PixelFormat, SampleType};
use photocraft_doc::adjust::{HueRange, LevelsChannel, ToneSpace};
use photocraft_doc::{
    Adjustment, BlendRange, Contour, Document, Effect, Fill, FxCommon, FxPaint, Gradient, GradientStyle, Layer, LayerContent, LayerMask, Pattern, Shadow,
    StrokeFx, StrokePosition,
};
use photocraft_geom::{Rect, Size};
use photocraft_raster::Surface;

use crate::{render, render_tiled};

const EPS: f32 = 2.0 / 255.0;

fn close4(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= EPS)
}

fn color_overlay(blend: BlendMode, opacity: f32, color: Color) -> Effect {
    Effect::ColorOverlay { common: FxCommon::new(blend, opacity), color }
}

fn gradient_overlay(blend: BlendMode, opacity: f32) -> Effect {
    Effect::GradientOverlay {
        common: FxCommon::new(blend, opacity),
        gradient: Gradient {
            stops: vec![(0.0, Color::BLACK), (1.0, Color::WHITE)],
            opacity_stops: vec![(0.0, 1.0), (1.0, 1.0)],
            style: GradientStyle::Linear,
            angle: 0.0,
            scale: 1.0,
            reverse: false,
            align: true,
            offset: (0.0, 0.0),
        },
        dither: false,
        interpolation: None,
    }
}

fn make_checker_pattern() -> Pattern {
    let mut surface = Surface::new(PixelFormat::RGBA8);
    // Top-left & bottom-right pure blue; top-right & bottom-left pure yellow.
    surface.fill_rect(Rect::from_xywh(0, 0, 1, 1), &[0.0, 0.0, 1.0, 1.0]);
    surface.fill_rect(Rect::from_xywh(1, 0, 1, 1), &[1.0, 1.0, 0.0, 1.0]);
    surface.fill_rect(Rect::from_xywh(0, 1, 1, 1), &[1.0, 1.0, 0.0, 1.0]);
    surface.fill_rect(Rect::from_xywh(1, 1, 1, 1), &[0.0, 0.0, 1.0, 1.0]);
    Pattern { id: "checker-36460".into(), name: "Checker".into(), width: 2, height: 2, source_mode: None, source_table: None, surface }
}

fn pattern_overlay(blend: BlendMode, opacity: f32) -> Effect {
    Effect::PatternOverlay {
        common: FxCommon::new(blend, opacity),
        name: "Checker".into(),
        id: "checker-36460".into(),
        scale: 1.0,
        angle: 0.0,
        link: false,
        phase: (0.0, 0.0),
    }
}

fn doc_with_bg(w: u32, h: u32, bg: Color) -> Document {
    Document::with_background("t", Size::new(w, h), ColorMode::Rgb, SampleType::U8, bg)
}

fn levels_brighten() -> Adjustment {
    Adjustment::Levels {
        master: LevelsChannel { in_black: 0.0, in_white: 0.75, gamma: 1.0, out_black: 0.0, out_white: 1.0 },
        per_channel: std::array::from_fn(|_| LevelsChannel::default()),
        space: ToneSpace::Rgb,
        black: LevelsChannel::default(),
    }
}

fn sample_adjustments() -> Vec<(&'static str, Adjustment)> {
    let mut adjustments = [[0.0f32; 4]; 9];
    adjustments[0] = [0.25, 0.0, 0.0, 0.0];
    vec![
        ("Brightness/Contrast", Adjustment::BrightnessContrast { brightness: 30.0, contrast: 20.0, legacy: false }),
        ("Levels", levels_brighten()),
        ("Curves", Adjustment::identity_curves()),
        (
            "Hue/Saturation",
            Adjustment::HueSaturation { hue: 40.0, saturation: 20.0, lightness: 0.0, colorize: false, ranges: HueRange::defaults(), inactive: None },
        ),
        ("Selective Color", Adjustment::SelectiveColor { relative: false, adjustments }),
        ("Invert", Adjustment::Invert),
    ]
}

fn mask_with_rect(rect: Rect) -> LayerMask {
    let mut m = LayerMask::hide_all();
    m.surface.fill_rect(rect, &[1.0]);
    m
}

#[test]
fn color_gradient_and_pattern_overlays_render_on_adjustment_layers() {
    let red = Color::rgb(1.0, 0.0, 0.0);
    for (name, adj) in sample_adjustments() {
        // 1. Color Overlay (Normal, 100%, Red) matches a Solid Color fill layer.
        let mut doc = doc_with_bg(16, 16, Color::rgb(0.4, 0.4, 0.4));
        let mut layer = Layer::new(name, LayerContent::Adjustment(adj.clone()));
        layer.effects.items.push(color_overlay(BlendMode::Normal, 1.0, red));
        doc.layers.push(layer);

        let mut fill_doc = doc_with_bg(16, 16, Color::rgb(0.4, 0.4, 0.4));
        let mut fill_layer = Layer::new("fill", LayerContent::Fill(Fill::Solid(Color::rgb(0.2, 0.2, 0.2))));
        fill_layer.effects.items.push(color_overlay(BlendMode::Normal, 1.0, red));
        fill_doc.layers.push(fill_layer);

        let got = render(&doc, doc.bounds());
        let expected = render(&fill_doc, fill_doc.bounds());
        assert!(close4(got.get(8, 8), expected.get(8, 8)), "{name} Color Overlay: got {:?}, expected {:?}", got.get(8, 8), expected.get(8, 8));
        assert_eq!(got.px, render_tiled(&doc, doc.bounds(), 8).px, "{name} tiled parity");

        // 2. Gradient Overlay (black -> white, horizontal).
        let mut doc = doc_with_bg(32, 8, Color::rgb(0.5, 0.5, 0.5));
        let mut layer = Layer::new(name, LayerContent::Adjustment(adj.clone()));
        layer.effects.items.push(gradient_overlay(BlendMode::Normal, 1.0));
        doc.layers.push(layer);
        let got = render(&doc, doc.bounds());
        let left = got.get(0, 4);
        let right = got.get(31, 4);
        assert!(left[0] < 0.15 && right[0] > 0.85, "{name} Gradient Overlay: left={left:?}, right={right:?}");

        // 3. Pattern Overlay (2x2 blue/yellow checker).
        let mut doc = doc_with_bg(8, 8, Color::rgb(0.5, 0.5, 0.5));
        doc.patterns.push(make_checker_pattern());
        let mut layer = Layer::new(name, LayerContent::Adjustment(adj));
        layer.effects.items.push(pattern_overlay(BlendMode::Normal, 1.0));
        doc.layers.push(layer);
        let got = render(&doc, doc.bounds());
        let p00 = got.get(0, 0);
        let p10 = got.get(1, 0);
        assert!(p00[2] > 0.9 && p00[0] < 0.1, "{name} Pattern Overlay (0,0) should be blue, got {p00:?}");
        assert!(p10[0] > 0.9 && p10[1] > 0.9 && p10[2] < 0.1, "{name} Pattern Overlay (1,0) should be yellow, got {p10:?}");
    }
}

#[test]
fn color_overlay_blends_over_adjusted_pixels_not_raw_backdrop() {
    // Background green (0, 1, 0); Invert produces magenta (1, 0, 1).
    let mut doc = doc_with_bg(8, 8, Color::rgb(0.0, 1.0, 0.0));
    let mut layer = Layer::new("invert", LayerContent::Adjustment(Adjustment::Invert));
    layer.effects.items.push(color_overlay(BlendMode::Normal, 0.5, Color::rgb(1.0, 0.0, 0.0)));
    doc.layers.push(layer);
    let px = render(&doc, doc.bounds()).get(4, 4);
    assert!(close4(px, [1.0, 0.0, 0.5, 1.0]), "50% red over inverted green (magenta), got {px:?}");

    // Multiply red (1, 0, 0) over inverted green (1, 0, 1) -> red (1, 0, 0).
    doc.layers[1].effects.items = vec![color_overlay(BlendMode::Multiply, 1.0, Color::rgb(1.0, 0.0, 0.0))];
    let px = render(&doc, doc.bounds()).get(4, 4);
    assert!(close4(px, [1.0, 0.0, 0.0, 1.0]), "multiply red over magenta, got {px:?}");
}

#[test]
fn color_overlay_respects_blend_if_underlying_layer() {
    // Exact workflow from #36460: red Color Overlay on an adjustment layer as a visual aid for Blend If.
    let mut doc = Document::new("bi", Size::new(16, 8), ColorMode::Rgb, SampleType::U8);
    let mut bg = Layer::raster("bg", PixelFormat::RGBA8);
    if let Some(s) = bg.surface_mut() {
        s.fill_rect(Rect::new(0, 0, 8, 8), &[0.2, 0.2, 0.2, 1.0]);
        s.fill_rect(Rect::new(8, 0, 16, 8), &[0.8, 0.8, 0.8, 1.0]);
    }
    doc.layers.push(bg);

    let mut adj = Layer::new("levels", LayerContent::Adjustment(levels_brighten()));
    adj.blend_if.set(0, [BlendRange::FULL, BlendRange { black: [128, 128], white: [255, 255] }]);
    adj.effects.items.push(color_overlay(BlendMode::Normal, 1.0, Color::rgb(1.0, 0.0, 0.0)));
    doc.layers.push(adj);

    let img = render(&doc, doc.bounds());
    let dark = img.get(4, 4);
    let bright = img.get(12, 4);
    assert!(close4(dark, [0.2, 0.2, 0.2, 1.0]), "dark half excluded by Blend If must stay untouched, got {dark:?}");
    assert!(close4(bright, [1.0, 0.0, 0.0, 1.0]), "bright half passing Blend If must show red overlay, got {bright:?}");
}

#[test]
fn masked_adjustment_layer_shapes_overlay_stroke_and_drop_shadow() {
    let mut doc = doc_with_bg(32, 32, Color::rgb(0.5, 0.5, 0.5));
    let mut adj = Layer::new("levels", LayerContent::Adjustment(levels_brighten()));
    adj.mask = Some(mask_with_rect(Rect::new(8, 8, 20, 20)));
    adj.effects.items.push(color_overlay(BlendMode::Normal, 1.0, Color::rgb(1.0, 0.0, 0.0)));
    adj.effects.items.push(Effect::Stroke(StrokeFx {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        size: 2.0,
        position: StrokePosition::Outside,
        paint: FxPaint::Color(Color::rgb(0.0, 1.0, 0.0)),
        overprint: false,
        fill: Default::default(),
    }));
    adj.effects.items.push(Effect::DropShadow(Shadow {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        color: Color::BLACK,
        angle: 135.0,
        use_global_light: false,
        distance: 5.0,
        spread: 0.0,
        size: 0.0,
        contour: Contour::Linear,
        anti_alias: false,
        noise: 0.0,
        knocks_out: true,
    }));
    doc.layers.push(adj);

    let img = render(&doc, doc.bounds());
    assert!(close4(img.get(14, 14), [1.0, 0.0, 0.0, 1.0]), "inside mask gets red overlay, got {:?}", img.get(14, 14));
    assert!(close4(img.get(7, 14), [0.0, 1.0, 0.0, 1.0]), "outside stroke hugs mask edge, got {:?}", img.get(7, 14));
    assert!(close4(img.get(1, 1), [0.5, 0.5, 0.5, 1.0]), "far outside mask stays backdrop, got {:?}", img.get(1, 1));
    // Angle 135° pushes shadow down-right (toward +x, +y).
    let shadow_px = img.get(22, 22);
    assert!(shadow_px[0] < 0.1 && shadow_px[1] < 0.1 && shadow_px[2] < 0.1, "drop shadow follows mask edge, got {shadow_px:?}");
}

#[test]
fn layer_mask_hides_effects_on_adjustment_layer() {
    let mut doc = doc_with_bg(32, 32, Color::rgb(0.5, 0.5, 0.5));
    let mut adj = Layer::new("levels", LayerContent::Adjustment(levels_brighten()));
    adj.mask = Some(mask_with_rect(Rect::new(8, 8, 20, 20)));
    adj.advanced.layer_mask_hides_effects = true;
    adj.effects.items.push(color_overlay(BlendMode::Normal, 1.0, Color::rgb(1.0, 0.0, 0.0)));
    adj.effects.items.push(Effect::Stroke(StrokeFx {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        size: 3.0,
        position: StrokePosition::Outside,
        paint: FxPaint::Color(Color::rgb(0.0, 1.0, 0.0)),
        overprint: false,
        fill: Default::default(),
    }));
    doc.layers.push(adj);

    let img = render(&doc, doc.bounds());
    assert!(close4(img.get(14, 14), [1.0, 0.0, 0.0, 1.0]), "inside mask shows overlay, got {:?}", img.get(14, 14));
    assert!(close4(img.get(7, 14), [0.5, 0.5, 0.5, 1.0]), "mask hides outside stroke along mask edge, got {:?}", img.get(7, 14));
}

#[test]
fn clipped_adjustment_layer_effects_stay_inside_base_alpha() {
    let mut doc = Document::new("clip", Size::new(16, 16), ColorMode::Rgb, SampleType::U8);
    let mut base = Layer::raster("base", PixelFormat::RGBA8);
    if let Some(s) = base.surface_mut() {
        s.fill_rect(Rect::new(4, 4, 12, 12), &[0.2, 0.6, 0.8, 1.0]);
    }
    doc.layers.push(base);

    let mut adj = Layer::new("levels", LayerContent::Adjustment(levels_brighten()));
    adj.clipped = true;
    adj.effects.items.push(color_overlay(BlendMode::Normal, 1.0, Color::rgb(1.0, 0.0, 0.0)));
    doc.layers.push(adj);

    let img = render(&doc, doc.bounds());
    assert!(close4(img.get(8, 8), [1.0, 0.0, 0.0, 1.0]), "clipped base receives red overlay, got {:?}", img.get(8, 8));
    assert!(close4(img.get(0, 0), [0.0, 0.0, 0.0, 0.0]), "outside base alpha stays transparent, got {:?}", img.get(0, 0));
}

#[test]
fn opacity_fill_opacity_and_blend_interior_interact_correctly() {
    // Background green; Invert -> magenta.
    // 1. Layer opacity 50% scales the overlay + adjustment.
    let mut doc = doc_with_bg(8, 8, Color::rgb(0.0, 1.0, 0.0));
    let mut adj = Layer::new("inv", LayerContent::Adjustment(Adjustment::Invert));
    adj.opacity = 0.5;
    adj.effects.items.push(color_overlay(BlendMode::Normal, 1.0, Color::rgb(1.0, 0.0, 0.0)));
    doc.layers.push(adj);
    let px = render(&doc, doc.bounds()).get(4, 4);
    assert!(close4(px, [0.5, 0.5, 0.0, 1.0]), "50% layer opacity mixes red over green, got {px:?}");

    // 2. Fill opacity 0% with Blend Interior Effects as Group OFF keeps Color Overlay visible over unadjusted backdrop.
    doc.layers[1].opacity = 1.0;
    doc.layers[1].fill_opacity = 0.0;
    doc.layers[1].effects.items = vec![color_overlay(BlendMode::Normal, 0.5, Color::rgb(1.0, 0.0, 0.0))];
    let px = render(&doc, doc.bounds()).get(4, 4);
    assert!(close4(px, [0.5, 0.5, 0.0, 1.0]), "fill=0 keeps 50% red over unadjusted green, got {px:?}");

    // 3. Fill opacity 0% with Blend Interior Effects as Group ON hides Color Overlay too.
    doc.layers[1].advanced.blend_interior = true;
    let px = render(&doc, doc.bounds()).get(4, 4);
    assert!(close4(px, [0.0, 1.0, 0.0, 1.0]), "blend_interior + fill=0 hides overlay, got {px:?}");
}

#[test]
fn transparent_and_semitransparent_backdrops_preserve_alpha_without_doubling() {
    // Semi-transparent green backdrop with an unmasked adjustment + Drop Shadow only:
    // adjustment must invert RGB and keep alpha at 0.5 (not double to 0.75).
    let mut doc = Document::new("semi", Size::new(16, 16), ColorMode::Rgb, SampleType::U8);
    let mut bg = Layer::raster("bg", PixelFormat::RGBA8);
    if let Some(s) = bg.surface_mut() {
        s.fill_rect(Rect::new(0, 0, 16, 16), &[0.0, 1.0, 0.0, 0.5]);
    }
    doc.layers.push(bg);
    let mut adj = Layer::new("inv", LayerContent::Adjustment(Adjustment::Invert));
    adj.effects.items.push(Effect::default_drop_shadow());
    doc.layers.push(adj);
    let px = render(&doc, doc.bounds()).get(8, 8);
    assert!((px[3] - 0.5).abs() <= EPS, "semi-transparent alpha must stay 0.5, got {px:?}");
    assert!(close4([px[0], px[1], px[2], 1.0], [1.0, 0.0, 1.0, 1.0]), "RGB should be inverted green, got {px:?}");

    // Fully transparent backdrop with Drop Shadow only stays transparent.
    let mut tdoc = Document::new("trans", Size::new(16, 16), ColorMode::Rgb, SampleType::U8);
    let mut adj = Layer::new("inv", LayerContent::Adjustment(Adjustment::Invert));
    adj.effects.items.push(Effect::default_drop_shadow());
    tdoc.layers.push(adj);
    let px = render(&tdoc, tdoc.bounds()).get(8, 8);
    assert!(close4(px, [0.0, 0.0, 0.0, 0.0]), "transparent canvas with drop shadow only stays transparent, got {px:?}");

    // Fully transparent backdrop with 100% Color Overlay paints solid red.
    tdoc.layers[0].effects.items.push(color_overlay(BlendMode::Normal, 1.0, Color::rgb(1.0, 0.0, 0.0)));
    let px = render(&tdoc, tdoc.bounds()).get(8, 8);
    assert!(close4(px, [1.0, 0.0, 0.0, 1.0]), "transparent canvas with red color overlay paints red, got {px:?}");
}

#[test]
fn adjustment_layer_inside_passthrough_and_normal_groups() {
    for group_blend in [BlendMode::PassThrough, BlendMode::Normal] {
        let mut doc = doc_with_bg(16, 16, Color::rgb(0.3, 0.5, 0.7));
        let mut adj = Layer::new("levels", LayerContent::Adjustment(levels_brighten()));
        adj.effects.items.push(color_overlay(BlendMode::Normal, 1.0, Color::rgb(1.0, 0.0, 0.0)));
        let mut group = Layer::group("g", vec![adj]);
        group.blend = group_blend;
        doc.layers.push(group);
        let px = render(&doc, doc.bounds()).get(8, 8);
        assert!(close4(px, [1.0, 0.0, 0.0, 1.0]), "{group_blend:?} group: got {px:?}");
    }
}

#[test]
fn disabled_effects_match_plain_adjustment_byte_for_byte() {
    let mut plain = doc_with_bg(16, 16, Color::rgb(0.3, 0.4, 0.5));
    plain.layers.push(Layer::new("levels", LayerContent::Adjustment(levels_brighten())));

    let mut disabled_master = plain.clone();
    disabled_master.layers[1].effects.items.push(color_overlay(BlendMode::Normal, 1.0, Color::rgb(1.0, 0.0, 0.0)));
    disabled_master.layers[1].effects.enabled = false;

    let mut disabled_item = plain.clone();
    let mut fx = color_overlay(BlendMode::Normal, 1.0, Color::rgb(1.0, 0.0, 0.0));
    if let Effect::ColorOverlay { common, .. } = &mut fx {
        common.enabled = false;
    }
    disabled_item.layers[1].effects.items.push(fx);

    let expected = render(&plain, plain.bounds());
    assert_eq!(render(&disabled_master, disabled_master.bounds()).px, expected.px);
    assert_eq!(render(&disabled_item, disabled_item.bounds()).px, expected.px);
}

#[test]
fn remaining_adjustment_kinds_support_color_overlay() {
    let red = Color::rgb(1.0, 0.0, 0.0);
    let kinds: Vec<(&str, Adjustment)> = vec![
        ("Exposure", Adjustment::Exposure { exposure: 0.5, offset: 0.0, gamma: 1.0 }),
        ("Vibrance", Adjustment::Vibrance { vibrance: 30.0, saturation: 10.0, temperature: 0.0, tint: 0.0, use_legacy: false }),
        ("Color Balance", Adjustment::ColorBalance { shadows: [10.0, 0.0, 0.0], midtones: [0.0; 3], highlights: [0.0; 3], preserve_luminosity: true }),
        ("Black & White", Adjustment::BlackWhite { weights: [0.4, 0.6, 0.4, 0.6, 0.2, 0.8], tint: None }),
        ("Photo Filter", Adjustment::PhotoFilter { color: [0.9, 0.5, 0.1], density: 0.25, preserve_luminosity: true }),
        (
            "Channel Mixer",
            Adjustment::ChannelMixer { matrix: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]], monochrome: false, cmyk: None },
        ),
        ("Posterize", Adjustment::Posterize { levels: 4 }),
        ("Threshold", Adjustment::Threshold { level: 0.5 }),
        ("Gradient Map", Adjustment::GradientMap { stops: vec![(0.0, [0.0, 0.0, 0.0]), (1.0, [1.0, 1.0, 1.0])], reverse: false, dither: false, source: None }),
    ];
    for (name, adj) in kinds {
        let mut doc = doc_with_bg(8, 8, Color::rgb(0.3, 0.5, 0.7));
        let mut layer = Layer::new(name, LayerContent::Adjustment(adj));
        layer.effects.items.push(color_overlay(BlendMode::Normal, 1.0, red));
        doc.layers.push(layer);
        let px = render(&doc, doc.bounds()).get(4, 4);
        assert!(close4(px, [1.0, 0.0, 0.0, 1.0]), "{name} Color Overlay: got {px:?}");
    }
}

#[test]
fn inside_stroke_frames_unmasked_adjustment_layer_at_canvas_edges() {
    let mut doc = doc_with_bg(16, 16, Color::rgb(0.5, 0.5, 0.5));
    let mut adj = Layer::new("levels", LayerContent::Adjustment(levels_brighten()));
    adj.effects.items.push(Effect::Stroke(StrokeFx {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        size: 2.0,
        position: StrokePosition::Inside,
        paint: FxPaint::Color(Color::rgb(0.0, 0.0, 1.0)),
        overprint: false,
        fill: Default::default(),
    }));
    doc.layers.push(adj);
    let img = render(&doc, doc.bounds());
    assert!(close4(img.get(0, 8), [0.0, 0.0, 1.0, 1.0]), "canvas edge gets inside stroke, got {:?}", img.get(0, 8));
    let center = img.get(8, 8);
    assert!(center[0] > 0.6 && center[2] > 0.6, "interior keeps adjusted gray, got {center:?}");
}

#[test]
fn masked_adjustment_layer_partial_mask_and_clipped_with_mask() {
    // 50% gray mask blends red overlay halfway over the unadjusted backdrop.
    let mut doc = doc_with_bg(16, 16, Color::rgb(0.0, 1.0, 0.0));
    let mut adj = Layer::new("inv", LayerContent::Adjustment(Adjustment::Invert));
    let mut mask = LayerMask::hide_all();
    mask.surface.fill_rect(Rect::new(0, 0, 16, 16), &[0.5]);
    adj.mask = Some(mask);
    adj.effects.items.push(color_overlay(BlendMode::Normal, 1.0, Color::rgb(1.0, 0.0, 0.0)));
    doc.layers.push(adj);
    let px = render(&doc, doc.bounds()).get(8, 8);
    assert!(close4(px, [0.5, 0.5, 0.0, 1.0]), "50% mask mixes overlay halfway, got {px:?}");

    // Clipped adjustment layer with a mask restricts overlay to intersection of base and mask.
    let mut cdoc = Document::new("clipmask", Size::new(16, 16), ColorMode::Rgb, SampleType::U8);
    let mut base = Layer::raster("base", PixelFormat::RGBA8);
    if let Some(s) = base.surface_mut() {
        s.fill_rect(Rect::new(2, 2, 14, 14), &[0.0, 0.0, 1.0, 1.0]);
    }
    cdoc.layers.push(base);
    let mut cadj = Layer::new("levels", LayerContent::Adjustment(levels_brighten()));
    cadj.clipped = true;
    cadj.mask = Some(mask_with_rect(Rect::new(8, 2, 14, 14)));
    cadj.effects.items.push(color_overlay(BlendMode::Normal, 1.0, Color::rgb(1.0, 0.0, 0.0)));
    cdoc.layers.push(cadj);
    let img = render(&cdoc, cdoc.bounds());
    assert!(close4(img.get(0, 0), [0.0, 0.0, 0.0, 0.0]), "outside base stays transparent");
    assert!(close4(img.get(4, 8), [0.0, 0.0, 1.0, 1.0]), "masked inside base stays blue");
    assert!(close4(img.get(10, 8), [1.0, 0.0, 0.0, 1.0]), "unmasked inside base turns red");
}

#[test]
fn blend_if_and_color_overlay_work_across_bit_depths() {
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let mut doc = Document::new("depths", Size::new(16, 8), ColorMode::Rgb, depth);
        let fmt = doc.pixel_format();
        let mut bg = Layer::raster("bg", fmt);
        if let Some(s) = bg.surface_mut() {
            s.fill_rect(Rect::new(0, 0, 8, 8), &[0.2, 0.2, 0.2, 1.0]);
            s.fill_rect(Rect::new(8, 0, 16, 8), &[0.8, 0.8, 0.8, 1.0]);
        }
        doc.layers.push(bg);
        let mut adj = Layer::new("levels", LayerContent::Adjustment(levels_brighten()));
        adj.blend_if.set(0, [BlendRange::FULL, BlendRange { black: [128, 128], white: [255, 255] }]);
        adj.effects.items.push(color_overlay(BlendMode::Normal, 1.0, Color::rgb(1.0, 0.0, 0.0)));
        doc.layers.push(adj);
        let img = render(&doc, doc.bounds());
        assert!(close4(img.get(4, 4), [0.2, 0.2, 0.2, 1.0]), "{depth:?}: dark half untouched, got {:?}", img.get(4, 4));
        assert!(close4(img.get(12, 4), [1.0, 0.0, 0.0, 1.0]), "{depth:?}: bright half red, got {:?}", img.get(12, 4));
    }
}

#[test]
fn mask_and_overlay_on_adjustment_layer_match_across_blend_modes() {
    let mut doc = doc_with_bg(8, 8, Color::rgb(0.0, 0.5, 0.0));
    let mut adj = Layer::new("inv", LayerContent::Adjustment(Adjustment::Invert));
    adj.blend = BlendMode::Multiply;
    adj.effects.items.push(color_overlay(BlendMode::Normal, 1.0, Color::rgb(1.0, 0.0, 0.0)));
    doc.layers.push(adj);
    // Blend Interior Effects as Group OFF: Normal Color Overlay paints on top of the Multiply adjustment.
    let off = render(&doc, doc.bounds()).get(4, 4);
    assert!(close4(off, [1.0, 0.0, 0.0, 1.0]), "blend_interior=false keeps red overlay Normal, got {off:?}");

    // Blend Interior Effects as Group ON: Red overlay is Multiplied against dark green (0, 0.5, 0) -> black.
    doc.layers[1].advanced.blend_interior = true;
    let on = render(&doc, doc.bounds()).get(4, 4);
    assert!(close4(on, [0.0, 0.0, 0.0, 1.0]), "blend_interior=true multiplies overlay with backdrop, got {on:?}");
}

#[test]
fn blend_interior_true_preserves_alpha_on_semitransparent_backdrop() {
    let make_doc = |fill: f32, blend: BlendMode, extra: Option<Effect>| {
        let mut doc = Document::new("bi-semi", Size::new(24, 24), ColorMode::Rgb, SampleType::U8);
        let mut bg = Layer::raster("bg", PixelFormat::RGBA8);
        if let Some(s) = bg.surface_mut() {
            s.fill_rect(Rect::new(0, 0, 24, 24), &[0.0, 1.0, 0.0, 0.5]);
        }
        doc.layers.push(bg);
        let mut adj = Layer::new("inv", LayerContent::Adjustment(Adjustment::Invert));
        adj.blend = blend;
        adj.fill_opacity = fill;
        adj.advanced.blend_interior = true;
        adj.effects.items.push(Effect::default_drop_shadow());
        if let Some(fx) = extra {
            adj.effects.items.push(fx);
        }
        doc.layers.push(adj);
        doc
    };

    // 1. fill = 1.0, Normal, Drop Shadow only -> alpha stays 0.5 (not 0.75), RGB inverted green.
    let px = render(&make_doc(1.0, BlendMode::Normal, None), Rect::new(0, 0, 24, 24)).get(18, 18);
    assert!(close4(px, [1.0, 0.0, 1.0, 0.5]), "fill=1.0 Normal blend_interior: got {px:?}");

    // 2. fill = 0.5, Normal, Drop Shadow only -> alpha stays 0.5 (not 0.625), RGB 50/50 green/magenta.
    let px = render(&make_doc(0.5, BlendMode::Normal, None), Rect::new(0, 0, 24, 24)).get(18, 18);
    assert!(close4(px, [0.5, 0.5, 0.5, 0.5]), "fill=0.5 Normal blend_interior: got {px:?}");

    // 3. fill = 1.0, Normal, Color Overlay 50% Red -> alpha 0.75 (not 0.875).
    let px =
        render(&make_doc(1.0, BlendMode::Normal, Some(color_overlay(BlendMode::Normal, 0.5, Color::rgb(1.0, 0.0, 0.0)))), Rect::new(0, 0, 24, 24)).get(18, 18);
    assert!(close4(px, [1.0, 0.0, 1.0 / 3.0, 0.75]), "fill=1.0 ColorOverlay 0.5 blend_interior: got {px:?}");

    // 4. fill = 1.0, Multiply, Drop Shadow only -> alpha stays 0.5 (not 0.75), RGB black.
    let px = render(&make_doc(1.0, BlendMode::Multiply, None), Rect::new(0, 0, 24, 24)).get(18, 18);
    assert!(close4(px, [0.0, 0.0, 0.0, 0.5]), "fill=1.0 Multiply blend_interior: got {px:?}");
}

#[test]
fn change_bounds_and_adjustment_reach_cover_canvas_when_effects_enabled() {
    use crate::{adjustment_reach, layer_change_bounds};

    for depth in [SampleType::U8, SampleType::F32] {
        // 1. Transparent canvas with no background layer.
        let mut doc = Document::new("empty", Size::new(64, 64), ColorMode::Rgb, depth);
        let mut adj = Layer::new("inv", LayerContent::Adjustment(Adjustment::Invert));
        adj.mask = Some(mask_with_rect(Rect::new(20, 20, 30, 30)));
        adj.effects.items.push(color_overlay(BlendMode::Normal, 1.0, Color::rgb(1.0, 0.0, 0.0)));
        let id = adj.id;
        doc.layers.push(adj);

        assert_eq!(layer_change_bounds(&doc, id), Some(doc.bounds()), "{depth:?} transparent canvas with effects must invalidate whole canvas");
        assert_eq!(adjustment_reach(&doc.layers, 0, &[], depth, doc.bounds()), Some(doc.bounds()), "{depth:?} adjustment_reach on transparent canvas");

        // Disabling effects restores empty reach (and toggling would union both -> full canvas).
        doc.layers[0].effects.enabled = false;
        assert_eq!(layer_change_bounds(&doc, id), Some(Rect::EMPTY), "{depth:?} disabled effects restore empty bounds");

        // 2. Partial raster layer at (0, 0, 16, 16) with masked adjustment at (20, 20, 30, 30).
        let mut pdoc = Document::new("partial", Size::new(64, 64), ColorMode::Rgb, depth);
        let mut bg = Layer::raster("bg", pdoc.pixel_format());
        if let Some(s) = bg.surface_mut() {
            s.fill_rect(Rect::new(0, 0, 16, 16), &[0.4, 0.4, 0.4, 1.0]);
        }
        pdoc.layers.push(bg);
        let mut padj = Layer::new("inv", LayerContent::Adjustment(Adjustment::Invert));
        padj.mask = Some(mask_with_rect(Rect::new(20, 20, 30, 30)));
        padj.effects.items.push(color_overlay(BlendMode::Normal, 1.0, Color::rgb(1.0, 0.0, 0.0)));
        let pid = padj.id;
        pdoc.layers.push(padj);

        assert_eq!(layer_change_bounds(&pdoc, pid), Some(pdoc.bounds()), "{depth:?} partial canvas with effects must invalidate whole canvas");
    }
}

#[test]
fn drop_shadow_knocks_out_false_preserved_on_transparent_and_semitransparent_backdrops() {
    let red_shadow = |knocks_out: bool| {
        Effect::DropShadow(Shadow {
            common: FxCommon::new(BlendMode::Normal, 1.0),
            color: Color::rgb(1.0, 0.0, 0.0),
            angle: 135.0,
            use_global_light: false,
            distance: 5.0,
            spread: 0.0,
            size: 0.0,
            contour: Contour::Linear,
            anti_alias: false,
            noise: 0.0,
            knocks_out,
        })
    };

    // 1. Transparent backdrop + knocks_out = false: inside mask where shadow falls must stay red, not black.
    let mut tdoc = Document::new("ko-false-trans", Size::new(32, 32), ColorMode::Rgb, SampleType::U8);
    let mut adj = Layer::new("inv", LayerContent::Adjustment(Adjustment::Invert));
    adj.mask = Some(mask_with_rect(Rect::new(8, 8, 20, 20)));
    adj.effects.items.push(red_shadow(false));
    tdoc.layers.push(adj);
    let img = render(&tdoc, tdoc.bounds());
    assert!(close4(img.get(22, 22), [1.0, 0.0, 0.0, 1.0]), "outside mask shadow is red, got {:?}", img.get(22, 22));
    assert!(close4(img.get(18, 18), [1.0, 0.0, 0.0, 1.0]), "inside mask shadow must stay red, got {:?}", img.get(18, 18));

    // With knocks_out = true on transparent backdrop, inside mask stays transparent while outside is red.
    tdoc.layers[0].effects.items = vec![red_shadow(true)];
    let img = render(&tdoc, tdoc.bounds());
    assert!(close4(img.get(22, 22), [1.0, 0.0, 0.0, 1.0]), "knocks_out=true outside shadow is red, got {:?}", img.get(22, 22));
    assert!(close4(img.get(18, 18), [0.0, 0.0, 0.0, 0.0]), "knocks_out=true inside mask stays clear, got {:?}", img.get(18, 18));

    // 2. Semi-transparent green backdrop + knocks_out = false: red shadow shows proportionally beneath magenta.
    let mut sdoc = Document::new("ko-false-semi", Size::new(32, 32), ColorMode::Rgb, SampleType::U8);
    let mut bg = Layer::raster("bg", PixelFormat::RGBA8);
    if let Some(s) = bg.surface_mut() {
        s.fill_rect(Rect::new(0, 0, 32, 32), &[0.0, 1.0, 0.0, 0.5]);
    }
    sdoc.layers.push(bg);
    let mut sadj = Layer::new("inv", LayerContent::Adjustment(Adjustment::Invert));
    sadj.mask = Some(mask_with_rect(Rect::new(8, 8, 20, 20)));
    sadj.effects.items.push(red_shadow(false));
    sdoc.layers.push(sadj);
    let inside = render(&sdoc, sdoc.bounds()).get(18, 18);
    assert!(close4(inside, [1.0, 0.0, 0.5, 1.0]), "semi-transparent knocks_out=false blends shadow under inverted green, got {inside:?}");

    // 3. Dissolve + knocks_out = false on transparent backdrop keeps red shadow pixels instead of turning black.
    tdoc.layers[0].blend = BlendMode::Dissolve;
    tdoc.layers[0].effects.items = vec![red_shadow(false)];
    let px = render(&tdoc, tdoc.bounds()).get(18, 18);
    assert!(close4(px, [1.0, 0.0, 0.0, 1.0]), "Dissolve knocks_out=false keeps red shadow, got {px:?}");
}

#[test]
fn hard_mix_zero_fill_opacity_preserves_hdr_highlights() {
    let mut doc = Document::new("hdr-hm", Size::new(8, 8), ColorMode::Rgb, SampleType::F32);
    let mut bg = Layer::raster("bg", PixelFormat::RGBA32F);
    if let Some(s) = bg.surface_mut() {
        s.fill_rect(Rect::new(0, 0, 8, 8), &[2.0, 0.5, 0.5, 1.0]);
    }
    doc.layers.push(bg);
    let mut adj = Layer::new("inv", LayerContent::Adjustment(Adjustment::Invert));
    adj.blend = BlendMode::HardMix;
    adj.fill_opacity = 0.0;
    adj.effects.items.push(color_overlay(BlendMode::Normal, 0.0, Color::rgb(1.0, 0.0, 0.0)));
    doc.layers.push(adj);
    let px = render(&doc, doc.bounds()).get(4, 4);
    assert!(px[0] > 1.9, "fill=0 HardMix must not clamp 32-bit HDR highlight, got {px:?}");
}

#[test]
fn vector_mask_and_vector_mask_hides_effects_on_adjustment_layer() {
    let path = photocraft_vector::shapes::rect(8.0, 8.0, 12.0, 12.0);
    let mut doc = doc_with_bg(32, 32, Color::rgb(0.5, 0.5, 0.5));
    let mut adj = Layer::new("levels", LayerContent::Adjustment(levels_brighten()));
    adj.vector_mask = Some(photocraft_doc::vector::VectorMask::new(path.clone()));
    adj.effects.items.push(color_overlay(BlendMode::Normal, 1.0, Color::rgb(1.0, 0.0, 0.0)));
    adj.effects.items.push(Effect::Stroke(StrokeFx {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        size: 2.0,
        position: StrokePosition::Outside,
        paint: FxPaint::Color(Color::rgb(0.0, 1.0, 0.0)),
        overprint: false,
        fill: Default::default(),
    }));
    doc.layers.push(adj);

    let img = render(&doc, doc.bounds());
    assert!(close4(img.get(14, 14), [1.0, 0.0, 0.0, 1.0]), "inside vector mask gets overlay");
    assert!(close4(img.get(7, 14), [0.0, 1.0, 0.0, 1.0]), "outside stroke hugs vector mask edge");

    // Combined with a raster mask that hides the left half of the vector mask.
    doc.layers[1].mask = Some(mask_with_rect(Rect::new(14, 0, 32, 32)));
    let img = render(&doc, doc.bounds());
    assert!(close4(img.get(10, 14), [0.0, 1.0, 0.0, 1.0]) || close4(img.get(10, 14), [0.5, 0.5, 0.5, 1.0]));
    assert!(close4(img.get(16, 14), [1.0, 0.0, 0.0, 1.0]), "intersection of vector and raster mask gets overlay");
    assert!(close4(img.get(7, 14), [0.5, 0.5, 0.5, 1.0]), "masked-out edge has no stroke");

    // vector_mask_hides_effects = true suppresses the stroke along the vector mask edge.
    doc.layers[1].mask = None;
    doc.layers[1].advanced.vector_mask_hides_effects = true;
    let img = render(&doc, doc.bounds());
    assert!(close4(img.get(14, 14), [1.0, 0.0, 0.0, 1.0]), "inside vector mask keeps overlay");
    assert!(close4(img.get(7, 14), [0.5, 0.5, 0.5, 1.0]), "vector_mask_hides_effects hides edge stroke");
}

#[test]
fn raster_mask_white_default_with_black_subrect_and_tiled_parity() {
    let mut doc = doc_with_bg(32, 32, Color::rgb(0.4, 0.4, 0.4));
    let mut mask = LayerMask::reveal_all();
    mask.surface.fill_rect(Rect::new(10, 10, 22, 22), &[0.0]);
    let mut adj = Layer::new("levels", LayerContent::Adjustment(levels_brighten()));
    adj.mask = Some(mask);
    adj.effects.items.push(color_overlay(BlendMode::Normal, 1.0, Color::rgb(1.0, 0.0, 0.0)));
    adj.effects.items.push(Effect::Stroke(StrokeFx {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        size: 2.0,
        position: StrokePosition::Outside,
        paint: FxPaint::Color(Color::rgb(0.0, 1.0, 0.0)),
        overprint: false,
        fill: Default::default(),
    }));
    adj.effects.items.push(Effect::OuterGlow(photocraft_doc::Glow {
        common: FxCommon::new(BlendMode::Screen, 0.75),
        paint: FxPaint::Color(Color::rgb(1.0, 1.0, 0.5)),
        technique: photocraft_doc::GlowTechnique::Softer,
        spread: 0.0,
        size: 5.0,
        contour: Contour::Linear,
        anti_alias: false,
        range: 0.5,
        jitter: 0.0,
        noise: 0.0,
        source: photocraft_doc::GlowSource::Edge,
    }));
    adj.effects.items.push(Effect::DropShadow(Shadow {
        common: FxCommon::new(BlendMode::Normal, 0.8),
        color: Color::BLACK,
        angle: 135.0,
        use_global_light: false,
        distance: 4.0,
        spread: 0.0,
        size: 3.0,
        contour: Contour::Linear,
        anti_alias: false,
        noise: 0.0,
        knocks_out: true,
    }));
    doc.layers.push(adj);

    let full = render(&doc, doc.bounds());
    let tiled = render_tiled(&doc, doc.bounds(), 10);
    assert!(close4(full.get(2, 2), [1.0, 0.0, 0.0, 1.0]), "white-default outer area gets overlay");
    assert!(close4(full.get(11, 16), [0.0, 1.0, 0.0, 1.0]), "stroke runs inside black cutout");
    assert_eq!(full.px, tiled.px, "full vs tiled parity across DropShadow/OuterGlow/OutsideStroke");

    // Non-zero-origin sub-rect matches corresponding slice of full render.
    let sub_rect = Rect::new(9, 7, 25, 23);
    let sub = render(&doc, sub_rect);
    for y in sub_rect.y0..sub_rect.y1 {
        for x in sub_rect.x0..sub_rect.x1 {
            assert_eq!(sub.get(x, y), full.get(x, y), "sub-rect mismatch at ({x}, {y})");
        }
    }
}

#[test]
fn clipped_adjustment_layer_effects_on_semitransparent_and_styled_base() {
    // 1. Semi-transparent base preserves base alpha while applying overlay RGB.
    let mut doc = Document::new("clip-semi", Size::new(16, 16), ColorMode::Rgb, SampleType::U8);
    let mut base = Layer::raster("base", PixelFormat::RGBA8);
    if let Some(s) = base.surface_mut() {
        s.fill_rect(Rect::new(4, 4, 12, 12), &[0.2, 0.6, 0.8, 0.5]);
    }
    doc.layers.push(base);
    let mut adj = Layer::new("levels", LayerContent::Adjustment(levels_brighten()));
    adj.clipped = true;
    adj.effects.items.push(color_overlay(BlendMode::Normal, 1.0, Color::rgb(1.0, 0.0, 0.0)));
    doc.layers.push(adj);
    let img = render(&doc, doc.bounds());
    assert!(close4(img.get(8, 8), [1.0, 0.0, 0.0, 0.5]), "clipped overlay preserves semi-transparent base alpha, got {:?}", img.get(8, 8));
    assert!(close4(img.get(0, 0), [0.0, 0.0, 0.0, 0.0]), "outside base stays transparent");

    // 2. Base with its own outside Stroke keeps its stroke visible (and fills behind the
    // semi-transparent base per outline_share: 50% red overlay over 50% blue stroke = purple).
    doc.layers[0].effects.items.push(Effect::Stroke(StrokeFx {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        size: 2.0,
        position: StrokePosition::Outside,
        paint: FxPaint::Color(Color::rgb(0.0, 0.0, 1.0)),
        overprint: false,
        fill: Default::default(),
    }));
    let img = render(&doc, doc.bounds());
    assert!(close4(img.get(8, 8), [0.5, 0.0, 0.5, 1.0]), "styled semi-transparent base mixes red overlay over blue stroke, got {:?}", img.get(8, 8));
    assert!(close4(img.get(3, 8), [0.0, 0.0, 1.0, 1.0]), "styled base outside stroke stays blue");
}

#[test]
fn premerge_adjustment_is_c0_continuous_across_faint_exterior_shadow() {
    let make_doc = |mode: BlendMode, shadow_opacity: f32| {
        let mut doc = Document::new("c0", Size::new(16, 16), ColorMode::Rgb, SampleType::F32);
        let mut bg = Layer::raster("bg", PixelFormat::RGBA32F);
        if let Some(s) = bg.surface_mut() {
            s.fill_rect(Rect::new(0, 0, 16, 16), &[0.0, 1.0, 0.0, 0.5]);
        }
        doc.layers.push(bg);
        let mut adj = Layer::new("inv", LayerContent::Adjustment(Adjustment::Invert));
        adj.blend = mode;
        adj.effects.items.push(Effect::DropShadow(Shadow {
            common: FxCommon::new(BlendMode::Normal, shadow_opacity),
            color: Color::rgb(1.0, 0.0, 0.0),
            angle: 135.0,
            use_global_light: false,
            distance: 4.0,
            spread: 0.0,
            size: 0.0,
            contour: Contour::Linear,
            anti_alias: false,
            noise: 0.0,
            knocks_out: false,
        }));
        adj.mask = Some(mask_with_rect(Rect::new(2, 2, 14, 14)));
        doc.layers.push(adj);
        doc
    };

    for mode in [BlendMode::Normal, BlendMode::Multiply, BlendMode::Dissolve] {
        let zero = render(&make_doc(mode, 0.0), Rect::new(0, 0, 16, 16)).get(10, 10);
        let faint = render(&make_doc(mode, 0.002), Rect::new(0, 0, 16, 16)).get(10, 10);
        let max_delta = zero.iter().zip(faint.iter()).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
        assert!(max_delta < 0.01, "{mode:?} discontinuity at faint shadow edge: zero={zero:?}, faint={faint:?}, max_delta={max_delta}");
    }
}

#[test]
fn group_containing_only_styled_adjustment_has_canvas_frame_and_distant_shadow_tiles() {
    use crate::{effects_frame, layer_bounds};

    // 1. Group-level Gradient Overlay spans the full canvas when group holds only a styled adjustment.
    let mut doc = doc_with_bg(32, 8, Color::rgb(0.4, 0.4, 0.4));
    let mut adj = Layer::new("levels", LayerContent::Adjustment(levels_brighten()));
    adj.effects.items.push(color_overlay(BlendMode::Normal, 1.0, Color::rgb(1.0, 0.0, 0.0)));
    let mut group = Layer::group("g", vec![adj]);
    group.blend = BlendMode::Normal;
    group.effects.items.push(gradient_overlay(BlendMode::Normal, 1.0));
    doc.layers.push(group);

    let canvas = doc.bounds();
    assert_eq!(layer_bounds(&doc.layers[1], canvas), canvas, "group bounds must cover canvas");
    assert_eq!(effects_frame(&doc.layers[1], canvas), canvas, "group effects_frame must cover canvas");
    let img = render(&doc, canvas);
    let left = img.get(0, 4);
    let right = img.get(31, 4);
    assert!(left[0] < 0.15 && right[0] > 0.85, "group Gradient Overlay spans canvas: left={left:?}, right={right:?}");

    // 2. Distant parent group Drop Shadow includes tiles cast by the styled adjustment child.
    let mut ddoc = Document::new("distant", Size::new(700, 16), ColorMode::Rgb, SampleType::U8);
    let mut dadj = Layer::new("levels", LayerContent::Adjustment(levels_brighten()));
    dadj.mask = Some(mask_with_rect(Rect::new(620, 2, 660, 14)));
    dadj.effects.items.push(color_overlay(BlendMode::Normal, 1.0, Color::rgb(1.0, 0.0, 0.0)));
    let mut dgroup = Layer::group("dg", vec![dadj]);
    dgroup.blend = BlendMode::Normal;
    dgroup.effects.items.push(Effect::DropShadow(Shadow {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        color: Color::rgb(0.0, 0.0, 1.0),
        angle: 0.0,
        use_global_light: false,
        distance: 600.0,
        spread: 0.0,
        size: 0.0,
        contour: Contour::Linear,
        anti_alias: false,
        noise: 0.0,
        knocks_out: true,
    }));
    ddoc.layers.push(dgroup);

    let dcanvas = ddoc.bounds();
    let full = render(&ddoc, dcanvas);
    let tiled = render_tiled(&ddoc, dcanvas, 128);
    // Angle 0° casts the shadow left by 600 px: [620, 660) -> [20, 60).
    let shadow_px = full.get(40, 8);
    assert!(close4(shadow_px, [0.0, 0.0, 1.0, 1.0]), "distant group drop shadow must render blue at (40,8), got {shadow_px:?}");
    assert_eq!(full.px, tiled.px, "distant group drop shadow must match tiled render");
}
