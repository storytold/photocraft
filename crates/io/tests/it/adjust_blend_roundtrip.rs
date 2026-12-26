//! Every adjustment kind and every blend mode through document → PSD → document.
//!
//! Asserts doc-model equality where the PSD encoding is lossless, and that the re-imported
//! document flattens to the same composite (within 1/255) in every case, so nothing a user made
//! in PhotoCraft silently disappears or changes when Photoshop opens the file.

use crate::common;

use std::sync::Arc;

use common::*;
use craft_psd::PsdFile;
use photocraft_color::{BlendMode, ColorMode, PixelFormat, SampleType};
use photocraft_doc::adjust::{CurvePoint, LevelsChannel};
use photocraft_doc::adjust::{HueRange, ToneSpace};
use photocraft_doc::*;
use photocraft_geom::Rect;
use photocraft_io::*;

const TOL: f32 = 1.0 / 255.0 + 1e-5;

fn export_import(doc: &Document) -> (Document, Vec<String>, PsdFile) {
    let r = export(doc, "x.psd", &ExportOptions::default()).expect("export");
    let file = PsdFile::from_bytes(&r.bytes).expect("parse");
    let back = import("x.psd", &r.bytes).expect("import").document;
    (back, r.warnings, file)
}

fn assert_composite_eq(a: &Document, b: &Document, ctx: &str) {
    let (x, y) = (photocraft_compose::flatten(a), photocraft_compose::flatten(b));
    assert_eq!(x.rect, y.rect, "{ctx}: composite rect");
    let m = max_diff(&x.px, &y.px);
    assert!(m <= TOL, "{ctx}: composite differs by {m} (> 1/255)");
}

fn q16(v: u16) -> f32 {
    f32::from(v) / 65535.0
}

/// Every [`Adjustment`] kind with representative settings, and whether its PSD encoding is
/// lossless (the document model comes back equal) or only renders the same.
fn adjustments() -> Vec<(Adjustment, bool)> {
    let pts = |v: &[(u8, u8)]| v.iter().map(|&(i, o)| CurvePoint { input: g(i), output: g(o) }).collect::<Vec<_>>();
    let lc = |a: u8, b: u8, gamma: f32| LevelsChannel { in_black: g(a), in_white: g(b), gamma, out_black: g(5), out_white: g(250) };
    let lut = craft_cms::lutfile::LutFile::from_fn("t", 5, |c| [c[1], c[2] * 0.5, 1.0 - c[0]]).unwrap();
    let all = vec![
        (Adjustment::BrightnessContrast { brightness: 30.0, contrast: -20.0, legacy: false }, true),
        (Adjustment::BrightnessContrast { brightness: -40.0, contrast: 50.0, legacy: true }, true),
        (
            Adjustment::Levels {
                master: lc(10, 240, 1.2),
                per_channel: [lc(0, 255, 1.0), lc(5, 250, 0.8), lc(20, 200, 1.5)],
                space: ToneSpace::Rgb,
                black: Default::default(),
            },
            true,
        ),
        (
            Adjustment::Curves {
                master: pts(&[(0, 0), (128, 150), (255, 255)]),
                per_channel: [pts(&[(0, 10), (255, 255)]), pts(&[(0, 0), (255, 245)]), pts(&[(0, 0), (64, 32), (255, 255)])],
                space: ToneSpace::Rgb,
                black: Vec::new(),
                pencil: false,
            },
            true,
        ),
        (Adjustment::Light { exposure: -0.71, contrast: 100.0, highlights: 26.0, shadows: 50.0, whites: 13.0, blacks: -35.0 }, true),
        (Adjustment::Exposure { exposure: 0.75, offset: -0.0125, gamma: 0.9 }, true),
        (Adjustment::Vibrance { vibrance: 60.0, saturation: -25.0, temperature: 40.0, tint: -15.0, use_legacy: true }, true),
        (Adjustment::HueSaturation { hue: 40.0, saturation: -30.0, lightness: 10.0, colorize: false, ranges: HueRange::defaults(), inactive: None }, true),
        (Adjustment::HueSaturation { hue: 200.0, saturation: 50.0, lightness: -10.0, colorize: true, ranges: HueRange::defaults(), inactive: None }, true),
        // Master and Colorize keep their own values through `hue2` (#14747).
        (
            Adjustment::HueSaturation {
                hue: 20.0,
                saturation: 10.0,
                lightness: -5.0,
                colorize: false,
                ranges: HueRange::defaults(),
                inactive: Some([100.0, 50.0, 0.0]),
            },
            true,
        ),
        (
            Adjustment::HueSaturation {
                hue: 100.0,
                saturation: 50.0,
                lightness: 0.0,
                colorize: true,
                ranges: HueRange::defaults(),
                inactive: Some([20.0, 10.0, -5.0]),
            },
            true,
        ),
        (
            Adjustment::ColorBalance { shadows: [20.0, -10.0, 5.0], midtones: [-15.0, 10.0, 30.0], highlights: [0.0, 5.0, -20.0], preserve_luminosity: true },
            true,
        ),
        (Adjustment::ColorBalance { shadows: [60.0, 0.0, 0.0], midtones: [0.0; 3], highlights: [0.0, 0.0, 40.0], preserve_luminosity: false }, true),
        (Adjustment::BlackWhite { weights: [40.0, 60.0, 40.0, 60.0, 20.0, 80.0], tint: None }, true),
        (Adjustment::BlackWhite { weights: [70.0, 20.0, 50.0, -10.0, 90.0, 130.0], tint: Some([0.9, 0.7, 0.5]) }, true),
        (Adjustment::PhotoFilter { color: [q16(60620), q16(35455), q16(0)], density: 0.4, preserve_luminosity: true }, true),
        (Adjustment::PhotoFilter { color: [q16(0), q16(39321), q16(65535)], density: 0.3, preserve_luminosity: false }, true),
        (Adjustment::ChannelMixer { matrix: [[0.5, 0.3, 0.2, 0.0], [0.1, 0.8, 0.1, 0.05], [0.0, 0.2, 0.9, -0.05]], monochrome: false, cmyk: None }, true),
        (Adjustment::ChannelMixer { matrix: [[0.4, 0.4, 0.2, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]], monochrome: true, cmyk: None }, true),
        // The LUT file is embedded as loaded (here a .cube), so it reads back with its source.
        (
            Adjustment::ColorLookup {
                name: "Look.cube".into(),
                source: Some(adjust::LutSource {
                    format: adjust::LutFormat::Cube,
                    bytes: Arc::new(craft_cms::lutfile::write_cube(&lut).into_bytes()),
                    data_order_bgr: false,
                    table_order_rgb: false,
                }),
                lut: Some(Arc::new(lut.data)),
                size: 5,
                tetrahedral: false,
                dither: false,
            },
            true,
        ),
        // No table chosen: written as an identity cube (renders the same, comes back with a table).
        (Adjustment::ColorLookup { name: String::new(), lut: None, size: 0, tetrahedral: false, dither: false, source: None }, false),
        (Adjustment::Invert, true),
        (Adjustment::Posterize { levels: 4 }, true),
        (Adjustment::Threshold { level: g(140) }, true),
        (
            Adjustment::GradientMap {
                stops: vec![(0.0, [q16(6554), 0.0, q16(19661)]), (0.5, [1.0, 0.2, 0.0]), (1.0, [1.0, 1.0, 0.8])],
                reverse: false,
                dither: false,
                source: None,
            },
            true,
        ),
        (Adjustment::GradientMap { stops: vec![(0.0, [0.0, 0.0, 1.0]), (1.0, [1.0, 1.0, 0.0])], reverse: true, dither: false, source: None }, true),
        // Fewer than two stops: written as the equivalent two-stop gradient.
        (Adjustment::GradientMap { stops: vec![], reverse: false, dither: false, source: None }, false),
        (Adjustment::GradientMap { stops: vec![(0.4, [0.2, 0.6, 0.4])], reverse: false, dither: false, source: None }, false),
        (Adjustment::SelectiveColor { relative: true, adjustments: std::array::from_fn(|r| [r as f32 * 10.0 - 40.0, 5.0, -30.0, 20.0]) }, true),
        (Adjustment::SelectiveColor { relative: false, adjustments: std::array::from_fn(|r| [0.0, r as f32 * 5.0, 0.0, -10.0]) }, true),
        // A block this version cannot read (a truncated Selective Color) is kept verbatim.
        (Adjustment::Unsupported { psd_key: "selc".into(), raw: vec![0, 1, 0, 0].into() }, true),
    ];
    // Compile-time guard: a new Adjustment kind must be added to the list above.
    for (a, _) in &all {
        match a {
            Adjustment::BrightnessContrast { .. }
            | Adjustment::Light { .. }
            | Adjustment::Levels { .. }
            | Adjustment::Curves { .. }
            | Adjustment::Exposure { .. }
            | Adjustment::Vibrance { .. }
            | Adjustment::HueSaturation { .. }
            | Adjustment::ColorBalance { .. }
            | Adjustment::BlackWhite { .. }
            | Adjustment::PhotoFilter { .. }
            | Adjustment::ChannelMixer { .. }
            | Adjustment::ColorLookup { .. }
            | Adjustment::Invert
            | Adjustment::Posterize { .. }
            | Adjustment::Threshold { .. }
            | Adjustment::GradientMap { .. }
            | Adjustment::SelectiveColor { .. }
            | Adjustment::Unsupported { .. } => {}
            // Not written to PSD yet: `clarity_dehaze_export_warns` below.
            Adjustment::ClarityDehaze { .. } => {}
            // No PSD encoding yet (#1748): `grain_warns_on_psd_save`.
            Adjustment::Grain { .. } => {}
            // No measured PSD layout yet (#1755): a PSD save warns, see
            // `raw_develop_layers_are_reported_not_written_to_psd`.
            Adjustment::RawDevelop { .. } => {}
            // PhotoCraft's own: becomes a Color Lookup (`hue_curves_save_as_the_color_lookup_they_render_as`).
            Adjustment::HueCurves { .. } => {}
        }
    }
    all
}

/// Clarity and Dehaze has no known PSD block yet (#22746): the export says that the layer's
/// settings are not written, rather than losing them without a word.
#[test]
fn clarity_dehaze_export_warns() {
    let mut d = Document::new("clarity", photocraft_geom::Size::new(8, 8), ColorMode::Rgb, SampleType::U8);
    d.layers.push(Layer::new("Haze 1", LayerContent::Adjustment(Adjustment::ClarityDehaze { clarity: 30.0, dehaze: 10.0 })));
    let (_, warnings, _) = export_import(&d);
    assert!(warnings.iter().any(|w| w.contains("Haze 1") && w.contains("Clarity and dehaze adjustment is not yet written to PSD")), "{warnings:?}");
}

/// A RAW Develop layer has no PSD encoding yet (#1755): the save says so instead of dropping it silently.
#[test]
fn raw_develop_layers_are_reported_not_written_to_psd() {
    let mut settings = photocraft_algo::camera_raw::CameraRaw::default();
    settings.exposure = 1.0;
    let d = adjustment_doc(&Adjustment::RawDevelop { settings: Box::new(settings) }, SampleType::U8, &adjustment_fixtures(SampleType::U8));
    let (_, warnings, _) = export_import(&d);
    assert!(warnings.iter().any(|w| w.contains("RAW Develop") && w.contains("not yet written to PSD")), "{warnings:?}");
}

/// Pixel inputs shared by the adjustment-kind sweep at one sample depth.
/// `Surface::clone` shares immutable tile storage, so each case can keep an independent document
/// while avoiding regeneration of the same patterned pixels and mask.
struct AdjustmentFixtures {
    background: Layer,
    mask: photocraft_raster::Surface,
    clip_base: Layer,
}

fn adjustment_fixtures(depth: SampleType) -> AdjustmentFixtures {
    let fmt = PixelFormat::new(ColorMode::Rgb, depth, true);
    AdjustmentFixtures {
        background: raster("Background", fmt, Rect::new(0, 0, 32, 20), 1, false),
        mask: mask_surface(depth, Rect::new(4, 3, 20, 15), 1.0, 3),
        clip_base: raster("clip base", fmt, Rect::new(10, 2, 28, 18), 9, true),
    }
}

/// A colourful base, a clipping base, and `adj` three times: plain; at half opacity with a mask
/// and a blend mode; clipped to a pixel layer.
fn adjustment_doc(adj: &Adjustment, depth: SampleType, fixtures: &AdjustmentFixtures) -> Document {
    let mut d = Document::new("adj", photocraft_geom::Size::new(32, 20), ColorMode::Rgb, depth);
    d.layers.push(fixtures.background.clone());
    let mut plain = Layer::new("plain", LayerContent::Adjustment(adj.clone()));
    plain.opacity = 1.0;
    d.layers.push(plain);
    let mut masked = Layer::new("masked", LayerContent::Adjustment(adj.clone()));
    masked.opacity = g(128);
    masked.blend = BlendMode::Multiply;
    masked.mask = Some(LayerMask { surface: fixtures.mask.clone(), enabled: true, linked: true, density: 1.0, feather: 0.0 });
    d.layers.push(masked);
    d.layers.push(fixtures.clip_base.clone());
    let mut clipped = Layer::new("clipped", LayerContent::Adjustment(adj.clone()));
    clipped.clipped = true;
    clipped.fill_opacity = g(200);
    d.layers.push(clipped);
    d
}

fn check_adjustment(adj: &Adjustment, lossless: bool, depth: SampleType, fixtures: &AdjustmentFixtures) {
    let ctx = format!("{adj:?} @ {depth:?}");
    let d = adjustment_doc(adj, depth, fixtures);
    let (back, warnings, file) = export_import(&d);
    assert!(!warnings.iter().any(|w| w.contains("adjustment")), "{ctx}: export warned {warnings:?}");
    // The adjustment layers carry an adjustment block, never an empty pixel layer.
    let with_adj = file.layers().iter().filter(|l| l.blocks.iter().any(|b| photocraft_io::ADJUSTMENT_KEYS.contains(&&b.key))).count();
    assert_eq!(with_adj, 3, "{ctx}: adjustment blocks written");
    assert_eq!(back.layers.len(), d.layers.len(), "{ctx}: layer count");
    for (x, y) in d.layers.iter().zip(&back.layers) {
        match (&x.content, &y.content) {
            (LayerContent::Adjustment(a), LayerContent::Adjustment(b)) => {
                if lossless {
                    assert_eq!(a, b, "{ctx}: adjustment");
                } else {
                    assert_eq!(std::mem::discriminant(a), std::mem::discriminant(b), "{ctx}: kind");
                }
                assert_eq!((x.blend, x.opacity, x.fill_opacity, x.clipped), (y.blend, y.opacity, y.fill_opacity, y.clipped), "{ctx}: {}", x.name);
                assert_eq!(x.mask.is_some(), y.mask.is_some(), "{ctx}: {} mask", x.name);
            }
            (LayerContent::Raster(_), LayerContent::Raster(_)) => {}
            (p, q) => panic!("{ctx}: {} became {}", p.kind_name(), q.kind_name()),
        }
    }
    if lossless {
        assert_docs_eq(&d, &back);
    }
    assert_composite_eq(&d, &back, &ctx);
    // A second generation is a fixed point for the document model.
    let (again, _, _) = export_import(&back);
    for (x, y) in back.layers.iter().zip(&again.layers) {
        if let (LayerContent::Adjustment(a), LayerContent::Adjustment(b)) = (&x.content, &y.content) {
            assert_eq!(a, b, "{ctx}: second generation");
        }
    }
}

#[test]
fn every_adjustment_kind_round_trips_8bit() {
    let fixtures = adjustment_fixtures(SampleType::U8);
    for (adj, lossless) in adjustments() {
        check_adjustment(&adj, lossless, SampleType::U8, &fixtures);
    }
}

#[test]
fn every_adjustment_kind_round_trips_16bit() {
    let fixtures = adjustment_fixtures(SampleType::U16);
    for (adj, lossless) in adjustments() {
        check_adjustment(&adj, lossless, SampleType::U16, &fixtures);
    }
}

/// Photoshop's `clrL` has no interpolation setting, so tetrahedral comes back trilinear: the
/// save must say so (#1347). Trilinear saves without a warning.
#[test]
fn color_lookup_tetrahedral_warns_on_psd_save() {
    let lut = craft_cms::lutfile::LutFile::from_fn("t", 2, |c| if c == [1.0; 3] { [1.0; 3] } else { [0.0; 3] }).unwrap();
    for tetrahedral in [true, false] {
        let adj =
            Adjustment::ColorLookup { name: "test.cube".into(), lut: Some(Arc::new(lut.data.clone())), size: 2, tetrahedral, dither: false, source: None };
        let mut d = Document::new("lut", photocraft_geom::Size::new(8, 8), ColorMode::Rgb, SampleType::U8);
        let fmt = d.pixel_format();
        d.layers.push(raster("Background", fmt, d.bounds(), 1, false));
        d.layers.push(Layer::new("Look", LayerContent::Adjustment(adj)));
        let (back, warnings, _) = export_import(&d);
        let warned = warnings.iter().any(|w| w.contains("\"Look\"") && w.contains("tetrahedral") && w.contains("trilinear"));
        assert_eq!(warned, tetrahedral, "tetrahedral={tetrahedral}: {warnings:?}");
        let content = back.layers.get(1).map(|l| &l.content);
        let Some(LayerContent::Adjustment(Adjustment::ColorLookup { tetrahedral: t, lut: Some(_), size: 2, .. })) = content else {
            panic!("Color Lookup lost: {:?}", content.map(LayerContent::kind_name))
        };
        assert!(!t, "PSD reopens as trilinear");
    }
}

/// Grain has no PSD encoding yet (#1748): a PSD save says the layer's grain is not written.
#[test]
fn grain_warns_on_psd_save() {
    let mut d = Document::new("grain", photocraft_geom::Size::new(8, 8), ColorMode::Rgb, SampleType::U8);
    let fmt = d.pixel_format();
    d.layers.push(raster("Background", fmt, d.bounds(), 1, false));
    d.layers.push(Layer::new("Grain 1", LayerContent::Adjustment(Adjustment::default_grain())));
    let (_, warnings, _) = export_import(&d);
    assert!(warnings.iter().any(|w| w.contains("\"Grain 1\"") && w.contains("Grain") && w.contains("not yet written to PSD")), "{warnings:?}");
}

/// Light is read in every mode but drawn only in 8 and 16-bit RGB: opening a Grayscale file that holds one says which
/// settings the document does not apply, and the layer is kept with all of them. An RGB file says nothing.
#[test]
fn light_in_a_document_that_does_not_hold_it_warns_on_import() {
    let light = Adjustment::Light { exposure: 1.0, contrast: 20.0, highlights: 10.0, shadows: 0.0, whites: 0.0, blacks: 0.0 };
    for (mode, warns) in [(ColorMode::Rgb, false), (ColorMode::Grayscale, true)] {
        let mut d = Document::new("light", photocraft_geom::Size::new(8, 8), mode, SampleType::U8);
        let fmt = d.pixel_format();
        d.layers.push(raster("Background", fmt, d.bounds(), 1, false));
        d.layers.push(Layer::new("Light 1", LayerContent::Adjustment(light.clone())));
        let r = export(&d, "x.psd", &ExportOptions::default()).expect("export");
        let imported = import("x.psd", &r.bytes).expect("import");
        let warned = imported.warnings.iter().any(|w| w.contains("\"Light 1\"") && w.contains("8 or 16-bit RGB") && w.contains("exposure"));
        assert_eq!(warned, warns, "{mode:?}: {:?}", imported.warnings);
        assert!(matches!(&imported.document.layers[1].content, LayerContent::Adjustment(a) if *a == light), "{mode:?}: the layer keeps its settings");
    }
}

/// Pixel inputs shared by the blend-mode sweep. Cloning these layers shares their immutable
/// surface tiles, while each generated document retains independent layer metadata.
struct BlendFixtures {
    background: Layer,
    layer: Layer,
    clipped: Layer,
    inner: Layer,
    group_child: Layer,
    pass_through_pixel: Layer,
}

fn blend_fixtures() -> BlendFixtures {
    let fmt = PixelFormat::new(ColorMode::Rgb, SampleType::U8, true);
    let mut layer = raster("layer", fmt, Rect::new(2, 1, 20, 12), 2, true);
    layer.fill_opacity = g(150);
    layer.opacity = g(220);
    layer.mask =
        Some(LayerMask { surface: mask_surface(SampleType::U8, Rect::new(3, 2, 15, 10), 1.0, 4), enabled: true, linked: true, density: 1.0, feather: 0.0 });
    BlendFixtures {
        background: raster("Background", fmt, Rect::new(0, 0, 24, 16), 1, false),
        layer,
        clipped: raster("clipped", fmt, Rect::new(0, 0, 12, 16), 3, true),
        inner: raster("in pass-through", fmt, Rect::new(8, 4, 24, 16), 4, true),
        group_child: raster("group child", fmt, Rect::new(4, 6, 18, 14), 5, true),
        pass_through_pixel: raster("px", fmt, Rect::new(0, 0, 6, 6), 6, true),
    }
}

/// One document per blend mode: the mode on a pixel layer (with fill opacity and a mask), on a
/// clipped layer, on a group, inside a pass-through group, and on an adjustment layer.
fn blend_doc(mode: BlendMode, fixtures: &BlendFixtures) -> Document {
    let mut d = Document::new("blend", photocraft_geom::Size::new(24, 16), ColorMode::Rgb, SampleType::U8);
    d.layers.push(fixtures.background.clone());
    let mut l = fixtures.layer.clone();
    l.blend = mode;
    d.layers.push(l);
    let mut clipped = fixtures.clipped.clone();
    clipped.clipped = true;
    clipped.blend = mode;
    d.layers.push(clipped);
    let mut inner = fixtures.inner.clone();
    inner.blend = mode;
    d.layers.push(Layer::group("pass-through", vec![inner]));
    let mut grp = Layer::group("group", vec![fixtures.group_child.clone()]);
    grp.blend = mode;
    grp.opacity = g(200);
    d.layers.push(grp);
    let mut adj = Layer::new("adjustment", LayerContent::Adjustment(Adjustment::Invert));
    adj.blend = mode;
    adj.opacity = g(100);
    d.layers.push(adj);
    d
}

#[test]
fn every_blend_mode_round_trips() {
    let fixtures = blend_fixtures();
    let mut modes = BlendMode::LAYER_MODES.to_vec();
    modes.push(BlendMode::PassThrough);
    for mode in modes {
        if mode == BlendMode::PassThrough {
            // Pass-through is a group-only mode; blend_doc's "pass-through" group covers it,
            // and a pass-through group with an adjustment inside checks it affects the backdrop.
            let mut d = blend_doc(BlendMode::Normal, &fixtures);
            let adj = Layer::new("inside", LayerContent::Adjustment(Adjustment::Invert));
            d.layers.push(Layer::group("pass-through adj", vec![fixtures.pass_through_pixel.clone(), adj]));
            let (back, _, file) = export_import(&d);
            assert!(file.layers().iter().any(|l| l.blend_mode == craft_psd::BlendMode::PassThrough), "pass key written");
            assert_docs_eq(&d, &back);
            assert_composite_eq(&d, &back, "pass-through");
            continue;
        }
        let d = blend_doc(mode, &fixtures);
        let (back, _, _) = export_import(&d);
        assert_docs_eq(&d, &back);
        assert_composite_eq(&d, &back, mode.label());
    }
}

/// Photoshop has no Hue Curves (#6241): the layers are saved as the Color Lookup they render as,
/// with a warning, and composite the same once reopened.
#[test]
fn hue_curves_save_as_the_color_lookup_they_render_as() {
    let adj = Adjustment::HueCurves {
        hue: [(0.0, 20.0), (60.0, 0.0), (120.0, 0.0), (180.0, -10.0), (240.0, 0.0), (300.0, 0.0)].map(|(input, output)| CurvePoint { input, output }).to_vec(),
        saturation: vec![CurvePoint { input: 120.0, output: 0.7 }, CurvePoint { input: 300.0, output: 1.0 }],
        luminance: vec![CurvePoint { input: 240.0, output: -20.0 }, CurvePoint { input: 60.0, output: 0.0 }],
    };
    for depth in [SampleType::U8, SampleType::U16] {
        let d = adjustment_doc(&adj, depth, &adjustment_fixtures(depth));
        let (back, warnings, _) = export_import(&d);
        assert_eq!(warnings.iter().filter(|w| w.contains("Hue Curves") && w.contains("Color Lookup")).count(), 3, "{warnings:?}");
        for (x, y) in d.layers.iter().zip(&back.layers) {
            if let LayerContent::Adjustment(_) = x.content {
                assert!(matches!(&y.content, LayerContent::Adjustment(Adjustment::ColorLookup { name, .. }) if name == "Hue Curves"), "{}", y.name);
                assert_eq!((x.blend, x.opacity, x.clipped, x.mask.is_some()), (y.blend, y.opacity, y.clipped, y.mask.is_some()), "{}", x.name);
            }
        }
        let (a, b) = (photocraft_compose::flatten(&d), photocraft_compose::flatten(&back));
        let m = max_diff(&a.px, &b.px);
        assert!(m <= 3.0 / 255.0, "{depth:?}: composite differs by {} levels", m * 255.0);
    }
}
