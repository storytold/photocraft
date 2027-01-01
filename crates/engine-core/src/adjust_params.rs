//! Full parameter sets for the per-pixel adjustment kinds, shared by the destructive
//! `image.adjustments.*` commands, `layer.newAdjustmentLayer.*` and `layer.setAdjustment`.
//!
//! [`from_params`] reads params over a base adjustment (missing keys keep the base's value, so a
//! partial update only changes what it names) and [`to_params`] writes the complete set back, so
//! `from_params(kind, &to_params(a), None, mode) == a`. Values out of range are clamped like
//! Photoshop's fields; a key of the wrong type is an error.
//!
//! Units: Levels and Curves in 0–255 levels; percentages for the rest (as in Photoshop's dialogs);
//! colours as `"#rrggbb"` or `[r, g, b]` in 0–1.

use std::{
    collections::{HashMap, hash_map::RandomState},
    hash::BuildHasher,
    sync::{LazyLock, Mutex, MutexGuard, PoisonError},
};

use photocraft_color::ColorMode;
use photocraft_doc::adjust::{
    CURVE_MAP_LEN, CurvePoint, HUE_SATURATION_COLORIZE_DEFAULTS, HUE_SATURATION_MASTER_DEFAULTS, HueRange, LevelsChannel, ToneSpace, curve_map,
    curve_map_outputs,
};
use photocraft_doc::{Adjustment, LayerId};
use photocraft_io::gradient_bake::Method;
use serde_json::{Map, Value, json};

use crate::{EngineError, Result, ToolState, doc_state::Opening};

/// Hue/Saturation and Black & White colour-range keys (storage order).
pub const HUE_RANGES: [&str; 6] = ["reds", "yellows", "greens", "cyans", "blues", "magentas"];

/// Black & White default weights (percent) for [`HUE_RANGES`].
pub const BW_DEFAULTS: [f32; 6] = [40.0, 60.0, 40.0, 60.0, 20.0, 80.0];

/// Bound on a Black & White layer's weights: far outside the panel's -200..300, only there to keep
/// a huge number finite.
const BW_WEIGHT_LIMIT: f32 = 1e6;

/// Photo Filter presets `(id, label, colour)`: common photographic filter colours.
pub const PHOTO_FILTERS: &[(&str, &str, [u8; 3])] = &[
    ("warming85", "Warming Filter (85)", [236, 138, 0]),
    ("warmingLBA", "Warming Filter (LBA)", [250, 150, 0]),
    ("warming81", "Warming Filter (81)", [235, 177, 19]),
    ("cooling80", "Cooling Filter (80)", [0, 109, 255]),
    ("coolingLBB", "Cooling Filter (LBB)", [0, 93, 255]),
    ("cooling82", "Cooling Filter (82)", [0, 181, 255]),
    ("red", "Red", [234, 26, 26]),
    ("orange", "Orange", [243, 132, 23]),
    ("yellow", "Yellow", [249, 227, 28]),
    ("green", "Green", [25, 201, 25]),
    ("cyan", "Cyan", [29, 203, 234]),
    ("blue", "Blue", [29, 53, 234]),
    ("violet", "Violet", [155, 29, 234]),
    ("magenta", "Magenta", [227, 24, 227]),
    ("sepia", "Sepia", [172, 122, 51]),
    ("deepRed", "Deep Red", [255, 0, 0]),
    ("deepBlue", "Deep Blue", [0, 34, 205]),
    ("deepEmerald", "Deep Emerald", [0, 141, 0]),
    ("deepYellow", "Deep Yellow", [255, 213, 0]),
    ("underwater", "Underwater", [0, 194, 177]),
];

/// Per-channel keys of Levels/Curves in each tone space (after the composite).
pub fn channel_keys(space: ToneSpace) -> &'static [&'static str] {
    match space {
        ToneSpace::Rgb => &["red", "green", "blue"],
        ToneSpace::Cmyk => &["cyan", "magenta", "yellow", "black"],
        ToneSpace::Lab => &["lightness", "a", "b"],
    }
}

/// The tone space new Levels/Curves get in a document of `mode`.
pub fn default_space(mode: ColorMode) -> ToneSpace {
    match mode {
        ColorMode::Cmyk => ToneSpace::Cmyk,
        ColorMode::Lab => ToneSpace::Lab,
        _ => ToneSpace::Rgb,
    }
}

/// Turns a Light adjustment for a document of `mode` and `depth` that does not hold Light into the
/// Brightness/Contrast layer that takes its place there, as the reference application does; the
/// warning names the settings this drops.
pub(crate) fn fit_light(adj: &mut Adjustment, mode: ColorMode, depth: photocraft_color::SampleType) -> Option<String> {
    let Adjustment::Light { contrast, .. } = *adj else { return None };
    if Adjustment::holds_light(mode, depth) {
        return None;
    }
    let loss = light_settings_loss(adj);
    *adj = Adjustment::light_as_brightness_contrast(contrast);
    loss.map(|loss| format!("Light needs an 8 or 16-bit RGB document: a Brightness/Contrast layer with the contrast was made, {loss}"))
}

/// What the Brightness/Contrast layer that takes the place of the Light layer `adj` leaves out, if anything.
fn light_settings_loss(adj: &Adjustment) -> Option<&'static str> {
    let Adjustment::Light { exposure, contrast, highlights, shadows, whites, blacks } = adj else { return None };
    let others = [exposure, highlights, shadows, whites, blacks].iter().any(|v| **v != 0.0);
    let clipped = matches!(Adjustment::light_as_brightness_contrast(*contrast), Adjustment::BrightnessContrast { contrast: kept, .. } if kept != *contrast);
    match (others, clipped) {
        (true, false) => Some("without exposure, highlights, shadows, whites and blacks"),
        (true, true) => Some("without exposure, highlights, shadows, whites and blacks, and with the contrast held at -50, its lowest there"),
        (false, true) => Some("with the contrast held at -50, its lowest there"),
        (false, false) => None,
    }
}

/// The names of the Light layers of `doc` that `test` accepts, quoted, for a warning; `None` without one.
fn light_layer_names(doc: &photocraft_doc::Document, test: impl Fn(&Adjustment) -> bool) -> Option<String> {
    let names: Vec<String> = doc
        .walk()
        .iter()
        .filter(|(_, _, l)| matches!(&l.content, photocraft_doc::LayerContent::Adjustment(adj @ Adjustment::Light { .. }) if test(adj)))
        .map(|(_, _, l)| format!("\"{}\"", l.name))
        .collect();
    (!names.is_empty()).then(|| names.join(", "))
}

/// Whether a visible layer of `layers`, groups included, is a Light layer.
pub(crate) fn holds_light_layer<'a>(layers: impl IntoIterator<Item = &'a photocraft_doc::Layer>) -> bool {
    layers.into_iter().filter(|l| l.visible).any(|l| match &l.content {
        photocraft_doc::LayerContent::Adjustment(adj) => matches!(adj, Adjustment::Light { .. }),
        photocraft_doc::LayerContent::Group(g) => holds_light_layer(&g.children),
        _ => false,
    })
}

/// What [`fit_light_layers`] will drop once `doc` is in `mode`: a warning for each kind of loss, naming the
/// Light layers it concerns.
pub(crate) fn light_loss(doc: &photocraft_doc::Document, mode: ColorMode) -> Vec<String> {
    if Adjustment::holds_light(mode, doc.depth) {
        return Vec::new();
    }
    let mut kinds: Vec<&'static str> = Vec::new();
    for (_, _, l) in doc.walk() {
        if let photocraft_doc::LayerContent::Adjustment(adj) = &l.content
            && let Some(loss) = light_settings_loss(adj)
            && !kinds.contains(&loss)
        {
            kinds.push(loss);
        }
    }
    kinds
        .into_iter()
        .filter_map(|loss| {
            let names = light_layer_names(doc, |adj| light_settings_loss(adj) == Some(loss))?;
            Some(format!("Light needs an 8 or 16-bit RGB document: {names} became Brightness/Contrast with the contrast, {loss}"))
        })
        .collect()
}

/// What a change of `doc` to 32 bits says about its Light layers, which it removes, with the look of the visible ones merged into any pixels beneath.
pub(crate) fn light_merged(doc: &photocraft_doc::Document) -> Option<String> {
    let names = light_layer_names(doc, |_| true)?;
    Some(format!("a 32-bit document holds no Light layers: {names} removed; pixels beneath a visible one keep its look"))
}

/// [`fit_light`] for every layer of `doc` after its colour mode or bit depth changed.
pub(crate) fn fit_light_layers(doc: &mut photocraft_doc::Document) {
    fn walk<'a>(layers: impl IntoIterator<Item = &'a mut photocraft_doc::Layer>, mode: ColorMode, depth: photocraft_color::SampleType) {
        for l in layers {
            match &mut l.content {
                photocraft_doc::LayerContent::Adjustment(adj) => {
                    fit_light(adj, mode, depth);
                }
                photocraft_doc::LayerContent::Group(g) => walk(&mut g.children, mode, depth),
                _ => {}
            }
        }
    }
    let (mode, depth) = (doc.mode, doc.depth);
    if !Adjustment::holds_light(mode, depth)
        && doc.walk().iter().any(|(_, _, l)| matches!(l.content, photocraft_doc::LayerContent::Adjustment(Adjustment::Light { .. })))
    {
        walk(&mut doc.layers, mode, depth);
    }
}

/// The neutral adjustment of `kind` (what "Reset to defaults" restores).
pub fn default_for(kind: &str, mode: ColorMode) -> Result<Adjustment> {
    from_params(kind, &json!({}), None, mode)
}

/// The persistent pixel swatches used by destructive Gradient Map, even while a mask, an alpha
/// channel, a spot channel or an ink has its own colors.
pub fn gradient_map_swatches(tools: &ToolState) -> [[f32; 3]; 2] {
    let pair = if tools.mask_swatches_active() { tools.other_colors } else { tools.outer_pair().0 };
    pair.map(|[r, g, b, _]| [r, g, b])
}

/// The destructive Gradient Map default, stored as a fixed Classic source with Smoothness 100.
pub fn gradient_map_default_source([foreground, background]: [[f32; 3]; 2]) -> Value {
    json!({"stops": [[0, hex(foreground)], [1, hex(background)]], "midpoints": [0.5], "smoothness": 1.0, "method": "classic"})
}

/// Fills an omitted map without overriding explicit stops or an explicit source, including `source: null`.
pub fn supply_gradient_map_source(params: &mut Value, source: impl FnOnce() -> Value) {
    if (params.is_object() || params.is_null()) && params.get("source").is_none() && params.get("stops").is_none_or(Value::is_null) {
        params["source"] = source();
    }
}

/// The Properties reset keeps a Grain layer's seed, including an explicitly set zero.
pub(crate) fn defaults_for_layer(kind: &str, base: &Adjustment, mode: ColorMode) -> Result<Adjustment> {
    let mut defaults = default_for(kind, mode)?;
    if let (Adjustment::Grain { seed: original, .. }, Adjustment::Grain { seed, .. }) = (base, &mut defaults) {
        *seed = *original;
    }
    Ok(defaults)
}

/// The Grain seeds handed out since the app started: each is the previous one plus one, from a start
/// that differs per run (#25442).
struct GrainSeeds {
    last: i32,
    /// The seed a layer's first edit got, so its previews and the commit agree. A file keeps its layer ids, so the
    /// key has the opening: the same layer in a copy, or opened again, takes its own seed.
    first_edits: HashMap<(Opening, LayerId), i32>,
}

impl GrainSeeds {
    fn lock() -> MutexGuard<'static, Self> {
        static SEEDS: LazyLock<Mutex<GrainSeeds>> = LazyLock::new(|| {
            let last = (RandomState::new().hash_one(0u8) % i32::MAX as u64) as i32;
            Mutex::new(GrainSeeds { last, first_edits: HashMap::new() })
        });
        SEEDS.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The next seed, 1 after the largest one; 0 is left to the layers that never got one.
    fn next(&mut self) -> i32 {
        self.last = self.last.checked_add(1).unwrap_or(1);
        self.last
    }

    fn for_first_edit(&mut self, layer: (Opening, LayerId)) -> i32 {
        if let Some(seed) = self.first_edits.get(&layer) {
            return *seed;
        }
        let seed = self.next();
        self.first_edits.insert(layer, seed);
        seed
    }
}

/// The seed a visible Grain adjustment still needs.
fn missing_grain_seed(adjustment: &mut Adjustment) -> Option<&mut Option<i32>> {
    match adjustment {
        Adjustment::Grain { amount, seed, .. } if *amount > 0.0 && seed.is_none() => Some(seed),
        _ => None,
    }
}

/// Gives the Grain adjustment of a new layer the next seed, unless it has one or adds no grain.
pub fn assign_grain_seed(adjustment: &mut Adjustment) {
    if let Some(seed) = missing_grain_seed(adjustment) {
        *seed = Some(GrainSeeds::lock().next());
    }
}

/// Apply serialized Properties values, preserving imported Curves points in live previews.
/// Grain also uses this for command edits so the preview and commit share the layer seed.
pub fn layer_from_params(kind: &str, p: &Value, base: &Adjustment, mode: ColorMode, layer: (Opening, LayerId)) -> Result<Adjustment> {
    let mut next = from_params(kind, p, Some(base), mode)?;
    // The first edit that turns the grain on picks the layer's seed.
    if matches!(base, Adjustment::Grain { amount, .. } if *amount <= 0.0)
        && let Some(seed) = missing_grain_seed(&mut next)
    {
        *seed = Some(GrainSeeds::lock().for_first_edit(layer));
    }
    Ok(next)
}

/// Tone params for a gray plane target: drop RGB, CMYK and Lab component records so only the
/// composite (or `gray` alias) can affect the plane. Hidden colour curves must stay neutral (#5335).
pub fn gray_tone_params(p: &Value) -> Value {
    match p {
        Value::Object(m) => {
            let mut o = Map::new();
            for (k, v) in m {
                if !matches!(
                    k.as_str(),
                    "red" | "green" | "blue" | "cyan" | "magenta" | "yellow" | "black" | "lightness" | "a" | "b" | CURVES_GRAY_PICK_MIDPOINTS
                ) {
                    o.insert(k.clone(), v.clone());
                }
            }
            Value::Object(o)
        }
        other => other.clone(),
    }
}

/// The params key the app's own Curves editors (the Properties panel, the Curves dialog) set to
/// `true`: their curves are ones the engine wrote (a file's 17 to 19 points, an eyedropper's anchor
/// at hundredths of a level), with the points the editor adds held to 16 already, so
/// [`from_command_params`] reads them by the serialized rules instead of refusing or truncating them.
pub const SERIALIZED_CURVES: &str = "__serialized";

/// The private Curves parameter carrying the inputs of midpoints placed by a gray pick.
pub const CURVES_GRAY_PICK_MIDPOINTS: &str = "__grayPickMidpoints";

/// [`from_params`] for the params a command was given (a script, an action step or an MCP call): a
/// Curves point array is first read by the reference's rules ([`CurveSource::Params`]: 2 to 16
/// points, fractions truncated, the later of two equal inputs wins). Params the engine serialized
/// itself, or that carry [`SERIALIZED_CURVES`], go through [`from_params`] directly and keep their
/// 17 to 19 points and hundredths.
pub fn from_command_params(kind: &str, p: &Value, base: Option<&Adjustment>, mode: ColorMode) -> Result<Adjustment> {
    if kind != "curves" || p.get(SERIALIZED_CURVES).and_then(Value::as_bool) == Some(true) {
        return from_params(kind, p, base, mode);
    }
    let Some(obj) = p.as_object() else { return from_params(kind, p, base, mode) };
    let mut obj = obj.clone();
    let keys =
        ["points", "gray"].into_iter().chain([ToneSpace::Rgb, ToneSpace::Cmyk, ToneSpace::Lab].into_iter().flat_map(|s| channel_keys(s).iter().copied()));
    for key in keys {
        // A pencil map (numbers) is not a point array and keeps its own reader.
        let Some(v) = obj.get(key).filter(|v| v.as_array().and_then(|a| a.first()).is_some_and(Value::is_array)) else { continue };
        let pts = parse_curve(&format!("{kind} adjustment"), key, v, CurveSource::Params)?;
        obj.insert(key.to_string(), curve_arr(&pts));
    }
    from_params(kind, &Value::Object(obj), base, mode)
}

/// `adj` as Image › Adjustments applies it: its Vibrance has no Use Legacy control and keeps the
/// older method (#18837), whatever the params say, and its Black & White weights stay in
/// -200..300 (a layer keeps them as given, #25567).
pub fn image_adjustment(adj: Adjustment) -> Adjustment {
    match adj {
        Adjustment::BlackWhite { weights, tint } => Adjustment::BlackWhite { weights: weights.map(|w| w.clamp(-200.0, 300.0)), tint },
        Adjustment::Vibrance { vibrance, saturation, temperature, tint, .. } => {
            Adjustment::Vibrance { vibrance, saturation, temperature, tint, use_legacy: true }
        }
        other => other,
    }
}

/// Reads the adjustment of `kind` from `p` over `base` (or the kind's defaults when `base` is
/// None or of another kind). `mode` picks the Levels/Curves channel space when neither the params
/// nor the base name one.
pub fn from_params(kind: &str, p: &Value, base: Option<&Adjustment>, mode: ColorMode) -> Result<Adjustment> {
    let cmd = format!("{kind} adjustment");
    if !p.is_object() && !p.is_null() {
        return Err(bad(&cmd, "params must be an object"));
    }
    let r = Reader { cmd: &cmd, p };
    Ok(match kind {
        "invert" => Adjustment::Invert,
        "brightnessContrast" => {
            let (b0, c0, l0) = match base {
                Some(Adjustment::BrightnessContrast { brightness, contrast, legacy }) => (*brightness, *contrast, *legacy),
                _ => (0.0, 0.0, false),
            };
            let legacy = r.boolean("legacy", l0)?;
            // Use Legacy narrows Brightness to −100..100 and widens Contrast to −100..100.
            let (b_lo, b_hi, c_lo) = if legacy { (-100.0, 100.0, -100.0) } else { (-150.0, 150.0, -50.0) };
            Adjustment::BrightnessContrast { brightness: r.num("brightness", b0, b_lo, b_hi)?, contrast: r.num("contrast", c0, c_lo, 100.0)?, legacy }
        }
        "light" => {
            let [e, c, h, s, w, k] = match base {
                Some(Adjustment::Light { exposure, contrast, highlights, shadows, whites, blacks }) => {
                    [*exposure, *contrast, *highlights, *shadows, *whites, *blacks]
                }
                _ => [0.0; 6],
            };
            // A setting is a whole number, but one the edit leaves as it was (omitted, or given back unchanged)
            // keeps the value it has: a PSD can hold fractions, and changing one setting must not move the others.
            let whole = |key: &str, from: f32| -> Result<f32> {
                let v = r.num(key, from, -100.0, 100.0)?;
                Ok(if v == from { v } else { v.round() })
            };
            Adjustment::Light {
                exposure: r.num("exposure", e, -5.0, 5.0)?,
                contrast: whole("contrast", c)?,
                highlights: whole("highlights", h)?,
                shadows: whole("shadows", s)?,
                whites: whole("whites", w)?,
                blacks: whole("blacks", k)?,
            }
        }
        "threshold" => {
            let l0 = match base {
                Some(Adjustment::Threshold { level }) => level * 255.0,
                _ => 128.0,
            };
            Adjustment::Threshold { level: r.num("level", l0, 1.0, 255.0)?.round() / 255.0 }
        }
        "posterize" => {
            let l0 = match base {
                Some(Adjustment::Posterize { levels }) => *levels as f32,
                _ => 4.0,
            };
            Adjustment::Posterize { levels: r.num("levels", l0, 2.0, 255.0)?.round() as u32 }
        }
        "exposure" => {
            let (e, o, g) = match base {
                Some(Adjustment::Exposure { exposure, offset, gamma }) => (*exposure, *offset, *gamma),
                _ => (0.0, 0.0, 1.0),
            };
            Adjustment::Exposure { exposure: r.num("exposure", e, -20.0, 20.0)?, offset: r.num("offset", o, -0.5, 0.5)?, gamma: r.num("gamma", g, 0.01, 9.99)? }
        }
        "vibrance" => {
            // A new Vibrance starts with Use Legacy off (#18837).
            let (v, s, tp, tn, legacy) = match base {
                Some(Adjustment::Vibrance { vibrance, saturation, temperature, tint, use_legacy }) => {
                    (*vibrance, *saturation, *temperature, *tint, *use_legacy)
                }
                _ => (0.0, 0.0, 0.0, 0.0, false),
            };
            Adjustment::Vibrance {
                vibrance: r.num("vibrance", v, -100.0, 100.0)?,
                saturation: r.num("saturation", s, -100.0, 100.0)?,
                temperature: r.num("temperature", tp, -100.0, 100.0)?,
                tint: r.num("tint", tn, -100.0, 100.0)?,
                use_legacy: r.boolean("useLegacy", legacy)?,
            }
        }
        "hueSaturation" => hue_saturation(&r, base)?,
        "levels" => levels(&r, base, mode, read_levels_channel)?,
        "curves" => curves(&r, base, mode)?,
        "colorBalance" => {
            let (mut tones, preserve) = match base {
                Some(Adjustment::ColorBalance { shadows, midtones, highlights, preserve_luminosity }) => {
                    ([*shadows, *midtones, *highlights], *preserve_luminosity)
                }
                _ => ([[0.0; 3]; 3], true),
            };
            for (i, key) in ["shadows", "midtones", "highlights"].iter().enumerate() {
                if let Some(v) = r.numbers(key, 3)? {
                    tones[i] = [v[0], v[1], v[2]].map(|x| x.round().clamp(-100.0, 100.0));
                }
            }
            Adjustment::ColorBalance {
                shadows: tones[0],
                midtones: tones[1],
                highlights: tones[2],
                preserve_luminosity: r.boolean("preserveLuminosity", preserve)?,
            }
        }
        "blackWhite" => {
            let (mut weights, tint0) = match base {
                Some(Adjustment::BlackWhite { weights, tint }) => (*weights, *tint),
                _ => (BW_DEFAULTS, None),
            };
            // A layer keeps weights outside the panel's -200..300 as given (#25567); only
            // Image > Adjustments holds them to that range ([`image_adjustment`]).
            for (i, key) in HUE_RANGES.iter().enumerate() {
                weights[i] = r.num(key, weights[i], -BW_WEIGHT_LIMIT, BW_WEIGHT_LIMIT)?;
            }
            // Photoshop's default tint colour is a light sepia.
            let color = r.color("tintColor", tint0.unwrap_or([0.882, 0.827, 0.702]))?;
            let tint = r.boolean("tint", tint0.is_some())?.then_some(color);
            Adjustment::BlackWhite { weights, tint }
        }
        "photoFilter" => {
            let (c0, d0, p0) = match base {
                Some(Adjustment::PhotoFilter { color, density, preserve_luminosity }) => (*color, *density, *preserve_luminosity),
                _ => ([236.0 / 255.0, 138.0 / 255.0, 0.0], 0.25, true),
            };
            let preset = match p.get("filter") {
                None | Some(Value::Null) => None,
                Some(Value::String(id)) => {
                    let f = PHOTO_FILTERS.iter().find(|f| f.0 == id).ok_or_else(|| bad(&cmd, format!("unknown filter `{id}`")))?;
                    Some(f.2.map(|v| f32::from(v) / 255.0))
                }
                Some(_) => return Err(bad(&cmd, "`filter` must be a preset id")),
            };
            let color = r.color("color", preset.unwrap_or(c0))?;
            Adjustment::PhotoFilter {
                color,
                density: r.num("density", d0 * 100.0, 0.0, 100.0)? / 100.0,
                preserve_luminosity: r.boolean("preserveLuminosity", p0)?,
            }
        }
        "channelMixer" => channel_mixer(&r, p, base, mode)?,
        "gradientMap" => {
            let (stops0, rev0, dither0, source0) = match base {
                Some(Adjustment::GradientMap { stops, reverse, dither, source }) => (stops.clone(), *reverse, *dither, source.clone()),
                _ => (vec![(0.0, [0.0; 3]), (1.0, [1.0; 3])], false, false, None),
            };
            // Photoshop's gradient (#8351): unchanged, it keeps the stops already baked from it
            // (a Lab document's bake isn't reproduced from sRGB stops); changed, it is baked again.
            // Plain `stops` (or `"source": null`) replace it.
            let (mut stops, source) = match (p.get("source"), p.get("stops")) {
                (Some(Value::Null), stops) => (stops.filter(|v| !v.is_null()).map_or(Ok(stops0), |v| gradient_stops(&cmd, v))?, None),
                (Some(v), _) => {
                    let same = source0.as_ref().is_some_and(|s0| source_params(s0) == *v);
                    if same {
                        (stops0, source0)
                    } else {
                        let mut src = gradient_source(&cmd, v)?;
                        let baked = photocraft_io::gradient_bake::bake_source(&src);
                        if expand_single_stop(&mut src.stops) {
                            src.midpoints.push(0.5);
                        }
                        (baked, Some(src))
                    }
                }
                (None, None | Some(Value::Null)) => (stops0, source0),
                (None, Some(v)) => (gradient_stops(&cmd, v)?, None),
            };
            expand_single_stop(&mut stops);
            Adjustment::GradientMap { stops, reverse: r.boolean("reverse", rev0)?, dither: r.boolean("dither", dither0)?, source }
        }
        "grain" => {
            let (a0, s0, r0) = photocraft_doc::adjust::GRAIN_DEFAULTS;
            let (a0, s0, r0, seed0) = match base {
                Some(Adjustment::Grain { amount, size, roughness, seed }) => (*amount, *size, *roughness, *seed),
                _ => (a0, s0, r0, None),
            };
            let seed = r
                .get("seed")
                .map(|v| v.as_i64().and_then(|v| i32::try_from(v).ok()).ok_or_else(|| bad(&cmd, "`seed` must be a signed 32-bit integer")))
                .transpose()?
                .or(seed0);
            Adjustment::Grain {
                amount: r.num("amount", a0, 0.0, 100.0)?,
                size: r.num("size", s0, 0.0, 100.0)?,
                roughness: r.num("roughness", r0, 0.0, 100.0)?,
                seed,
            }
        }
        "selectiveColor" => crate::adjust_cmds::selective_from_params(p, base.filter(|b| matches!(b, Adjustment::SelectiveColor { .. })))?,
        "clarityDehaze" => {
            let (c, d) = match base {
                Some(Adjustment::ClarityDehaze { clarity, dehaze }) => (*clarity, *dehaze),
                _ => (0.0, 0.0),
            };
            Adjustment::ClarityDehaze { clarity: r.num("clarity", c, -100.0, 100.0)?, dehaze: r.num("dehaze", d, -100.0, 100.0)? }
        }
        "colorLookup" => crate::adjust_cmds::lookup_from_params(p, base.filter(|b| matches!(b, Adjustment::ColorLookup { .. })))?,
        "rawDevelop" => raw_develop(&cmd, p, base)?,
        other => return Err(bad("adjustment", format!("unknown adjustment kind `{other}`"))),
    })
}

/// Serialize the channel records in the Levels parameter shape, scaling their endpoints to levels.
pub(crate) fn levels_records(
    master: &LevelsChannel,
    per_channel: &[LevelsChannel; 3],
    space: ToneSpace,
    black: &LevelsChannel,
    level: impl Fn(f32) -> Value,
) -> Value {
    let record = |c: &LevelsChannel| levels_record(c, &level);
    let mut params = record(if space == ToneSpace::Lab { &per_channel[0] } else { master });
    for (key, channel) in channel_keys(space).iter().zip(per_channel.iter().chain(std::iter::once(black))) {
        params[*key] = record(channel);
    }
    params
}

/// One channel's five settings in the Levels parameter shape, its endpoints scaled by `level`.
pub(crate) fn levels_record(c: &LevelsChannel, level: &impl Fn(f32) -> Value) -> Value {
    json!({
        "inBlack": level(c.in_black), "gamma": c.gamma, "inWhite": level(c.in_white),
        "outBlack": level(c.out_black), "outWhite": level(c.out_white)
    })
}

/// Serialize editable tone records without the persistence serializer's display rounding.
/// Opening a recorded Action must not quantize accepted Levels values or point coordinates
/// before the user edits them. Pencil maps are already quantized by the checked parser.
pub fn to_dialog_params(adj: &Adjustment) -> Value {
    match adj {
        Adjustment::Levels { master, per_channel, space, black } => levels_records(master, per_channel, *space, black, |v| json!(v * 255.0)),
        Adjustment::Curves { master, per_channel, space, black, pencil: false, gray_pick_midpoints } => {
            let record = |c: &[CurvePoint]| json!(c.iter().map(|p| [p.input * 255.0, p.output * 255.0]).collect::<Vec<_>>());
            let mut params = json!({"points":record(if *space == ToneSpace::Lab { &per_channel[0] } else { master })});
            let identity = identity_curve();
            let ink = if black.len() >= 2 { black } else { &identity };
            for (key, channel) in channel_keys(*space).iter().zip(per_channel.iter().chain(std::iter::once(ink))) {
                params[*key] = record(channel);
            }
            write_gray_pick_midpoints(&mut params, *space, *gray_pick_midpoints);
            params
        }
        _ => to_params(adj),
    }
}

/// The complete parameter set of `adj` (the inverse of [`from_params`]).
pub fn to_params(adj: &Adjustment) -> Value {
    match adj {
        Adjustment::Invert | Adjustment::Unsupported { .. } => json!({}),
        Adjustment::BrightnessContrast { brightness, contrast, legacy } => json!({"brightness": brightness, "contrast": contrast, "legacy": legacy}),
        Adjustment::Light { exposure, contrast, highlights, shadows, whites, blacks } => {
            json!({"exposure": exposure, "contrast": contrast, "highlights": highlights, "shadows": shadows, "whites": whites, "blacks": blacks})
        }
        Adjustment::Threshold { level } => json!({"level": (level * 255.0).round()}),
        Adjustment::Posterize { levels } => json!({"levels": levels}),
        Adjustment::Exposure { exposure, offset, gamma } => json!({"exposure": exposure, "offset": offset, "gamma": gamma}),
        Adjustment::Vibrance { vibrance, saturation, temperature, tint, use_legacy } => {
            json!({"vibrance": vibrance, "saturation": saturation, "temperature": temperature, "tint": tint, "useLegacy": use_legacy})
        }
        Adjustment::HueSaturation { hue, saturation, lightness, colorize, ranges, inactive } => {
            let mut v = json!({"hue": hue, "saturation": saturation, "lightness": lightness, "colorize": colorize});
            // Both sets by name (#14747); the hidden one only once it was set.
            let set = |[hue, saturation, lightness]: [f32; 3]| json!({"hue": hue, "saturation": saturation, "lightness": lightness});
            let (active, hidden) = if *colorize { (HUE_SAT_COLORIZE_KEY, HUE_SAT_MASTER_KEY) } else { (HUE_SAT_MASTER_KEY, HUE_SAT_COLORIZE_KEY) };
            v[active] = set([*hue, *saturation, *lightness]);
            if let Some(other) = inactive {
                v[hidden] = set(*other);
            }
            for (key, r) in HUE_RANGES.iter().zip(ranges.iter()) {
                v[*key] = json!({"hue": r.hue, "saturation": r.saturation, "lightness": r.lightness, "range": r.bounds});
            }
            v
        }
        Adjustment::Levels { master, per_channel, space, black } => {
            let mut v = levels_obj(master);
            for (key, c) in channel_keys(*space).iter().zip([&per_channel[0], &per_channel[1], &per_channel[2], black]) {
                v[*key] = levels_obj(c);
            }
            if *space == ToneSpace::Lab {
                // No composite in Lab: the top-level keys are the lightness channel.
                v = merge(levels_obj(&per_channel[0]), v);
            }
            v
        }
        Adjustment::Curves { master, per_channel, space, black, pencil, gray_pick_midpoints } => {
            let arr = |c: &[CurvePoint]| if *pencil { map_arr(c) } else { curve_arr(c) };
            let mut v = json!({"points": arr(master)});
            let ink = if black.len() >= 2 { black.clone() } else { identity_curve() };
            let chans = per_channel.iter().cloned().chain(std::iter::once(ink));
            for (key, c) in channel_keys(*space).iter().zip(chans) {
                v[*key] = arr(&c);
            }
            if *space == ToneSpace::Lab {
                v["points"] = arr(&per_channel[0]);
            }
            if *pencil {
                v["pencil"] = json!(true);
            } else {
                write_gray_pick_midpoints(&mut v, *space, *gray_pick_midpoints);
            }
            v
        }
        Adjustment::ColorBalance { shadows, midtones, highlights, preserve_luminosity } => {
            json!({"shadows": shadows, "midtones": midtones, "highlights": highlights, "preserveLuminosity": preserve_luminosity})
        }
        Adjustment::BlackWhite { weights, tint } => {
            let mut v = json!({"tint": tint.is_some(), "tintColor": hex(tint.unwrap_or([0.882, 0.827, 0.702]))});
            for (key, w) in HUE_RANGES.iter().zip(weights.iter()) {
                v[*key] = json!(w);
            }
            v
        }
        Adjustment::PhotoFilter { color, density, preserve_luminosity } => {
            json!({"color": hex(*color), "density": (density * 1000.0).round() / 10.0, "preserveLuminosity": preserve_luminosity})
        }
        Adjustment::ChannelMixer { cmyk: Some(rows), monochrome, .. } => {
            let row = |r: &[f32; 5]| json!(r.map(|x| (x * 1000.0).round() / 10.0));
            let mut v = json!({"monochrome": monochrome});
            for (key, r) in MIXER_INKS.iter().zip(rows) {
                v[*key] = row(r);
            }
            if *monochrome {
                v["gray"] = row(&rows[0]);
            }
            v
        }
        Adjustment::ChannelMixer { matrix, monochrome, cmyk: None } => {
            let row = |r: &[f32; 4]| json!(r.map(|x| (x * 1000.0).round() / 10.0));
            let mut v = json!({"red": row(&matrix[0]), "green": row(&matrix[1]), "blue": row(&matrix[2]), "monochrome": monochrome});
            if *monochrome {
                v["gray"] = row(&matrix[0]);
            }
            v
        }
        Adjustment::GradientMap { stops, reverse, dither, source } => {
            let mut v = json!({"stops": stops.iter().map(|(t, c)| json!([t, hex(*c)])).collect::<Vec<_>>(), "reverse": reverse, "dither": dither});
            if let Some(src) = source {
                v["source"] = source_params(src);
            }
            v
        }
        Adjustment::SelectiveColor { relative, adjustments } => {
            let mut v = json!({"method": if *relative { "relative" } else { "absolute" }});
            for (i, key) in crate::adjust_cmds::RANGES.iter().enumerate() {
                v[*key] = json!(adjustments[i]);
            }
            v
        }
        Adjustment::ColorLookup { tetrahedral, dither, .. } => {
            json!({"interpolation": if *tetrahedral { "tetrahedral" } else { "trilinear" }, "dither": dither})
        }
        Adjustment::ClarityDehaze { clarity, dehaze } => json!({"clarity": clarity, "dehaze": dehaze}),
        Adjustment::Grain { amount, size, roughness, seed } => {
            let mut params = json!({"amount": amount, "size": size, "roughness": roughness});
            if let Some(seed) = seed {
                params["seed"] = json!(seed);
            }
            params
        }
        // The RAW Develop Filter's params, every control by its settings key.
        Adjustment::RawDevelop { settings } => serde_json::to_value(&**settings).unwrap_or_else(|_| json!({})),
    }
}

/// The RAW Develop params `raw_params` clamps into their documented range, so a finite value outside it is taken.
const RAW_DEVELOP_CLAMPED: &[&str] = &["exposure", "sharpenDetail", "noiseLuminance", "noiseLuminanceDetail", "noiseColor", "noiseColorDetail"];

/// Refuses a RAW Develop setting `p` gives outside the range the layer command documents, as `filter.cameraRaw` refuses
/// it, and any number that doesn't fit the settings' `f32`: a stored infinity blocks later edits and the `.pcraft` save.
fn check_raw_develop_params(cmd: &str, p: &Value) -> Result<()> {
    fn finite(v: &Value) -> bool {
        match v {
            Value::Number(n) => n.as_f64().is_some_and(|n| (n as f32).is_finite()),
            Value::Array(items) => items.iter().all(finite),
            Value::Object(map) => map.values().all(finite),
            _ => true,
        }
    }
    let Some(schema) = crate::commands::find("layer.newAdjustmentLayer.rawDevelop").and_then(crate::param_schema::of) else { return Ok(()) };
    for (key, value) in p.as_object().into_iter().flatten().filter(|(_, v)| !v.is_null()) {
        let Some(param) = schema.own().params().find(|param| param.keys.iter().any(|k| k == key)) else { continue };
        if !finite(value) {
            return Err(bad(cmd, format!("`{key}` must hold finite numbers")));
        }
        if !RAW_DEVELOP_CLAMPED.contains(&key.as_str()) && !param.accepts(value) {
            return Err(bad(cmd, format!("`{key}` must be {}", param.expected())));
        }
        check_raw_develop_parts(cmd, key, value)?;
    }
    Ok(())
}

/// The ranges inside a RAW Develop object or array param, which the schema states but `Param::accepts` doesn't check:
/// each grade wheel's `sat` 0..100 and `lum` -100..100, and each colour mixer and calibration value -100..100. Only the
/// parts given are checked, so a partial wheel edit stays valid. `filter.cameraRaw` checks a new call with it too (#27257).
pub(crate) fn check_raw_develop_parts(cmd: &str, key: &str, value: &Value) -> Result<()> {
    let out_of = |v: &Value, lo: f64, hi: f64| v.as_f64().is_some_and(|n| !(lo..=hi).contains(&n));
    match key {
        "gradeShadows" | "gradeMidtones" | "gradeHighlights" | "gradeGlobal" => {
            for (part, lo, hi) in [("sat", 0.0, 100.0), ("lum", -100.0, 100.0)] {
                if value.get(part).is_some_and(|v| out_of(v, lo, hi)) {
                    return Err(bad(cmd, format!("`{key}.{part}` must be a number in {lo}..{hi}")));
                }
            }
        }
        "hslHue" | "hslSat" | "hslLum" | "calibrationHue" | "calibrationSat" => {
            if let Some(i) = value.as_array().and_then(|items| items.iter().position(|v| out_of(v, -100.0, 100.0))) {
                return Err(bad(cmd, format!("`{key}[{i}]` must be a number in -100..100")));
            }
        }
        _ => {}
    }
    Ok(())
}

/// A RAW Develop layer's settings from `p` over `base`'s (#1755): the RAW Develop Filter's params, checked against the
/// layer command's schema and read and clamped as `filter.cameraRaw` reads them (keys it doesn't know are ignored, a
/// null is not given). A point curve the params change is checked as a new filter's is; one left as the layer holds it
/// is kept, as a Smart Filter edit keeps it.
fn raw_develop(cmd: &str, p: &Value, base: Option<&Adjustment>) -> Result<Adjustment> {
    check_raw_develop_params(cmd, p)?;
    let stored = match base {
        Some(Adjustment::RawDevelop { settings }) => Some(&**settings),
        _ => None,
    };
    let mut merged = match stored.map(serde_json::to_value) {
        Some(Ok(Value::Object(map))) => map,
        _ => Map::new(),
    };
    // A grade wheel given in part (`{"gradeShadows": {"sat": 20}}`) changes only the keys it names, as a
    // top-level key does.
    for (k, v) in p.as_object().into_iter().flatten().filter(|(_, v)| !v.is_null()) {
        match (merged.get_mut(k), v) {
            (Some(Value::Object(old)), Value::Object(new)) => {
                old.extend(new.iter().filter(|(_, v)| !v.is_null()).map(|(name, value)| (name.clone(), value.clone())));
            }
            _ => {
                merged.insert(k.clone(), v.clone());
            }
        }
    }
    let settings = crate::lens_cmds::raw_params(cmd, &Value::Object(merged))?;
    let checked = match stored {
        Some(stored) => settings.validate_changes(stored),
        None => settings.validate(),
    };
    checked.map_err(|e| bad(cmd, e))?;
    Ok(Adjustment::RawDevelop { settings: Box::new(settings) })
}

// ---------------------------------------------------------------------------------------------

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

/// Typed, clamped access to optional params.
struct Reader<'a> {
    cmd: &'a str,
    p: &'a Value,
}

impl Reader<'_> {
    fn get(&self, key: &str) -> Option<&Value> {
        self.p.get(key).filter(|v| !v.is_null())
    }

    fn num(&self, key: &str, default: f32, lo: f32, hi: f32) -> Result<f32> {
        match self.get(key) {
            None => Ok(default.clamp(lo, hi)),
            Some(v) => num_in(self.cmd, key, v, lo, hi),
        }
    }

    fn boolean(&self, key: &str, default: bool) -> Result<bool> {
        match self.get(key) {
            None => Ok(default),
            Some(Value::Bool(b)) => Ok(*b),
            Some(_) => Err(bad(self.cmd, format!("`{key}` must be true or false"))),
        }
    }

    /// An array of exactly `n` numbers.
    fn numbers(&self, key: &str, n: usize) -> Result<Option<Vec<f32>>> {
        let Some(v) = self.get(key) else { return Ok(None) };
        let a = v.as_array().filter(|a| a.len() == n).ok_or_else(|| bad(self.cmd, format!("`{key}` must be an array of {n} numbers")))?;
        a.iter().map(|x| num_in(self.cmd, key, x, -1e6, 1e6)).collect::<Result<Vec<_>>>().map(Some)
    }

    fn color(&self, key: &str, default: [f32; 3]) -> Result<[f32; 3]> {
        match self.get(key) {
            None => Ok(default),
            Some(v) => color_of(self.cmd, key, v),
        }
    }

    /// A channel object (`{"inBlack": …}`) or None.
    fn object(&self, key: &str) -> Result<Option<Reader<'_>>> {
        match self.get(key) {
            None => Ok(None),
            Some(v) if v.is_object() => Ok(Some(Reader { cmd: self.cmd, p: v })),
            Some(_) => Err(bad(self.cmd, format!("`{key}` must be an object"))),
        }
    }
}

fn num_in(cmd: &str, key: &str, v: &Value, lo: f32, hi: f32) -> Result<f32> {
    let x = v.as_f64().filter(|x| x.is_finite()).ok_or_else(|| bad(cmd, format!("`{key}` must be a number")))?;
    Ok((x as f32).clamp(lo, hi))
}

fn color_of(cmd: &str, key: &str, v: &Value) -> Result<[f32; 3]> {
    let err = || bad(cmd, format!("`{key}` must be \"#rrggbb\" or [r, g, b] in 0..1"));
    match v {
        Value::String(s) => {
            let h = s.trim_start_matches('#');
            let b = |i: usize| {
                h.get(i..i + 2).filter(|x| x.bytes().all(|c| c.is_ascii_hexdigit())).and_then(|x| u8::from_str_radix(x, 16).ok()).map(|x| f32::from(x) / 255.0)
            };
            match (h.len(), b(0), b(2), b(4)) {
                (6 | 8, Some(r), Some(g), Some(bb)) => Ok([r, g, bb]),
                _ => Err(err()),
            }
        }
        Value::Array(a) if a.len() >= 3 => {
            let c = |i: usize| a.get(i).and_then(Value::as_f64).filter(|x| x.is_finite()).map(|x| (x as f32).clamp(0.0, 1.0)).ok_or_else(err);
            Ok([c(0)?, c(1)?, c(2)?])
        }
        _ => Err(err()),
    }
}

pub fn hex(c: [f32; 3]) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", b(c[0]), b(c[1]), b(c[2]))
}

fn merge(mut a: Value, b: Value) -> Value {
    if let (Some(ao), Value::Object(bo)) = (a.as_object_mut(), b) {
        for (k, v) in bo {
            ao.entry(k).or_insert(v);
        }
    }
    a
}

/// One Channel Mixer output row (RGB `[r, g, b, constant]` or ink `[c, m, y, k, constant]`):
/// every coefficient and the constant is a whole percentage. Scripted values round to the nearest
/// whole percent before clamping, as the reference application measures (0.4 to 0, 0.5 to 1,
/// 50.6 to 51, 300 to 200, #14414); halves round away from zero, which is what the dialog's own
/// slider pass already does (`f32::round`).
fn mixer_row<const N: usize>(v: &[f32]) -> [f32; N] {
    std::array::from_fn(|i| v.get(i).copied().unwrap_or(0.0).round().clamp(-200.0, 200.0) / 100.0)
}

/// Channel Mixer outputs of a CMYK mixer (each `[cyan, magenta, yellow, black, constant]` %).
pub const MIXER_INKS: [&str; 4] = ["cyan", "magenta", "yellow", "black"];

/// Why a CMYK Channel Mixer refuses `monochrome: true` (#8047); the UI shows it on the disabled
/// Monochrome checkbox.
pub const MONOCHROME_CMYK_UNSUPPORTED: &str = "unsupported: Monochrome is not available for a CMYK Channel Mixer yet (no Photoshop sample to match)";

/// Channel Mixer: RGB outputs (`red`, `green`, `blue`, each `[red, green, blue, constant]` %) or,
/// in CMYK documents or with CMYK keys, Photoshop's four ink outputs ([`MIXER_INKS`]); `gray` is
/// the monochrome mix. Monochrome on a CMYK mixer is refused as unsupported
/// ([`MONOCHROME_CMYK_UNSUPPORTED`]).
fn channel_mixer(r: &Reader<'_>, p: &Value, base: Option<&Adjustment>, mode: ColorMode) -> Result<Adjustment> {
    let rgb_identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
    let (mut matrix, mono0, cmyk0) = match base {
        Some(Adjustment::ChannelMixer { matrix, monochrome, cmyk }) => (*matrix, *monochrome, *cmyk),
        _ => (rgb_identity, false, None),
    };
    // Only CMYK keys, a CMYK base or (with neither colour's keys) a CMYK document make CMYK outputs.
    let base_space = base.filter(|b| matches!(b, Adjustment::ChannelMixer { .. })).map(|_| if cmyk0.is_some() { ToneSpace::Cmyk } else { ToneSpace::Rgb });
    let cmyk = space_of(r, base_space, mode) == ToneSpace::Cmyk;
    let monochrome = r.boolean("monochrome", mono0)?;
    if cmyk {
        if monochrome {
            // No Photoshop sample of a monochrome CMYK mixer yet (#8047): its rendering and saved
            // layout would be guesses. An imported one still renders and saves back verbatim, but
            // can only be edited by turning Monochrome off.
            return Err(bad(r.cmd, MONOCHROME_CMYK_UNSUPPORTED));
        }
        let mut rows = cmyk0.unwrap_or(photocraft_doc::adjust::CMYK_MIXER_IDENTITY);
        for (i, key) in MIXER_INKS.iter().enumerate() {
            if let Some(v) = r.numbers(key, 5)? {
                rows[i] = mixer_row(&v);
            }
        }
        if let Some(v) = r.numbers("gray", 5)? {
            rows[0] = mixer_row(&v);
        }
        return Ok(Adjustment::ChannelMixer { matrix: if cmyk0.is_some() { matrix } else { rgb_identity }, monochrome, cmyk: Some(rows) });
    }
    if cmyk0.is_some() {
        matrix = rgb_identity;
    }
    if monochrome && !mono0 && p.get("gray").is_none() {
        // Turning Monochrome on starts from Photoshop's grey mix.
        matrix[0] = [0.4, 0.4, 0.2, 0.0];
    }
    for (i, key) in ["red", "green", "blue"].iter().enumerate() {
        if let Some(v) = r.numbers(key, 4)? {
            matrix[i] = mixer_row(&v);
        }
    }
    if let Some(v) = r.numbers("gray", 4)? {
        matrix[0] = mixer_row(&v);
    }
    Ok(Adjustment::ChannelMixer { matrix, monochrome, cmyk: None })
}

/// Hue/Saturation's hue range: a shift of -180..180, or with Colorize an absolute hue of 0..360.
pub(crate) fn hue_saturation_bounds(colorize: bool) -> (f32, f32) {
    if colorize { (0.0, 360.0) } else { (-180.0, 180.0) }
}

/// The param holding Hue/Saturation's master hue / saturation / lightness, whichever is active.
const HUE_SAT_MASTER_KEY: &str = "masterValues";
/// The param holding Hue/Saturation's Colorize hue / saturation / lightness.
const HUE_SAT_COLORIZE_KEY: &str = "colorizeValues";

/// One Hue/Saturation set read from `key` over `base` (`None` when neither has it): hue in
/// [`hue_saturation_bounds`], saturation -100..100 (Colorize 0..100).
fn hue_sat_set(r: &Reader<'_>, key: &str, base: Option<[f32; 3]>, colorize: bool) -> Result<Option<[f32; 3]>> {
    let Some(o) = r.object(key)? else { return Ok(base) };
    let [h, s, l] = base.unwrap_or(if colorize { HUE_SATURATION_COLORIZE_DEFAULTS } else { HUE_SATURATION_MASTER_DEFAULTS });
    let (hue_min, hue_max) = hue_saturation_bounds(colorize);
    let hue = o.num("hue", if colorize { h.rem_euclid(hue_max) } else { h }, hue_min, hue_max)?;
    let saturation = o.num("saturation", s, if colorize { 0.0 } else { -100.0 }, 100.0)?;
    Ok(Some([hue, saturation, o.num("lightness", l, -100.0, 100.0)?]))
}

fn hue_saturation(r: &Reader<'_>, base: Option<&Adjustment>) -> Result<Adjustment> {
    let (h, s, l, c, mut ranges, other) = match base {
        Some(Adjustment::HueSaturation { hue, saturation, lightness, colorize, ranges, inactive }) => {
            (*hue, *saturation, *lightness, *colorize, ranges.clone(), *inactive)
        }
        _ => (0.0, 0.0, 0.0, false, HueRange::defaults(), None),
    };
    let colorize = r.boolean("colorize", c)?;
    // Master and Colorize keep their own values (#14747): the base's active set, its hidden one,
    // then `masterValues` / `colorizeValues` over them.
    let (master, colorized) = if c { (other, Some([h, s, l])) } else { (Some([h, s, l]), other) };
    let master = hue_sat_set(r, HUE_SAT_MASTER_KEY, master, false)?;
    // An explicit `null` for the hidden Colorize set forgets it ("never given" again), as a Reset does.
    let forget_colorized = !colorize && r.p.get(HUE_SAT_COLORIZE_KEY).is_some_and(Value::is_null);
    let colorized = if forget_colorized { None } else { hue_sat_set(r, HUE_SAT_COLORIZE_KEY, colorized, true)? };
    let (active, inactive) = if colorize { (colorized, master) } else { (master, colorized) };
    // A hidden master set at its defaults is the same as none, as the PSD reader keeps it: switching back shows the
    // defaults either way. A hidden Colorize set is kept even at its defaults (#23565): `None` there means "never
    // given", which carries the master values over when Colorize is switched on again. PSD writes the same bytes.
    let inactive = inactive.filter(|set| !colorize || *set != HUE_SATURATION_MASTER_DEFAULTS);
    // Switching back to a master set that was never given shows it at its defaults, as
    // Photoshop shows the master values from before Colorize. Switching to a Colorize set that
    // was never given carries the values over, as before #14747 (the reference takes the
    // foreground hue there, which the dialog's checkbox will do).
    let carried = colorize && active.is_none();
    let [h, s, l] = active.unwrap_or(if colorize { [h, s, l] } else { HUE_SATURATION_MASTER_DEFAULTS });
    // The top-level values are the active set and win over its named object.
    let (hue_min, hue_max) = hue_saturation_bounds(colorize);
    let hue = r.num("hue", if colorize { h.rem_euclid(hue_max) } else { h }, hue_min, hue_max)?;
    // Turning Colorize on starts at 25% saturation unless one is given, like the dialog's
    // checkbox and Photoshop; an explicit 0 stays 0, which colorizes to grey (#2326).
    let s = if colorize && !c && carried { s.max(25.0) } else { s };
    let (saturation, lightness) = (r.num("saturation", s, if colorize { 0.0 } else { -100.0 }, 100.0)?, r.num("lightness", l, -100.0, 100.0)?);
    for (i, key) in HUE_RANGES.iter().enumerate() {
        let Some(o) = r.object(key)? else { continue };
        let Some(range) = ranges.get_mut(i) else { continue };
        range.hue = o.num("hue", range.hue, -180.0, 180.0)?;
        range.saturation = o.num("saturation", range.saturation, -100.0, 100.0)?;
        range.lightness = o.num("lightness", range.lightness, -100.0, 100.0)?;
        if let Some(b) = o.numbers("range", 4)? {
            // Keep the four sliders ordered and within one turn of the first.
            range.bounds = HueRange::canonical_bounds([b[0], b[1], b[2], b[3]]);
        }
    }
    Ok(Adjustment::HueSaturation { hue, saturation, lightness, colorize, ranges, inactive })
}

/// Which tone space the params address: any channel key of a space picks it.
fn space_of(r: &Reader<'_>, base: Option<ToneSpace>, mode: ColorMode) -> ToneSpace {
    let has = |keys: &[&str]| keys.iter().any(|k| r.get(k).is_some());
    if has(&["cyan", "magenta", "yellow", "black"]) {
        ToneSpace::Cmyk
    } else if has(&["a", "b"]) || (has(&["lightness"]) && !has(&["red", "green", "blue"])) {
        ToneSpace::Lab
    } else if has(&["red", "green", "blue"]) {
        ToneSpace::Rgb
    } else {
        base.unwrap_or_else(|| default_space(mode))
    }
}

/// How far (in levels) past 0..255 a Levels threshold point is kept: a white point below black
/// turns every level white (Photoshop: input (300, -20)), and 32-bit samples can lie outside
/// 0..1, so the point is not pulled onto the range; this only bounds it.
const LEVELS_THRESHOLD_REACH: f32 = 255.0;

/// Presets restore stored records. The same channel layout and partial-record defaults apply. A Lab layer has no
/// composite in the parameter shape, yet a PSD can store a master record there: `lab_master` is that record (a
/// Lab preset's own `master` field) and is read only for a Lab target.
pub(crate) fn levels_from_preset(p: &Value, target: ToneSpace, mode: ColorMode, lab_master: Option<&Value>) -> Result<Adjustment> {
    let cmd = "levels preset file";
    let neutral = Adjustment::Levels { master: LevelsChannel::default(), per_channel: Default::default(), space: target, black: LevelsChannel::default() };
    let mut adj = levels(&Reader { cmd, p }, Some(&neutral), mode, read_stored_levels_channel)?;
    if let (Adjustment::Levels { master, space: ToneSpace::Lab, .. }, Some(record)) = (&mut adj, lab_master) {
        *master = read_stored_levels_channel(&Reader { cmd, p: record }, &LevelsChannel::default())?;
    }
    Ok(adj)
}

fn read_stored_levels_channel(o: &Reader<'_>, c: &LevelsChannel) -> Result<LevelsChannel> {
    let read = |key, default, scale, range: std::ops::RangeInclusive<f32>| {
        let Some(value) = o.get(key) else { return Ok(default) };
        let value = value.as_f64().ok_or_else(|| bad(o.cmd, format!("`{key}` must be a number")))?;
        let stored = (value / scale) as f32;
        if !range.contains(&stored) {
            return Err(bad(o.cmd, format!("`{key}` is outside the stored Levels range")));
        }
        Ok(stored)
    };
    // PSD records store unsigned 16-bit values. Scripted thresholds can also have negative inputs.
    let endpoint_max = f32::from(u16::MAX) / 255.0;
    let input_min = -LEVELS_THRESHOLD_REACH / 255.0;
    Ok(LevelsChannel {
        in_black: read("inBlack", c.in_black, 255.0, input_min..=endpoint_max)?,
        in_white: read("inWhite", c.in_white, 255.0, input_min..=endpoint_max)?,
        gamma: read("gamma", c.gamma, 1.0, 0.0..=f32::from(u16::MAX) / 100.0)?,
        out_black: read("outBlack", c.out_black, 255.0, 0.0..=endpoint_max)?,
        out_white: read("outWhite", c.out_white, 255.0, 0.0..=endpoint_max)?,
    })
}

fn read_levels_channel(o: &Reader<'_>, c: &LevelsChannel) -> Result<LevelsChannel> {
    // Input black at or above input white, which only scripts and actions can pass (the
    // dialog keeps white two levels above black), is Photoshop's threshold at the input white
    // point (#25750): stored as an equal pair there, which `levels_q` steps at (0 at and below
    // it, white above), and kept as one by a partial edit that names neither point. A stored
    // crossing record that is not named keeps the dialog's rule below.
    let raw_black = o.num("inBlack", c.in_black * 255.0, f32::MIN, f32::MAX)?;
    let raw_white = o.num("inWhite", c.in_white * 255.0, f32::MIN, f32::MAX)?;
    let named = o.get("inBlack").is_some() || o.get("inWhite").is_some();
    let (in_black, in_white) = if raw_black >= raw_white && (named || c.in_black == c.in_white) {
        let at = raw_white.clamp(-LEVELS_THRESHOLD_REACH, 255.0 + LEVELS_THRESHOLD_REACH);
        (at, at)
    } else {
        let in_black = raw_black.clamp(0.0, 253.0);
        (in_black, raw_white.clamp(2.0, 255.0).max(in_black + 2.0))
    };
    Ok(LevelsChannel {
        in_black: in_black / 255.0,
        in_white: in_white / 255.0,
        gamma: o.num("gamma", c.gamma, 0.01, 9.99)?,
        out_black: o.num("outBlack", c.out_black * 255.0, 0.0, 255.0)? / 255.0,
        out_white: o.num("outWhite", c.out_white * 255.0, 0.0, 255.0)? / 255.0,
    })
}

fn levels(r: &Reader<'_>, base: Option<&Adjustment>, mode: ColorMode, read: fn(&Reader<'_>, &LevelsChannel) -> Result<LevelsChannel>) -> Result<Adjustment> {
    let (mut master, mut chans, base_space) = match base {
        Some(Adjustment::Levels { master, per_channel, space, black }) => {
            (master.clone(), [per_channel[0].clone(), per_channel[1].clone(), per_channel[2].clone(), black.clone()], Some(*space))
        }
        _ => (LevelsChannel::default(), Default::default(), None),
    };
    let space = space_of(r, base_space, mode);
    if base_space.is_some_and(|b| b != space) {
        chans = Default::default();
    }
    if space == ToneSpace::Lab {
        // Top-level keys (and "gray") address lightness: Lab has no composite.
        chans[0] = read(r, &chans[0])?;
    } else {
        master = read(r, &master)?;
        if let Some(o) = r.object("gray")? {
            master = read(&o, &master)?;
        }
    }
    for (i, key) in channel_keys(space).iter().enumerate() {
        if let (Some(o), Some(c)) = (r.object(key)?, chans.get(i).cloned()) {
            chans[i] = read(&o, &c)?;
        }
    }
    let [c0, c1, c2, black] = chans;
    Ok(Adjustment::Levels { master, per_channel: [c0, c1, c2], space, black: if space == ToneSpace::Cmyk { black } else { LevelsChannel::default() } })
}

fn identity_curve() -> Vec<CurvePoint> {
    vec![CurvePoint { input: 0.0, output: 0.0 }, CurvePoint { input: 1.0, output: 1.0 }]
}

const CURVE_COORDINATE_PRECISION: f32 = 100.0;
const CURVE_POINT_DUPLICATE_DISTANCE: f32 = 0.5 / 255.0;

fn serialized_curve_level(value: f32) -> f32 {
    (value * 255.0 * CURVE_COORDINATE_PRECISION).round() / CURVE_COORDINATE_PRECISION
}

fn curve_arr(c: &[CurvePoint]) -> Value {
    let c = if c.len() >= 2 { c.to_vec() } else { identity_curve() };
    json!(c.iter().map(|p| [serialized_curve_level(p.input), serialized_curve_level(p.output)]).collect::<Vec<_>>())
}

fn write_gray_pick_midpoints(params: &mut Value, space: ToneSpace, midpoints: Option<[Option<f32>; 3]>) {
    if let Some(midpoints) = midpoints.filter(|_| space == ToneSpace::Rgb) {
        params[CURVES_GRAY_PICK_MIDPOINTS] = json!(midpoints.map(|input| input.map(serialized_curve_level)));
    }
}

/// Most points a curve read from a file or edited by the engine may have (the PSD record holds 19;
/// the command's own params take [`MAX_CURVE_PARAM_POINTS`], and Photoshop's dialog places 16).
pub const MAX_CURVE_POINTS: usize = 19;

/// Most points a Curves command accepts in its `points` and channel params (measured: the
/// reference takes 2 to 16 and refuses 17). Curves a file carries keep [`MAX_CURVE_POINTS`].
pub const MAX_CURVE_PARAM_POINTS: usize = 16;

/// Points Photoshop's "Edit points to modify the curve" places on a pencil-drawn curve at most.
const MAX_FITTED_POINTS: usize = 16;

/// Most Smooth passes one `smooth` param applies.
pub const MAX_SMOOTH_PASSES: f32 = 10.0;

/// A pencil-mode curve as params: its [`CURVE_MAP_LEN`] outputs in 0..255.
fn map_arr(c: &[CurvePoint]) -> Value {
    json!(curve_map_outputs(c).iter().map(|o| (o * 255.0 * CURVE_COORDINATE_PRECISION).round() / CURVE_COORDINATE_PRECISION).collect::<Vec<_>>())
}

/// `lut` (evenly spaced over 0..=1) at `x`, linearly interpolated.
fn lut_at(lut: &[f32], x: f32) -> f32 {
    let Some(last) = lut.len().checked_sub(1) else { return x };
    let f = x.clamp(0.0, 1.0) * last as f32;
    let i = (f.floor() as usize).min(last);
    let (a, b) = (lut.get(i).copied().unwrap_or(x), lut.get((i + 1).min(last)).copied().unwrap_or(x));
    a + (b - a) * (f - i as f32)
}

/// A point curve drawn into a pencil-mode map (Photoshop switching to "Draw to modify the curve").
pub fn points_to_map(points: &[CurvePoint]) -> Vec<CurvePoint> {
    let lut = photocraft_compose::adjust::curve_lut(points);
    let last = (CURVE_MAP_LEN - 1) as f32;
    curve_map(&(0..CURVE_MAP_LEN).map(|k| lut_at(&lut, k as f32 / last)).collect::<Vec<_>>())
}

/// A pencil-mode map turned back into a point curve (Photoshop's "Edit points to modify the
/// curve"): the endpoints, then the worst-fitting input until the spline is within one level of
/// the map or [`MAX_FITTED_POINTS`] are placed.
pub fn map_to_points(map: &[CurvePoint]) -> Vec<CurvePoint> {
    let target = curve_map_outputs(map);
    let last = CURVE_MAP_LEN - 1;
    let at = |k: usize| CurvePoint { input: k as f32 / last as f32, output: target.get(k).copied().unwrap_or(0.0) };
    let mut pts = vec![at(0), at(last)];
    while pts.len() < MAX_FITTED_POINTS {
        let lut = photocraft_compose::adjust::curve_lut(&pts);
        let worst = (0..CURVE_MAP_LEN)
            .map(|k| (k, (lut_at(&lut, k as f32 / last as f32) - target.get(k).copied().unwrap_or(0.0)).abs()))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        let Some((k, _)) = worst.filter(|w| w.1 > 1.0 / 255.0) else { break };
        let p = at(k);
        if pts.iter().any(|q| (q.input - p.input).abs() < CURVE_POINT_DUPLICATE_DISTANCE) {
            break;
        }
        pts.push(p);
        pts.sort_by(|a, b| a.input.total_cmp(&b.input));
    }
    pts
}

/// One pass of Curves' Smooth button over pencil-mode outputs (any scale): each value becomes
/// the mean of a symmetric window of up to three neighbours a side, so straight runs and the two
/// endpoints stay put while jagged strokes even out.
pub fn smooth_curve_map(outputs: &mut [f32]) {
    const RADIUS: usize = 3;
    let src = outputs.to_vec();
    let n = src.len();
    for (k, out) in outputs.iter_mut().enumerate() {
        let r = RADIUS.min(k).min(n.saturating_sub(k + 1));
        if r == 0 {
            continue;
        }
        let window = src.get(k - r..=k + r).unwrap_or_default();
        *out = window.iter().sum::<f32>() / window.len().max(1) as f32;
    }
}

/// Whether a pencil-mode curve maps every level to itself.
fn is_identity_map(c: &[CurvePoint]) -> bool {
    let last = (CURVE_MAP_LEN - 1) as f32;
    curve_map_outputs(c).iter().enumerate().all(|(k, o)| (o - k as f32 / last).abs() < 0.5 / 255.0)
}

/// Fixed-target Curves eyedroppers. The UI keeps the sampled operation provisional; this helper
/// only resolves a sample into an ordinary Curves adjustment that the existing command can apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CurvesEyedropper {
    Black,
    NeutralGray,
    White,
}

/// Verify that serializing and parsing `points` keeps every point and the requested anchor.
fn curve_round_trip_keeps_anchor(points: &[CurvePoint], input: f32, output: f32) -> bool {
    let Ok(parsed) = parse_curve("curves eyedropper", "curve", &curve_arr(points), CurveSource::Serialized) else { return false };
    if parsed.len() != points.len() {
        return false;
    }
    let serialized = |value: f32| serialized_curve_level(value) / 255.0;
    let (input, output) = (serialized(input), serialized(output));
    parsed.iter().any(|point| (point.input - input).abs() < 1e-6 && (point.output - output).abs() < 1e-6)
}

/// Output level of the midpoint placed by the Curves gray eyedropper (#25619).
const CURVES_GRAY_MID_OUTPUT: f32 = 127.0 / 255.0;

/// Evaluate the natural cubic spline through `(b, 0)`, `(m, y_m)`, `(w, 1)` at `x`,
/// matching [`photocraft_compose::adjust::curve_lut`].
fn eval_three_point_spline(b: f32, m: f32, w: f32, y_m: f32, x: f32) -> f32 {
    if x <= b {
        return 0.0;
    }
    if x >= w {
        return 1.0;
    }
    let (b, m, w, y_m, x) = (f64::from(b), f64::from(m), f64::from(w), f64::from(y_m), f64::from(x));
    let h0 = m - b;
    let h1 = w - m;
    if h0 <= 0.0 || h1 <= 0.0 {
        return ((x - b) / (w - b).max(1e-12)).clamp(0.0, 1.0) as f32;
    }
    let m2_mid = 3.0 * ((1.0 - y_m) / h1 - y_m / h0) / (h0 + h1);
    let y = if x <= m {
        let t = (x - b) / h0;
        t * y_m + ((t * t * t - t) / 6.0) * h0 * h0 * m2_mid
    } else {
        let u = (w - x) / h1;
        let t = (x - m) / h1;
        u * y_m + t + ((u * u * u - u) / 6.0) * h1 * h1 * m2_mid
    };
    (y as f32).clamp(0.0, 1.0)
}

/// Bisect the midpoint input `m` in `lo..=hi` so the natural spline `[(b, 0), (m, y_m), (w, 1)]`
/// evaluates to `target` at `x`. The spline output at `x` is monotonically non-increasing in `m`.
fn solve_gray_midpoint(b: f32, w: f32, x: f32, target: f32, lo: f32, hi: f32) -> f32 {
    let (mut left, mut right) = (lo, hi);
    for _ in 0..40 {
        let mid = (left + right) * 0.5;
        if eval_three_point_spline(b, mid, w, CURVES_GRAY_MID_OUTPUT, x) > target {
            left = mid;
        } else {
            right = mid;
        }
    }
    (left + right) * 0.5
}

/// The 8-bit level a colour value falls on: the table entry the compositor reads for it.
fn eight_bit_index(value: f32) -> usize {
    (value.clamp(0.0, 1.0) * 255.0).round() as usize
}

/// Whether channel outputs, read as the whole levels the compositor writes, differ by at most one.
fn saved_levels_agree(outputs: &[f32; 3]) -> bool {
    let levels = outputs.map(|o| (o * 255.0).round());
    levels.iter().fold(0.0f32, |m, &l| m.max(l)) - levels.iter().fold(255.0f32, |m, &l| m.min(l)) <= 1.0
}

/// Insert a gray-pick midpoint strictly between a two-point channel's end points without
/// overwriting either end point or flattening the channel when the end points are too close.
fn try_insert_gray_midpoint(curve: &mut Vec<CurvePoint>, input: f32) -> Option<f32> {
    let [first, last] = curve.as_slice() else { return None };
    let input = input.clamp(0.0, 1.0);
    if !(first.input < input && input < last.input) {
        return None;
    }
    let candidate = vec![first.clone(), CurvePoint { input, output: CURVES_GRAY_MID_OUTPUT }, last.clone()];
    if curve_round_trip_keeps_anchor(&candidate, input, CURVES_GRAY_MID_OUTPUT) {
        *curve = candidate;
        return Some(input);
    }
    None
}

/// Match a recorded gray-pick input against the current channel before it can be replaced.
fn gray_pick_midpoint(curve: &[CurvePoint], input: Option<f32>) -> Option<f32> {
    let [first, mid, last] = curve else { return None };
    let input = input?;
    (serialized_curve_level(input) == serialized_curve_level(mid.input)
        && first.output.abs() < 1e-6
        && (mid.output - CURVES_GRAY_MID_OUTPUT).abs() < 1e-6
        && (last.output - 1.0).abs() < 1e-6)
        .then_some(mid.input)
}

fn move_curve_endpoint(points: &mut Vec<CurvePoint>, sample: f32, black: bool, keep_other_end: bool, replace_gray_mid: bool) {
    let sample = sample.clamp(0.0, 1.0);
    let target = if black { 0.0 } else { 1.0 };
    // After a gray pick placed a single midpoint at output 127 between moved RGB end points, a
    // white (or black) pick replaces that midpoint and keeps the other end point (#25619).
    if replace_gray_mid && let [first, _, last_pt] = points.as_slice() {
        let (lo, hi) = if black { (sample, last_pt.input) } else { (first.input, sample) };
        let candidate = if black {
            vec![CurvePoint { input: sample, output: 0.0 }, last_pt.clone()]
        } else {
            vec![first.clone(), CurvePoint { input: sample, output: 1.0 }]
        };
        if lo < hi && curve_round_trip_keeps_anchor(&candidate, sample, target) {
            *points = candidate;
            return;
        }
    }
    let Some(last) = points.len().checked_sub(1) else { return };
    let (own, other) = if black { (0, last) } else { (last, 0) };
    // The scaling the eyedroppers have always used: a black pick maps every input into
    // `sample..1`, a white pick into `0..sample`.
    let scaled = |input: f32| if black { sample + input * (1.0 - sample) } else { input * sample };

    // Both passes scale the inner points as before and put the picked end point on the sample.
    // The first pass leaves the other end point where it is, so black then white (or white then
    // black) sets both references (#14377). The second is the old behaviour and scales that end
    // point too. It is used when the first would fold the curve (a pick at or past the other end
    // point, or an inner point scaled past it) or lose points in the round trip below. With both
    // end points at 0 and 255 (an unedited curve) the two passes give the same curve.
    // `keep_other_end` false skips the first pass (the Properties panel pickers).
    for keep_other in [true, false] {
        if keep_other && (own == other || !keep_other_end) {
            continue;
        }
        let mut candidate = points.to_vec();
        for (i, p) in candidate.iter_mut().enumerate() {
            if !(keep_other && i == other) {
                p.input = scaled(p.input);
            }
        }
        if let Some(picked) = candidate.get_mut(own) {
            picked.input = sample;
            picked.output = target;
        }
        // Scaling keeps the points in order, but a kept end point does not move with them.
        let ordered = !keep_other || candidate.windows(2).all(|w| matches!(w, [a, b] if a.input < b.input));
        // `curve_arr` stores hundredths of a 0..255 level, while `parse_curve` drops points
        // separated by less than half a level. Moving an endpoint toward the sample can collapse
        // several edited points together even when the target endpoint itself survives. Check
        // that the full curve survives the actual serializer and parser.
        if ordered && curve_round_trip_keeps_anchor(&candidate, sample, target) {
            points.clone_from_slice(&candidate);
            return;
        }
    }

    // If neither pass is usable, keep the user's point positions and edits, and make the
    // two points nearest the selected endpoint a target plateau. Near an endpoint sample, those
    // two points bracket the sample; the plateau is representable and leaves the rest of the
    // curve intact.
    if black {
        for point in points.iter_mut().rev().take(2) {
            point.output = 0.0;
        }
    } else {
        for point in points.iter_mut().take(2) {
            point.output = 1.0;
        }
    }
}

fn anchor_curve(points: &mut Vec<CurvePoint>, input: f32, output: f32) {
    let (input, output) = (input.clamp(0.0, 1.0), output.clamp(0.0, 1.0));
    let mut candidate = points.clone();
    if let Some(point) = candidate.iter_mut().find(|p| (p.input - input).abs() < CURVE_POINT_DUPLICATE_DISTANCE) {
        point.input = input;
        point.output = output;
    } else if candidate.len() < MAX_CURVE_POINTS {
        candidate.push(CurvePoint { input, output });
    } else if let Some((index, _)) = candidate
        .iter()
        .enumerate()
        .filter(|(index, _)| *index > 0 && *index + 1 < candidate.len())
        .min_by(|(_, a), (_, b)| (a.input - input).abs().total_cmp(&(b.input - input).abs()))
        && let Some(point) = candidate.get_mut(index)
    {
        *point = CurvePoint { input, output };
    }
    candidate.sort_by(|a, b| a.input.total_cmp(&b.input));
    if curve_round_trip_keeps_anchor(&candidate, input, output) {
        *points = candidate;
        return;
    }

    // A channel sample can land between two points only half a level apart. Moving one point to
    // the sample would then make the parser collapse the pair, so retain their positions and make
    // the bracketing pair a deterministic neutral plateau instead.
    let Some(last) = points.len().checked_sub(1) else { return };
    let split = points.partition_point(|point| point.input < input);
    let mut lower = split.saturating_sub(1).min(last);
    let mut upper = split.min(last);
    if lower == upper {
        if upper < last {
            upper += 1;
        } else {
            lower = lower.saturating_sub(1);
        }
    }
    if let Some(point) = points.get_mut(lower) {
        point.output = output;
    }
    if let Some(point) = points.get_mut(upper) {
        point.output = output;
    }
}

/// Rec. 709 luma in the sampled display-RGB values. This is the neutral level the gray picker
/// should preserve when it removes a colour cast.
fn rgb_luma(rgb: [f32; 3]) -> f32 {
    rgb[0] * 0.2126 + rgb[1] * 0.7152 + rgb[2] * 0.0722
}

/// Find the master-curve input whose output is closest to `target`. The master curve is kept
/// intact by the gray picker, so channel curves must target its inverse to preserve final luma.
/// A non-monotone or flat curve may not have an exact inverse; the first nearest LUT entry gives
/// a deterministic best fit.
fn inverse_master_target(master: &[CurvePoint], target: f32) -> f32 {
    if photocraft_doc::adjust::is_identity_curve(master) {
        return target;
    }
    let lut = photocraft_compose::adjust::curve_lut(master);
    let Some(denominator) = lut.len().checked_sub(1).filter(|last| *last > 0) else { return target };
    let mut best_input = target;
    let mut best_error = f32::INFINITY;
    for (index, value) in lut.iter().enumerate() {
        let error = (*value - target).abs();
        if error < best_error {
            best_error = error;
            best_input = index as f32 / denominator as f32;
        }
    }
    best_input
}

/// The sample and colour modes the eyedroppers support: RGB, and Grayscale without the Neutral
/// Gray picker. With `ink_and_lab` (Levels, #25748) also CMYK with all three pickers and Lab
/// without the Neutral Gray picker; Curves keeps refusing both.
fn check_eyedropper(cmd: &str, picker: CurvesEyedropper, sample: [f32; 3], mode: ColorMode, ink_and_lab: bool) -> Result<()> {
    if sample.iter().any(|v| !v.is_finite()) {
        return Err(bad(cmd, "sample components must be finite"));
    }
    let supported = match mode {
        ColorMode::Rgb | ColorMode::Grayscale => true,
        ColorMode::Cmyk | ColorMode::Lab => ink_and_lab,
        _ => false,
    };
    if !supported {
        let modes = if ink_and_lab { "only RGB, Grayscale, CMYK and Lab documents are supported" } else { "only RGB and Grayscale documents are supported" };
        return Err(bad(cmd, modes));
    }
    if picker == CurvesEyedropper::NeutralGray {
        match mode {
            ColorMode::Grayscale => return Err(bad(cmd, "Neutral Gray is unavailable for Grayscale documents")),
            ColorMode::Lab => return Err(bad(cmd, "Neutral Gray is unavailable for Lab documents")),
            _ => {}
        }
    }
    Ok(())
}

/// The smallest input range Levels allows (two levels), as the parser enforces.
const LEVELS_MIN_RANGE: f32 = 2.0 / 255.0;

/// Moves the input black (or white) of `c` to `sample`, so the sample maps to the output black
/// (white). The other input end moves away if it would leave less than two levels between them.
fn set_levels_input(c: &mut LevelsChannel, sample: f32, black: bool) {
    if black {
        c.in_black = sample.clamp(0.0, 1.0 - LEVELS_MIN_RANGE);
        c.in_white = c.in_white.max(c.in_black + LEVELS_MIN_RANGE).min(1.0);
    } else {
        c.in_white = sample.clamp(LEVELS_MIN_RANGE, 1.0);
        c.in_black = c.in_black.min(c.in_white - LEVELS_MIN_RANGE).max(0.0);
    }
}

/// Sets the midtone gamma of `c` so `sample` maps to `target` (both 0..1). Bisection over the
/// gamma range on the compositor's own Levels curve (monotone in gamma), so the shadow toe is
/// accounted for. A sample at or outside the input range, or a target outside the output range,
/// can't be reached by gamma and leaves `c` unchanged.
fn set_levels_gamma(c: &mut LevelsChannel, sample: f32, target: f32) {
    let u = (sample - c.in_black) / (c.in_white - c.in_black).max(1e-6);
    let span = c.out_white - c.out_black;
    let t = (target - c.out_black) / span;
    if !(u > 0.0 && u < 1.0) || span.abs() < 1e-6 || !(t > 0.0 && t < 1.0) {
        return;
    }
    let reached = |gamma: f32| {
        let trial = LevelsChannel { gamma, ..c.clone() };
        (photocraft_compose::adjust::levels(&trial, sample) - c.out_black) / span
    };
    let (mut lo, mut hi) = (0.01f32.ln(), 9.99f32.ln());
    for _ in 0..40 {
        let mid = (lo + hi) / 2.0;
        if reached(mid.exp()) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    c.gamma = ((lo + hi) / 2.0).exp().clamp(0.01, 9.99);
}

/// Photoshop's Levels eyedroppers on the Levels in `base` (params, as for `from_params`), from a
/// colour sample of the image the Levels adjust. RGB: Set Black/White Point move each channel's
/// input black/white to the sample's value in that channel, so the sample maps to the output
/// black/white; Set Neutral Gray Point sets each channel's midtone gamma so the channel maps to
/// the sample's luma, removing the cast while keeping its brightness. A new white point clears
/// those channel gammas and keeps the composite. Grayscale picks move only the composite input.
///
/// CMYK and Lab (#25748) act on their own rows, with the display sample taken into the rows'
/// space through the conversions the compositor applies them with. The cyan, magenta and yellow
/// rows follow the RGB rule on the sample's ink brightness (1 - ink); the black ink row stays for
/// all three pickers (measured: the picked colour keeps its black ink). In Lab only the Lightness
/// row moves, to the sample's stored Lightness; the a and b rows stay (measured: the picked colour
/// keeps its a and b), and Lab has no Neutral Gray picker.
pub fn levels_eyedropper(base: &Value, picker: CurvesEyedropper, sample: [f32; 3], mode: ColorMode) -> Result<Adjustment> {
    levels_eyedropper_rows(base, picker, sample, None, None, mode)
}

/// The document's own inks or stored Lab values at an `eyedropper` param's `at`, with layer `hide`
/// hidden, as the three colour rows of a CMYK or Lab Levels read them (ink brightness of cyan,
/// magenta and yellow, or stored L, a, b): what the rows act on, where a display colour only
/// approximates them (many ink mixes show as one colour). `None` for a given `color`, for other
/// modes, and for stacks the native compositors do not work out; those convert the display sample
/// instead.
fn levels_native_sample(doc: &photocraft_doc::Document, hide: Option<photocraft_doc::LayerId>, e: &Value) -> Option<[f32; 3]> {
    use crate::sample_cmds::{SampleLayers, sample_cmyk_at, sample_lab_at};
    if e.get("color").is_some() || !matches!(doc.mode, ColorMode::Cmyk | ColorMode::Lab) {
        return None;
    }
    let at = e.get("at")?.as_array()?;
    let (x, y) = (at.first()?.as_f64()?, at.get(1)?.as_f64()?);
    let size = crate::sample_cmds::size_param(EYEDROPPER, e).ok()?;
    let zoom = crate::sample_cmds::zoom_param(EYEDROPPER, e).ok()?;
    let below = match hide {
        Some(id) => {
            let mut below = doc.clone();
            below.layer_mut(id)?.visible = false;
            Some(below)
        }
        None => None,
    };
    let src = below.as_ref().unwrap_or(doc);
    if doc.mode == ColorMode::Cmyk {
        let [c, m, y, _] = sample_cmyk_at(src, hide, x, y, size, zoom, SampleLayers::All)?.map(|ink| 1.0 - ink);
        Some([c, m, y])
    } else {
        let [l, a, b] = sample_lab_at(src, hide, x, y, size, zoom, SampleLayers::All)?;
        Some([l / 100.0, (a + 128.0) / 255.0, (b + 128.0) / 255.0])
    }
}

/// [`levels_eyedropper`]; `native` is the sample already in the rows' space
/// ([`levels_native_sample`]), used in place of the converted display `sample` in CMYK and Lab.
/// Without it a CMYK display sample is separated through `cmyk` (the document's
/// [`photocraft_compose::cmyk_space`]), the separation the compositor applies the ink rows in.
fn levels_eyedropper_rows(
    base: &Value,
    picker: CurvesEyedropper,
    sample: [f32; 3],
    native: Option<[f32; 3]>,
    cmyk: Option<&std::sync::Arc<photocraft_color::convert::CmykSpace>>,
    mode: ColorMode,
) -> Result<Adjustment> {
    const CMD: &str = "levels eyedropper";
    check_eyedropper(CMD, picker, sample, mode, true)?;
    let mut adjustment = from_params("levels", base, None, mode)?;
    let Adjustment::Levels { master, per_channel, space, .. } = &mut adjustment else {
        return Err(bad(CMD, "expected a Levels adjustment"));
    };
    if *space != default_space(mode) {
        return Err(bad(CMD, "only Levels on the document's own channels are supported"));
    }
    let sample = sample.map(|v| v.clamp(0.0, 1.0));
    if mode == ColorMode::Grayscale {
        set_levels_input(master, (sample[0] + sample[1] + sample[2]) / 3.0, picker == CurvesEyedropper::Black);
        return Ok(adjustment);
    }
    // The sample in the space of the three colour rows.
    let rows = match (*space, native) {
        (ToneSpace::Rgb, _) => sample,
        (_, Some(native)) => native,
        (ToneSpace::Cmyk, None) => {
            let [c, m, y, _] = photocraft_color::convert::with_cmyk_space(cmyk, || photocraft_color::convert::rgb_to_cmyk(sample)).map(|ink| 1.0 - ink);
            [c, m, y]
        }
        (ToneSpace::Lab, None) => {
            let [l, a, b] = photocraft_color::convert::srgb_to_lab(sample);
            [l / 100.0, (a + 128.0) / 255.0, (b + 128.0) / 255.0]
        }
    };
    let rows = rows.map(|v| v.clamp(0.0, 1.0));
    match picker {
        CurvesEyedropper::Black | CurvesEyedropper::White => {
            let is_black = picker == CurvesEyedropper::Black;
            // Lab moves Lightness alone; RGB and CMYK move their three colour rows, never the black ink.
            let moved = if *space == ToneSpace::Lab { 1 } else { per_channel.len() };
            for (c, v) in per_channel.iter_mut().zip(rows).take(moved) {
                set_levels_input(c, v, is_black);
                if !is_black {
                    c.gamma = 1.0;
                }
            }
        }
        CurvesEyedropper::NeutralGray => {
            let target = rgb_luma(rows);
            for (c, v) in per_channel.iter_mut().zip(rows) {
                set_levels_gamma(c, v, target);
            }
        }
    }
    Ok(adjustment)
}

/// The eyedropper of adjustment `kind` ("levels" or "curves"): [`levels_eyedropper`] or
/// [`curves_eyedropper`].
pub fn adjustment_eyedropper(kind: &str, base: &Value, picker: CurvesEyedropper, sample: [f32; 3], mode: ColorMode) -> Result<Adjustment> {
    match kind {
        "levels" => levels_eyedropper(base, picker, sample, mode),
        "curves" => curves_eyedropper(base, picker, sample, mode),
        _ => Err(bad(EYEDROPPER, "`eyedropper` applies to Levels and Curves only")),
    }
}

/// Resolve a merged-composite colour sample into the black, neutral-gray or white target.
/// The gray pick preserves luma where the channel end points permit it. RGB uses the three channel
/// curves. Grayscale uses the composite curve and has no gray picker.
/// Other colour models stay unsupported until their native channel semantics can be sampled.
pub fn curves_eyedropper(base: &Value, picker: CurvesEyedropper, sample: [f32; 3], mode: ColorMode) -> Result<Adjustment> {
    curves_end_point_eyedropper(base, picker, sample, mode, true)
}

/// [`curves_eyedropper`]. A black or white pick that replaces a gray-pick midpoint keeps the
/// other end point on both paths (#25619). Otherwise, `keep_other_end` false uses the original
/// scaling for the Properties panel pickers (#14377).
fn curves_end_point_eyedropper(base: &Value, picker: CurvesEyedropper, sample: [f32; 3], mode: ColorMode, keep_other_end: bool) -> Result<Adjustment> {
    check_eyedropper("curves eyedropper", picker, sample, mode, false)?;
    // The pickers place points: a pencil-drawn curve is first fitted with points, as when
    // Photoshop leaves the pencil for point editing.
    let mut base = base.clone();
    if let Some(o) = base.as_object_mut() {
        o.remove("smooth");
        if o.get("pencil").and_then(Value::as_bool) == Some(true) {
            o.insert("pencil".into(), json!(false));
        }
    }
    let mut adjustment = from_params("curves", &base, None, mode)?;
    let Adjustment::Curves { master, per_channel, gray_pick_midpoints, .. } = &mut adjustment else {
        return Err(bad("curves eyedropper", "expected a Curves adjustment"));
    };
    let sample = sample.map(|v| v.clamp(0.0, 1.0));
    if mode == ColorMode::Grayscale {
        let tone = (sample[0] + sample[1] + sample[2]) / 3.0;
        move_curve_endpoint(master, tone, picker == CurvesEyedropper::Black, keep_other_end, false);
        return Ok(adjustment);
    }
    match picker {
        CurvesEyedropper::Black | CurvesEyedropper::White => {
            let black = picker == CurvesEyedropper::Black;
            let mut midpoints = gray_pick_midpoints.take().unwrap_or_default();
            for ((curve, value), midpoint) in per_channel.iter_mut().zip(sample).zip(&mut midpoints) {
                move_curve_endpoint(curve, value, black, keep_other_end, midpoint.is_some());
                // A failed replacement can use the regular scaling and leave the gray point in place.
                *midpoint = midpoint.and_then(|_| curve.get(1)).and_then(|point| gray_pick_midpoint(curve, Some(point.input)));
            }
            *gray_pick_midpoints = midpoints.iter().any(Option::is_some).then_some(midpoints);
            if let Some(endpoint) = if black { master.first_mut() } else { master.last_mut() } {
                endpoint.output = if black { 0.0 } else { 1.0 };
            }
        }
        CurvesEyedropper::NeutralGray => {
            // After a black or white pick moved an end point on a straight channel curve with an
            // unedited composite curve, place the gray midpoint at output 127 when it fits
            // between the channel's end points (#25619). Curves with inner points, an edited
            // composite curve, or unmoved default end points keep the luma-preserving anchor behaviour.
            let moved_straight = photocraft_doc::adjust::is_identity_curve(master)
                && per_channel.iter().all(|curve| matches!(curve.as_slice(), [first, last] if first.output.abs() < 1e-6 && (last.output - 1.0).abs() < 1e-6))
                && per_channel.iter().any(|curve| matches!(curve.as_slice(), [first, last] if first.input > 1e-6 || last.input < 1.0 - 1e-6));
            if moved_straight {
                let mut midpoints = [None; 3];
                let margin = 1.0 / 255.0;
                // Solve for a common post-curve output. A neutral sample can be clipped in one
                // channel or fall in a channel too narrow for a midpoint. That channel's output is
                // fixed, so include it in the target range for the other channels. For a chromatic
                // sample outside the end points, use the measured sequence's placement below.
                let neutral_sample = sample[0] == sample[1] && sample[1] == sample[2];
                let bounds: Option<[(f32, f32); 3]> = (|| {
                    let mut out = [(0.0f32, 0.0f32); 3];
                    for (slot, (curve, value)) in out.iter_mut().zip(per_channel.iter().zip(sample)) {
                        let [first, last] = curve.as_slice() else { return None };
                        if !neutral_sample && !(value > first.input + 1e-6 && value < last.input - 1e-6 && first.input + margin <= last.input - margin) {
                            return None;
                        }
                        *slot = (first.input, last.input);
                    }
                    Some(out)
                })();
                if let Some(bounds) = bounds {
                    let post = std::array::from_fn(|i| {
                        let (black, white) = bounds[i];
                        ((sample[i] - black) / (white - black)).clamp(0.0, 1.0)
                    });
                    let mut common_lo = 0.0f32;
                    let mut common_hi = 1.0f32;
                    for (i, &(b, w)) in bounds.iter().enumerate() {
                        let (lo, hi) = (b + margin, w - margin);
                        let (min_out, max_out) = if lo <= hi {
                            (
                                eval_three_point_spline(b, hi, w, CURVES_GRAY_MID_OUTPUT, sample[i]),
                                eval_three_point_spline(b, lo, w, CURVES_GRAY_MID_OUTPUT, sample[i]),
                            )
                        } else {
                            (post[i], post[i])
                        };
                        common_lo = common_lo.max(min_out);
                        common_hi = common_hi.min(max_out);
                    }
                    let target = if common_lo <= common_hi { rgb_luma(post).clamp(common_lo, common_hi) } else { (common_lo + common_hi) * 0.5 };
                    // Choose the midpoints on the hundredth-level grid the serializer keeps. One grid step
                    // can move a narrow channel's output by about a level, so try several neighbours of
                    // each solved input and take the combination whose saved curves agree best at the
                    // sample. When a common output exists but the saved curves miss it by more than a
                    // level, leave the channels unchanged.
                    type Candidate = (Option<f32>, Vec<CurvePoint>, f32);
                    let step = 1.0 / 255.0 / CURVE_COORDINATE_PRECISION;
                    // A whole-level sample reads the 256-level table an 8-bit document renders with. A
                    // fractional sample (16-bit or float documents) reads the interpolated 4096-entry
                    // table those documents render with, so it is not rounded to a level.
                    let output_at = |curve: &[CurvePoint], x: f32| {
                        let level = x.clamp(0.0, 1.0) * 255.0;
                        if (level - level.round()).abs() < 1e-3 {
                            photocraft_compose::adjust::curve_samples::<256>(curve).get(eight_bit_index(x)).copied().unwrap_or(0.0)
                        } else {
                            lut_at(&photocraft_compose::adjust::curve_lut(curve), x)
                        }
                    };
                    let candidates: [Vec<Candidate>; 3] = std::array::from_fn(|i| {
                        let unchanged = || (None, per_channel[i].clone(), output_at(&per_channel[i], sample[i]));
                        let (b, w) = bounds[i];
                        let (lo, hi) = (b + margin, w - margin);
                        if lo > hi {
                            return vec![unchanged()];
                        }
                        let input = if sample[i] <= b || sample[i] >= w {
                            (b + (w - b) * CURVES_GRAY_MID_OUTPUT).clamp(lo, hi)
                        } else {
                            solve_gray_midpoint(b, w, sample[i], target, lo, hi)
                        };
                        let grid = serialized_curve_level(input) / 255.0;
                        let mut placed: Vec<Candidate> = (-8i32..=8)
                            .filter_map(|k| {
                                let mut candidate = per_channel[i].clone();
                                let level = serialized_curve_level(grid + k as f32 * step);
                                // Keep the one-level margin to both end points; allow the rounding
                                // of the grid itself.
                                let slack = 0.5 / CURVE_COORDINATE_PRECISION + 1e-4;
                                if level < lo * 255.0 - slack || level > hi * 255.0 + slack {
                                    return None;
                                }
                                let mid = try_insert_gray_midpoint(&mut candidate, level / 255.0)?;
                                let output = output_at(&candidate, sample[i]);
                                Some((Some(mid), candidate, output))
                            })
                            .collect();
                        if placed.is_empty() {
                            placed.push(unchanged());
                        }
                        placed
                    });
                    let mut best: Option<(f32, f32, [usize; 3])> = None;
                    for (r, red) in candidates[0].iter().enumerate() {
                        for (g, green) in candidates[1].iter().enumerate() {
                            for (b, blue) in candidates[2].iter().enumerate() {
                                let outs = [red.2, green.2, blue.2];
                                let spread = outs.iter().fold(0.0f32, |m, &o| m.max(o)) - outs.iter().fold(1.0f32, |m, &o| m.min(o));
                                let miss: f32 = outs.iter().map(|o| (o - target).abs()).sum();
                                if best.is_none_or(|(s, m, _)| spread < s - 1e-6 || ((spread - s).abs() <= 1e-6 && miss < m)) {
                                    best = Some((spread, miss, [r, g, b]));
                                }
                            }
                        }
                    }
                    if let Some((_, _, picked)) =
                        best.filter(|(_, _, picked)| common_lo > common_hi || saved_levels_agree(&std::array::from_fn(|i| candidates[i][picked[i]].2)))
                    {
                        for (i, (curve, &k)) in per_channel.iter_mut().zip(&picked).enumerate() {
                            let (mid, candidate, _) = &candidates[i][k];
                            *curve = candidate.clone();
                            midpoints[i] = *mid;
                        }
                    }
                } else {
                    let luma_24 = (sample[0].powf(2.4) * 0.2126 + sample[1].powf(2.4) * 0.7152 + sample[2].powf(2.4) * 0.0722).powf(1.0 / 2.4);
                    let power = if luma_24 > 1e-6 && luma_24 < 1.0 - 1e-6 { Some((1.0 - CURVES_GRAY_MID_OUTPUT).ln() / (1.0 - luma_24).ln()) } else { None };
                    for (i, (curve, value)) in per_channel.iter_mut().zip(sample).enumerate() {
                        if let [first, last] = curve.as_slice() {
                            let t = match power {
                                Some(p) => (1.0 - (1.0 - value).powf(p)).clamp(0.0, 1.0),
                                None => CURVES_GRAY_MID_OUTPUT,
                            };
                            let raw_input = first.input + (last.input - first.input) * t;
                            let lo = first.input + margin;
                            let hi = last.input - margin;
                            if lo <= hi {
                                midpoints[i] = try_insert_gray_midpoint(curve, raw_input.clamp(lo, hi));
                            }
                        }
                    }
                }
                *gray_pick_midpoints = midpoints.iter().any(Option::is_some).then_some(midpoints);
            } else {
                // Use sampled luma instead of a fixed mid-gray so removing a cast keeps the sample's
                // brightness. The per-channel curves precede the composite curve, so invert the
                // existing master curve while preserving it.
                let target = inverse_master_target(master, rgb_luma(sample));
                let mut midpoints = gray_pick_midpoints.take().unwrap_or_default();
                for ((curve, value), midpoint) in per_channel.iter_mut().zip(sample).zip(&mut midpoints) {
                    anchor_curve(curve, value, target);
                    *midpoint = gray_pick_midpoint(curve, *midpoint);
                }
                *gray_pick_midpoints = midpoints.iter().any(Option::is_some).then_some(midpoints);
            }
        }
    }
    Ok(adjustment)
}

/// The `eyedropper` param of the Levels and Curves commands (`kind`), so agents and the CLI can
/// drive the dialog's Set Black/Neutral Gray/White Point pickers:
/// `{"point":"black"|"gray"|"white","at":[x,y]}` samples the merged composite at document pixel
/// (x, y) (`"size"`: the Eyedropper's Sample Size, 1 = Point Sample; `"zoom"`: the view zoom its
/// box follows), or `"color":[r,g,b]` (0–1) gives the sample directly. For Levels in CMYK and Lab,
/// `at` reads the document's own inks or stored Lab values ([`levels_native_sample`]) and a given
/// `color` is converted into the rows' space. The rest of `p` is the adjustment the picker edits.
/// `None` without the key.
pub fn eyedropper_from_params(s: &crate::Session, kind: &str, p: &Value) -> Result<Option<Adjustment>> {
    let Some(e) = p.get("eyedropper") else { return Ok(None) };
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let (picker, sample) = eyedropper_sample(&d.doc, None, e, None)?;
    let mut base = p.clone();
    if let Some(o) = base.as_object_mut() {
        o.remove("eyedropper");
    }
    if kind == "levels" {
        let cmyk = photocraft_compose::cmyk_space(&d.doc);
        return levels_eyedropper_rows(&base, picker, sample, levels_native_sample(&d.doc, None, e), cmyk.as_ref(), d.doc.mode).map(Some);
    }
    adjustment_eyedropper(kind, &base, picker, sample, d.doc.mode).map(Some)
}

/// Refuses a Levels pick on a CMYK colour set without the cyan, magenta or yellow ink (#25748): the three points set
/// those inks' rows and never the black ink's, so the pick would change nothing there and be reported as applied.
pub fn check_cmyk_pick_target(colors: crate::state::ColorChannels) -> Result<()> {
    if colors.indices().any(|k| k < 3) {
        return Ok(());
    }
    Err(bad(EYEDROPPER, "the CMYK points set the cyan, magenta and yellow inks, which the target leaves out"))
}

/// What `image.adjustments.levels` refuses about an `eyedropper` in a CMYK or Lab document from its params alone (#25748):
/// the Neutral Gray point in Lab, a CMYK colour set without cyan, magenta or yellow, a Lab one without Lightness. The
/// dispatcher runs it before a floating selection drops, so a refused pick leaves the piece floating; `run` repeats the
/// target checks on the Levels it resolved. A pick on a mask, alpha channel or Quick Mask, or without an `eyedropper`,
/// passes.
pub(crate) fn levels_pick_refusal(s: &crate::Session, p: &Value) -> Result<()> {
    let Some(e) = p.get("eyedropper").filter(|e| !e.is_null()) else { return Ok(()) };
    let Some(mode) = s.active().map(|st| st.doc.mode).filter(|mode| matches!(mode, ColorMode::Cmyk | ColorMode::Lab)) else { return Ok(()) };
    if crate::channel_cmds::gray_target(p).is_some() {
        return Ok(());
    }
    let picker = match e.get("point").and_then(Value::as_str) {
        Some("black") => Some(CurvesEyedropper::Black),
        Some("gray") => Some(CurvesEyedropper::NeutralGray),
        Some("white") => Some(CurvesEyedropper::White),
        _ => None,
    };
    if let Some(picker) = picker {
        check_eyedropper("levels eyedropper", picker, [0.0; 3], mode, true)?;
    }
    let Some(colors) = crate::color_channels::target(s, p)? else { return Ok(()) };
    match mode {
        ColorMode::Cmyk => check_cmyk_pick_target(colors),
        _ => check_lab_pick_target(colors),
    }
}

/// Refuses a Levels pick on a Lab colour set without Lightness (#25748): the black and white points set that row alone.
fn check_lab_pick_target(colors: crate::state::ColorChannels) -> Result<()> {
    if colors.indices().any(|k| k == 0) {
        return Ok(());
    }
    Err(bad(EYEDROPPER, "the Lab black and white points set Lightness, which the target leaves out"))
}

/// The params of a Levels pick on the Lab colour set `colors` (#25748): `p` without its
/// `eyedropper`, with the Lightness row of the pick `adj` named, so the set keeps it beside `p`'s
/// combined record. The pick moves Lightness alone, so a set without Lightness is refused instead
/// of reported as applied. Without a `lightness` record the pick is taken on the Lightness row as
/// [`crate::color_channels::tone_adjustment`] reads it: for Lightness alone the top-level record
/// with `gray` over it; in a set of several components, where those are the combined record, a
/// row of its own.
pub(crate) fn lab_set_pick_params(s: &crate::Session, kind: &str, p: &Value, adj: &Adjustment, colors: crate::state::ColorChannels) -> Result<Value> {
    check_lab_pick_target(colors)?;
    let own;
    let adj = if p.get("lightness").is_none_or(Value::is_null) {
        let mut q = p.clone();
        if let Some(o) = q.as_object_mut() {
            o.remove("eyedropper");
        }
        let unpicked = from_command_params(kind, &q, None, ColorMode::Lab)?;
        let unpicked = crate::color_channels::tone_adjustment(kind, &q, unpicked, ColorMode::Lab, colors)?;
        let row = to_params(&unpicked).get("lightness").cloned();
        if let (Some(o), Some(row), Some(eyedropper)) = (q.as_object_mut(), row, p.get("eyedropper")) {
            o.retain(|k, _| !matches!(k.as_str(), "inBlack" | "gamma" | "inWhite" | "outBlack" | "outWhite" | "gray"));
            o.insert("lightness".to_owned(), row);
            o.insert("eyedropper".to_owned(), eyedropper.clone());
        }
        own = destructive_eyedropper(s, kind, &q)?.ok_or_else(|| bad(EYEDROPPER, "missing eyedropper"))?;
        &own
    } else {
        adj
    };
    let mut tone = p.clone();
    if let (Value::Object(tone), Value::Object(picked)) = (&mut tone, to_params(adj)) {
        tone.remove("eyedropper");
        if let Some(row) = picked.get("lightness") {
            tone.insert("lightness".to_owned(), row.clone());
        }
    }
    Ok(tone)
}

/// The Image > Adjustments picker: a mask/alpha/Quick Mask is sampled directly in gray levels,
/// at its native depth, independently of the document's colour mode and channel visibility.
/// Adjustment-layer pickers keep sampling the colour composite through [`eyedropper_from_params`].
pub fn destructive_eyedropper(s: &crate::Session, kind: &str, p: &Value) -> Result<Option<Adjustment>> {
    if p.get("eyedropper").is_none() {
        return Ok(None);
    }
    let p = crate::channel_cmds::inject_target(s, &format!("image.adjustments.{kind}"), p.clone());
    let target = crate::channel_cmds::resolve_tone_target(s, false, &p)?;
    if crate::channel_cmds::gray_target(&p).is_none() {
        return eyedropper_from_params(s, kind, &p);
    }
    let d = s.active().ok_or(EngineError::NoDocument)?;
    // A Smart Filter mask starts as implicit Reveal All. Sampling it must not materialize it.
    let reveal_all;
    let surface = if crate::channel_cmds::target_of(&p) == crate::channel_cmds::Target::FilterMask {
        let layer = target.layer.and_then(|id| d.doc.layer(id)).ok_or_else(|| bad(EYEDROPPER, "no target layer"))?;
        crate::smart_cmds::filter_mask_paintable(layer).map_err(EngineError::Other)?;
        reveal_all = photocraft_doc::LayerMask::reveal_all();
        crate::mask_view_cmds::viewed_mask(layer, true).map_or(&reveal_all.surface, |m| &m.surface)
    } else {
        crate::channel_cmds::read_target_surface(&d.doc, target.layer, &p)?
    };
    let e = p.get("eyedropper").ok_or_else(|| bad(EYEDROPPER, "missing eyedropper"))?;
    let (picker, sample) = eyedropper_sample(&d.doc, None, e, Some(surface))?;
    let mut base = gray_tone_params(&p);
    if let Some(o) = base.as_object_mut() {
        o.remove("eyedropper");
    }
    adjustment_eyedropper(kind, &base, picker, sample, ColorMode::Grayscale).map(Some)
}

/// The `eyedropper` param of `layer.setAdjustment` on Levels or Curves adjustment layer `layer`:
/// the Properties panel's Set Black/Neutral Gray/White Point pickers. `at` samples the image the
/// layer adjusts (the composite with the layer hidden, like its Properties histogram), so clicking
/// the same pixel again maps it the same way. The picker edits the layer's adjustment with the
/// other keys of `p` merged over it. A black or white Curves pick that replaces a gray-pick
/// midpoint keeps the other end point (#25619). Other Curves end point picks use the original
/// scaling (#14377). `None` without the key.
pub fn layer_eyedropper(s: &crate::Session, layer: photocraft_doc::LayerId, p: &Value) -> Result<Option<Adjustment>> {
    let Some(e) = p.get("eyedropper") else { return Ok(None) };
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let l = d.doc.layer(layer).ok_or(EngineError::NoLayer(layer))?;
    let mut rest = p.clone();
    if let Some(o) = rest.as_object_mut() {
        o.remove("eyedropper");
    }
    let (kind, adj) = match &l.content {
        photocraft_doc::LayerContent::Adjustment(adj @ Adjustment::Curves { .. }) => ("curves", adj),
        photocraft_doc::LayerContent::Adjustment(adj @ Adjustment::Levels { .. }) => ("levels", adj),
        photocraft_doc::LayerContent::Adjustment(adj @ Adjustment::Vibrance { .. }) => return white_balance(&d.doc, layer, adj, &rest, e).map(Some),
        _ => return Err(bad(EYEDROPPER, "`eyedropper` applies to Levels, Curves and Vibrance adjustment layers only")),
    };
    if e.get("point").and_then(Value::as_str) == Some(WHITE_BALANCE) {
        return Err(bad(EYEDROPPER, "`eyedropper.point` \"whiteBalance\" applies to Vibrance layers only"));
    }
    let current = if user_keys(&rest).is_empty() { adj.clone() } else { from_command_params(kind, &rest, Some(adj), d.doc.mode)? };
    let (picker, sample) = eyedropper_sample(&d.doc, Some(layer), e, None)?;
    if kind == "levels" {
        let cmyk = photocraft_compose::cmyk_space(&d.doc);
        return levels_eyedropper_rows(&to_params(&current), picker, sample, levels_native_sample(&d.doc, Some(layer), e), cmyk.as_ref(), d.doc.mode).map(Some);
    }
    match kind {
        "curves" => curves_end_point_eyedropper(&to_params(&current), picker, sample, d.doc.mode, false),
        _ => adjustment_eyedropper(kind, &to_params(&current), picker, sample, d.doc.mode),
    }
    .map(Some)
}

const EYEDROPPER: &str = "eyedropper";

/// The `eyedropper.point` of the Vibrance Properties' White balance button (#18838).
pub const WHITE_BALANCE: &str = "whiteBalance";

/// Whether `doc` takes the Vibrance White balance eyedropper (#18838): Temperature and Tint change its
/// pixels (8- and 16-bit RGB).
pub fn white_balance_applies(doc: &photocraft_doc::Document) -> bool {
    photocraft_compose::adjust::temperature_tint::applies(1.0, 0.0, Some(doc.depth), doc.mode)
}

/// The White balance eyedropper of Vibrance layer `layer` (#18838): the Temperature and Tint that turn
/// the sample (the image below the layer, as for Levels) neutral through the layer, with `rest` merged
/// over the layer's Vibrance first; Vibrance and Saturation stay. Refused where Temperature and Tint do
/// nothing: outside 8- and 16-bit RGB.
fn white_balance(doc: &photocraft_doc::Document, layer: photocraft_doc::LayerId, adj: &Adjustment, rest: &Value, e: &Value) -> Result<Adjustment> {
    if e.get("point").and_then(Value::as_str) != Some(WHITE_BALANCE) {
        return Err(bad(EYEDROPPER, "`eyedropper.point` must be \"whiteBalance\" on a Vibrance layer"));
    }
    if !white_balance_applies(doc) {
        return Err(bad(EYEDROPPER, "White balance needs an 8- or 16-bit RGB document"));
    }
    let current = if user_keys(rest).is_empty() { adj.clone() } else { from_params("vibrance", rest, Some(adj), doc.mode)? };
    let Adjustment::Vibrance { vibrance, saturation, use_legacy, .. } = current else {
        return Err(bad(EYEDROPPER, "expected a Vibrance adjustment"));
    };
    // The layer's own input: the layers below it only, not what is composited over it, and before the
    // groups around it mix their result into the outside backdrop.
    let input = layer_input_document(doc, layer);
    let sample = eyedropper_color(&input, Some(layer), e, None, crate::sample_cmds::SampleLayers::CurrentAndBelow)?;
    if sample.iter().any(|v| !v.is_finite() || !(0.0..=1.0).contains(v)) {
        return Err(bad(EYEDROPPER, "sample components must be finite and in 0..1"));
    }
    let (temperature, tint) = photocraft_compose::adjust::temperature_tint::white_balance(sample, vibrance, saturation, use_legacy, Some(doc.depth))
        .ok_or_else(|| EngineError::Other("the Temperature and Tint responses are unavailable".into()))?;
    Ok(Adjustment::Vibrance { vibrance, saturation, temperature: temperature as f32, tint: tint as f32, use_legacy })
}

/// `doc` with the groups around `layer` made neutral: full opacity and fill, no masks, effects or
/// Blend If, and a group the compositor renders isolated blending Normal (a pass-through group that
/// composites into its backdrop stays pass-through). The compositor applies those after the group's
/// children, so with them gone the image at `layer` (the layers below it, see
/// [`crate::sample_cmds::SampleLayers::CurrentAndBelow`]) is the buffer the layer receives rather than
/// the group's mix of it with what lies outside. The innermost isolated group starts from
/// transparency, so everything outside it is hidden too: a half-transparent child there is sampled
/// as the layer receives it, not over the layers outside the group.
fn layer_input_document(doc: &photocraft_doc::Document, layer: photocraft_doc::LayerId) -> photocraft_doc::Document {
    let mut input = doc.clone();
    let walk = doc.walk();
    let Some(path) = walk.iter().find(|(_, _, l)| l.id == layer).map(|(p, _, _)| p.clone()) else { return input };
    let mut innermost_isolated = None;
    for depth in 1..path.len() {
        let at = path.get(..depth).unwrap_or_default();
        let Some(original) = doc.layer_at(at) else { continue };
        let isolated = !passes_through(doc, &walk, at, original);
        if let Some(group) = input.layer_at_mut(at) {
            group.opacity = 1.0;
            group.fill_opacity = 1.0;
            group.mask = None;
            group.vector_mask = None;
            group.effects = Default::default();
            group.blend_if = Default::default();
            if isolated {
                group.blend = photocraft_color::BlendMode::Normal;
                innermost_isolated = Some(depth);
            }
        }
    }
    if let Some(depth) = innermost_isolated {
        let scope = path.get(..depth).unwrap_or_default();
        // Everything that is neither inside the isolated group nor one of the groups holding it.
        for (p, _, _) in &walk {
            if !p.starts_with(scope)
                && !scope.starts_with(p)
                && let Some(l) = input.layer_at_mut(p)
            {
                l.visible = false;
            }
        }
        // The isolated group and the groups holding it no longer clip to a base outside: that base is
        // hidden now, and a hidden base hides its whole clipped run. Clipping inside the group stays.
        for k in 1..=depth {
            if let Some(l) = input.layer_at_mut(path.get(..k).unwrap_or_default()) {
                l.clipped = false;
            }
        }
    }
    input
}

/// Whether the compositor draws group `group` (at `path`) straight into its backdrop rather than
/// isolated: the conditions of its pass-through path (`photocraft_compose`'s `composite_layer`):
/// Pass Through, no frame, full fill, no effects, no Blend If, and not the base of a visible
/// clipping group while it holds an adjustment layer.
fn passes_through(
    doc: &photocraft_doc::Document,
    walk: &[(photocraft_doc::LayerPath, usize, &photocraft_doc::Layer)],
    path: &[usize],
    group: &photocraft_doc::Layer,
) -> bool {
    let photocraft_doc::LayerContent::Group(g) = &group.content else { return false };
    let Some((&index, parent)) = path.split_last() else { return false };
    // The layers clipped to the group: the siblings right after it with the clipping flag.
    let mut siblings: Vec<(usize, &photocraft_doc::Layer)> = walk
        .iter()
        .filter(|(p, _, _)| p.len() == path.len() && p.starts_with(parent) && p.last().is_some_and(|&i| i > index))
        .filter_map(|(p, _, l)| p.last().map(|&i| (i, *l)))
        .collect();
    siblings.sort_by_key(|(i, _)| *i);
    let clipped_visible = siblings.iter().map(|(_, l)| l).take_while(|l| l.clipped).any(|l| l.visible);
    let holds_adjustment = g.children.iter().any(|c| c.visible && matches!(c.content, photocraft_doc::LayerContent::Adjustment(_)));
    group.frame.is_none()
        && group.blend == photocraft_color::BlendMode::PassThrough
        && group.fill_opacity >= 1.0
        && !photocraft_compose::effects::has_effects(group)
        && !(clipped_visible && holds_adjustment)
        && !photocraft_compose::blend_if_active(group, doc.mode)
}

/// The picker and sample of an `eyedropper` param; `at` samples `doc` with layer `hide` hidden.
fn eyedropper_sample(
    doc: &photocraft_doc::Document,
    hide: Option<photocraft_doc::LayerId>,
    e: &Value,
    gray: Option<&photocraft_raster::Surface>,
) -> Result<(CurvesEyedropper, [f32; 3])> {
    const CMD: &str = EYEDROPPER;
    let picker = match e.get("point").and_then(Value::as_str) {
        Some("black") => CurvesEyedropper::Black,
        Some("gray") => CurvesEyedropper::NeutralGray,
        Some("white") => CurvesEyedropper::White,
        _ => return Err(bad(CMD, "`eyedropper.point` must be \"black\", \"gray\" or \"white\"")),
    };
    Ok((picker, eyedropper_color(doc, hide, e, gray, crate::sample_cmds::SampleLayers::All)?))
}

/// The sample of an `eyedropper` param (its `color`, or the image at `at`), whatever its `point`; `at`
/// samples `doc` with layer `hide` hidden, through `which` with `hide` as the active layer
/// (`CurrentAndBelow`: only the layers below it).
fn eyedropper_color(
    doc: &photocraft_doc::Document,
    hide: Option<photocraft_doc::LayerId>,
    e: &Value,
    gray: Option<&photocraft_raster::Surface>,
    which: crate::sample_cmds::SampleLayers,
) -> Result<[f32; 3]> {
    const CMD: &str = EYEDROPPER;
    let triple = |v: &Value| -> Option<[f64; 3]> {
        let a = v.as_array().filter(|a| a.len() == 3)?;
        Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?])
    };
    let sample = if let Some(c) = e.get("color") {
        let c = triple(c).ok_or_else(|| bad(CMD, "`eyedropper.color` must be [r, g, b] in 0..1"))?;
        c.map(|v| v as f32)
    } else if let Some(at) = e.get("at") {
        let xy = at.as_array().filter(|a| a.len() == 2).and_then(|a| Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?]));
        let [x, y] = xy.filter(|xy| xy.iter().all(|v| v.is_finite())).ok_or_else(|| bad(CMD, "`eyedropper.at` must be [x, y] in document pixels"))?;
        let (w, h) = (f64::from(doc.size.width), f64::from(doc.size.height));
        if x < 0.0 || y < 0.0 || x >= w || y >= h {
            return Err(bad(CMD, "`eyedropper.at` is outside the image"));
        }
        let size = crate::sample_cmds::size_param(CMD, e)?;
        let zoom = crate::sample_cmds::zoom_param(CMD, e)?;
        if let Some(surface) = gray {
            let area = crate::sample_cmds::sample_rect_at(x, y, size, zoom, doc.bounds()).ok_or_else(|| bad(CMD, "invalid sample area"))?;
            let mut sum = 0.0f64;
            for y in area.y0..area.y1 {
                for x in area.x0..area.x1 {
                    sum += f64::from(surface.sample_channel(x, y, 0));
                }
            }
            let count = u64::from(area.width()) * u64::from(area.height());
            if count == 0 {
                return Err(bad(CMD, "empty sample area"));
            }
            let mean = (sum / count as f64) as f32;
            if !mean.is_finite() {
                return Err(bad(CMD, "sample components must be finite"));
            }
            // Integer channels round the averaged value to their own depth; floats keep HDR.
            let depth = surface.format().sample;
            let mut encoded = [0u8; 4];
            photocraft_color::write_sample(&mut encoded, depth, 0, mean);
            let mean = photocraft_color::read_sample(&encoded, depth, 0);
            return Ok([mean; 3]);
        }
        let all = crate::sample_cmds::SampleLayers::All;
        let [r, g, b, a] = match hide {
            Some(id) => {
                let mut below = doc.clone();
                if let Some(l) = below.layer_mut(id) {
                    l.visible = false;
                }
                crate::sample_cmds::sample_color_at(&below, Some(id), x, y, size, zoom, which)
            }
            None => crate::sample_cmds::sample_color_at(doc, None, x, y, size, zoom, all),
        };
        if a <= 0.0 {
            return Err(bad(CMD, "the sampled pixel is transparent"));
        }
        [r, g, b]
    } else {
        return Err(bad(CMD, "`eyedropper` needs `at` [x, y] or `color` [r, g, b]"));
    };
    Ok(sample)
}

/// Who wrote the `[[in, out], …]` array [`parse_curve`] is reading: points a command was given, or
/// points the engine's own serializer wrote for a curve it holds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CurveSource {
    /// Points named by a script, an action step or an MCP call: 2..=16 of them, as the reference.
    Params,
    /// Points [`curve_arr`] wrote for a curve the engine holds, read back to check that the curve
    /// survives the round trip: those may run to [`MAX_CURVE_POINTS`], the limit of a curve a file
    /// carries or the engine's own edits place.
    Serialized,
}

/// `[[in, out], …]` in 0..255 as a command names them: sorted by input, the later of two points
/// closer than half a level wins, 2..=16 points with fractions truncated to whole levels
/// ([`CurveSource::Params`]) or 2..=19 points at the precision they were written
/// ([`CurveSource::Serialized`], which [`curve_arr`] writes at hundredths of a level).
pub fn parse_curve(cmd: &str, key: &str, v: &Value, source: CurveSource) -> Result<Vec<CurvePoint>> {
    let limit = match source {
        CurveSource::Params => MAX_CURVE_PARAM_POINTS,
        CurveSource::Serialized => MAX_CURVE_POINTS,
    };
    let err = || bad(cmd, format!("`{key}` must be an array of 2..={limit} [input, output] pairs in 0..255"));
    let a = v.as_array().ok_or_else(err)?;
    if a.len() < 2 || a.len() > limit {
        return Err(err());
    }
    let mut given: Vec<[f64; 2]> = Vec::with_capacity(a.len());
    for q in a {
        let q = q.as_array().filter(|q| q.len() == 2).ok_or_else(err)?;
        // Like Photoshop, a point outside 0..255 is refused rather than moved onto the edge.
        let level = |v: Option<&Value>| v.and_then(Value::as_f64).filter(|v| (-1e-6..=255.0 + 1e-6).contains(v));
        given.push([level(q.first()).ok_or_else(err)?, level(q.get(1)).ok_or_else(err)?]);
    }
    let point = |p: &[f64; 2]| CurvePoint { input: (p[0] as f32).clamp(0.0, 255.0) / 255.0, output: (p[1] as f32).clamp(0.0, 255.0) / 255.0 };
    // Sort by input - a stable sort keeps points at one input in the order they were given - and
    // let each point replace its neighbour closer than half a level: the reference keeps the point
    // given last at one input, so the later of two duplicates wins.
    let collapse = |mut pairs: Vec<[f64; 2]>| {
        pairs.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let mut kept: Vec<[f64; 2]> = Vec::with_capacity(pairs.len());
        for p in pairs {
            match kept.last_mut() {
                Some(last) if (point(&p).input - point(last).input).abs() < CURVE_POINT_DUPLICATE_DISTANCE => *last = p,
                _ => kept.push(p),
            }
        }
        kept
    };
    // The reference truncates fractional coordinates of what a command is given to whole levels:
    // `127.5,160.4` acts as `127,160`. Points the engine wrote itself (an eyedropper's anchor sits at
    // the sampled level, hundredths of a level) keep their precision.
    if source == CurveSource::Params {
        for p in &mut given {
            *p = p.map(f64::trunc);
        }
    }
    let given = collapse(given);
    let pts = given.iter().map(point).collect::<Vec<_>>();
    if pts.len() < 2 {
        return Err(err());
    }
    Ok(pts)
}

/// A pencil-mode map param: exactly [`CURVE_MAP_LEN`] outputs in 0..255.
fn parse_map(cmd: &str, key: &str, v: &Value) -> Result<Vec<CurvePoint>> {
    let err = || bad(cmd, format!("`{key}` must be {CURVE_MAP_LEN} output levels in 0..255 (a pencil-drawn map) or [input, output] pairs"));
    let a = v.as_array().filter(|a| a.len() == CURVE_MAP_LEN).ok_or_else(err)?;
    let outs =
        a.iter().map(|x| x.as_f64().filter(|x| x.is_finite()).map(|x| (x as f32).clamp(0.0, 255.0) / 255.0)).collect::<Option<Vec<_>>>().ok_or_else(err)?;
    Ok(curve_map(&outs))
}

/// A Curves channel param in the adjustment's mode: `[[in, out], …]` points (drawn into a map in
/// pencil mode) or a [`CURVE_MAP_LEN`]-level map (fitted with points outside pencil mode).
fn parse_curve_in(cmd: &str, key: &str, v: &Value, pencil: bool) -> Result<Vec<CurvePoint>> {
    if v.as_array().and_then(|a| a.first()).is_some_and(Value::is_number) {
        let map = parse_map(cmd, key, v)?;
        Ok(if pencil { map } else { map_to_points(&map) })
    } else {
        // Both what a command names and what the engine serialized arrive here (`from_params` is
        // also the inverse of `to_params`), so the wide limit and the written precision apply;
        // [`from_command_params`] holds a command's own params to the reference's rules first.
        let pts = parse_curve(cmd, key, v, CurveSource::Serialized)?;
        Ok(if pencil { points_to_map(&pts) } else { pts })
    }
}

fn curves(r: &Reader<'_>, base: Option<&Adjustment>, mode: ColorMode) -> Result<Adjustment> {
    let (mut master, mut chans, base_space, base_pencil, base_midpoints) = match base {
        Some(Adjustment::Curves { master, per_channel, space, black, pencil, gray_pick_midpoints }) => (
            master.clone(),
            [per_channel[0].clone(), per_channel[1].clone(), per_channel[2].clone(), black.clone()],
            Some(*space),
            *pencil,
            gray_pick_midpoints.unwrap_or_default(),
        ),
        _ => (identity_curve(), std::array::from_fn(|_| identity_curve()), None, false, [None; 3]),
    };
    let space = space_of(r, base_space, mode);
    if base_space.is_some_and(|b| b != space) {
        chans = std::array::from_fn(|_| identity_curve());
    }
    let pencil = r.boolean("pencil", base_pencil)?;
    // Every stored curve in the adjustment's mode: maps are drawn from the spline when switching
    // to the pencil, fitted with points when switching back, and filled out to full maps.
    let convert = |c: Vec<CurvePoint>| match (base_pencil, pencil) {
        (false, true) => points_to_map(&c),
        (true, false) => map_to_points(&c),
        (true, true) if c.len() != CURVE_MAP_LEN => curve_map(&curve_map_outputs(&c)),
        _ => c,
    };
    let [c0, c1, c2, k] = chans;
    let [m, c0, c1, c2, k] = [master, c0, c1, c2, k].map(convert);
    (master, chans) = (m, [c0, c1, c2, k]);
    let composite = r.get("points").or_else(|| r.get("gray"));
    if let Some(v) = composite {
        let c = parse_curve_in(r.cmd, "points", v, pencil)?;
        if space == ToneSpace::Lab {
            chans[0] = c;
        } else {
            master = c;
        }
    }
    for (i, key) in channel_keys(space).iter().enumerate() {
        if let Some(v) = r.get(key)
            && let Some(slot) = chans.get_mut(i)
        {
            *slot = parse_curve_in(r.cmd, key, v, pencil)?;
        }
    }
    let passes = r.num("smooth", 0.0, 0.0, MAX_SMOOTH_PASSES)?.round() as usize;
    if pencil {
        // Smoothed, then held at the params' precision so `to_params` round-trips exactly.
        let level = |o: f32| (o * 255.0 * CURVE_COORDINATE_PRECISION).round() / CURVE_COORDINATE_PRECISION / 255.0;
        for c in std::iter::once(&mut master).chain(chans.iter_mut()) {
            let mut outs = curve_map_outputs(c);
            for _ in 0..passes {
                smooth_curve_map(&mut outs);
            }
            *c = curve_map(&outs.into_iter().map(level).collect::<Vec<_>>());
        }
    }
    let gray_pick_midpoints = if !pencil && mode == ColorMode::Rgb && space == ToneSpace::Rgb && photocraft_doc::adjust::is_identity_curve(&master) {
        let recorded = r.p.get(CURVES_GRAY_PICK_MIDPOINTS);
        let levels = recorded.and_then(Value::as_array).filter(|points| points.len() == 3);
        let midpoints = std::array::from_fn(|i| {
            let input = if let Some(levels) = levels {
                levels[i].as_f64().filter(|x| (0.0..=255.0).contains(x)).map(|level| level as f32 / 255.0)
            } else if recorded.is_none() && r.get(channel_keys(space)[i]).is_none() {
                base_midpoints[i]
            } else {
                None
            };
            gray_pick_midpoint(&chans[i], input)
        });
        midpoints.iter().any(Option::is_some).then_some(midpoints)
    } else {
        None
    };
    let [c0, c1, c2, black] = chans;
    let identity = if pencil { is_identity_map(&black) } else { photocraft_doc::adjust::is_identity_curve(&black) };
    let black = if space == ToneSpace::Cmyk && !identity { black } else { Vec::new() };
    Ok(Adjustment::Curves { master, per_channel: [c0, c1, c2], space, black, pencil, gray_pick_midpoints })
}

fn levels_obj(c: &LevelsChannel) -> Value {
    let q = |v: f32| (v * 255.0 * 100.0).round() / 100.0;
    json!({"inBlack": q(c.in_black), "gamma": (c.gamma * 1000.0).round() / 1000.0, "inWhite": q(c.in_white), "outBlack": q(c.out_black), "outWhite": q(c.out_white)})
}

/// `[[location 0..1, colour], …]` (colour as for `color`), sorted by location.
fn gradient_stops(cmd: &str, v: &Value) -> Result<Vec<(f32, [f32; 3])>> {
    let err = || bad(cmd, "`stops` must be an array of 1..=64 [location 0..1, colour] pairs");
    let a = v.as_array().filter(|a| (1..=64).contains(&a.len())).ok_or_else(err)?;
    let mut out = Vec::with_capacity(a.len());
    for s in a {
        let (t, c) = match s {
            Value::Array(p) if p.len() == 2 => (p.first(), p.get(1)),
            Value::Object(o) => (o.get("location"), o.get("color")),
            _ => return Err(err()),
        };
        let t = t.and_then(Value::as_f64).filter(|t| t.is_finite()).ok_or_else(err)?;
        let c = color_of(cmd, "stops", c.ok_or_else(err)?)?;
        out.push(((t as f32).clamp(0.0, 1.0), c));
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(out)
}

/// Keep a flat ramp editable and writable in formats that require at least two stops.
fn expand_single_stop(stops: &mut Vec<(f32, [f32; 3])>) -> bool {
    let [(_, color)] = stops.as_slice() else { return false };
    *stops = vec![(0.0, *color), (1.0, *color)];
    true
}

/// A Gradient Map's Photoshop gradient as params: `{"stops": [[location, "#rrggbb"], …],
/// "midpoints": [0.05..0.95 per segment], "smoothness": 0..1, "method": name}`.
pub fn source_params(src: &photocraft_doc::adjust::GradientSource) -> Value {
    json!({
        "stops": src.stops.iter().map(|(t, c)| json!([t, hex(*c)])).collect::<Vec<_>>(),
        "midpoints": src.midpoints,
        "smoothness": src.smoothness,
        "method": src.method,
    })
}

/// What an adjustment command has to say about params [`from_params`] takes another way than they
/// read: a Gradient Map `source.method` that names no method draws Classic, as in the reference
/// application (#14704), and the command's result says so in `warnings`.
pub fn warnings(kind: &str, p: &Value) -> Vec<String> {
    if kind == "rawDevelop" {
        return raw_develop_warnings(p);
    }
    if kind != "gradientMap" {
        return Vec::new();
    }
    let method = p.get("source").and_then(|s| s.get("method")).filter(|m| !m.is_null());
    method
        .filter(|m| m.as_str().and_then(Method::from_name).is_none())
        .map(|m| format!("unknown `source.method` {m}: the gradient uses classic (the methods are classic, perceptual, linear and smooth)"))
        .into_iter()
        .collect()
}

/// The RAW Develop controls `p` sets that a RAW Develop layer keeps but doesn't apply yet (#1755): those that need the
/// whole image or neighbouring pixels ([`photocraft_algo::camera_raw::FRAME_CONTROLS`]), which a render tile doesn't hold.
/// A control counts by the value the layer keeps, read and clamped as the command reads it, so one clamped to neutral
/// (`"noiseLuminance": -10` keeps 0) is not reported. Only the frame controls `p` gives are read, so a key the command
/// ignores (a null, here or inside a grade wheel) doesn't hide the others.
fn raw_develop_warnings(p: &Value) -> Vec<String> {
    let given: Map<String, Value> = photocraft_algo::camera_raw::FRAME_CONTROLS
        .iter()
        .filter_map(|(key, _)| p.get(*key).filter(|v| !v.is_null()).map(|v| ((*key).to_string(), v.clone())))
        .collect();
    if given.is_empty() {
        return Vec::new();
    }
    let Ok(read) = crate::lens_cmds::raw_params("rawDevelop", &Value::Object(given)) else { return Vec::new() };
    let unapplied = photocraft_algo::camera_raw::frame_controls_set(&read);
    if unapplied.is_empty() {
        return Vec::new();
    }
    vec![format!(
        "a RAW Develop layer doesn't apply {} yet (they need the whole image or neighbouring pixels): the layer keeps the values, the composite leaves them out",
        unapplied.join(", ")
    )]
}

/// An adjustment command's `result` with its [`warnings`], unchanged when there are none.
pub(crate) fn with_warnings(mut result: Value, warnings: Vec<String>) -> Value {
    if !warnings.is_empty() {
        if !result.is_object() {
            result = json!({});
        }
        result["warnings"] = json!(warnings);
    }
    result
}

/// [`source_params`] read back, checked: 1..=64 stops (sorted), one midpoint (0.05..0.95) per
/// segment (default halfway), Smoothness 0..1 (default 0). Omitted methods use Classic, and so do
/// unknown ones, which [`warnings`] reports.
fn gradient_source(cmd: &str, v: &Value) -> Result<photocraft_doc::adjust::GradientSource> {
    let o = v.as_object().ok_or_else(|| bad(cmd, "`source` must be {stops, midpoints?, smoothness?, method?}"))?;
    let stops = gradient_stops(cmd, o.get("stops").ok_or_else(|| bad(cmd, "`source.stops` is missing"))?)?;
    let segments = stops.len() - 1;
    let midpoints = match o.get("midpoints") {
        None | Some(Value::Null) => vec![0.5; segments],
        Some(Value::Array(a)) if a.len() == segments => a
            .iter()
            .map(|m| m.as_f64().filter(|m| m.is_finite() && *m <= 0.95).map(|m| m.max(0.05) as f32))
            .collect::<Option<Vec<f32>>>()
            .ok_or_else(|| bad(cmd, "`source.midpoints` must be numbers in 0.05..0.95"))?,
        Some(_) => return Err(bad(cmd, format!("`source.midpoints` must hold {segments} numbers, one per segment"))),
    };
    let smoothness = match o.get("smoothness") {
        None | Some(Value::Null) => 0.0,
        Some(s) => s.as_f64().filter(|s| s.is_finite() && (0.0..=1.0).contains(s)).ok_or_else(|| bad(cmd, "`source.smoothness` must be 0..1"))? as f32,
    };
    let method = o.get("method").and_then(Value::as_str).and_then(Method::from_name).unwrap_or(Method::Classic).name().to_string();
    Ok(photocraft_doc::adjust::GradientSource { stops, midpoints, smoothness, method })
}

/// Params with the private keys (`layer`, `coalesce`, `__kind`) removed.
pub fn user_keys(p: &Value) -> Map<String, Value> {
    p.as_object()
        .map(|o| {
            o.iter()
                .filter(|(k, _)| !matches!(k.as_str(), "layer" | "coalesce" | "channel" | "targetChannel") && !k.starts_with("__"))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod curves_point_params_tests;
#[cfg(test)]
mod gradient_map_midpoint_clamp_tests;
#[cfg(test)]
mod gradient_map_script_params_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod curves_eyedropper_endpoints_tests;

#[cfg(test)]
mod brightness_contrast_limits_tests;

#[cfg(test)]
mod gradient_map_default_gradient_tests;

#[cfg(test)]
mod gradient_map_layer_default_tests;

#[cfg(test)]
mod hue_saturation_sets_tests;

#[cfg(test)]
mod levels_degenerate_input_tests;
#[cfg(test)]
#[path = "levels_white_eyedropper_gamma_tests.rs"]
mod levels_white_eyedropper_gamma_tests;

#[cfg(test)]
#[path = "photo_filter_presets_tests.rs"]
mod photo_filter_presets_tests;

#[cfg(test)]
#[path = "curves_eyedropper_sequence_tests.rs"]
mod curves_eyedropper_sequence_tests;
