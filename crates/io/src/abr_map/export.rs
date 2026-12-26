//! Brush presets → Photoshop brushes (`.abr`): the reverse of [`read_abr`](super::read_abr).
//!
//! [`AbrWriter`] takes presets one at a time, so a caller can load one brush's full tips, add it
//! and drop them. Each preset becomes a `brushPreset` descriptor with the keys the import reads;
//! its sampled tips and texture tiles are embedded once each, however many presets use them. A
//! procedural texture is drawn into a tile, since the format only holds bitmaps. Settings the
//! format has no place for are listed in [`AbrExport::warnings`].
//!
//! Keys and their value types follow the published sample brush files of ag-psd
//! (MIT, <https://github.com/Agamnentzar/ag-psd>, `test/abr-read` at the commit of
//! `xtask/src/corpus_pins.rs`). Options the format keeps as integers (Opacity, Flow, Brush Pose…)
//! are rounded to whole units.

use std::collections::{BTreeMap, HashMap, HashSet};

use craft_psd::abr::{self, AbrSample};
use craft_psd::descriptor::{Descriptor, Id, UnicodeString, Value};
use craft_psd::patterns::PsdPattern;
use photocraft_paint::{
    BrushPreset, BrushSettings, Control, Dynamic, GrayTile, MaskMode, MixerSettings, Pattern, PresetCaptures, ResponseCurve, TipShape, brush::Smoothing,
};

use crate::effects_map::{blend_has_id, blend_value};

/// Most brush names one warning lists.
const NAMES_IN_WARNING: usize = 5;

/// A written file plus everything it could not hold.
#[derive(Clone, Debug, Default)]
pub struct AbrExport {
    pub bytes: Vec<u8>,
    /// Presets written.
    pub count: usize,
    pub warnings: Vec<String>,
}

/// A bitmap's id, a hash of its size and samples: equal tips share one entry of the file.
type TileId = String;

/// Collects presets and writes them as one version 6 file.
#[derive(Default)]
pub struct AbrWriter {
    samples: Vec<AbrSample>,
    sample_ids: HashSet<TileId>,
    patterns: Vec<PsdPattern>,
    /// The name in `patterns` of each tile.
    pattern_names: HashMap<TileId, String>,
    /// Decoded bytes of `samples` and `patterns`, which a reader caps over the whole file.
    decoded: usize,
    presets: Vec<Descriptor>,
    folders: Vec<Vec<String>>,
    /// The presets each unsupported setting was dropped from, by setting.
    dropped: BTreeMap<&'static str, Vec<String>>,
}

impl AbrWriter {
    /// Adds `preset` in the file's folder `folder` (outermost first; empty = top level). Its
    /// stored bitmaps must be loaded: a preview in place of a tip is refused, not written. A
    /// preset that is refused leaves the writer as it was, so other presets can still be added.
    pub fn add(&mut self, preset: &BrushPreset, folder: Vec<String>) -> Result<(), String> {
        if self.presets.len() >= abr::MAX_BRUSHES {
            return Err(format!("an .abr file holds at most {} brushes", abr::MAX_BRUSHES));
        }
        let mark = (self.samples.len(), self.patterns.len(), self.decoded);
        let descriptor = match self.preset(preset) {
            Ok(descriptor) => descriptor,
            Err(e) => {
                self.roll_back(mark);
                return Err(format!("\"{}\": {e}", preset.name));
            }
        };
        for what in unsupported(preset) {
            self.dropped.entry(what).or_default().push(preset.name.clone());
        }
        if folder.len() > abr::MAX_FOLDER_DEPTH {
            self.dropped.entry("Folders nested more than 32 deep").or_default().push(preset.name.clone());
        }
        self.presets.push(descriptor);
        self.folders.push(folder);
        Ok(())
    }

    /// Removes the bitmaps added since `mark`, and their bytes from the budget.
    fn roll_back(&mut self, (samples, patterns, decoded): (usize, usize, usize)) {
        for sample in self.samples.drain(samples..) {
            self.sample_ids.remove(&sample.id);
        }
        for pattern in self.patterns.drain(patterns..) {
            self.pattern_names.remove(&pattern.id);
        }
        self.decoded = decoded;
    }

    /// The finished file.
    pub fn finish(self) -> Result<AbrExport, String> {
        let bytes = abr::write_v6_folders(2, &self.samples, &self.patterns, &self.presets, &self.folders, true).map_err(|e| e.to_string())?;
        let warnings = self.dropped.iter().map(|(what, names)| format!("{what} can't be saved in an .abr file: {}", name_list(names))).collect();
        Ok(AbrExport { bytes, count: self.presets.len(), warnings })
    }

    fn preset(&mut self, p: &BrushPreset) -> Result<Descriptor, String> {
        let b = &p.brush;
        let mut d = Descriptor::new("brushPreset").with("Nm  ", text(&p.name)).with("Brsh", object(self.main_tip(b)?));

        let s = &b.shape_dynamics;
        d = d.with("useTipDynamics", Value::Boolean(s.enabled));
        if s.enabled {
            d = d
                .with("flipX", Value::Boolean(s.flip_x_jitter))
                .with("flipY", Value::Boolean(s.flip_y_jitter))
                .with("brushProjection", Value::Boolean(s.brush_projection))
                .with("minimumDiameter", percent(s.size.minimum))
                .with("minimumRoundness", percent(s.roundness.minimum))
                .with("tiltScale", percent(s.tilt_scale))
                .with("szVr", dynamic(&s.size))
                .with("angleDynamics", dynamic(&s.angle))
                .with("roundnessDynamics", dynamic(&s.roundness));
        }

        let s = &b.scattering;
        d = d.with("useScatter", Value::Boolean(s.enabled));
        if s.enabled {
            d = d
                .with("Spcn", percent(1.0))
                .with("Cnt ", count(s.count))
                .with("bothAxes", Value::Boolean(s.both_axes))
                .with("countDynamics", dynamic(&s.count_jitter))
                .with("scatterDynamics", dynamic(&s.scatter));
        }

        let dual = &b.dual_brush;
        let mut db = Descriptor::new("dualBrush").with("useDualBrush", Value::Boolean(dual.enabled));
        if dual.enabled {
            let tip = self
                .tip(&dual.tip, "Sampled Tip")?
                .with("Dmtr", pixels(dual.size))
                .with("Hrdn", percent(dual.hardness))
                .with("Angl", degrees(dual.angle))
                .with("Rndn", percent(dual.roundness))
                .with("Spcn", percent(dual.spacing))
                .with("Intr", Value::Boolean(true))
                .with("flipX", Value::Boolean(false))
                .with("flipY", Value::Boolean(false));
            db = db
                .with("Flip", Value::Boolean(dual.flip))
                .with("Brsh", object(tip))
                .with("BlnM", mask_code(dual.mode))
                .with("useScatter", Value::Boolean(dual.scatter > 0.0 || dual.count > 1))
                .with("Spcn", percent(1.0))
                .with("Cnt ", count(dual.count))
                .with("bothAxes", Value::Boolean(dual.both_axes))
                .with("countDynamics", dynamic(&Dynamic::default()))
                .with("scatterDynamics", dynamic(&Dynamic::jitter(dual.scatter)));
        }
        d = d.with("dualBrush", object(db)).with("brushGroup", object(Descriptor::new("brushGroup").with("useBrushGroup", Value::Boolean(false))));

        let t = &b.texture;
        d = d.with("useTexture", Value::Boolean(t.enabled));
        if t.enabled {
            // The model's -1..0 and 0..1 halves of Contrast onto the file's -50..0 and 0..100.
            let contrast = t.contrast * if t.contrast < 0.0 { 50.0 } else { 100.0 };
            d = d
                .with("TxtC", Value::Boolean(t.each_tip))
                .with("interpretation", Value::Boolean(true))
                .with("textureBlendMode", mask_code(t.mode))
                .with("textureDepth", percent(t.depth))
                .with("minimumDepth", percent(t.depth_jitter.minimum))
                .with("textureDepthDynamics", dynamic(&t.depth_jitter))
                .with("Txtr", object(self.pattern(&t.pattern)?))
                .with("textureScale", percent(t.scale))
                .with("InvT", Value::Boolean(t.invert))
                .with("textureBrightness", integer(t.brightness * 150.0))
                .with("textureContrast", integer(contrast));
        }
        d = d.with("protectTexture", Value::Boolean(b.protect_texture));

        let t = &b.transfer;
        let base = applied_flow(p);
        let (flow, flow_dynamic) = file_flow(b, base);
        d = d.with("usePaintDynamics", Value::Boolean(t.enabled));
        if t.enabled {
            d = d.with("prVr", dynamic(&flow_dynamic)).with("opVr", dynamic(&t.opacity)).with("wtVr", dynamic(&t.wetness)).with("mxVr", dynamic(&t.mix));
        }

        let c = &b.color_dynamics;
        d = d.with("useColorDynamics", Value::Boolean(c.enabled));
        if c.enabled {
            d = d
                .with("clVr", dynamic(&c.fg_bg))
                .with("H   ", percent(c.hue_jitter))
                .with("Strt", percent(c.saturation_jitter))
                .with("Brgh", percent(c.brightness_jitter))
                .with("purity", percent(c.purity))
                .with("colorDynamicsPerTip", Value::Boolean(c.per_tip));
        }

        d = d
            .with("Wtdg", Value::Boolean(b.wet_edges))
            .with("Nose", Value::Boolean(b.noise))
            .with("Rpt ", Value::Boolean(b.build_up))
            .with("useBrushSize", Value::Boolean(p.captures.size));

        let pose = &b.pose;
        d = d.with("useBrushPose", Value::Boolean(pose.enabled));
        if pose.enabled {
            // The file's tilt is ±100 %, the model's ±90°.
            d = d
                .with("overridePoseAngle", Value::Boolean(pose.override_rotation))
                .with("overridePoseTiltX", Value::Boolean(pose.override_tilt_x))
                .with("overridePoseTiltY", Value::Boolean(pose.override_tilt_y))
                .with("overridePosePressure", Value::Boolean(pose.override_pressure))
                .with("brushPosePressure", percent(pose.pressure))
                .with("brushPoseTiltX", integer(pose.tilt_x / 0.9))
                .with("brushPoseTiltY", integer(pose.tilt_y / 0.9))
                .with("brushPoseAngle", integer(pose.rotation));
        }

        if p.captures.tool_settings {
            d = d.with("toolOptions", object(tool_options(b, flow)));
        } else if writes_lone_flow(flow) {
            // The file has no other place for a strength. An object with only a Flow captures no tool
            // settings: the import turns it back into the Transfer dynamic (`faint_dynamic`).
            d = d.with("toolOptions", object(flow_option(flow)));
        }
        Ok(d)
    }

    /// The Brush Tip Shape object of `b`.
    fn main_tip(&mut self, b: &BrushSettings) -> Result<Descriptor, String> {
        if let Some(bristles) = b.tip.bristles() {
            return Ok(bristle_tip(bristles)
                .with("Dmtr", pixels(b.size))
                .with("Angl", degrees(b.angle))
                .with("Spcn", percent(b.spacing))
                .with("Intr", Value::Boolean(b.spacing_enabled)));
        }
        let mut t = self.tip(&b.tip, b.tip_name.as_deref().unwrap_or_default().trim())?.with("Dmtr", pixels(b.size));
        // A sampled tip has no hardness of its own.
        if *b.tip == TipShape::Round {
            t = t.with("Hrdn", percent(b.hardness));
        }
        Ok(t.with("Angl", degrees(b.angle))
            .with("Rndn", percent(b.roundness))
            .with("Spcn", percent(b.spacing))
            .with("Intr", Value::Boolean(b.spacing_enabled))
            .with("flipX", Value::Boolean(b.flip_x))
            .with("flipY", Value::Boolean(b.flip_y)))
    }

    /// A `computedBrush`, or a `sampledBrush` naming the embedded bitmap; `name` is the sampled tip's own,
    /// empty for an unnamed one, so an import doesn't take a made-up name for the tip's.
    fn tip(&mut self, tip: &TipShape, name: &str) -> Result<Descriptor, String> {
        if !tip.is_loaded() {
            return Err("its brush tip isn't loaded".into());
        }
        let Some(tile) = tip.bitmap() else { return Ok(Descriptor::new("computedBrush")) };
        check_tile(tile)?;
        if tile.width.max(tile.height) > abr::MAX_EDGE {
            return Err(format!("its {}×{} brush tip is too large (the limit is {} px)", tile.width, tile.height, abr::MAX_EDGE));
        }
        let (depth, data) = encode(tile);
        let id = tile_id(tile, &data);
        if !self.sample_ids.contains(&id) {
            // A reader skips the tips past its limit, and the brushes that use them.
            if self.samples.len() >= abr::MAX_BRUSHES {
                return Err(format!("an .abr file holds at most {} brush tips: export fewer brushes at a time", abr::MAX_BRUSHES));
            }
            self.charge(data.len())?;
            self.sample_ids.insert(id.clone());
            self.samples.push(AbrSample { id: id.clone(), width: tile.width, height: tile.height, depth, data });
        }
        Ok(Descriptor::new("sampledBrush").with("Nm  ", text(name)).with("sampledData", text(&id)))
    }

    /// Counts `bytes` more of decoded bitmaps; a file past the cap would not open again.
    fn charge(&mut self, bytes: usize) -> Result<(), String> {
        let decoded = self.decoded.saturating_add(bytes);
        if decoded > abr::MAX_TOTAL_BYTES {
            return Err("the brush tips and textures are too large for one file: export fewer brushes at a time".into());
        }
        self.decoded = decoded;
        Ok(())
    }

    /// A `Ptrn` reference to the embedded texture.
    fn pattern(&mut self, pattern: &Pattern) -> Result<Descriptor, String> {
        let drawn;
        let tile = match pattern {
            Pattern::Procedural { style, size, seed } => {
                let image = photocraft_paint::procedural::pattern(*style, *size, *seed);
                let (w, h) = (image.width as u32, image.height as u32);
                drawn = GrayTile::from_fn(w, h, |x, y| image.data.get(y as usize * image.width + x as usize).copied().unwrap_or(0.0));
                &drawn
            }
            Pattern::Tile(tile) => tile,
            Pattern::Stored(stored) if stored.is_loaded() => stored.bitmap(),
            Pattern::Stored(_) => return Err("its texture isn't loaded".into()),
        };
        check_tile(tile)?;
        let (depth, data) = encode(tile);
        let id = tile_id(tile, &data);
        let name = match self.pattern_names.get(&id) {
            Some(name) => name.clone(),
            None => {
                self.charge(data.len())?;
                let name = format!("Brush Texture {}", self.patterns.len() + 1);
                self.patterns.push(PsdPattern {
                    mode: 1,
                    width: tile.width,
                    height: tile.height,
                    name: name.clone(),
                    id: id.clone(),
                    palette: None,
                    depth,
                    channels: vec![data],
                    alpha: None,
                });
                self.pattern_names.insert(id.clone(), name.clone());
                name
            }
        };
        Ok(Descriptor::new("Ptrn").with("Nm  ", text(&name)).with("Idnt", text(&id)))
    }
}

/// The Flow that picking `p` sets. A preset without tool settings keeps the tool's, so its stored
/// Flow is never applied and doesn't count: it paints at its strength times whatever the tool has.
fn applied_flow(p: &BrushPreset) -> f32 {
    if p.captures.tool_settings { p.brush.flow } else { 1.0 }
}

/// The Flow and the Transfer flow dynamic the file gets, over the preset's `base` Flow
/// ([`applied_flow`]). The file holds no response curve, so a curve that only makes the brush fainter
/// goes into the Flow instead: one that gives every dab the same amount, and a straight pen pressure
/// curve from zero that ends below 100 %.
fn file_flow(b: &BrushSettings, base: f32) -> (f32, Dynamic) {
    let d = b.transfer.flow;
    let points = d.curve.points();
    let (Some(&[x0, y0]), Some(&[x1, y1])) = (points.first(), points.last()) else { return (base, d) };
    // Off and the direction controls ignore the curve.
    let curved = matches!(d.control, Control::Fade | Control::PenPressure | Control::PenTilt | Control::StylusWheel | Control::Rotation);
    if !b.transfer.enabled || !curved {
        return (base, d);
    }
    let minimum = d.minimum.clamp(0.0, 1.0);
    // The most the dynamic gives, at the curve's end.
    let top = minimum + (1.0 - minimum) * y1;
    // The Flow is a whole percentage: a faint brush must not round to one that paints nothing.
    let scaled = |amount: f32| if base * amount > 0.0 { (base * amount).max(0.01) } else { 0.0 };
    // Outputs never fall, so equal ends are a flat curve. Jitter can't go below the Minimum, which is
    // all a curve at zero leaves.
    if y0 == y1 && (y1 == 0.0 || d.jitter <= 0.0) {
        return (scaled(top), Dynamic::default());
    }
    let straight = [x0, y0, x1] == [0.0, 0.0, 1.0] && points.iter().all(|[x, y]| (y - x * y1).abs() < 1e-4);
    if d.control == Control::PenPressure && straight && y1 < 1.0 {
        // The Minimum is a share of the Flow, so it grows as the Flow shrinks.
        return (scaled(top), Dynamic { minimum: minimum / top, curve: ResponseCurve::LINEAR, ..d });
    }
    (base, d)
}

/// Whether a preset without tool settings gets `toolOptions` for its `flow` alone: below 100 % once
/// rounded to the file's whole percentage.
fn writes_lone_flow(flow: f32) -> bool {
    (flow * 100.0).round() < 100.0
}

/// The reverse of [`file_flow`] for a preset without tool settings, whose `toolOptions` hold only its
/// `strength`: the Transfer flow dynamic that paints at that share of the tool's Flow, from the file's
/// dynamic `d`. `None` when the export writes no strength beside a dynamic like `d`.
pub(super) fn faint_dynamic(d: Dynamic, strength: f32) -> Option<Dynamic> {
    match d.control {
        // Every dab the same: a Fade whose response stays at zero holds the Minimum from the first
        // dab on.
        Control::Off if d.jitter <= 0.0 => {
            let curve = ResponseCurve::new(&[[0.0, 0.0], [1.0, 0.0]]);
            Some(Dynamic { control: Control::Fade, fade_steps: 1, minimum: strength, curve, ..d })
        }
        // The file's Minimum is a share of the strength.
        Control::PenPressure => {
            let minimum = d.minimum.clamp(0.0, 1.0) * strength;
            let end = if minimum < 1.0 { (strength - minimum) / (1.0 - minimum) } else { 1.0 };
            Some(Dynamic { minimum, curve: ResponseCurve::new(&[[0.0, 0.0], [1.0, end]]), ..d })
        }
        _ => None,
    }
}

/// The strength of tool options the export wrote with only a Flow below 100 %: `None` for any other,
/// which are the captured tool settings.
pub(super) fn lone_flow(options: &Descriptor) -> Option<f32> {
    let written = options.class_id.is("PbTl") && options.items.len() == 2 && options.get("brushPreset").is_some();
    let flow = options.get("flow").and_then(|v| if let Value::Integer(v) = v { Some(*v) } else { None })?;
    (written && (0..100).contains(&flow)).then(|| flow as f32 / 100.0)
}

/// Tool options that hold only a Flow.
fn flow_option(flow: f32) -> Descriptor {
    let mut d = Descriptor::new("PbTl").with("brushPreset", Value::Boolean(true));
    // A four-letter name stored as a string: the code form is another key.
    d.items.push((Id::Str(b"flow".to_vec()), integer(flow * 100.0)));
    d
}

/// The options-bar settings a preset captured, with the Flow of [`file_flow`]. Mixer Brush options are
/// written only when they were changed, as the import takes their presence to mean a Mixer Brush preset.
fn tool_options(b: &BrushSettings, flow: f32) -> Descriptor {
    let s = &b.smoothing;
    let mut d = flow_option(flow)
        .with("Md  ", blend_value(b.mode))
        .with("Opct", integer(b.opacity * 100.0))
        .with("smoothing", Value::Boolean(s.enabled))
        .with("smoothingValue", Value::Double(f64::from(s.amount) * 100.0))
        .with("smoothingRadiusMode", Value::Boolean(s.pulled_string))
        .with("smoothingCatchup", Value::Boolean(s.catch_up))
        .with("smoothingCatchupAtEnd", Value::Boolean(s.catch_up_on_end))
        .with("smoothingZoomCompensation", Value::Boolean(s.adjust_for_zoom))
        .with("pressureSmoothing", Value::Boolean(false))
        .with("usePressureOverridesSize", Value::Boolean(b.pressure_size))
        .with("usePressureOverridesOpacity", Value::Boolean(b.pressure_opacity))
        .with("useLegacy", Value::Boolean(false));
    let m = &b.mixer;
    if *m != MixerSettings::default() {
        d = d
            .with("wetness", integer(m.wet * 100.0))
            .with("dryness", integer(m.load * 100.0))
            .with("mix", integer(m.mix * 100.0))
            .with("sampleMerged", Value::Boolean(m.sample_all_layers));
    }
    d
}

/// The settings of `p` that change how it paints, or what picking it sets, and that the file can't
/// hold.
fn unsupported(p: &BrushPreset) -> Vec<&'static str> {
    let b = &p.brush;
    // Keeping the tool's size is the file's `useBrushSize`.
    let PresetCaptures { size: _, tool_settings, color, ref pattern, eraser_mode } = p.captures;
    let curved = |on: bool, all: &[&Dynamic]| on && all.iter().any(|d| d.control != Control::Off && d.curve != ResponseCurve::LINEAR);
    let (shape, transfer) = (&b.shape_dynamics, &b.transfer);
    // What the file gets: a curve that went into the Flow is not lost.
    let (flow, flow_dynamic) = file_flow(b, applied_flow(p));
    let curves = curved(shape.enabled, &[&shape.size, &shape.roundness])
        || curved(b.scattering.enabled, &[&b.scattering.scatter, &b.scattering.count_jitter])
        || curved(b.texture.enabled, &[&b.texture.depth_jitter])
        || curved(b.color_dynamics.enabled, &[&b.color_dynamics.fg_bg])
        || curved(transfer.enabled, &[&transfer.opacity, &flow_dynamic, &transfer.wetness, &transfer.mix]);
    // The file has one Flow, the brush's; the import gives it to both.
    let mixer = MixerSettings { wet: b.mixer.wet, load: b.mixer.load, mix: b.mixer.mix, sample_all_layers: b.mixer.sample_all_layers, ..Default::default() };
    let mixer = b.mixer != MixerSettings::default() && b.mixer != MixerSettings { flow, ..mixer };
    [
        (color, "The brush's color"),
        (pattern.is_some(), "The Pattern Stamp's pattern"),
        (tool_settings && eraser_mode.is_some(), "The Eraser's mode"),
        (b.behind, "The Behind paint mode"),
        (tool_settings && !blend_has_id(b.mode), "The blend mode"),
        (tool_settings && mixer, "Some Mixer Brush options"),
        // It paints the same, but picking it sets another Flow.
        (tool_settings && (flow * 100.0).round() != (b.flow * 100.0).round(), "The captured Flow, changed by a faint flow curve,"),
        // Our import reads a lone Flow as the strength; other readers take it as tool settings.
        (!tool_settings && writes_lone_flow(flow), "Keeping the tool's settings in other applications and older versions, for a faint preset,"),
        // The file keeps these two among the tool settings.
        (!tool_settings && b.mixer != MixerSettings::default(), "Mixer Brush options, in a preset without tool settings,"),
        (!tool_settings && b.smoothing != Smoothing::default(), "Smoothing, in a preset without tool settings,"),
        (b.aliased || b.square, "A tip without smooth edges"),
        (b.build_up && b.build_up_rate != BrushSettings::default().build_up_rate, "The airbrush build-up rate"),
        (curves, "Response curves"),
    ]
    .into_iter()
    .filter_map(|(lost, what)| lost.then_some(what))
    .collect()
}

/// `"A", "B"`, at most [`NAMES_IN_WARNING`] of them.
fn name_list(names: &[String]) -> String {
    let mut list = names.iter().take(NAMES_IN_WARNING).map(|n| format!("\"{n}\"")).collect::<Vec<_>>().join(", ");
    if let Some(more) = names.len().checked_sub(NAMES_IN_WARNING).filter(|more| *more > 0) {
        list.push_str(&format!(" and {more} more"));
    }
    list
}

// ------------------------------------------------------------------ bitmaps

fn check_tile(t: &GrayTile) -> Result<(), String> {
    if t.width == 0 || t.height == 0 || t.data.len() != t.width as usize * t.height as usize {
        return Err("one of its bitmaps is empty or damaged".into());
    }
    Ok(())
}

/// The samples at 8 bits when that loses nothing (the tip came from 8-bit data), else at 16.
fn encode(t: &GrayTile) -> (u16, Vec<u8>) {
    if t.data.iter().all(|v| v % 257 == 0) {
        (8, t.data.iter().map(|v| (v / 257) as u8).collect())
    } else {
        (16, t.data.iter().flat_map(|v| v.to_be_bytes()).collect())
    }
}

/// A uuid-shaped id from the bitmap and its encoded samples, so exporting the same brushes twice
/// writes the same bytes.
fn tile_id(t: &GrayTile, encoded: &[u8]) -> TileId {
    let mut h = blake3::Hasher::new();
    h.update(&t.width.to_be_bytes()).update(&t.height.to_be_bytes()).update(encoded);
    let hex = h.finalize().to_hex();
    let part = |r: std::ops::Range<usize>| hex.get(r).unwrap_or_default().to_owned();
    format!("{}-{}-{}-{}-{}", part(0..8), part(8..12), part(12..16), part(16..20), part(20..32))
}

// ------------------------------------------------------------------ descriptor values

fn text(s: &str) -> Value {
    Value::Text(UnicodeString::new_nul(s))
}
fn object(d: Descriptor) -> Value {
    Value::Descriptor(d)
}
fn unit(unit: [u8; 4], v: f64) -> Value {
    Value::UnitFloat { unit, value: if v.is_finite() { v } else { 0.0 } }
}
/// A 0..1 fraction as a percentage.
fn percent(v: f32) -> Value {
    unit(*b"#Prc", f64::from(v) * 100.0)
}
fn pixels(v: f32) -> Value {
    unit(*b"#Pxl", f64::from(v))
}
fn degrees(v: f32) -> Value {
    unit(*b"#Ang", f64::from(v))
}
fn integer(v: f32) -> Value {
    Value::Integer(v.round() as i32)
}
fn count(v: u32) -> Value {
    Value::Double(f64::from(v.clamp(1, 16)))
}

fn dynamic(d: &Dynamic) -> Value {
    let control = match d.control {
        Control::Off => 0,
        Control::Fade => 1,
        Control::PenPressure => 2,
        Control::PenTilt => 3,
        Control::StylusWheel => 4,
        Control::InitialDirection => 5,
        Control::Direction => 6,
        Control::Rotation => 8,
    };
    object(
        Descriptor::new("brVr")
            .with("bVTy", Value::Integer(control))
            .with("fStp", Value::Integer(d.fade_steps.clamp(1, 9999) as i32))
            .with("jitter", percent(d.jitter))
            .with("Mnm ", percent(d.minimum)),
    )
}

/// The reverse of [`mask_mode`](super::mask_mode).
fn mask_code(m: MaskMode) -> Value {
    let code = match m {
        MaskMode::Multiply => "Mltp",
        MaskMode::Subtract => "Sbtr",
        MaskMode::Darken => "Drkn",
        MaskMode::Overlay => "Ovrl",
        MaskMode::ColorDodge => "CDdg",
        MaskMode::ColorBurn => "CBrn",
        MaskMode::LinearBurn => "linearBurn",
        MaskMode::HardMix => "hardMix",
        MaskMode::LinearHeight => "linearHeight",
        MaskMode::Height => "Hght",
    };
    Value::Enumerated { type_id: Id::new("BlnM"), value: Id::new(code) }
}

/// The `dBrush` object of a bristle tip, as [`super::bristle_tip`] reads it.
fn bristle_tip(t: &photocraft_paint::BristleTip) -> Descriptor {
    let shape = photocraft_paint::BristleShape::ALL.iter().position(|s| *s == t.shape).unwrap_or(0);
    let amount = |v: f32| Value::Double(f64::from(v));
    Descriptor::new("dBrush")
        .with("Shp ", Value::Integer(shape as i32))
        .with("Dnst", amount(t.density))
        .with("Lngt", amount(t.length))
        .with("clumping", Value::Double(0.25))
        .with("thickness", amount(t.thickness))
        .with("stiffness", amount(t.stiffness))
        .with("physics", Value::Boolean(true))
}

#[cfg(test)]
mod tests;
