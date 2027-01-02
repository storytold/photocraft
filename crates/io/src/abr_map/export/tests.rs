use super::super::read_abr;
use super::*;
use photocraft_paint::brush::{ColorDynamics, DualBrush, PatternStyle, Pose, Scattering, ShapeDynamics, Smoothing, Texture, Transfer};
use std::sync::Arc;

fn tile(w: u32, h: u32, seed: u32) -> GrayTile {
    GrayTile { width: w, height: h, data: (0..w * h).map(|i| ((i * 7919 + seed * 104_729) % 65_536) as u16).collect() }
}

fn preset(name: &str, brush: BrushSettings) -> BrushPreset {
    BrushPreset { name: name.into(), brush, builtin: false, group: "Mine".into(), folder: Vec::new(), captures: PresetCaptures::default() }
}

fn dynamic(control: Control, jitter: f32, minimum: f32) -> Dynamic {
    Dynamic { jitter, control, fade_steps: 40, minimum, ..Default::default() }
}

/// A brush with every setting the format holds away from its default.
fn full() -> BrushSettings {
    BrushSettings {
        size: 64.0,
        spacing: 0.4,
        spacing_enabled: false,
        opacity: 0.8,
        flow: 0.6,
        pressure_size: true,
        pressure_opacity: true,
        tip: TipShape::Sampled(tile(9, 5, 1)).into(),
        tip_name: Some("Leaf tip".into()),
        angle: 30.0,
        roundness: 0.75,
        flip_x: true,
        flip_y: true,
        shape_dynamics: ShapeDynamics {
            enabled: true,
            size: dynamic(Control::PenPressure, 0.25, 0.5),
            tilt_scale: 1.5,
            angle: dynamic(Control::Direction, 0.125, 0.0),
            roundness: dynamic(Control::PenTilt, 0.0625, 0.25),
            flip_x_jitter: true,
            flip_y_jitter: true,
            brush_projection: true,
        },
        scattering: Scattering {
            enabled: true,
            scatter: dynamic(Control::Fade, 2.5, 0.0),
            both_axes: true,
            count: 3,
            count_jitter: dynamic(Control::StylusWheel, 0.5, 0.0),
        },
        texture: Texture {
            enabled: true,
            pattern: Pattern::Tile(tile(4, 6, 2)),
            pattern_id: None,
            invert: true,
            scale: 1.5,
            brightness: -0.5,
            contrast: -0.5,
            each_tip: true,
            mode: MaskMode::Height,
            depth: 0.625,
            depth_jitter: dynamic(Control::InitialDirection, 0.25, 0.125),
        },
        dual_brush: DualBrush {
            enabled: true,
            mode: MaskMode::HardMix,
            tip: TipShape::Sampled(tile(3, 8, 3)),
            size: 12.0,
            hardness: 0.5,
            roundness: 0.25,
            angle: -45.0,
            spacing: 0.75,
            scatter: 1.25,
            both_axes: true,
            count: 2,
            flip: true,
        },
        color_dynamics: ColorDynamics {
            enabled: true,
            per_tip: false,
            fg_bg: dynamic(Control::Rotation, 0.5, 0.0),
            hue_jitter: 0.125,
            saturation_jitter: 0.25,
            brightness_jitter: 0.375,
            purity: -0.5,
        },
        transfer: Transfer {
            enabled: true,
            opacity: dynamic(Control::PenPressure, 0.0, 0.125),
            flow: dynamic(Control::Fade, 0.25, 0.0),
            wetness: dynamic(Control::PenTilt, 0.5, 0.0),
            mix: dynamic(Control::Off, 0.75, 0.0),
        },
        pose: Pose {
            enabled: true,
            tilt_x: 45.0,
            tilt_y: -45.0,
            rotation: 90.0,
            pressure: 0.5,
            override_tilt_x: true,
            override_tilt_y: true,
            override_rotation: true,
            override_pressure: true,
        },
        noise: true,
        wet_edges: true,
        build_up: true,
        smoothing: Smoothing { enabled: false, amount: 0.4, pulled_string: true, catch_up: false, catch_up_on_end: true, adjust_for_zoom: false },
        protect_texture: true,
        mode: photocraft_color::BlendMode::LinearDodge,
        mixer: MixerSettings { wet: 0.2, load: 0.3, mix: 0.7, flow: 0.6, sample_all_layers: true, ..Default::default() },
        ..Default::default()
    }
}

fn export(presets: &[BrushPreset]) -> AbrExport {
    let mut w = AbrWriter::default();
    for p in presets {
        w.add(p, std::iter::once(p.group.clone()).chain(p.folder.iter().cloned()).collect()).unwrap();
    }
    w.finish().unwrap()
}

/// Every setting the format holds survives an export and an import, with nothing reported lost on
/// either side. The comparison is over the whole settings, so a setting that stops being written or
/// read fails here.
#[test]
fn every_supported_setting_survives_a_round_trip() {
    let presets = [preset("Full", full()), preset("Round", BrushSettings { size: 0.5, hardness: 0.375, roundness: 0.5, ..Default::default() })];
    let out = export(&presets);
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    let back = read_abr(&out.bytes, "Shared").unwrap();
    assert!(back.warnings.is_empty(), "{:?}", back.warnings);
    assert_eq!(back.presets.len(), out.count);
    for (b, p) in back.presets.iter().zip(&presets) {
        assert_eq!((&b.name, &b.brush, &b.captures), (&p.name, &p.brush, &p.captures));
        assert_eq!((b.group.as_str(), b.folder.as_slice()), ("Shared", &["Mine".to_string()][..]));
    }
}

/// The keys and value types other applications look for, which a round trip through our own lenient
/// import can't check (ag-psd's `test/abr-read` sample files).
#[test]
fn options_are_written_as_real_files_hold_them() {
    let f = craft_psd::abr::parse(&export(&[preset("Full", full())]).bytes).unwrap();
    let d = &f.presets[0];
    let Some(Value::Descriptor(options)) = d.get("toolOptions") else { panic!("no tool options") };
    assert!(options.class_id.is("PbTl"));
    let (flow, _) = options.items.iter().find(|(k, _)| k.is("flow")).unwrap();
    assert_eq!(flow, &Id::Str(b"flow".to_vec()), "a string id, not a four-character code");
    assert!(matches!(options.get("smoothingValue"), Some(Value::Double(_))));
    assert!(matches!(d.get("Cnt "), Some(Value::Double(_))));
    assert!(d.get("brushGroup").is_some() && d.get("useBrushSize").is_some());
}

/// Picking the imported preset keeps the tool's size when picking the original does.
#[test]
fn the_size_capture_survives_a_round_trip() {
    let mut p = preset("Sizeless", BrushSettings::default());
    p.captures.size = false;
    let out = export(std::slice::from_ref(&p));
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    assert_eq!(read_abr(&out.bytes, "g").unwrap().presets[0].captures, p.captures);
}

/// Each control and each texture mode comes back as itself.
#[test]
fn every_control_and_mask_mode_survives_a_round_trip() {
    use {Control as C, MaskMode as M};
    let controls = [C::Off, C::Fade, C::PenPressure, C::PenTilt, C::StylusWheel, C::Rotation, C::InitialDirection, C::Direction];
    let modes = [M::Multiply, M::Subtract, M::Darken, M::Overlay, M::ColorDodge, M::ColorBurn, M::LinearBurn, M::HardMix, M::LinearHeight, M::Height];
    let presets: Vec<_> = modes
        .iter()
        .zip(controls.iter().cycle())
        .map(|(&mode, &control)| {
            let b = BrushSettings {
                shape_dynamics: ShapeDynamics { enabled: true, angle: dynamic(control, 0.0, 0.0), ..Default::default() },
                texture: Texture { enabled: true, mode, pattern: Pattern::Tile(tile(2, 2, 0)), ..Default::default() },
                ..Default::default()
            };
            preset(&format!("{mode:?} {control:?}"), b)
        })
        .collect();
    let back = read_abr(&export(&presets).bytes, "g").unwrap();
    for (b, p) in back.presets.iter().zip(&presets) {
        assert_eq!(b.brush, p.brush, "{}", p.name);
    }
}

/// The format has only bitmaps, so a procedural texture arrives as the tile it draws.
#[test]
fn a_procedural_texture_is_written_as_the_tile_it_draws() {
    let (style, size, seed) = (PatternStyle::Canvas, 64, 2);
    let texture = Texture { enabled: true, pattern: Pattern::Procedural { style, size, seed }, ..Default::default() };
    let b = BrushSettings { texture, ..Default::default() };
    let back = read_abr(&export(&[preset("Canvas", b)]).bytes, "g").unwrap();
    let got = back.presets[0].brush.texture.pattern.bitmap().expect("a tile").clone();
    let drawn = photocraft_paint::procedural::pattern(style, size, seed);
    assert_eq!((got.width as usize, got.height as usize), (drawn.width, drawn.height));
    assert!(got.data.iter().zip(&drawn.data).all(|(a, b)| (f32::from(*a) / 65535.0 - b).abs() < 1e-3));
}

/// Presets that share a tip or a texture share one copy of it in the file.
#[test]
fn equal_bitmaps_are_written_once() {
    let many: Vec<_> = (0..4).map(|i| preset(&format!("B{i}"), full())).collect();
    let f = craft_psd::abr::parse(&export(&many).bytes).unwrap();
    assert_eq!(f.presets.len(), many.len());
    // The main tip and the dual tip.
    assert_eq!((f.samples.len(), f.patterns.len()), (2, 1));
}

/// A setting the file can't hold is named, with the brushes it was dropped from; a disabled section
/// doesn't count.
#[test]
fn settings_the_file_cannot_hold_are_reported() {
    let curve = ResponseCurve::new(&[[0.0, 0.0], [0.5, 0.2], [1.0, 1.0]]);
    let curved = Dynamic { curve, ..dynamic(Control::PenPressure, 0.0, 0.0) };
    let with_size = |enabled| BrushSettings { shape_dynamics: ShapeDynamics { enabled, size: curved, ..Default::default() }, ..Default::default() };
    assert!(export(&[preset("Off", with_size(false))]).warnings.is_empty());
    let mut color = preset("Tinted", BrushSettings::default());
    color.captures.color = true;
    let reflect = preset("Shiny", BrushSettings { mode: photocraft_color::BlendMode::Reflect, ..Default::default() });
    let w = export(&[preset("On", with_size(true)), color, reflect]).warnings;
    assert_eq!(w.len(), 3, "{w:?}");
    assert!(w.iter().any(|w| w.contains("blend mode") && w.contains("\"Shiny\"")), "{w:?}");
    assert!(w.iter().any(|w| w.contains("curves") && w.contains("\"On\"")), "{w:?}");
    assert!(w.iter().any(|w| w.contains("color") && w.contains("\"Tinted\"")), "{w:?}");
}

/// The file keeps Mixer Brush options and Smoothing among the tool settings, so a preset without them
/// loses both: that is reported, never silent.
#[test]
fn options_lost_with_the_tool_settings_are_reported() {
    let brush = BrushSettings {
        mixer: MixerSettings { wet: 0.9, ..Default::default() },
        smoothing: Smoothing { amount: 0.4, ..Default::default() },
        ..Default::default()
    };
    let mut p = preset("Wet", brush);
    assert!(export(std::slice::from_ref(&p)).warnings.is_empty());
    p.captures.tool_settings = false;
    let w = export(&[p]).warnings;
    assert!(w.len() == 2 && w.iter().any(|w| w.contains("Mixer")) && w.iter().any(|w| w.contains("Smoothing")), "{w:?}");
}

/// A folder path deeper than the format's limit is cut, and the brush it was cut for is named.
#[test]
fn folders_past_the_depth_limit_are_reported() {
    let mut p = preset("Deep", BrushSettings::default());
    p.folder = (0..abr::MAX_FOLDER_DEPTH).map(|i| format!("f{i}")).collect();
    let w = export(&[p]).warnings;
    assert!(w.len() == 1 && w[0].contains("Folders") && w[0].contains("\"Deep\""), "{w:?}");
}

/// The import reduces a large texture; it still repeats over the same distance, and says so.
#[test]
fn a_texture_the_import_reduces_keeps_its_repeat() {
    let (edge, scale) = (super::super::MAX_PATTERN_EDGE * 2, 0.5);
    let texture = Texture { enabled: true, scale, pattern: Pattern::Tile(tile(edge, 2, 3)), ..Default::default() };
    let out = export(&[preset("Wide", BrushSettings { texture, ..Default::default() })]);
    let back = read_abr(&out.bytes, "g").unwrap();
    let t = &back.presets[0].brush.texture;
    let Pattern::Tile(small) = &t.pattern else { panic!("the texture is lost") };
    assert!(small.width < edge);
    assert_eq!(small.width as f32 * t.scale, edge as f32 * scale);
    assert!(back.warnings.iter().any(|w| w.contains("downsampled")), "{:?}", back.warnings);
}

/// Bitmaps past what a reader accepts are refused here, not written into a file that won't open.
#[test]
fn bitmaps_a_reader_would_refuse_are_refused() {
    let wide = BrushSettings { tip: TipShape::Sampled(tile(abr::MAX_EDGE + 1, 1, 0)).into(), ..Default::default() };
    let e = AbrWriter::default().add(&preset("Wide", wide), Vec::new()).unwrap_err();
    assert!(e.contains("\"Wide\"") && e.contains("too large"), "{e}");
    let mut nearly_full = AbrWriter { decoded: abr::MAX_TOTAL_BYTES - 1, ..Default::default() };
    assert!(nearly_full.add(&preset("Full", full()), Vec::new()).is_err());
}

/// A brush can bring two tips, so the tips reach a reader's limit before the brushes do. Tips the
/// file already has take no more room.
#[test]
fn more_tips_than_a_reader_keeps_are_refused() {
    let mut w = AbrWriter::default();
    w.add(&preset("First", full()), Vec::new()).unwrap();
    let sample = w.samples[0].clone();
    w.samples.resize(abr::MAX_BRUSHES, sample);
    w.add(&preset("Same tips", full()), Vec::new()).unwrap();
    let other = BrushSettings { tip: TipShape::Sampled(tile(2, 2, 9)).into(), ..Default::default() };
    let e = w.add(&preset("One more", other), Vec::new()).unwrap_err();
    assert!(e.contains("\"One more\"") && e.contains("brush tips"), "{e}");
}

/// A preset refused partway leaves nothing behind: its first tip is not kept, a tip it never stored
/// is not taken as stored, and its bytes don't count against the presets added after it.
#[test]
fn a_refused_preset_leaves_the_writer_as_it_was() {
    let (small, big) = (tile(4, 4, 1), tile(64, 64, 2));
    let tip = |t: &GrayTile| TipShape::Sampled(t.clone());
    let both = BrushSettings { tip: tip(&small).into(), dual_brush: DualBrush { enabled: true, tip: tip(&big), ..Default::default() }, ..Default::default() };
    // Room for the small tip, not for both.
    let mut w = AbrWriter { decoded: abr::MAX_TOTAL_BYTES - 100, ..Default::default() };
    assert!(w.add(&preset("Both", both), Vec::new()).is_err());
    assert!(w.add(&preset("Big", BrushSettings { tip: tip(&big).into(), ..Default::default() }), Vec::new()).is_err());
    w.add(&preset("Small", BrushSettings { tip: tip(&small).into(), ..Default::default() }), Vec::new()).unwrap();
    let out = w.finish().unwrap();
    let back = read_abr(&out.bytes, "g").unwrap();
    assert!(back.warnings.is_empty(), "{:?}", back.warnings);
    assert_eq!(back.presets.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Small"]);
}

/// A stored tip whose bitmap isn't loaded holds only a small preview, which must never be written as
/// the brush's tip.
#[test]
fn a_tip_that_is_not_loaded_is_refused() {
    let stored = photocraft_paint::StoredTile { key: "x".into(), width: 500, height: 500, preview: Arc::new(tile(8, 8, 0)), full: None };
    let b = BrushSettings { tip: TipShape::Stored(stored).into(), ..Default::default() };
    let e = AbrWriter::default().add(&preset("Big", b), Vec::new()).unwrap_err();
    assert!(e.contains("\"Big\"") && e.contains("loaded"), "{e}");
    let b = BrushSettings { tip: TipShape::Erodible(Default::default()).into(), ..Default::default() };
    let e = AbrWriter::default().add(&preset("Worn", b), Vec::new()).unwrap_err();
    assert!(e.contains("\"Worn\"") && e.contains("erodible"), "{e}");
}

/// A tip without a name comes back without one, not with a name the export made up.
#[test]
fn an_unnamed_tip_stays_unnamed() {
    let b = BrushSettings { tip: TipShape::Sampled(tile(4, 3, 2)).into(), ..Default::default() };
    let back = read_abr(&export(&[preset("Mine", b)]).bytes, "g").unwrap();
    assert_eq!((back.presets[0].name.as_str(), back.presets[0].brush.tip_name.as_deref()), ("Mine", None));
}

/// The flow of each dab of a stroke at `pressure`, once `preset` is picked over a tool at 100 % flow.
fn dab_flows(preset: &BrushPreset, pressure: f32) -> Vec<f32> {
    let points = [0.0, 400.0].map(|x| photocraft_paint::StrokePoint::new(x, 0.0, pressure));
    let mut g = photocraft_paint::dynamics::DabGenerator::new(&preset.picked_over(&BrushSettings::default()), 1.0);
    let (mut dabs, mut dual) = (Vec::new(), Vec::new());
    g.push(&points, &mut dabs, &mut dual);
    g.finish(&mut dabs, &mut dual);
    assert!(dabs.len() > 5, "{}: {} dabs", preset.name, dabs.len());
    dabs.iter().map(|d| d.alpha).collect()
}

/// Exports and imports `p`, and checks that every dab keeps its flow, from the first one on, and that
/// picking it sets the same tool settings.
fn assert_flow_survives(p: &BrushPreset) -> AbrExport {
    let out = export(std::slice::from_ref(p));
    let back = read_abr(&out.bytes, "g").unwrap();
    assert_eq!(back.presets[0].captures, p.captures, "{}", p.name);
    let tool = BrushSettings {
        mode: photocraft_color::BlendMode::Multiply,
        opacity: 0.5,
        flow: 0.7,
        pressure_size: true,
        pressure_opacity: true,
        ..Default::default()
    };
    let settings = |p: &BrushPreset| {
        let b = p.picked_over(&tool);
        (b.mode, b.opacity, b.flow, b.pressure_size, b.pressure_opacity)
    };
    if !p.captures.tool_settings {
        assert_eq!(settings(&back.presets[0]), settings(p), "{}", p.name);
    }
    for pressure in [1.0, 0.5, 0.0] {
        let (before, after) = (dab_flows(p, pressure), dab_flows(&back.presets[0], pressure));
        let first = (before[0], after[0]);
        assert!((first.0 - first.1).abs() < 1e-3, "{}: first dab {first:?} at pressure {pressure}", p.name);
        assert!(before.iter().zip(&after).all(|(a, b)| (a - b).abs() < 1e-3), "{}: a later dab at pressure {pressure}", p.name);
    }
    out
}

fn with_flow(name: &str, flow: Dynamic) -> BrushPreset {
    preset(name, BrushSettings { transfer: Transfer { enabled: true, flow, ..Default::default() }, ..Default::default() })
}

/// The faint built-ins get their strength from a response curve, which the file can't hold.
#[test]
fn faint_built_ins_keep_their_flow_through_a_file() {
    let presets = photocraft_paint::presets::builtin_shared();
    for name in ["Airbrush Soft", "Airbrush Pressure Flow", "Ink Wash Sponge"] {
        let p = photocraft_paint::presets::find(&presets, name).unwrap();
        assert!(dab_flows(p, 1.0)[0] < 1.0, "{name} is faint");
        let out = assert_flow_survives(p);
        // The curve went into the file as a Flow, so it is not reported lost.
        assert!(!out.warnings.iter().any(|w| w.contains("curves")), "{:?}", out.warnings);
    }
}

/// A Minimum under a straight pressure curve is kept, and a strength under half a percent still paints.
#[test]
fn a_faint_flow_keeps_its_minimum_and_never_rounds_to_nothing() {
    let pressure = |end| Dynamic { curve: ResponseCurve::new(&[[0.0, 0.0], [1.0, end]]), ..dynamic(Control::PenPressure, 0.0, 0.2) };
    assert_flow_survives(&with_flow("Minimum", pressure(0.5)));
    let flat = Dynamic { curve: ResponseCurve::new(&[[0.0, 0.0], [1.0, 0.0]]), ..dynamic(Control::Fade, 0.0, 0.002) };
    let back = read_abr(&export(&[with_flow("Faintest", flat)]).bytes, "g").unwrap();
    assert!(dab_flows(&back.presets[0], 1.0)[0] > 0.0);
}

/// A preset without tool settings never applies its stored Flow, so that must not weaken the strength
/// in the file.
#[test]
fn a_flow_the_preset_never_applies_is_left_out_of_its_strength() {
    let flat = Dynamic { curve: ResponseCurve::new(&[[0.0, 0.0], [1.0, 0.0]]), ..dynamic(Control::Fade, 0.0, 0.1) };
    let pressure = Dynamic { curve: ResponseCurve::new(&[[0.0, 0.0], [1.0, 0.5]]), ..dynamic(Control::PenPressure, 0.25, 0.2) };
    for flow in [flat, pressure] {
        let mut p = with_flow("Saved", flow);
        p.brush.flow = 0.5;
        p.captures.tool_settings = false;
        assert_flow_survives(&p);
    }
}

/// Any other curve changes neither the Flow nor what the preset captures.
#[test]
fn other_flow_curves_leave_the_flow_alone() {
    let bent = ResponseCurve::new(&[[0.0, 0.0], [0.5, 0.1], [1.0, 0.5]]);
    let faint = ResponseCurve::new(&[[0.0, 0.0], [1.0, 0.5]]);
    for (control, curve) in [(Control::PenPressure, bent), (Control::PenTilt, faint)] {
        let mut p = with_flow("Other", Dynamic { curve, ..dynamic(control, 0.0, 0.0) });
        p.captures.tool_settings = false;
        let back = read_abr(&export(std::slice::from_ref(&p)).bytes, "g").unwrap();
        let b = &back.presets[0];
        assert_eq!((b.brush.flow, b.brush.transfer.flow.control, &b.captures), (p.brush.flow, control, &p.captures));
    }
}

/// A faint curve folded into Flow changes what a preset with tool settings sets when picked, and gives
/// one without them `toolOptions` that other readers take as tool settings: both are reported.
#[test]
fn what_a_faint_flow_changes_for_a_reader_is_reported() {
    let curve = ResponseCurve::new(&[[0.0, 0.0], [1.0, 0.4]]);
    let mut p = with_flow("Faint", Dynamic { curve, ..Dynamic::controlled(Control::PenPressure) });
    p.brush.flow = 0.5;
    let w = export(std::slice::from_ref(&p)).warnings;
    assert!(w.len() == 1 && w[0].contains("captured Flow") && w[0].contains("\"Faint\""), "{w:?}");
    p.captures.tool_settings = false;
    let w = export(&[p]).warnings;
    assert!(w.len() == 1 && w[0].contains("tool's settings") && w[0].contains("\"Faint\""), "{w:?}");
}

/// The file's one Flow is also the Mixer Brush's, whose dabs ignore the dynamic: that loss is reported.
#[test]
fn a_mixer_flow_lost_to_a_faint_flow_is_reported() {
    let mut p = with_flow("Mixed", Dynamic { curve: ResponseCurve::new(&[[0.0, 0.0], [1.0, 0.5]]), ..Dynamic::controlled(Control::PenPressure) });
    p.brush.mixer.wet = 0.9;
    let w = export(&[p]).warnings;
    assert!(w.iter().any(|w| w.contains("Mixer")), "{w:?}");
}
