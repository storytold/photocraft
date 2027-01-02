//! Built-in brush presets (our own designs; sampled tips and textures are generated procedurally).
//!
//! Grouped like the reference application's default Brushes panel folders: General Brushes, Dry
//! Media Brushes, Wet Media Brushes and Special Effects Brushes. Every preset is plain
//! [`BrushSettings`] data, so it serialises, journals and can be edited like any user preset.

use crate::brush::{
    BrushPreset, BrushSettings, ColorDynamics, Control, DualBrush, Dynamic, MaskMode, Pattern, PatternStyle, PresetCaptures, Scattering, ShapeDynamics,
    Smoothing, Texture, TipShape, Transfer,
};
use crate::curve::ResponseCurve;
use crate::erodible_tip::{ErodibleShape, ErodibleTip};
use crate::procedural::{
    bristle_tip, chalk_tip, charcoal_tip, grass_tip, leaf_tip, ragged_disc_tip, rake_tip, salt_tip, spatter_tip, sponge_tip, star_tip, wet_blot_tip,
};
use crate::tile::GrayTile;

/// Preset groups, in panel order (#17654).
pub const GROUPS: [&str; 4] = ["General Brushes", "Dry Media Brushes", "Wet Media Brushes", "Special Effects Brushes"];

/// The built-in groups' names before #17654 and the names they have now.
const RENAMED_GROUPS: [(&str, &str); 4] =
    [("General", "General Brushes"), ("Dry Media", "Dry Media Brushes"), ("Wet Media", "Wet Media Brushes"), ("Special Effects", "Special Effects Brushes")];

/// The group a saved preset or panel state named `group` belongs to now: a built-in group's old
/// name maps to its new one, so presets and open folders saved before #17654 stay in the renamed
/// group instead of a second group beside it. Any other name is returned as is.
pub fn current_group(group: &str) -> &str {
    RENAMED_GROUPS.iter().find(|(old, _)| *old == group).map_or(group, |(_, new)| new)
}

fn preset(group: &str, name: &str, mut brush: BrushSettings) -> BrushPreset {
    if matches!(*brush.tip, TipShape::Sampled(_) | TipShape::Stored(_)) && brush.tip_name.is_none() {
        brush.tip_name = Some(name.to_string());
    }
    BrushPreset {
        name: name.to_string(),
        brush,
        builtin: true,
        group: group.to_string(),
        folder: Vec::new(),
        captures: PresetCaptures { tool_settings: false, ..Default::default() },
    }
}

fn pressure() -> Dynamic {
    Dynamic::controlled(Control::PenPressure)
}

fn pressure_min(minimum: f32) -> Dynamic {
    Dynamic { minimum, ..pressure() }
}

fn size_dyn(size: Dynamic) -> ShapeDynamics {
    ShapeDynamics { enabled: true, size, ..Default::default() }
}

fn transfer(opacity: Dynamic, flow: Dynamic) -> Transfer {
    Transfer { enabled: true, opacity, flow, ..Default::default() }
}

/// Every dab at `amount` of the tool's flow, for a preset that paints faintly: picking a built-in
/// keeps the tool's own Flow, so the preset's strength is in its Transfer section instead (#27094).
/// A Fade whose response stays at zero holds the Minimum from the first dab on.
fn faint_flow(amount: f32) -> Dynamic {
    Dynamic { fade_steps: 1, minimum: amount, curve: ResponseCurve::new(&[[0.0, 0.0], [1.0, 0.0]]), ..Dynamic::controlled(Control::Fade) }
}

/// Pen pressure sets the flow, up to `amount` of the tool's at full pressure (see [`faint_flow`]).
fn faint_pressure_flow(amount: f32) -> Dynamic {
    Dynamic { curve: ResponseCurve::new(&[[0.0, 0.0], [1.0, amount]]), ..pressure() }
}

fn paper(seed: u32, depth: f32) -> Texture {
    Texture { enabled: true, pattern: Pattern::Procedural { style: PatternStyle::Paper, size: 128, seed }, depth, ..Default::default() }
}

/// The dried-wash texture every watercolour preset paints through, at full depth over the whole
/// stroke: blooms, pools, paper tooth and granulation at `scale`, and `brightness` below zero
/// for a lighter wash. One big tile, one seed, so every stroke dries on the same sheet of paper.
fn wash_texture(scale: f32, brightness: f32) -> Texture {
    Texture {
        enabled: true,
        pattern: Pattern::Procedural { style: PatternStyle::Wash, size: 512, seed: 9 },
        scale,
        brightness,
        depth: 1.0,
        ..Default::default()
    }
}

/// A watercolour stroke: dense dabs of a wet blot whose outer band dries into a pigment line
/// under Wet Edges, pen pressure setting the pigment density, through the wash texture. The
/// tool's opacity and flow are not part of the look (a built-in preset keeps the tool's).
fn watercolor(size: f32, blot: &GrayTile, disc: &GrayTile, spacing: f32, texture: Texture, base: &BrushSettings) -> BrushSettings {
    BrushSettings {
        size,
        tip: TipShape::Sampled(blot.clone()).into(),
        spacing,
        wet_edges: true,
        shape_dynamics: ShapeDynamics { enabled: true, angle: Dynamic::jitter(1.0), size: Dynamic::jitter(0.06), ..Default::default() },
        // A little scatter and size jitter make the silhouette finely irregular; the dried line
        // follows it.
        scattering: Scattering { enabled: true, scatter: Dynamic::jitter(0.05), both_axes: true, ..Default::default() },
        transfer: transfer(pressure_min(0.35), Dynamic::default()),
        texture,
        // A ragged disc with slow lobes, scattered a little, bites into the silhouette too.
        dual_brush: DualBrush {
            enabled: true,
            tip: TipShape::Sampled(disc.clone()),
            size,
            // Sparser than the main tip: dense dual dabs cost several times the paint time.
            spacing: 0.2,
            scatter: 0.08,
            both_axes: true,
            flip: true,
            mode: MaskMode::Multiply,
            ..Default::default()
        },
        ..base.clone()
    }
}

fn general(base: &BrushSettings) -> Vec<BrushPreset> {
    let g = |n: &str, b: BrushSettings| preset("General Brushes", n, b);
    let round = |name: &str, brush: BrushSettings| {
        let mut preset = g(name, brush);
        preset.captures.size = false;
        preset
    };
    // Dense dabs keep large hard-round outlines and pressure-opacity tapers continuous (#8842).
    let hard_round = BrushSettings { spacing: 0.05, ..base.clone() };
    // Soft/Hard pairs first (#17654): plain, Pressure Size, Pressure Opacity, Pressure Opacity and Flow.
    vec![
        round("Soft Round", BrushSettings { size: 45.0, hardness: 0.0, ..base.clone() }),
        round("Hard Round", BrushSettings { size: 30.0, hardness: 1.0, ..hard_round.clone() }),
        round("Soft Round Pressure Size", BrushSettings { size: 45.0, hardness: 0.0, shape_dynamics: size_dyn(pressure()), ..base.clone() }),
        round("Hard Round Pressure Size", BrushSettings { size: 30.0, hardness: 1.0, shape_dynamics: size_dyn(pressure()), ..hard_round.clone() }),
        round("Soft Round Pressure Opacity", BrushSettings { size: 45.0, hardness: 0.0, transfer: transfer(pressure(), Dynamic::default()), ..base.clone() }),
        round(
            "Hard Round Pressure Opacity",
            BrushSettings { size: 30.0, hardness: 1.0, transfer: transfer(pressure(), Dynamic::default()), ..hard_round.clone() },
        ),
        round(
            "Soft Round Pressure Opacity and Flow",
            BrushSettings { size: 45.0, hardness: 0.0, transfer: transfer(pressure(), pressure_min(0.2)), ..base.clone() },
        ),
        round(
            "Hard Round Pressure Opacity and Flow",
            BrushSettings { size: 30.0, hardness: 0.9, transfer: transfer(pressure(), pressure_min(0.2)), ..hard_round.clone() },
        ),
        // Our other General presets stay in this group after the measured pairs.
        round("Hard Round Fine", BrushSettings { size: 5.0, hardness: 1.0, ..hard_round.clone() }),
        round("Soft Round Large", BrushSettings { size: 300.0, hardness: 0.0, spacing: 0.15, ..base.clone() }),
        g(
            "Airbrush Soft",
            BrushSettings {
                size: 80.0,
                hardness: 0.0,
                spacing: 0.1,
                build_up: true,
                build_up_rate: 25.0,
                transfer: transfer(Dynamic::default(), faint_flow(0.1)),
                ..base.clone()
            },
        ),
        g(
            "Airbrush Pressure Flow",
            BrushSettings {
                size: 120.0,
                hardness: 0.0,
                spacing: 0.1,
                build_up: true,
                build_up_rate: 30.0,
                transfer: transfer(Dynamic::default(), faint_pressure_flow(0.15)),
                ..base.clone()
            },
        ),
        g("Calligraphy Flat", BrushSettings { size: 28.0, hardness: 1.0, roundness: 0.2, angle: 45.0, spacing: 0.05, ..base.clone() }),
    ]
}

fn dry_media(base: &BrushSettings) -> Vec<BrushPreset> {
    let g = |n: &str, b: BrushSettings| preset("Dry Media Brushes", n, b);
    vec![
        g("Hard Pencil", BrushSettings { size: 3.0, hardness: 1.0, aliased: true, spacing: 0.1, ..base.clone() }),
        g(
            "Soft Pencil",
            BrushSettings {
                size: 6.0,
                hardness: 0.6,
                spacing: 0.08,
                shape_dynamics: size_dyn(pressure_min(0.4)),
                transfer: transfer(pressure_min(0.15), Dynamic::default()),
                texture: Texture { scale: 0.5, ..paper(21, 0.8) },
                ..base.clone()
            },
        ),
        // A stick that starts as a fine point and wears broad, on paper.
        g(
            "Wearing Pencil",
            BrushSettings {
                size: 30.0,
                tip: TipShape::Erodible(ErodibleTip { shape: ErodibleShape::Point, softness: 0.4, ..Default::default() }).into(),
                spacing: 0.02,
                texture: Texture { scale: 0.5, ..paper(23, 0.6) },
                ..base.clone()
            },
        ),
        g(
            "Chalk",
            BrushSettings {
                size: 40.0,
                tip: TipShape::Sampled(chalk_tip(64, 7)).into(),
                spacing: 0.2,
                shape_dynamics: ShapeDynamics {
                    enabled: true,
                    angle: Dynamic::jitter(1.0),
                    size: Dynamic { jitter: 0.15, ..Default::default() },
                    ..Default::default()
                },
                texture: paper(3, 0.6),
                ..base.clone()
            },
        ),
        g(
            "Charcoal",
            BrushSettings {
                size: 45.0,
                tip: TipShape::Sampled(charcoal_tip(64, 4)).into(),
                spacing: 0.12,
                shape_dynamics: ShapeDynamics { enabled: true, size: pressure_min(0.5), angle: Dynamic::controlled(Control::Direction), ..Default::default() },
                transfer: transfer(pressure_min(0.3), Dynamic::default()),
                // Subtract takes paint away where the pattern is light (#3340); inverting keeps
                // these presets as they were designed, with the dark parts taking it away.
                texture: Texture { mode: MaskMode::Subtract, invert: true, ..paper(5, 0.7) },
                ..base.clone()
            },
        ),
        g(
            "Pastel",
            BrushSettings {
                size: 50.0,
                tip: TipShape::Sampled(chalk_tip(64, 31)).into(),
                spacing: 0.15,
                shape_dynamics: ShapeDynamics {
                    enabled: true,
                    angle: Dynamic::jitter(1.0),
                    roundness: Dynamic { jitter: 0.3, minimum: 0.5, ..Default::default() },
                    ..Default::default()
                },
                scattering: Scattering { enabled: true, scatter: Dynamic::jitter(0.25), ..Default::default() },
                texture: Texture {
                    enabled: true,
                    pattern: Pattern::Procedural { style: PatternStyle::Canvas, size: 64, seed: 2 },
                    depth: 0.55,
                    mode: MaskMode::Subtract,
                    invert: true,
                    ..Default::default()
                },
                ..base.clone()
            },
        ),
        g(
            "Wax Crayon",
            BrushSettings {
                size: 22.0,
                hardness: 0.85,
                roundness: 0.7,
                spacing: 0.08,
                shape_dynamics: ShapeDynamics { enabled: true, angle: Dynamic::controlled(Control::Direction), ..Default::default() },
                texture: Texture { each_tip: true, mode: MaskMode::HardMix, depth_jitter: Dynamic::jitter(0.3), ..paper(17, 0.9) },
                ..base.clone()
            },
        ),
        g(
            "Dry Bristle",
            BrushSettings {
                size: 50.0,
                tip: TipShape::Sampled(bristle_tip(64, 5)).into(),
                spacing: 0.04,
                shape_dynamics: ShapeDynamics { enabled: true, angle: Dynamic::controlled(Control::Direction), ..Default::default() },
                transfer: Transfer {
                    enabled: true,
                    flow: Dynamic { control: Control::Fade, fade_steps: 400, minimum: 0.1, ..Default::default() },
                    ..Default::default()
                },
                ..base.clone()
            },
        ),
        g(
            "Rake",
            BrushSettings {
                size: 60.0,
                tip: TipShape::Sampled(rake_tip(64, 3, 7)).into(),
                spacing: 0.03,
                shape_dynamics: ShapeDynamics { enabled: true, angle: Dynamic::controlled(Control::Direction), ..Default::default() },
                transfer: transfer(pressure_min(0.25), Dynamic::default()),
                ..base.clone()
            },
        ),
    ]
}

fn wet_media(base: &BrushSettings) -> Vec<BrushPreset> {
    let g = |n: &str, b: BrushSettings| preset("Wet Media Brushes", n, b);
    // The watercolour presets share their tips' samples.
    let (blot, thin_rim_blot, disc) = (wet_blot_tip(256, 3, 0.15), wet_blot_tip(256, 3, 0.08), ragged_disc_tip(256, 7));
    vec![
        // Watercolour, like a scanned stroke: a crisp, finely irregular silhouette with a thin
        // darker line dried along it, blooms and pools inside, paper tooth and granulation, and
        // pigment denser where the pen pressed. Wet Edges caps the stroke at half colour, so
        // overlaps build up.
        g("Watercolor Wet Edges", watercolor(60.0, &blot, &disc, 0.1, wash_texture(0.5, 0.0), base)),
        // A wide, lighter wash with bigger blooms.
        g("Watercolor Wash", watercolor(160.0, &thin_rim_blot, &disc, 0.1, wash_texture(1.0, -0.3), base)),
        // A fine line that swells and thins with pen pressure, for detail over a wash.
        g(
            "Watercolor Detail",
            BrushSettings {
                shape_dynamics: ShapeDynamics { enabled: true, size: pressure_min(0.08), angle: Dynamic::jitter(1.0), ..Default::default() },
                transfer: transfer(pressure_min(0.5), Dynamic::default()),
                dual_brush: DualBrush::default(),
                ..watercolor(20.0, &blot, &disc, 0.03, wash_texture(0.3, 0.0), base)
            },
        ),
        // Salt sprinkled over a wash: a sparse crystal tip, scattered wide with jittered strength.
        g(
            "Watercolor Salt",
            BrushSettings {
                size: 60.0,
                tip: TipShape::Sampled(salt_tip(64, 77, 28)).into(),
                spacing: 0.3,
                shape_dynamics: ShapeDynamics {
                    enabled: true,
                    angle: Dynamic::jitter(1.0),
                    size: Dynamic { jitter: 0.4, minimum: 0.4, ..Default::default() },
                    flip_x_jitter: true,
                    ..Default::default()
                },
                scattering: Scattering { enabled: true, scatter: Dynamic::jitter(1.6), both_axes: true, ..Default::default() },
                transfer: transfer(Dynamic::jitter(0.45), Dynamic::jitter(0.47)),
                ..base.clone()
            },
        ),
        g(
            "Ink Pen",
            BrushSettings {
                size: 8.0,
                hardness: 1.0,
                spacing: 0.05,
                shape_dynamics: size_dyn(pressure_min(0.15)),
                smoothing: Smoothing { amount: 0.35, ..Default::default() },
                ..base.clone()
            },
        ),
        g(
            "Oil Bristle",
            BrushSettings {
                size: 70.0,
                tip: TipShape::Sampled(bristle_tip(64, 41)).into(),
                spacing: 0.03,
                shape_dynamics: ShapeDynamics { enabled: true, angle: Dynamic::controlled(Control::Direction), size: pressure_min(0.6), ..Default::default() },
                color_dynamics: ColorDynamics { enabled: true, per_tip: false, fg_bg: Dynamic::jitter(0.15), brightness_jitter: 0.05, ..Default::default() },
                texture: Texture {
                    enabled: true,
                    pattern: Pattern::Procedural { style: PatternStyle::Canvas, size: 64, seed: 4 },
                    depth: 0.3,
                    ..Default::default()
                },
                ..base.clone()
            },
        ),
        g(
            "Gouache Flat",
            BrushSettings {
                size: 40.0,
                hardness: 0.9,
                roundness: 0.35,
                spacing: 0.05,
                shape_dynamics: ShapeDynamics { enabled: true, angle: Dynamic::controlled(Control::Direction), ..Default::default() },
                transfer: transfer(Dynamic::default(), Dynamic { control: Control::Fade, fade_steps: 600, minimum: 0.35, ..Default::default() }),
                ..base.clone()
            },
        ),
        g(
            "Ink Wash Sponge",
            BrushSettings {
                size: 70.0,
                tip: TipShape::Sampled(sponge_tip(96, 8)).into(),
                spacing: 0.3,
                wet_edges: true,
                transfer: transfer(Dynamic::default(), faint_flow(0.6)),
                shape_dynamics: ShapeDynamics { enabled: true, angle: Dynamic::jitter(1.0), size: Dynamic::jitter(0.2), ..Default::default() },
                ..base.clone()
            },
        ),
    ]
}

fn special_effects(base: &BrushSettings) -> Vec<BrushPreset> {
    let g = |n: &str, b: BrushSettings| preset("Special Effects Brushes", n, b);
    vec![
        g(
            "Spatter",
            BrushSettings {
                size: 60.0,
                tip: TipShape::Sampled(spatter_tip(64, 11, 14)).into(),
                spacing: 0.6,
                shape_dynamics: ShapeDynamics {
                    enabled: true,
                    size: Dynamic { jitter: 0.6, minimum: 0.2, ..Default::default() },
                    angle: Dynamic::jitter(1.0),
                    flip_x_jitter: true,
                    flip_y_jitter: true,
                    ..Default::default()
                },
                scattering: Scattering { enabled: true, scatter: Dynamic::jitter(1.5), both_axes: true, count: 2, count_jitter: Dynamic::jitter(0.5) },
                ..base.clone()
            },
        ),
        g(
            "Stipple",
            BrushSettings {
                size: 40.0,
                tip: TipShape::Sampled(spatter_tip(64, 77, 40)).into(),
                spacing: 0.5,
                shape_dynamics: ShapeDynamics { enabled: true, angle: Dynamic::jitter(1.0), flip_x_jitter: true, ..Default::default() },
                scattering: Scattering { enabled: true, scatter: Dynamic::jitter(0.6), both_axes: true, ..Default::default() },
                transfer: transfer(pressure(), Dynamic::default()),
                ..base.clone()
            },
        ),
        g(
            "Confetti",
            BrushSettings {
                size: 24.0,
                hardness: 1.0,
                roundness: 0.5,
                spacing: 1.2,
                shape_dynamics: ShapeDynamics { enabled: true, angle: Dynamic::jitter(1.0), size: Dynamic::jitter(0.5), ..Default::default() },
                scattering: Scattering { enabled: true, scatter: Dynamic::jitter(3.0), both_axes: true, count: 3, ..Default::default() },
                color_dynamics: ColorDynamics { enabled: true, per_tip: true, hue_jitter: 1.0, saturation_jitter: 0.2, purity: 0.5, ..Default::default() },
                ..base.clone()
            },
        ),
        g(
            "Foliage",
            BrushSettings {
                size: 50.0,
                tip: TipShape::Sampled(leaf_tip(64)).into(),
                spacing: 0.35,
                shape_dynamics: ShapeDynamics {
                    enabled: true,
                    size: Dynamic { jitter: 0.5, minimum: 0.3, ..Default::default() },
                    angle: Dynamic::jitter(1.0),
                    roundness: Dynamic { jitter: 0.4, minimum: 0.4, ..Default::default() },
                    flip_y_jitter: true,
                    ..Default::default()
                },
                scattering: Scattering { enabled: true, scatter: Dynamic::jitter(1.2), both_axes: true, count: 2, count_jitter: Dynamic::jitter(0.5) },
                color_dynamics: ColorDynamics {
                    enabled: true,
                    per_tip: true,
                    fg_bg: Dynamic::jitter(0.6),
                    hue_jitter: 0.04,
                    brightness_jitter: 0.12,
                    ..Default::default()
                },
                ..base.clone()
            },
        ),
        g(
            "Grass",
            BrushSettings {
                size: 70.0,
                tip: TipShape::Sampled(grass_tip(96, 6, 11)).into(),
                spacing: 0.25,
                shape_dynamics: ShapeDynamics {
                    enabled: true,
                    size: Dynamic { jitter: 0.4, minimum: 0.4, ..pressure() },
                    angle: Dynamic::jitter(0.06),
                    flip_x_jitter: true,
                    ..Default::default()
                },
                scattering: Scattering { enabled: true, scatter: Dynamic::jitter(0.3), ..Default::default() },
                color_dynamics: ColorDynamics { enabled: true, per_tip: true, fg_bg: Dynamic::jitter(0.7), hue_jitter: 0.03, ..Default::default() },
                ..base.clone()
            },
        ),
        g(
            "Sparkle",
            BrushSettings {
                size: 40.0,
                tip: TipShape::Sampled(star_tip(64)).into(),
                spacing: 1.5,
                shape_dynamics: ShapeDynamics { enabled: true, size: Dynamic { jitter: 0.8, minimum: 0.15, ..Default::default() }, ..Default::default() },
                scattering: Scattering { enabled: true, scatter: Dynamic::jitter(2.5), both_axes: true, ..Default::default() },
                transfer: transfer(Dynamic::jitter(0.5), Dynamic::default()),
                ..base.clone()
            },
        ),
        g(
            "Sponge Texture",
            BrushSettings {
                size: 60.0,
                tip: TipShape::Sampled(sponge_tip(64, 19)).into(),
                spacing: 0.45,
                shape_dynamics: ShapeDynamics { enabled: true, angle: Dynamic::jitter(1.0), ..Default::default() },
                transfer: transfer(Dynamic::jitter(0.3), Dynamic::default()),
                ..base.clone()
            },
        ),
        g(
            "Canvas Texture",
            BrushSettings {
                size: 50.0,
                hardness: 0.8,
                texture: Texture {
                    enabled: true,
                    pattern: Pattern::Procedural { style: PatternStyle::Canvas, size: 64, seed: 1 },
                    mode: MaskMode::Subtract,
                    invert: true,
                    depth: 0.7,
                    ..Default::default()
                },
                ..base.clone()
            },
        ),
        g(
            "Halftone Dots",
            BrushSettings {
                size: 80.0,
                hardness: 0.5,
                texture: Texture {
                    enabled: true,
                    pattern: Pattern::Procedural { style: PatternStyle::Dots, size: 64, seed: 1 },
                    mode: MaskMode::HardMix,
                    depth: 1.0,
                    ..Default::default()
                },
                ..base.clone()
            },
        ),
        g(
            "Dual Grain",
            BrushSettings {
                size: 50.0,
                hardness: 0.6,
                noise: true,
                dual_brush: DualBrush {
                    enabled: true,
                    tip: TipShape::Sampled(spatter_tip(48, 23, 20)),
                    size: 30.0,
                    spacing: 0.3,
                    scatter: 1.0,
                    both_axes: true,
                    count: 2,
                    flip: true,
                    ..Default::default()
                },
                ..base.clone()
            },
        ),
    ]
}

#[cfg(test)]
static BUILTIN_INITIALIZATIONS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn build_builtin() -> Vec<BrushPreset> {
    let base = BrushSettings { pressure_size: false, spacing: 0.25, ..Default::default() };
    let mut v = general(&base);
    v.extend(dry_media(&base));
    v.extend(wet_media(&base));
    v.extend(special_effects(&base));
    v
}

/// An owned copy of the built-in preset set, in display order (grouped by [`GROUPS`]).
pub fn builtin() -> Vec<BrushPreset> {
    builtin_shared().as_ref().clone()
}

/// The built-in set shared by new sessions until one is edited.
pub fn builtin_shared() -> std::sync::Arc<Vec<BrushPreset>> {
    static BUILTIN: std::sync::OnceLock<std::sync::Arc<Vec<BrushPreset>>> = std::sync::OnceLock::new();
    BUILTIN
        .get_or_init(|| {
            #[cfg(test)]
            BUILTIN_INITIALIZATIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            std::sync::Arc::new(build_builtin())
        })
        .clone()
}

/// Find a preset by name (case-insensitive).
pub fn find<'a>(presets: &'a [BrushPreset], name: &str) -> Option<&'a BrushPreset> {
    presets.iter().find(|p| p.name.eq_ignore_ascii_case(name))
}

#[cfg(test)]
#[path = "round_presets_keep_size_tests.rs"]
mod round_presets_keep_size_tests;

#[cfg(test)]
#[path = "presets_default_groups_tests.rs"]
mod presets_default_groups_tests;

#[cfg(test)]
#[path = "presets_low_flow_look_tests.rs"]
mod presets_low_flow_look_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_initialize_once_across_owned_and_shared_calls() {
        let first = builtin_shared();
        let owned = builtin();
        let second = builtin_shared();
        assert!(std::sync::Arc::ptr_eq(&first, &second));
        assert_eq!(*first, owned);
        assert_eq!(BUILTIN_INITIALIZATIONS.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    #[test]
    fn builtins_are_grouped_and_unique() {
        let v = builtin();
        assert!((30..=40).contains(&v.len()), "{}", v.len());
        let mut names: Vec<&str> = v.iter().map(|p| p.name.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), v.len(), "duplicate preset names");
        for g in GROUPS {
            assert!(v.iter().filter(|p| p.group == g).count() >= 6, "{g}");
        }
        assert!(v.iter().all(|p| p.builtin && GROUPS.contains(&p.group.as_str())));
        // Groups are contiguous, in panel order.
        let order: Vec<usize> = v.iter().filter_map(|p| GROUPS.iter().position(|g| *g == p.group)).collect();
        assert!(order.windows(2).all(|w| w[0] <= w[1]));
        // Pressure variants respond to pressure.
        let ps = find(&v, "Hard Round Pressure Size").map(|p| p.brush.shape_dynamics.size.control);
        assert_eq!(ps, Some(Control::PenPressure));
    }

    /// Watercolour presets paint below full colour, so a second stroke over the first builds up,
    /// and they do so as picked: a built-in preset keeps the tool's mode, opacity and flow, so
    /// the look must not depend on its own.
    #[test]
    fn watercolor_strokes_build_up_on_overlap() {
        use crate::StrokePoint;
        use crate::render::render_stroke;
        use photocraft_color::PixelFormat;
        use photocraft_raster::Surface;
        let v = builtin();
        let tool = BrushSettings::default();
        // The mean alpha over a patch of one stroke, so the paper grain does not decide.
        let mean = |s: &Surface| (190..210).flat_map(|x| (140..160).map(move |y| (x, y))).map(|(x, y)| s.rgba(x, y)[3]).sum::<f32>() / 400.0;
        let line = [StrokePoint::new(20.0, 150.0, 1.0), StrokePoint::new(380.0, 150.0, 1.0)];
        let paint = |b: &BrushSettings| {
            let mut s = Surface::new(PixelFormat::RGBA32F);
            render_stroke(&mut s, b, &line, None, false, 1.0);
            let once = mean(&s);
            render_stroke(&mut s, b, &line, None, false, 1.0);
            (once, mean(&s))
        };
        let mut singles = Vec::new();
        for name in ["Watercolor Wet Edges", "Watercolor Wash", "Watercolor Detail"] {
            let p = find(&v, name).unwrap_or_else(|| panic!("{name}"));
            let (once, twice) = paint(&p.picked_over(&tool));
            assert!(once > 0.05 && once < 0.95, "{name}: one stroke {once}");
            assert!(twice > once, "{name}: overlap {twice} vs {once}");
            let (own, _) = paint(&p.brush);
            assert!((own - once).abs() < 0.02, "{name}: picked over the tool {once} vs its own settings {own}");
            singles.push(once);
        }
        assert!(singles[1] < singles[0], "the wash is the lighter one: {singles:?}");
    }
}
