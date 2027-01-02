//! The second batch of `filter.*` commands: Pixelate, Stylize, Distort (Displace, Shear,
//! ZigZag), Render (Fibers, Lens Flare, Lighting Effects, Relight), Reduce Noise, Smart/Lens/Shape Blur,
//! Blur Gallery, Other (Custom, HSB/HSL) and Video.
//!
//! They run through [`crate::filters::run_filter`] (selection, smart objects, history and
//! `filter.lastFilter` work the same as for every other filter). This module adds what some of
//! them need from the session: the foreground/background colours, a displacement map from
//! another document or a file, and a layer mask as Lens Blur depth.

use std::sync::Arc;

use photocraft_algo::{
    self as algo, BlurPath, BlurQuality, BlurShape, DepthSource, DiffuseMode, Distribution, ExtrudeType, FieldPin, FilterParams, HsbModel, IrisPin, LensType,
    Light, LightKind, MezzotintType, SmartBlurMode, SpinPin, TextureChannel, TileFill, UndefinedAreas, WindMethod, ZigZagStyle,
};
use photocraft_color::{BlendMode, ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Knockout, Layer, LayerContent};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

fn f(p: &Value, k: &str, d: f32) -> f32 {
    p.get(k).and_then(Value::as_f64).map_or(d, |v| v as f32)
}
fn i(p: &Value, k: &str, d: i64) -> i64 {
    p.get(k).and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f.round() as i64))).unwrap_or(d)
}
fn b(p: &Value, k: &str, d: bool) -> bool {
    p.get(k).and_then(Value::as_bool).unwrap_or(d)
}
fn s<'a>(p: &'a Value, k: &str, d: &'a str) -> &'a str {
    p.get(k).and_then(Value::as_str).unwrap_or(d)
}
fn seed(p: &Value) -> u32 {
    i(p, "seed", 0) as u32
}
/// The filters outside the gallery that draw a new pattern on every run with no `seed`, or seed 0, as in
/// the reference application: Clouds and Difference Clouds (#11338), Crystallize (#27685), Mezzotint
/// (#30872). The gallery's are in [`crate::gallery_cmds::seeded_params`]. Other seeded filters keep seed 0
/// as a seed.
fn draws_new_pattern(id: &str) -> bool {
    matches!(id, "filter.render.clouds" | "filter.render.differenceClouds" | "filter.pixelate.crystallize" | "filter.pixelate.mezzotint")
}

/// Draws the seed for a run on every ink of a Multichannel document, so that the inks share its pattern as the
/// channels of an RGB document do (#30882).
pub(crate) fn share_pattern(id: &str, p: &mut Value) {
    if !draws_new_pattern(id) || seed(p) != 0 {
        return;
    }
    if !p.is_object() {
        *p = json!({});
    }
    let shared = drawn_seed(p).unwrap_or_else(fresh_seed);
    if let Value::Object(m) = p {
        m.insert(DRAWN_SEED.into(), json!(shared));
    }
}

/// The seed a dialog drew for its preview, passed beside a `seed` of 0 so that OK applies what the
/// preview showed (#27685). It is for one run: the journal and a recorded step leave it out.
pub const DRAWN_SEED: &str = "_drawnSeed";

/// The [`DRAWN_SEED`] in `p`; `None` for one that cannot be a drawn seed.
fn drawn_seed(p: &Value) -> Option<u32> {
    p.get(DRAWN_SEED).and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok()).filter(|v| *v != 0)
}

/// Puts the seed of this run into the params of a filter that draws a new pattern on every run: the
/// one its dialog drew, else a fresh one. The menu item, Last Filter and a played action step all
/// run with seed 0 (the journal keeps the step as it was called, so a recorded step stays random and
/// is saved without a seed), while a smart filter keeps the drawn seed in its params and re-renders
/// the same pattern. An explicit seed is kept, so it stays reproducible. Every gallery effect that
/// draws a pattern has a seed of its own (#28820, #28862).
pub(crate) fn resolve_render_seed(id: &str, p: &mut Value) {
    if draws_new_pattern(id) {
        draw_seed(p);
    }
    crate::gallery_cmds::seeded_params(id, p).into_iter().for_each(draw_seed);
}

fn draw_seed(p: &mut Value) {
    let seed = pattern_seed(p).unwrap_or_else(fresh_seed);
    if let Value::Object(m) = p {
        m.remove(DRAWN_SEED);
        m.insert("seed".into(), json!(seed));
    }
}

/// The seed `p` names for a random pattern: its own, else the one its dialog drew. `None` when it names neither.
pub(crate) fn pattern_seed(p: &Value) -> Option<u32> {
    let drawn = || p.get(DRAWN_SEED).and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok());
    Some(seed(p)).filter(|v| *v != 0).or_else(drawn).filter(|v| *v != 0)
}

/// The `run_params` hook: the journal (Last Filter, recorded actions) keeps the step without the seed
/// its dialog drew, so a repeat draws a new pattern (#27685).
pub(crate) fn journal_drawn_seed(_: &Session, id: &str, p: &mut Value) {
    let forget = |p: &mut Value| p.as_object_mut().map(|m| m.remove(DRAWN_SEED));
    if draws_new_pattern(id) {
        forget(p);
    }
    for effect in crate::gallery_cmds::seeded_params(id, p) {
        forget(effect);
    }
}

/// A new nonzero seed on each call, on native and on the web: the process's random hash keys,
/// the wall clock and a call counter (so two calls in the same instant still differ).
pub fn fresh_seed() -> u32 {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static DRAWS: AtomicU64 = AtomicU64::new(0);
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(DRAWS.fetch_add(1, Ordering::Relaxed));
    let now = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
    h.write_u64(now);
    let v = h.finish();
    ((v >> 32) as u32 ^ v as u32).max(1)
}
/// Straight RGBA colour from `[r, g, b(, a)]` (0–1) or `#rrggbb`.
fn colour(p: &Value, k: &str, d: [f32; 4]) -> [f32; 4] {
    match p.get(k) {
        Some(Value::Array(a)) if a.len() >= 3 => {
            let c = |j: usize, dv: f32| a.get(j).and_then(Value::as_f64).map_or(dv, |v| v as f32);
            [c(0, 0.0), c(1, 0.0), c(2, 0.0), c(3, 1.0)]
        }
        Some(Value::String(h)) if h.len() == 7 && h.starts_with('#') => {
            let ch = |j: usize| h.get(j..j + 2).and_then(|s| u8::from_str_radix(s, 16).ok()).map_or(0.0, |v| v as f32 / 255.0);
            [ch(1), ch(3), ch(5), 1.0]
        }
        _ => d,
    }
}
fn undefined(p: &Value, d: &str) -> UndefinedAreas {
    match s(p, "undefinedAreas", d) {
        "repeat" => UndefinedAreas::Repeat,
        "transparent" => UndefinedAreas::Transparent,
        _ => UndefinedAreas::Wrap,
    }
}
/// A JSON array param deserialized into `T`s (invalid entries are skipped).
fn list<T: serde::de::DeserializeOwned>(p: &Value, k: &str) -> Option<Vec<T>> {
    let a = p.get(k)?.as_array()?;
    let v: Vec<T> = a.iter().filter_map(|e| serde_json::from_value(e.clone()).ok()).collect();
    (!v.is_empty()).then_some(v)
}

const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];

/// The value `options` pairs with param `k` (default name `d`), or `other` for a name it doesn't list.
fn choice<T: Copy>(p: &Value, k: &str, d: &str, options: &[(&str, T)], other: T) -> T {
    let name = s(p, k, d);
    options.iter().find(|(n, _)| *n == name).map_or(other, |&(_, v)| v)
}

const MEZZOTINT_TYPES: &[(&str, MezzotintType)] = &[
    ("fineDots", MezzotintType::FineDots),
    ("mediumDots", MezzotintType::MediumDots),
    ("grainyDots", MezzotintType::GrainyDots),
    ("coarseDots", MezzotintType::CoarseDots),
    ("shortLines", MezzotintType::ShortLines),
    ("mediumLines", MezzotintType::MediumLines),
    ("longLines", MezzotintType::LongLines),
    ("shortStrokes", MezzotintType::ShortStrokes),
    ("mediumStrokes", MezzotintType::MediumStrokes),
    ("longStrokes", MezzotintType::LongStrokes),
];
const DIFFUSE_MODES: &[(&str, DiffuseMode)] = &[
    ("normal", DiffuseMode::Normal),
    ("darkenOnly", DiffuseMode::DarkenOnly),
    ("lightenOnly", DiffuseMode::LightenOnly),
    ("anisotropic", DiffuseMode::Anisotropic),
];
const TILE_FILLS: &[(&str, TileFill)] =
    &[("background", TileFill::Background), ("foreground", TileFill::Foreground), ("inverse", TileFill::Inverse), ("unaltered", TileFill::Unaltered)];
const WIND_METHODS: &[(&str, WindMethod)] = &[("wind", WindMethod::Wind), ("blast", WindMethod::Blast), ("stagger", WindMethod::Stagger)];
const ZIGZAG_STYLES: &[(&str, ZigZagStyle)] =
    &[("pondRipples", ZigZagStyle::PondRipples), ("outFromCenter", ZigZagStyle::OutFromCenter), ("aroundCenter", ZigZagStyle::AroundCenter)];
const LENS_TYPES: &[(&str, LensType)] =
    &[("zoom", LensType::Zoom), ("prime35", LensType::Prime35), ("prime105", LensType::Prime105), ("moviePrime", LensType::MoviePrime)];
const LIGHT_KINDS: &[(&str, LightKind)] = &[("spot", LightKind::Spot), ("point", LightKind::Point), ("infinite", LightKind::Infinite)];
const TEXTURE_CHANNELS: &[(&str, TextureChannel)] = &[
    ("none", TextureChannel::None),
    ("red", TextureChannel::Red),
    ("green", TextureChannel::Green),
    ("blue", TextureChannel::Blue),
    ("alpha", TextureChannel::Alpha),
    ("luminance", TextureChannel::Luminance),
];
const BLUR_QUALITIES: &[(&str, BlurQuality)] = &[("high", BlurQuality::High), ("low", BlurQuality::Low), ("medium", BlurQuality::Medium)];
const SMART_BLUR_MODES: &[(&str, SmartBlurMode)] =
    &[("normal", SmartBlurMode::Normal), ("edgeOnly", SmartBlurMode::EdgeOnly), ("overlayEdge", SmartBlurMode::OverlayEdge)];
const IRIS_BLADES: &[(&str, u32)] = &[("triangle", 3), ("square", 4), ("pentagon", 5), ("hexagon", 6), ("heptagon", 7), ("octagon", 8)];
const DEPTH_SOURCES: &[(&str, DepthSource)] =
    &[("none", DepthSource::None), ("transparency", DepthSource::Transparency), ("layerMask", DepthSource::LayerMask), ("channel", DepthSource::Channel)];
const BLUR_SHAPES: &[(&str, BlurShape)] = &[
    ("circle", BlurShape::Circle),
    ("ring", BlurShape::Ring),
    ("square", BlurShape::Square),
    ("diamond", BlurShape::Diamond),
    ("triangle", BlurShape::Triangle),
    ("hexagon", BlurShape::Hexagon),
    ("star", BlurShape::Star),
    ("heart", BlurShape::Heart),
    ("cross", BlurShape::Cross),
];
const HSB_MODELS: &[(&str, HsbModel)] = &[("rgb", HsbModel::Rgb), ("hsb", HsbModel::Hsb), ("hsl", HsbModel::Hsl)];

type Build = fn(&Value) -> FilterParams;

const PARAMS: &[(&str, Build)] = &[
    // Pixelate
    ("filter.pixelate.colorHalftone", |p| FilterParams::ColorHalftone {
        max_radius: f(p, "maxRadius", 8.0).clamp(4.0, 127.0),
        angles: [f(p, "channel1", 108.0), f(p, "channel2", 162.0), f(p, "channel3", 90.0), f(p, "channel4", 45.0)],
    }),
    ("filter.pixelate.crystallize", |p| FilterParams::Crystallize { cell_size: i(p, "cellSize", 10).clamp(3, 300) as f32, seed: seed(p) }),
    ("filter.pixelate.facet", |_| FilterParams::Facet),
    ("filter.pixelate.fragment", |_| FilterParams::Fragment),
    ("filter.pixelate.mezzotint", |p| FilterParams::Mezzotint { kind: choice(p, "type", "fineDots", MEZZOTINT_TYPES, MezzotintType::FineDots), seed: seed(p) }),
    ("filter.pixelate.pointillize", |p| FilterParams::Pointillize {
        cell_size: f(p, "cellSize", 5.0).clamp(3.0, 300.0),
        seed: seed(p),
        background: colour(p, "background", WHITE),
    }),
    // Stylize
    ("filter.stylize.diffuse", |p| FilterParams::Diffuse { mode: choice(p, "mode", "normal", DIFFUSE_MODES, DiffuseMode::Normal), seed: seed(p) }),
    ("filter.stylize.extrude", extrude),
    ("filter.stylize.oilPaint", oil_paint),
    ("filter.stylize.tiles", tiles),
    ("filter.stylize.traceContour", |p| FilterParams::TraceContour { level: f(p, "level", 128.0).clamp(0.0, 255.0), upper: s(p, "edge", "upper") == "upper" }),
    ("filter.stylize.wind", |p| FilterParams::Wind {
        method: choice(p, "method", "wind", WIND_METHODS, WindMethod::Wind),
        from_right: s(p, "direction", "fromRight") != "fromLeft",
        seed: seed(p),
    }),
    // Distort
    ("filter.distort.displace", displace),
    ("filter.distort.shear", shear),
    ("filter.distort.zigZag", |p| FilterParams::ZigZag {
        amount: f(p, "amount", 10.0).clamp(-100.0, 100.0),
        ridges: f(p, "ridges", 5.0).clamp(0.0, 20.0),
        style: choice(p, "style", "pondRipples", ZIGZAG_STYLES, ZigZagStyle::PondRipples),
    }),
    // Render
    ("filter.render.clouds", |p| FilterParams::Clouds {
        seed: seed(p),
        difference: false,
        foreground: colour(p, "foreground", BLACK),
        background: colour(p, "background", WHITE),
    }),
    ("filter.render.differenceClouds", |p| FilterParams::Clouds {
        seed: seed(p),
        difference: true,
        foreground: colour(p, "foreground", BLACK),
        background: colour(p, "background", WHITE),
    }),
    ("filter.render.fibers", |p| FilterParams::Fibers {
        variance: f(p, "variance", 16.0).clamp(1.0, 64.0),
        strength: f(p, "strength", 4.0).clamp(1.0, 64.0),
        seed: seed(p),
        foreground: colour(p, "foreground", BLACK),
        background: colour(p, "background", WHITE),
    }),
    ("filter.render.lensFlare", lens_flare),
    ("filter.render.relight", |p| FilterParams::Relight {
        angle: f(p, "angle", 45.0).clamp(-180.0, 180.0),
        elevation: f(p, "elevation", 40.0).clamp(0.0, 90.0),
        intensity: f(p, "intensity", 40.0).clamp(0.0, 100.0),
        ambient: f(p, "ambient", 55.0).clamp(0.0, 100.0),
        warmth: f(p, "warmth", 0.0).clamp(-100.0, 100.0),
        softness: f(p, "softness", 25.0).clamp(1.0, 100.0),
    }),
    ("filter.render.lightingEffects", lighting_effects),
    // Noise
    ("filter.noise.reduceNoise", |p| FilterParams::ReduceNoise {
        strength: f(p, "strength", 6.0).clamp(0.0, 10.0),
        preserve_details: f(p, "preserveDetails", 60.0).clamp(0.0, 100.0),
        reduce_color_noise: f(p, "reduceColorNoise", 45.0).clamp(0.0, 100.0),
        sharpen_details: f(p, "sharpenDetails", 25.0).clamp(0.0, 100.0),
        remove_jpeg_artifact: b(p, "removeJpegArtifact", false),
    }),
    // Blur
    ("filter.blur.smartBlur", smart_blur),
    ("filter.blur.lensBlur", lens_blur),
    ("filter.blur.shapeBlur", |p| {
        let radius = f(p, "radius", 10.0).clamp(5.0, 1000.0);
        if ["shapeId", "shapeName", "shapePath"].iter().any(|key| p.get(key).is_some_and(|v| !v.is_null())) {
            FilterParams::CustomShapeBlur { radius, kernel: None }
        } else {
            FilterParams::ShapeBlur { radius, shape: choice(p, "shape", "circle", BLUR_SHAPES, BlurShape::Circle) }
        }
    }),
    // Blur Gallery
    ("filter.blurGallery.tiltShift", tilt_shift),
    ("filter.blurGallery.irisBlur", iris_blur),
    ("filter.blurGallery.fieldBlur", |p| FilterParams::FieldBlur {
        pins: list::<FieldPin>(p, "pins").unwrap_or_else(|| vec![FieldPin { x: f(p, "centerX", 0.5), y: f(p, "centerY", 0.5), blur: gallery_blur(p) }]),
    }),
    ("filter.blurGallery.spinBlur", spin_blur),
    ("filter.blurGallery.pathBlur", path_blur),
    // Other
    ("filter.other.custom", custom),
    ("filter.other.hsbHsl", |p| FilterParams::HsbHsl {
        input: choice(p, "inputMode", "rgb", HSB_MODELS, HsbModel::Rgb),
        output: choice(p, "rowOrder", "hsb", HSB_MODELS, HsbModel::Rgb),
    }),
    (crate::color_to_alpha_cmds::ID, crate::color_to_alpha_cmds::params),
    // Video
    ("filter.video.deInterlace", |p| FilterParams::DeInterlace {
        eliminate_even: s(p, "eliminate", "oddFields") == "evenFields",
        interpolate: s(p, "createBy", "interpolation") != "duplication",
    }),
    ("filter.video.ntscColors", |_| FilterParams::NtscColors),
];

/// Algorithm parameters for the ids this module owns (Photoshop dialog units).
pub fn params_for(id: &str, p: &Value) -> Option<FilterParams> {
    match PARAMS.iter().find(|(k, _)| *k == id) {
        Some((_, build)) => Some(build(p)),
        None => crate::gallery_cmds::params_for(id, p),
    }
}

/// The blur amount the Blur Gallery filters share.
fn gallery_blur(p: &Value) -> f32 {
    f(p, "blur", 15.0).clamp(0.0, 500.0)
}

/// Filter › Stylize › Extrude parameters.
fn extrude(p: &Value) -> FilterParams {
    FilterParams::Extrude {
        kind: if s(p, "type", "blocks") == "pyramids" { ExtrudeType::Pyramids } else { ExtrudeType::Blocks },
        size: f(p, "size", 30.0).clamp(2.0, 255.0),
        depth: f(p, "depth", 30.0).clamp(1.0, 255.0),
        level_based: s(p, "depthMode", "random") == "levelBased",
        solid_front: b(p, "solidFrontFaces", false),
        mask_incomplete: b(p, "maskIncompleteBlocks", false),
        seed: seed(p),
    }
}

pub(crate) const OIL_PAINT: &str = "filter.stylize.oilPaint";

/// Oil Paint's Angle runs over a turn either way (#31306): one beyond half a turn is the light direction one full turn away,
/// turned back here so that it gives the very same pixels.
fn within_half_a_turn(angle: f32) -> f32 {
    if angle > 180.0 {
        angle - 360.0
    } else if angle < -180.0 {
        angle + 360.0
    } else {
        angle
    }
}

/// Filter › Stylize › Oil Paint parameters.
fn oil_paint(p: &Value) -> FilterParams {
    FilterParams::OilPaint {
        stylization: f(p, "stylization", 4.0).clamp(0.1, 10.0),
        cleanliness: f(p, "cleanliness", 5.0).clamp(0.0, 10.0),
        scale: f(p, "scale", 1.0).clamp(0.1, 10.0),
        bristle_detail: f(p, "bristleDetail", 5.0).clamp(0.0, 10.0),
        lighting: b(p, "lighting", true),
        angle: within_half_a_turn(f(p, "angle", -60.0)),
        shine: f(p, "shine", 1.0).clamp(0.0, 10.0),
    }
}

/// Filter › Stylize › Tiles parameters.
fn tiles(p: &Value) -> FilterParams {
    FilterParams::Tiles {
        count: i(p, "count", 10).clamp(1, 99) as u32,
        max_offset: f(p, "maxOffset", 10.0).clamp(1.0, 99.0),
        fill: choice(p, "fill", "background", TILE_FILLS, TileFill::Background),
        foreground: colour(p, "foreground", BLACK),
        background: colour(p, "background", WHITE),
        seed: seed(p),
    }
}

/// Filter › Distort › Displace parameters.
fn displace(p: &Value) -> FilterParams {
    FilterParams::Displace {
        horizontal: f(p, "horizontal", 10.0).clamp(-999.0, 999.0),
        vertical: f(p, "vertical", 10.0).clamp(-999.0, 999.0),
        stretch: s(p, "fit", "stretch") != "tile",
        undefined: undefined(p, "repeat"),
        // PSD imports carry the map, and `mapPath` or `mapDocument` resolve later. An embedded map
        // is 8-bit.
        map: photocraft_io::smart_map::displace_embedded_map(p),
        map_8bit: true,
    }
}

/// Filter › Distort › Shear parameters: the listed curve points, or one bend from `amount`.
fn shear(p: &Value) -> FilterParams {
    FilterParams::Shear {
        points: list::<[f32; 2]>(p, "points").unwrap_or_else(|| {
            let a = f(p, "amount", 0.0).clamp(-100.0, 100.0) / 100.0;
            vec![[0.0, 0.0], [0.5, a], [1.0, 0.0]]
        }),
        undefined: undefined(p, "wrap"),
    }
}

/// Filter › Render › Lens Flare parameters.
fn lens_flare(p: &Value) -> FilterParams {
    FilterParams::LensFlare {
        brightness: f(p, "brightness", 100.0).clamp(10.0, 300.0),
        center_x: f(p, "centerX", 0.5),
        center_y: f(p, "centerY", 0.5),
        lens: choice(p, "lens", "zoom", LENS_TYPES, LensType::Zoom),
    }
}

/// The one light Lighting Effects uses when the params list no `lights`.
fn single_light(p: &Value) -> Light {
    let c = colour(p, "color", WHITE);
    Light {
        kind: choice(p, "lightType", "spot", LIGHT_KINDS, LightKind::Spot),
        x: f(p, "lightX", 0.25),
        y: f(p, "lightY", 0.2),
        z: f(p, "lightZ", 0.6).clamp(0.0, 10.0),
        target_x: f(p, "targetX", 0.5),
        target_y: f(p, "targetY", 0.55),
        angle: f(p, "angle", 135.0),
        elevation: f(p, "elevation", 45.0).clamp(0.0, 90.0),
        color: [c[0], c[1], c[2]],
        intensity: f(p, "intensity", 75.0).clamp(-100.0, 100.0),
        cone: f(p, "cone", 45.0).clamp(1.0, 89.0),
        hotspot: f(p, "hotspot", 50.0).clamp(0.0, 100.0),
        radius: f(p, "radius", 0.8).clamp(0.01, 10.0),
    }
}

/// Filter › Render › Lighting Effects parameters.
fn lighting_effects(p: &Value) -> FilterParams {
    FilterParams::LightingEffects {
        lights: list::<Light>(p, "lights").unwrap_or_else(|| vec![single_light(p)]),
        gloss: f(p, "gloss", 0.0).clamp(-100.0, 100.0),
        metallic: f(p, "metallic", 0.0).clamp(-100.0, 100.0),
        exposure: f(p, "exposure", 0.0).clamp(-100.0, 100.0),
        ambience: f(p, "ambience", 8.0).clamp(-100.0, 100.0),
        texture: choice(p, "texture", "none", TEXTURE_CHANNELS, TextureChannel::None),
        height: f(p, "height", 50.0).clamp(0.0, 100.0),
        white_is_high: b(p, "whiteIsHigh", true),
    }
}

/// Filter › Blur › Smart Blur parameters.
fn smart_blur(p: &Value) -> FilterParams {
    FilterParams::SmartBlur {
        radius: f(p, "radius", 3.0).clamp(0.1, 100.0),
        threshold: f(p, "threshold", 25.0).clamp(0.1, 100.0),
        quality: choice(p, "quality", "high", BLUR_QUALITIES, BlurQuality::High),
        mode: choice(p, "mode", "normal", SMART_BLUR_MODES, SmartBlurMode::Normal),
    }
}

/// Filter › Blur › Lens Blur parameters, with the depth map resolved later.
fn lens_blur(p: &Value) -> FilterParams {
    FilterParams::LensBlur {
        radius: f(p, "radius", 15.0).clamp(0.0, 100.0),
        blades: choice(p, "shape", "hexagon", IRIS_BLADES, 6),
        curvature: f(p, "bladeCurvature", 0.0).clamp(0.0, 100.0),
        rotation: f(p, "rotation", 0.0),
        depth: choice(p, "depthMap", "none", DEPTH_SOURCES, DepthSource::None),
        focal_distance: f(p, "focalDistance", 0.0).clamp(0.0, 255.0),
        invert_depth: b(p, "invert", false),
        brightness: f(p, "brightness", 0.0).clamp(0.0, 100.0),
        threshold: f(p, "threshold", 255.0).clamp(0.0, 255.0),
        noise: f(p, "noise", 0.0).clamp(0.0, 100.0),
        distribution: if s(p, "distribution", "uniform") == "gaussian" { Distribution::Gaussian } else { Distribution::Uniform },
        monochromatic: b(p, "monochromatic", false),
        seed: seed(p),
        depth_map: None,
    }
}

/// Blur Gallery › Tilt-Shift parameters.
fn tilt_shift(p: &Value) -> FilterParams {
    FilterParams::TiltShift {
        blur: gallery_blur(p),
        center_x: f(p, "centerX", 0.5),
        center_y: f(p, "centerY", 0.5),
        angle: f(p, "angle", 0.0),
        focus: f(p, "focus", 0.1).clamp(0.0, 2.0),
        transition: f(p, "transition", 0.15).clamp(0.001, 2.0),
    }
}

/// Blur Gallery › Iris Blur parameters: the listed pins, or one pin from the flat params.
fn iris_blur(p: &Value) -> FilterParams {
    FilterParams::IrisBlur {
        pins: list::<IrisPin>(p, "pins").unwrap_or_else(|| {
            vec![IrisPin {
                x: f(p, "centerX", 0.5),
                y: f(p, "centerY", 0.5),
                radius_x: f(p, "radiusX", 0.35).max(0.001),
                radius_y: f(p, "radiusY", 0.25).max(0.001),
                angle: f(p, "angle", 0.0),
                roundness: f(p, "roundness", 0.0).clamp(0.0, 100.0),
                feather: f(p, "feather", 0.5).clamp(0.0, 0.99),
                blur: gallery_blur(p),
            }]
        }),
    }
}

/// `a` clamped to `lo..=360`, or 0 when it isn't finite.
fn spin_angle(a: f32, lo: f32) -> f32 {
    if a.is_finite() { a.clamp(lo, 360.0) } else { 0.0 }
}

/// `v` clamped to `lo..=hi` and rounded to a whole number, or `default` when it isn't finite.
fn spin_whole(v: f32, lo: f32, hi: f32, default: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi).round() } else { default }
}

/// Blur Gallery › Spin Blur parameters: the listed pins with bounded angles, or one pin from the flat params.
fn spin_blur(p: &Value) -> FilterParams {
    FilterParams::SpinBlur {
        pins: list::<SpinPin>(p, "pins")
            .map(|mut v| {
                for pin in &mut v {
                    pin.angle = spin_angle(pin.angle, -360.0);
                    pin.blur_angle = spin_angle(pin.blur_angle, 0.0);
                    pin.strobe_strength = spin_whole(pin.strobe_strength, 0.0, 100.0, 0.0);
                    pin.strobe_flashes = spin_whole(pin.strobe_flashes, 1.0, 100.0, 4.0);
                    pin.strobe_flash_duration = spin_whole(pin.strobe_flash_duration, 0.0, 20.0, 1.0);
                }
                v
            })
            .unwrap_or_else(|| {
                vec![SpinPin {
                    x: f(p, "centerX", 0.5),
                    y: f(p, "centerY", 0.5),
                    radius_x: f(p, "radiusX", 0.3).max(0.001),
                    radius_y: f(p, "radiusY", 0.3).max(0.001),
                    angle: spin_angle(f(p, "angle", 0.0), -360.0),
                    blur_angle: f(p, "blurAngle", 15.0).clamp(0.0, 360.0),
                    strobe_strength: spin_whole(f(p, "strobeStrength", 0.0), 0.0, 100.0, 0.0),
                    strobe_flashes: spin_whole(f(p, "strobeFlashes", 4.0), 1.0, 100.0, 4.0),
                    strobe_flash_duration: spin_whole(f(p, "strobeFlashDuration", 1.0), 0.0, 20.0, 1.0),
                }]
            }),
    }
}

/// How far the picture moves at an end of a Path Blur path, in pixels; Speed is a percentage of it.
const PATH_BLUR_END_POINT_SPEED: f64 = 16.0;

/// The speed in pixels of a Path Blur recorded without one, before Speed was a percentage.
pub const OLDER_PATH_BLUR_SPEED: u32 = 50;

/// The length in pixels of the streaks that Path Blur's Speed of `percent` gives. Speed is a whole percentage.
pub fn path_blur_pixels(percent: f64) -> f64 {
    percent.round().clamp(0.0, 500.0) / 100.0 * PATH_BLUR_END_POINT_SPEED
}

/// Blur Gallery › Path Blur parameters: the listed paths with bounded speeds, or one straight path from the flat params.
/// An empty list is no path, which blurs nothing (#31526).
///
/// `speedPercent` is a percentage of the end point speed (#31516). Records from before it hold `speed` in pixels, and one
/// that names neither runs with 50 px, as when it was made.
fn path_blur(p: &Value) -> FilterParams {
    let strobe_strength = i(p, "strobeStrength", 0).clamp(0, 100) as u32;
    let strobe_flashes = i(p, "strobeFlashes", 4).clamp(1, 100) as u32;
    if p.get("paths").and_then(Value::as_array).is_some_and(Vec::is_empty) {
        return FilterParams::PathBlur { paths: Vec::new(), strobe_strength, strobe_flashes };
    }
    let percent = p.get("speedPercent").and_then(Value::as_f64).map(|percent| path_blur_pixels(percent) as f32);
    let mut own = p.get("paths").cloned().unwrap_or_default();
    if let Some(speed) = percent {
        // A path without a speed of its own takes the one for all paths.
        for path in own.as_array_mut().into_iter().flatten().filter_map(Value::as_object_mut) {
            path.entry("speed").or_insert_with(|| json!(speed));
        }
    }
    let own = json!({ "paths": own });
    FilterParams::PathBlur {
        paths: list::<BlurPath>(&own, "paths")
            .map(|mut v| {
                // The halo casts speeds to i32, so unclamped entries overflow (#708).
                for b in &mut v {
                    b.speed = b.speed.clamp(0.0, 500.0);
                }
                v
            })
            .unwrap_or_else(|| {
                vec![BlurPath {
                    points: vec![[f(p, "startX", 0.2), f(p, "startY", 0.5)], [f(p, "endX", 0.8), f(p, "endY", 0.5)]],
                    speed: percent.unwrap_or_else(|| f(p, "speed", 50.0).clamp(0.0, 500.0)),
                    taper: f(p, "taper", 0.0).clamp(0.0, 100.0),
                }]
            }),
        strobe_strength,
        strobe_flashes,
    }
}

/// Filter › Other › Custom parameters: up to 25 kernel weights (the identity by default), scale and offset.
fn custom(p: &Value) -> FilterParams {
    FilterParams::Custom {
        kernel: p
            .get("kernel")
            .and_then(Value::as_array)
            .map(|a| a.iter().take(25).map(|v| v.as_f64().unwrap_or(0.0).clamp(-999.0, 999.0) as f32).collect())
            .unwrap_or_else(|| (0..25).map(|k| if k == 12 { 1.0 } else { 0.0 }).collect()),
        scale: f(p, "scale", 1.0).clamp(1.0, 9999.0),
        offset: f(p, "offset", 0.0).clamp(-9999.0, 9999.0),
    }
}

/// Ids whose rendering uses the foreground/background colours.
fn uses_colours(id: &str) -> bool {
    matches!(id, "filter.render.clouds" | "filter.render.differenceClouds" | "filter.render.fibers" | "filter.stylize.tiles" | "filter.pixelate.pointillize")
        || crate::gallery_cmds::uses_colours(id)
}

/// Tiles fills the gaps on each ink as if that ink were selected alone (#32178), with the swatches that ink is shown
/// with: the pair put aside while several inks are targeted (the visible all-inks swatches are a separate pair), or the
/// live pair while one ink is (a lone ink of a converted Grayscale document counts every ink as targeted). The preview's
/// temporary session doesn't have the user's swatches, and its own targeting of the composite switches to its defaults,
/// so the pair is given as explicit parameters. Parameters the caller gave stay.
pub fn supply_tiles_ink_colours(s: &Session, id: &str, params: &mut Value) {
    if id != "filter.stylize.tiles" {
        return;
    }
    let Some(st) = s.active() else { return };
    let on_inks = crate::channel_cmds::is_multichannel_ink(&st.doc, params)
        || params.get("target").is_none_or(Value::is_null) && crate::channel_cmds::filters_every_ink(s, id, params);
    let tools = &s.tools;
    let [fg, bg] = if tools.several_on {
        tools.other_colors
    } else if tools.alpha_swatches {
        [tools.foreground, tools.background]
    } else {
        return;
    };
    if on_inks && let Value::Object(m) = params {
        m.entry("foreground").or_insert_with(|| json!(fg));
        m.entry("background").or_insert_with(|| json!(bg));
    }
}

/// Fills in session state a filter reads (the current colours) as explicit params, so the
/// recorded params (journal, smart filters) reproduce the result.
pub(crate) fn prepare(s: &Session, id: &str, p: &Value) -> Value {
    let mut out = if p.is_object() { p.clone() } else { json!({}) };
    let _ = resolve_shape_path(s, id, &mut out);
    supply_last_values(s, id, &mut out);
    supply_tiles_ink_colours(s, id, &mut out);
    if uses_colours(id)
        && let Value::Object(m) = &mut out
    {
        m.entry("foreground").or_insert_with(|| json!(s.tools.foreground));
        m.entry("background").or_insert_with(|| json!(s.tools.background));
    }
    if id == "filter.pixelate.colorHalftone"
        && let Some(radius) = out.get_mut("maxRadius")
    {
        round_halftone_radius(radius);
    }
    journal_path_blur_speed(s, id, &mut out);
    out
}

/// The `run_params` hook: the journal (Last Filter, recorded actions) keeps the speed Path Blur ran with, so a step that
/// named none replays as it ran (#31516). A new call without one runs with the dialog's 50 %. A step an action, a batch or a
/// droplet plays was recorded when 50 px was the default, and keeps it.
pub(crate) fn journal_path_blur_speed(s: &Session, id: &str, p: &mut Value) {
    if id != "filter.blurGallery.pathBlur" {
        return;
    }
    if p.is_null() {
        *p = json!({});
    }
    let Value::Object(m) = p else { return };
    if let Some(percent) = m.get("speedPercent").and_then(Value::as_f64) {
        m.insert("speedPercent".into(), json!(percent.round()));
    } else if !m.get("speed").is_some_and(Value::is_number) {
        let played = s.recording.playing > 0 || s.recording.batch_depth > 0;
        let (key, speed) = if played { ("speed", OLDER_PATH_BLUR_SPEED) } else { ("speedPercent", 50) };
        m.insert(key.into(), json!(speed));
    }
}

/// The whole radius within the dialog's range that a new Color Halftone runs with (#27337). Stored smart filters keep
/// the radius they hold, so this is not part of [`params_for`]. A fraction of exactly one half was not measured, so it
/// is left as given.
pub(crate) fn round_halftone_radius(radius: &mut Value) {
    if let Some(n) = radius.as_f64().filter(|n| !is_half(*n)) {
        *radius = json!(n.round().clamp(4.0, 127.0));
    }
}

/// Whether `n` has a fraction of exactly one half.
pub(crate) fn is_half(n: f64) -> bool {
    n.fract().abs() == 0.5
}

/// The `run_params` hook: the journal (Last Filter, recorded actions) keeps the Color Halftone radius that ran, so a
/// step recorded on pixels also replays on a smart object, which refuses one outside the range (#27337).
pub(crate) fn journal_halftone_radius(_: &Session, id: &str, p: &mut Value) {
    if id == "filter.pixelate.colorHalftone"
        && let Some(radius) = p.get_mut("maxRadius")
    {
        round_halftone_radius(radius);
    }
}

/// The `run_params` hook: Shape Blur by an installed shape's id or name records the geometry it
/// ran with, as the filter's own prepared params carry it, so the journal (Last Filter, recorded
/// actions) replays where that shape is not installed. The run resolved it already, so it can't
/// fail here.
pub(crate) fn journal_shape_path(s: &Session, id: &str, p: &mut Value) {
    let _ = resolve_shape_path(s, id, p);
}

/// Keep portable custom-shape geometry in recorded params. Kernel preparation stays in the job.
pub(crate) fn resolve_shape_path(s: &Session, id: &str, p: &mut Value) -> Result<()> {
    if id == "filter.blur.shapeBlur" && p.get("shapePath").is_none() && ["shapeId", "shapeName"].iter().any(|key| p.get(key).is_some_and(|v| !v.is_null())) {
        p["shapePath"] = crate::vector_cmds::path_json(&crate::presets::shapes::filter_path(s, p)?);
    }
    Ok(())
}

/// A value a filter takes from its own last run when a call leaves it out, or the schema's default before any run.
#[derive(Clone, Copy)]
enum Remembered {
    Int(i64),
    Text(&'static str),
    Flag(bool),
}

impl Remembered {
    fn value(self) -> Value {
        match self {
            Remembered::Int(n) => json!(n),
            Remembered::Text(t) => json!(t),
            Remembered::Flag(b) => json!(b),
        }
    }
}

/// The values a filter run without them takes from that filter's last run, as in the reference application. A seed or
/// a colour is never among them.
const REMEMBERED: &[(&str, &[(&str, Remembered)])] = &[
    // #27720
    ("filter.pixelate.crystallize", &[("cellSize", Remembered::Int(10))]),
    // #32465
    ("filter.stylize.wind", &[("method", Remembered::Text("wind")), ("direction", Remembered::Text("fromRight"))]),
    // #29822
    (
        "filter.stylize.extrude",
        &[
            ("type", Remembered::Text("blocks")),
            ("size", Remembered::Int(30)),
            ("depth", Remembered::Int(30)),
            ("depthMode", Remembered::Text("random")),
            ("solidFrontFaces", Remembered::Flag(false)),
            ("maskIncompleteBlocks", Remembered::Flag(false)),
        ],
    ),
    // #31661
    ("filter.pixelate.pointillize", &[("cellSize", Remembered::Int(5))]),
    // #32176: not the colours, which come from the current ones.
    ("filter.stylize.tiles", &[("count", Remembered::Int(10)), ("maxOffset", Remembered::Int(10)), ("fill", Remembered::Text("background"))]),
    // #30880
    ("filter.pixelate.mezzotint", &[("type", Remembered::Text("fineDots"))]),
];

/// Fills in the values of [`REMEMBERED`] a call of filter `id` leaves out: each from the filter's last run, or the
/// schema's default when there was none. A played step without them keeps running with the defaults. Also a
/// `run_params` hook, so the journal and a recorded step hold the values that ran.
pub(crate) fn supply_last_values(s: &Session, id: &str, p: &mut Value) {
    // This path prepares both a new run and its recorded values. Rounding in params_for would
    // also change how a saved ZigZag smart filter renders before it is edited (#32476).
    if id == "filter.distort.zigZag" {
        for key in ["amount", "ridges"] {
            if let Some(value) = p.get_mut(key)
                && let Some(n) = value.as_f64().filter(|n| n.fract() != 0.0)
            {
                *value = json!(n.round());
            }
        }
        return;
    }
    let Some((_, keys)) = REMEMBERED.iter().find(|(filter, _)| *filter == id) else { return };
    if p.is_null() {
        *p = json!({});
    }
    let Value::Object(m) = p else { return };
    for (key, default) in keys.iter() {
        if m.contains_key(*key) {
            continue;
        }
        let last = if s.recording.playing > 0 { None } else { crate::filters::last_param(s, id, key) };
        m.insert((*key).into(), last.unwrap_or_else(|| default.value()));
    }
}

/// A flattened document (or one of its layers, alone) over the canvas, laid over white, as an opaque
/// map image, and whether it is 8-bit. Displace shifts by the map's first two channels: a CMYK or Lab
/// document's own, red and green otherwise. On an 8-bit document, partly transparent pixels are
/// rounded to whole levels, as a map embedded in a smart filter stores them. The canvas is rendered
/// whole and then copied into the map, so both full-canvas RGBA `f32` buffers are admitted before
/// anything is rendered: a canvas too large to hold them is an error, not an allocation failure.
pub(crate) fn map_from_document(doc: &Document, layer: Option<u64>) -> Result<Option<(algo::Image, bool)>> {
    let layer = layer.and_then(|l| doc.layer(photocraft_doc::LayerId(l)));
    // Over the canvas, not the layer's painted area: its unpainted surround counts as white too.
    let area = doc.bounds();
    let levels = doc.depth == SampleType::U8;
    if matches!(doc.mode, ColorMode::Cmyk | ColorMode::Lab) {
        return Ok(native_map(doc, layer, area)?.map(|img| (img, levels)));
    }
    let canvas_px = u64::from(area.width()).saturating_mul(u64::from(area.height()));
    // Held until the render buffer is dropped, with the map's own copy of it alive beside it.
    let _working = photocraft_raster::memory::try_reserve_operation(canvas_px.saturating_mul(2 * 16)).map_err(EngineError::Other)?;
    let buf = match layer {
        Some(l) => crate::adjust_cmds::layer_alone(doc, l, area),
        None => photocraft_compose::flatten(doc),
    };
    if buf.rect.is_empty() {
        return Ok(None);
    }
    let data =
        buf.px.iter().flat_map(|&[r, g, b, a]| [over_white(r, 1.0, a, levels), over_white(g, 1.0, a, levels), over_white(b, 1.0, a, levels), 1.0]).collect();
    let img = algo::Image { rect: buf.rect, ch: 4, data };
    Ok(Some((img, levels)))
}

/// A map sample `v` with alpha `a` laid over white, whose sample is `white`. Displace reads only the colour, so no paint
/// counts as white and partial paint as its mix with white. An embedded map keeps whole 8-bit levels, so with `levels`
/// a mix is rounded to one here too: otherwise the same map would displace differently read from a file and embedded
/// from an open document.
fn over_white(v: f32, white: f32, a: f32, levels: bool) -> f32 {
    let mixed = v * a + white * (1.0 - a);
    if levels && a < 1.0 { (mixed * 255.0).round() / 255.0 } else { mixed }
}

/// [`map_from_document`] in a CMYK or Lab document's own channels: cyan and magenta (inverted, so
/// no ink is the positive end), or lightness and a. It lies over white, as an RGB map does:
/// no ink, or full lightness and a neutral a.
fn native_map(doc: &Document, layer: Option<&Layer>, area: Rect) -> Result<Option<algo::Image>> {
    // Past the render limit the map is empty, as an RGB one is.
    let pixels = u64::from(area.width()) * u64::from(area.height());
    if area.is_empty() || pixels > photocraft_compose::MAX_RENDER_PIXELS {
        return Ok(None);
    }
    // One layer is flattened as a document of its own, where its blend mode has nothing to blend
    // with (Dissolve still thins the alpha).
    let only = layer.map(|l| {
        let mut l = l.clone();
        l.clipped = false;
        if !matches!(l.blend, BlendMode::Dissolve | BlendMode::PassThrough) {
            l.blend = BlendMode::Normal;
        }
        [l]
    });
    let mut flat = doc.clone();
    flat.layers = painting(only.as_ref().map_or(&doc.layers[..], |l| l.as_slice()), area).into();
    let fmt = PixelFormat::new(doc.mode, SampleType::F32, true);
    // A neutral a is stored as level 128, which is an 8-bit map's zero; a deeper map's is half.
    let levels = doc.depth == SampleType::U8;
    let a_offset = if levels { 0.0 } else { 0.5 - photocraft_compose::adjust::LAB_NEUTRAL };
    let n = fmt.channels();
    // Composited and converted a band at a time, so only the map itself covers the whole area.
    let mut data = crate::allocation::capacity::<f32>((pixels as usize).saturating_mul(4), "the displacement map")?;
    let mut samples = Vec::new();
    for band in bands(area) {
        photocraft_compose::composite_to_surface(&flat, band, fmt, None).read_region_into(band, &mut samples);
        data.extend(samples.chunks_exact(n).flat_map(|p| {
            let alpha = p[n - 1];
            let (across, down, white_down) = match doc.mode {
                ColorMode::Cmyk => (1.0 - p[0], 1.0 - p[1], 1.0),
                _ => (p[0], p[1] + a_offset, photocraft_compose::adjust::LAB_NEUTRAL + a_offset),
            };
            [over_white(across, 1.0, alpha, levels), over_white(down, white_down, alpha, levels), 0.0, 1.0]
        }));
    }
    Ok(Some(algo::Image { rect: area, ch: 4, data }))
}

/// `area` cut into the runs of rows a CMYK or Lab map is read in.
fn bands(area: Rect) -> impl Iterator<Item = Rect> {
    let rows = photocraft_compose::band_rows_for(area.width(), 64);
    (area.y0..area.y1).step_by(rows.unsigned_abs() as usize).map(move |y| Rect::new(area.x0, y, area.x1, y.saturating_add(rows).min(area.y1)))
}

/// `layers` without those that paint nothing over `area`, and the layers clipped to them. Left in,
/// one with a blend mode or the like would send a Lab map through the RGB compositor, which clips
/// its colours.
fn painting(layers: &[Layer], area: Rect) -> Vec<Layer> {
    let mut out = Vec::new();
    let mut base_dropped = false;
    let mut layers = layers.iter().peekable();
    while let Some(layer) = layers.next() {
        if layer.clipped && base_dropped {
            continue;
        }
        let mut layer = layer.clone();
        if let LayerContent::Group(g) = &mut layer.content {
            g.children = painting(&g.children, area);
        }
        let has_clipped = !layer.clipped && layers.peek().is_some_and(|next| next.clipped);
        let nothing = paints_nothing(&layer, area, has_clipped);
        if !layer.clipped {
            base_dropped = nothing;
        }
        if !nothing {
            out.push(layer);
        }
    }
    out
}

/// Whether `layer` adds nothing to a composite over `area`, whatever lies beneath it.
fn paints_nothing(layer: &Layer, area: Rect, has_clipped: bool) -> bool {
    if !layer.visible {
        return true;
    }
    // An artboard paints its background whatever its own settings, and with Transparency Shapes
    // Layer off, effects and knockout need no pixels.
    if matches!(&layer.content, LayerContent::Group(g) if g.artboard.is_some()) || !layer.advanced.transparency_shapes {
        return false;
    }
    // Layers clipped to a base show whatever its Fill, and a shape's stroke stays.
    let no_fill = layer.fill_opacity <= 0.0
        && !has_clipped
        && !photocraft_compose::split_layer_fill(layer)
        && layer.effects.items.is_empty()
        && layer.advanced.knockout == Knockout::None;
    let empty = match &layer.content {
        LayerContent::Raster(s) => layer.video.is_none() && layer.frame.is_none() && s.default_is_clear() && s.covered_bounds().is_empty(),
        LayerContent::Group(g) => layer.frame.is_none() && g.frame_stroke.is_none() && g.children.is_empty(),
        _ => false,
    };
    // A frame's stroke lies over its masked content. Effects don't: a mask that hides them rather
    // than shaping them still hides them where it hides the layer.
    let masked_out = || {
        photocraft_compose::shape_split::frame_shape(layer).is_none()
            && layer.mask.as_ref().filter(|m| m.enabled && m.feather <= 0.0).is_some_and(|m| {
                let mut values = Vec::new();
                bands(area).all(|band| {
                    m.values_into(band, &mut values);
                    values.iter().all(|&v| v <= 0.0)
                })
            })
    };
    layer.opacity <= 0.0 || no_fill || empty || masked_out()
}

/// Resolves inputs that live outside the target layer: Displace's map (`mapPath`, or
/// `mapDocument` index with optional `mapLayer` id), and the alpha channel Lens Blur reads its
/// depth from (`depthChannel`, an index or a name).
pub(crate) fn resolve(s: &Session, fp: &mut FilterParams, p: &Value) -> Result<()> {
    if let FilterParams::LensBlur { depth: DepthSource::Channel, depth_map, .. } = fp {
        let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
        let channel = p
            .get("depthChannel")
            .ok_or_else(|| EngineError::Other("Lens Blur: `depthMap` channel needs `depthChannel` (an alpha channel's index or name)".into()))?;
        let surface = crate::edit_menu_cmds::channel_mask(doc, channel)
            .ok_or_else(|| EngineError::Other(format!("Lens Blur: the document has no alpha channel {channel}")))?;
        *depth_map = Some(Arc::new(algo::Image::read(surface, doc.bounds())));
        return Ok(());
    }
    let FilterParams::Displace { map, map_8bit, .. } = fp else { return Ok(()) };
    if map.is_some() {
        return Ok(());
    }
    let layer = p.get("mapLayer").and_then(Value::as_u64);
    let img = if let Some(path) = map_path(p) {
        map_from_path(path, layer)?
    } else if let Some(d) = map_document(p) {
        let docs = s.documents();
        let found = match d {
            Value::String(name) => docs.iter().find(|ds| ds.doc.name == *name || ds.path.as_deref() == Some(name.as_str())),
            other => other.as_u64().and_then(|k| docs.get(k as usize)),
        };
        let ds = found.ok_or_else(|| EngineError::Other("displacement map document not found".into()))?;
        map_from_document(&ds.doc, layer)?
    } else {
        return Err(EngineError::Other("Displace needs a displacement map: pass `mapPath` or `mapDocument`".into()));
    };
    let (img, levels) = img.ok_or_else(|| EngineError::Other("the displacement map is empty".into()))?;
    (*map, *map_8bit) = (Some(Arc::new(img)), levels);
    Ok(())
}

/// Why running Displace with the map [`resolve`] read must stop before it edits anything: a map file
/// has to be 8 bits per channel (#29512). Only a new run asks this: an open document as the map, and
/// a smart filter already in a document (its edit and its re-render), take any depth.
pub(crate) fn displace_map_refusal(fp: &FilterParams, p: &Value) -> Result<()> {
    match (fp, map_path(p)) {
        (FilterParams::Displace { map: Some(_), map_8bit: false, .. }, Some(path)) => {
            Err(EngineError::Other(format!("Displace: the displacement map `{path}` has to be 8 bits per channel")))
        }
        _ => Ok(()),
    }
}

/// Displace's params as a request for its map: a map named in them (`mapPath` or `mapDocument`)
/// wins over the one already embedded, which is read only when none is named. Otherwise a dialog
/// or agent passing the filter's stored params back with a new map got the old map again.
pub(crate) fn displace_request(p: &Value) -> Value {
    if map_path(p).is_some() || map_document(p).is_some() { photocraft_io::smart_map::displace_without_map(p) } else { p.clone() }
}

pub(crate) fn map_path(p: &Value) -> Option<&str> {
    p.get("mapPath").and_then(Value::as_str).filter(|p| !p.is_empty())
}

/// Displace's `mapDocument`: an index or a name. Null and a negative index (the dialog's "None")
/// name no document.
pub(crate) fn map_document(p: &Value) -> Option<&Value> {
    p.get("mapDocument").filter(|d| !d.is_null() && d.as_i64().is_none_or(|i| i >= 0))
}

/// Whether Displace's `p` names the active document as its own map.
pub(crate) fn maps_by_active_document(s: &Session, p: &Value) -> bool {
    let map = match map_document(p).filter(|_| map_path(p).is_none()) {
        Some(Value::String(name)) => s.documents().iter().position(|d| d.doc.name == *name || d.path.as_deref() == Some(name.as_str())),
        Some(index) => index.as_u64().map(|k| k as usize),
        None => None,
    };
    map.is_some() && map == s.active_index()
}

/// Largest displacement-map file read (the same cap as imported presets).
const MAX_MAP_FILE_BYTES: u64 = 512 << 20;

/// Displace's map read from a file (flattened, or its `mapLayer`), and whether it is 8-bit.
fn map_from_path(path: &str, layer: Option<u64>) -> Result<Option<(algo::Image, bool)>> {
    let bytes =
        crate::allocation::read_file_within(path, MAX_MAP_FILE_BYTES).map_err(|e| EngineError::Other(format!("cannot read displacement map `{path}`: {e}")))?;
    let imported = crate::file_cmds::import(path, &bytes).map_err(|e| EngineError::Other(format!("cannot open displacement map `{path}`: {e}")))?;
    map_from_document(&imported, layer)
}

/// The session-free part of [`resolve`]: Displace's `mapPath`. Smart filters record params, not
/// the map, so their re-render reads the map again here; without it the filter passed the pixels
/// through. The path is stored in the document, so it is followed only as
/// [`crate::doc_path::resolve`] allows. `mapDocument` needs the session and is left unresolved.
pub(crate) fn resolve_map_path(fp: &mut FilterParams, p: &Value, ctl: &photocraft_raster::Interrupt) -> Result<()> {
    resolve_shape_kernel(fp, p, ctl)?;
    if let FilterParams::Displace { map, map_8bit, .. } = fp
        && map.is_none()
        && let Some(path) = map_path(p)
    {
        let file = crate::doc_path::resolve(path).map_err(|why| crate::doc_path::refusal("the displacement map", path, why))?;
        if let Some((img, levels)) = map_from_path(&file.to_string_lossy(), p.get("mapLayer").and_then(Value::as_u64))? {
            (*map, *map_8bit) = (Some(Arc::new(img)), levels);
        }
    }
    Ok(())
}

/// Rebuild a custom kernel from portable vector data for direct and Smart Filter rendering.
pub(crate) fn resolve_shape_kernel(fp: &mut FilterParams, p: &Value, ctl: &photocraft_raster::Interrupt) -> Result<()> {
    let FilterParams::CustomShapeBlur { radius, kernel } = fp else { return Ok(()) };
    ctl.check().map_err(|_| EngineError::Cancelled)?;
    // Preserve Shape Blur's existing radius ceiling before rasterizing an O(r²) kernel.
    if !radius.is_finite() || !(0.0..=1000.0).contains(radius) {
        return Err(EngineError::Other("Shape Blur radius must be finite and at most 1000".into()));
    }
    let value = p.get("shapePath").ok_or_else(|| EngineError::Other("Shape Blur needs an installed shape or shapePath".into()))?;
    let path = crate::vector_cmds::parse_path(value).map_err(|why| EngineError::Other(format!("Shape Blur: {why}")))?;
    if path.is_empty() || path.control_bounds().is_none() {
        return Err(EngineError::Other("Shape Blur needs a nonempty shape".into()));
    }
    let ri = radius.ceil() as i32;
    let size = ri.saturating_mul(2).saturating_add(1);
    let fitted = crate::presets::shapes::fit(&path, [0.0, 0.0, f64::from(size), f64::from(size)], true);
    if fitted
        .subpaths
        .iter()
        .flat_map(|sub| &sub.knots)
        .flat_map(|knot| [knot.anchor, knot.in_ctrl, knot.out_ctrl])
        .any(|p| !p.x.is_finite() || !p.y.is_finite())
    {
        return Err(EngineError::Other("Shape Blur's selected shape has nonfinite geometry".into()));
    }
    let rect = Rect::new(0, 0, size, size);
    // The coverage buffer is size² floats (16 MB at radius 1000): admit it before allocating.
    let side = u64::try_from(size).unwrap_or(0);
    let _working = photocraft_raster::memory::try_reserve_operation(side.saturating_mul(side).saturating_mul(4)).map_err(EngineError::Other)?;
    let data = photocraft_vector::path_coverage_with(&fitted, rect, ctl).ok_or(EngineError::Cancelled)?;
    if data.len() != (size as usize).saturating_mul(size as usize) || !data.iter().any(|v| *v > 0.0) {
        return Err(EngineError::Other("Shape Blur's selected shape has no coverage".into()));
    }
    *kernel = Some(Arc::new(algo::Image { rect, ch: 1, data }));
    Ok(())
}

/// Resolves inputs read from the target layer itself: the layer mask as Lens Blur depth.
pub(crate) fn resolve_in_layer(fp: &mut FilterParams, layer: &Layer, bounds: Rect) {
    if let FilterParams::LensBlur { depth: DepthSource::LayerMask, depth_map, .. } = fp
        && depth_map.is_none()
        && let Some(m) = &layer.mask
    {
        *depth_map = Some(Arc::new(algo::Image::read(&m.surface, bounds)));
    }
}

fn relight_bad(msg: &str) -> EngineError {
    EngineError::BadParams { cmd: "filter.render.relight".into(), msg: msg.into() }
}

fn relight_num(p: &Value, key: &str, default: f32, min: f32, max: f32) -> Result<f32> {
    match p.get(key) {
        None => Ok(default),
        Some(Value::Number(n)) => {
            let Some(x) = n.as_f64() else {
                return Err(relight_bad(&format!("\"{key}\" must be a finite number")));
            };
            let x = x as f32;
            if !x.is_finite() {
                return Err(relight_bad(&format!("\"{key}\" must be finite")));
            }
            if x < min || x > max {
                return Err(relight_bad(&format!("\"{key}\" must be in {min}..{max}")));
            }
            Ok(x)
        }
        Some(_) => Err(relight_bad(&format!("\"{key}\" must be a number"))),
    }
}

fn validate_relight(p: &Value) -> Result<()> {
    if p.is_null() {
        return Err(relight_bad("params must be a JSON object"));
    }
    if !p.is_object() {
        return Err(relight_bad("params must be a JSON object"));
    }
    relight_num(p, "angle", 45.0, -180.0, 180.0)?;
    relight_num(p, "elevation", 40.0, 0.0, 90.0)?;
    relight_num(p, "intensity", 40.0, 0.0, 100.0)?;
    relight_num(p, "ambient", 55.0, 0.0, 100.0)?;
    relight_num(p, "warmth", 0.0, -100.0, 100.0)?;
    relight_num(p, "softness", 25.0, 1.0, 100.0)?;
    Ok(())
}

fn relight_enabled(s: &Session) -> std::result::Result<(), String> {
    crate::filters::has_filterable_layer(s)?;
    if crate::channel_cmds::edits_channel(s) {
        return Ok(());
    }
    let l = crate::active_layer_of(s)?;
    let locks = s.active().ok_or("no document open")?.doc.effective_locks(l.id);
    if locks.pixels || locks.all { Err(format!("the layer \"{}\" is locked", l.name)) } else { Ok(()) }
}

fn run_relight(s: &mut Session, p: &Value) -> Result<Value> {
    validate_relight(p)?;
    crate::filters::run_filter(s, "filter.render.relight", p)
}

/// Filter > Video > NTSC Colors' id.
pub(crate) const NTSC_COLORS: &str = "filter.video.ntscColors";

/// Filter > Other > HSB/HSL's id.
pub(crate) const HSB_HSL: &str = "filter.other.hsbHsl";

/// The target rules of the filters that need every colour channel (#30256, #30244). Both are refused on a single
/// targeted colour channel; NTSC Colors also on a targeted alpha channel, HSB/HSL also on a targeted layer mask. Every
/// other target (two colour channels, the Quick Mask, a smart filter's mask, and the channel or mask each filter
/// doesn't refuse) keeps today's behaviour. Last Filter is judged as the filter it repeats, on the target that filter
/// gets. `None` when the rule doesn't apply.
pub(crate) fn colour_target_enabled(s: &Session, id: &str, p: &Value) -> Option<std::result::Result<(), String>> {
    use crate::channel_cmds::Target;
    let (filter, p) = match crate::filters::repeat_last_filter(s, id, p) {
        Some((filter, repeated)) => {
            let injected = crate::channel_cmds::inject_target(s, &filter, repeated);
            (filter, injected)
        }
        None => (id.to_string(), p.clone()),
    };
    if !matches!(filter.as_str(), NTSC_COLORS | HSB_HSL) {
        return None;
    }
    let needs = if filter == HSB_HSL { "needs all three colour channels" } else { "needs every colour channel" };
    let refuse = || Some(Err(needs.to_string()));
    match crate::channel_cmds::target_of(&p) {
        Target::Alpha(_) if filter == NTSC_COLORS => refuse(),
        Target::Mask if filter == HSB_HSL => refuse(),
        Target::Pixels if crate::color_channels::target(s, &p).ok().flatten().is_some_and(|colors| colors.len() == 1) => refuse(),
        _ => None,
    }
}

macro_rules! cmd {
    ($id:literal, $label:literal, [$($m:literal),*], $params:literal) => {
        CommandSpec {
            id: $id,
            label: $label,
            menu: &[$($m),*],
            shortcut: None,
            params: $params,
            enabled: crate::filters::has_filterable_layer,
            run: |s, p| crate::filters::run_filter(s, $id, p),
            journal: true,
        }
    };
}

/// The command specs of this batch.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        // Pixelate
        cmd!(
            "filter.pixelate.colorHalftone",
            "Color Halftone…",
            ["Filter", "Pixelate"],
            r##"{"maxRadius":4..127=8,"channel1":-10000..10000=108,"channel2":-10000..10000=162,"channel3":-10000..10000=90,"channel4":-10000..10000=45}"##
        ),
        cmd!("filter.pixelate.crystallize", "Crystallize…", ["Filter", "Pixelate"], r##"{"cellSize":3..300=10,"seed":u32=0}"##),
        cmd!("filter.pixelate.facet", "Facet", ["Filter", "Pixelate"], "{}"),
        cmd!("filter.pixelate.fragment", "Fragment", ["Filter", "Pixelate"], "{}"),
        cmd!(
            "filter.pixelate.mezzotint",
            "Mezzotint…",
            ["Filter", "Pixelate"],
            r##"{"type":"fineDots|mediumDots|grainyDots|coarseDots|shortLines|mediumLines|longLines|shortStrokes|mediumStrokes|longStrokes","seed":u32=0}"##
        ),
        cmd!("filter.pixelate.pointillize", "Pointillize…", ["Filter", "Pixelate"], r##"{"cellSize":3..300=5,"seed":u32=0,"background":json}"##),
        // Stylize
        cmd!("filter.stylize.diffuse", "Diffuse…", ["Filter", "Stylize"], r##"{"mode":"normal|darkenOnly|lightenOnly|anisotropic","seed":u32=0}"##),
        cmd!(
            "filter.stylize.extrude",
            "Extrude…",
            ["Filter", "Stylize"],
            r##"{"type":"blocks|pyramids","size":2..255=30,"depth":1..255=30,"depthMode":"random|levelBased","solidFrontFaces":bool,"maskIncompleteBlocks":bool,"seed":u32=0}"##
        ),
        cmd!(
            "filter.stylize.oilPaint",
            "Oil Paint…",
            ["Filter", "Stylize"],
            r##"{"stylization":0.1..10=4,"cleanliness":0..10=5,"scale":0.1..10=1,"bristleDetail":0..10=5,"lighting":bool=true,"angle":-360..360=-60,"shine":0..10=1} (angle takes whole degrees)"##
        ),
        cmd!(
            "filter.stylize.tiles",
            "Tiles…",
            ["Filter", "Stylize"],
            r##"{"count":1..99=10,"maxOffset":1..99=10,"fill":"background|foreground|inverse|unaltered","seed":u32=0,"foreground":json,"background":json}"##
        ),
        cmd!("filter.stylize.traceContour", "Trace Contour…", ["Filter", "Stylize"], r##"{"level":0..255=128,"edge":"lower|upper"="upper"}"##),
        cmd!("filter.stylize.wind", "Wind…", ["Filter", "Stylize"], r##"{"method":"wind|blast|stagger","direction":"fromRight|fromLeft","seed":u32=0}"##),
        // Distort
        cmd!(
            "filter.distort.displace",
            "Displace…",
            ["Filter", "Distort"],
            r##"{"horizontal":-999..999=10,"vertical":-999..999=10,"fit":"stretch|tile","undefinedAreas":"repeat|wrap","mapDocument":doc,"mapPath":text,"mapLayer":json}"##
        ),
        cmd!("filter.distort.shear", "Shear…", ["Filter", "Distort"], r##"{"amount":-100..100=0,"undefinedAreas":"wrap|repeat","points":json}"##),
        cmd!(
            "filter.distort.zigZag",
            "ZigZag…",
            ["Filter", "Distort"],
            r##"{"amount":-100..100=10,"ridges":0..20=5,"style":"pondRipples|outFromCenter|aroundCenter"}"##
        ),
        // Render
        cmd!(
            "filter.render.clouds",
            "Clouds",
            ["Filter", "Render"],
            r##"{"seed":u32=0 (0 draws new clouds on every run),"foreground":json,"background":json}"##
        ),
        cmd!(
            "filter.render.differenceClouds",
            "Difference Clouds",
            ["Filter", "Render"],
            r##"{"seed":u32=0 (0 draws new clouds on every run),"foreground":json,"background":json}"##
        ),
        cmd!(
            "filter.render.fibers",
            "Fibers…",
            ["Filter", "Render"],
            r##"{"variance":1..64=16,"strength":1..64=4,"seed":u32|i32=0 (a negative seed is its 32-bit pattern, as actions record it),"foreground":json,"background":json}"##
        ),
        cmd!(
            "filter.render.lensFlare",
            "Lens Flare…",
            ["Filter", "Render"],
            r##"{"brightness":10..300=100,"centerX":0..1=0.5,"centerY":0..1=0.5,"lens":"zoom|prime35|prime105|moviePrime"} (normalized centre: 0..1 is the canvas; agents and actions may pass values outside it, which place the flare off the canvas unclamped)"##
        ),
        cmd!(
            "filter.render.lightingEffects",
            "Lighting Effects…",
            ["Filter", "Render"],
            r##"{"lightType":"spot|point|infinite","intensity":-100..100=75,"lightX":0..1=0.25,"lightY":0..1=0.2,"lightZ":0..2=0.6,"targetX":0..1=0.5,"targetY":0..1=0.55,"cone":1..89=45,"hotspot":0..100=50,"angle":-180..180=135,"elevation":0..90=45,"gloss":-100..100=0,"metallic":-100..100=0,"exposure":-100..100=0,"ambience":-100..100=8,"texture":"none|red|green|blue|alpha|luminance","height":0..100=50,"whiteIsHigh":bool=true,"radius":0.01..10=0.8,"color":color,"lights":json}"##
        ),
        CommandSpec {
            id: "filter.render.relight",
            label: "Relight…",
            menu: &["Filter", "Render"],
            shortcut: None,
            params: r##"{"angle":-180..180=45,"elevation":0..90=40,"intensity":0..100=40,"ambient":0..100=55,"warmth":-100..100=0,"softness":1..100=25}"##,
            enabled: relight_enabled,
            run: run_relight,
            journal: true,
        },
        // Noise
        cmd!(
            "filter.noise.reduceNoise",
            "Reduce Noise…",
            ["Filter", "Noise"],
            r##"{"strength":0..10=6,"preserveDetails":0..100=60,"reduceColorNoise":0..100=45,"sharpenDetails":0..100=25,"removeJpegArtifact":bool}"##
        ),
        // Blur
        cmd!(
            "filter.blur.smartBlur",
            "Smart Blur…",
            ["Filter", "Blur"],
            r##"{"radius":0.1..100=3,"threshold":0.1..100=25,"quality":"low|medium|high"="low","mode":"normal|edgeOnly|overlayEdge"}"##
        ),
        cmd!(
            "filter.blur.lensBlur",
            "Lens Blur…",
            ["Filter", "Blur"],
            r##"{"radius":0..100=15,"shape":"hexagon|triangle|square|pentagon|heptagon|octagon","bladeCurvature":0..100=0,"rotation":0..360=0,"depthMap":"none|transparency|layerMask|channel","depthChannel":index|name?,"focalDistance":0..255=0,"invert":bool,"brightness":0..100=0,"threshold":0..255=255,"noise":0..100=0,"distribution":"uniform|gaussian","monochromatic":bool,"seed":u32=0}"##
        ),
        cmd!(
            "filter.blur.shapeBlur",
            "Shape Blur…",
            ["Filter", "Blur"],
            r##"{"radius":5..1000=10,"shape":"circle|ring|square|diamond|triangle|hexagon|star|heart|cross","shapeId":str?,"shapeName":str?,"shapePath":json?,"shapeOriginType":9? (recorded ATN metadata)} (custom shape: exact installed id, name, or portable path; ids never fall back to names)"##
        ),
        // Blur Gallery
        cmd!(
            "filter.blurGallery.tiltShift",
            "Tilt-Shift…",
            ["Filter", "Blur Gallery"],
            r##"{"blur":0..500=15,"centerX":0..1=0.5,"centerY":0..1=0.5,"angle":-90..90=0,"focus":0..1=0.1,"transition":0.01..1=0.15,"pinSpace":"object|canvas"?}"##
        ),
        cmd!(
            "filter.blurGallery.irisBlur",
            "Iris Blur…",
            ["Filter", "Blur Gallery"],
            r##"{"blur":0..500=15,"centerX":0..1=0.5,"centerY":0..1=0.5,"radiusX":0.01..1=0.35,"radiusY":0.01..1=0.25,"angle":-180..180=0,"roundness":0..100=0,"feather":0..0.99=0.5,"pins":json,"pinSpace":"object|canvas"?}"##
        ),
        cmd!(
            "filter.blurGallery.fieldBlur",
            "Field Blur…",
            ["Filter", "Blur Gallery"],
            r##"{"blur":0..500=15,"centerX":0..1=0.5,"centerY":0..1=0.5,"pins":json,"pinSpace":"object|canvas"?}"##
        ),
        cmd!(
            "filter.blurGallery.spinBlur",
            "Spin Blur…",
            ["Filter", "Blur Gallery"],
            r##"{"blurAngle":0..360=15,"centerX":0..1=0.5,"centerY":0..1=0.5,"radiusX":0.01..1=0.3,"radiusY":0.01..1=0.3,"angle":-180..180=0,"strobeStrength":0..100=0,"strobeFlashes":1..100=4,"strobeFlashDuration":0..20=1,"pins":json,"pinSpace":"object|canvas"?}"##
        ),
        cmd!(
            "filter.blurGallery.pathBlur",
            "Path Blur…",
            ["Filter", "Blur Gallery"],
            r##"{"speedPercent":0..500=50,"taper":0..100=0,"strobeStrength":0..100=0,"strobeFlashes":1..100=4,"startX":0..1=0.2,"startY":0..1=0.5,"endX":0..1=0.8,"endY":0..1=0.5,"paths":json,"speed":0..500? (in pixels; speedPercent goes first),"pinSpace":"object|canvas"?}"##
        ),
        // Other
        cmd!("filter.other.custom", "Custom…", ["Filter", "Other"], r##"{"kernel":int[25],"scale":1..9999=1,"offset":-9999..9999=0}"##),
        cmd!("filter.other.hsbHsl", "HSB/HSL", ["Filter", "Other"], r##"{"inputMode":"rgb|hsb|hsl","rowOrder":"hsb|hsl|rgb"}"##),
        // Video
        cmd!(
            "filter.video.deInterlace",
            "De-Interlace…",
            ["Filter", "Video"],
            r##"{"eliminate":"oddFields|evenFields","createBy":"interpolation|duplication"}"##
        ),
        cmd!("filter.video.ntscColors", "NTSC Colors", ["Filter", "Video"], "{}"),
    ]
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod path_strobe_cmd_tests {
    use photocraft_doc::LayerContent;
    use serde_json::json;

    const ID: &str = "filter.blurGallery.pathBlur";

    #[test]
    fn path_blur_strobe_params_defaults_rounding_and_bounds() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 32, "height": 16, "background": "black"})).unwrap();

        let default_reply = s.execute(ID, json!({})).unwrap();
        assert_eq!(default_reply["filter"]["strobeStrength"], json!(0));
        assert_eq!(default_reply["filter"]["strobeFlashes"], json!(4));

        let rounded = s.execute(ID, json!({"strobeStrength": 33.6, "strobeFlashes": 7.4})).unwrap();
        assert_eq!(rounded["filter"]["strobeStrength"], json!(34));
        assert_eq!(rounded["filter"]["strobeFlashes"], json!(7));

        for bad in [json!({"strobeStrength": -1}), json!({"strobeStrength": 101}), json!({"strobeFlashes": 0}), json!({"strobeFlashes": 101})] {
            assert!(s.execute(ID, bad.clone()).is_err(), "expected {bad} to be rejected");
        }
    }

    #[test]
    fn path_blur_smart_filter_keeps_strobe_values_across_save_and_edit() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 32, "height": 16, "background": "black"})).unwrap();
        s.execute("filter.convertForSmartFilters", json!({})).unwrap();
        s.execute(ID, json!({"speed": 48, "strobeStrength": 50, "strobeFlashes": 6})).unwrap();

        let file = photocraft_format::save_to_bytes(&s.active().unwrap().doc, &Default::default()).unwrap();
        let doc = photocraft_format::load_from_bytes(&file).unwrap();
        let LayerContent::Smart(smart) = &doc.layers[0].content else { panic!("expected smart object") };
        assert_eq!(smart.smart_filters[0].params["strobeStrength"], json!(50));
        assert_eq!(smart.smart_filters[0].params["strobeFlashes"], json!(6));

        s.execute("layer.smartFilter.setParams", json!({"index": 0, "params": {"speed": 48, "strobeStrength": 100, "strobeFlashes": 2}})).unwrap();
        let LayerContent::Smart(edited) = &s.active().unwrap().doc.layers[0].content else { panic!("expected smart object") };
        assert_eq!(edited.smart_filters[0].params["strobeStrength"], json!(100));
        assert_eq!(edited.smart_filters[0].params["strobeFlashes"], json!(2));
    }
}
