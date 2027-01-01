//! Color Sampler points (#1046): numbered colour readings pinned to canvas pixels and listed in
//! the Info panel, so a fixed position can be compared instead of chasing the live pointer.
//!
//! Points are per-document view state ([`crate::DocState::color_samplers`]): they belong to their
//! document and are discarded when it closes. Placing, moving and removing them records a
//! pixel-neutral History step. Each
//! point reads one composite pixel (no averaging); its values match the Info panel's pointer
//! readout: every colour readout mode ([`Readouts`]) plus the extra channels' ink
//! ([`channel_readouts`]), and its own readout is in the mode and range set for it (the `readout`
//! module, #11735).

use craft_cms::convert::CmykConverter;
use photocraft_doc::Document;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use photocraft_engine_core::sampler_readout::{SamplerMode, SamplerRange, SamplerReadout};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

mod readout;

/// Photoshop's Color Sampler limit: at most 10 points per document.
pub const MAX_SAMPLERS: usize = 10;

/// The refusal `view.colorSamplers.add` gives at [`MAX_SAMPLERS`], so a caller can tell it from
/// other failures.
pub fn limit_message() -> String {
    format!("Color Sampler limit reached: at most {MAX_SAMPLERS} points per document")
}

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

/// Colour-managed CMYK, in percent, as the Info panel shows it: the same conversion the Color
/// Picker uses (`photocraft_color::convert::rgb_to_cmyk`: the CMYK profile active on this thread,
/// else the built-in coated CMYK), so both panels agree (#8101). 32-bit samples can lie outside
/// 0..1, so each channel is clamped first (NaN reads as 0), like the RGB readout.
pub fn device_cmyk(r: f32, g: f32, b: f32) -> [i32; 4] {
    let unit = |v: f32| if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
    photocraft_color::convert::rgb_to_cmyk([unit(r), unit(g), unit(b)]).map(|v| (unit(v) * 100.0).round() as i32)
}

/// The same working-CMYK conversion as the Color Picker. Native CMYK samples bypass it.
pub fn working_cmyk(s: &Session) -> CmykConverter {
    use crate::color_cmds::ColorExt;
    CmykConverter::new(s.color().working(photocraft_doc::ColorMode::Cmyk)).ok().unwrap_or_else(|| CmykConverter::coated().clone())
}

/// Only RGB readouts use this converter. Resolving a custom working ICC reads and parses its
/// file even when its transforms are cached, so native CMYK and the other unchanged modes must
/// skip the factory entirely. Keep the factory deferred until the document mode is known.
fn working_for_rgb(s: &Session, converter: impl FnOnce(&Session) -> CmykConverter) -> Option<CmykConverter> {
    (s.active()?.doc.mode == photocraft_doc::ColorMode::Rgb).then(|| converter(s))
}

/// CMYK percentages in an explicitly selected working space, with the readout's channel clamps.
pub fn device_cmyk_in(converter: &CmykConverter, rgb: [f32; 3]) -> [i32; 4] {
    let unit = |v: f32| if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
    converter.from_srgb(rgb.map(unit)).map(|v| (unit(v) * 100.0).round() as i32)
}

/// CMYK percentages of composite `rgb` (0..1) in an RGB document whose composite profile is not sRGB (an assigned
/// Adobe RGB, a linear profile): the same encoded values are other inks there. Read through `destination`. `None` for
/// sRGB, for the other modes and for a profile that will not link, which keep the sRGB conversion.
fn source_cmyk(doc: &Document, rgb: [f32; 3], destination: &craft_cms::Profile) -> Option<[i32; 4]> {
    if crate::color_cmds::mode_space(doc.mode) != craft_cms::ColorSpace::Rgb {
        return None;
    }
    let src = crate::color_cmds::composite_profile(doc);
    if src.same_bytes(craft_cms::Builtin::Srgb.profile()) {
        return None;
    }
    let unit = |v: f32| if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
    let transform = craft_cms::cached(&src, destination, craft_cms::TransformOptions::default()).ok()?;
    let mut plates = [0.0; 4];
    transform.eval_fast(&rgb, &mut plates).ok()?;
    Some(plates.map(|v| (unit(v) * 100.0).round() as i32))
}

/// Every colour readout of one composite sample, as the Info panel's readout modes show it
/// (Photoshop's Panel Options › Color Readout): RGB 0–255, colour-managed CMYK percentages,
/// Grayscale, HSB, HSL, Lab, Web Color, Total Ink and Opacity.
///
/// Verified against Photoshop 2027's Info panel (2026-10-28, flat swatches): Grayscale is
/// `100 − Rec.601 luma` of the encoded RGB (pure red reads K 70 %, gray 128 reads 50 %), whatever
/// the document's profile (sRGB and Adobe RGB read alike) or the gray working space; Opacity is
/// the composite alpha under the pointer (a 50 % layer over an opaque layer reads 100 %).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Readouts {
    pub rgb: [i32; 3],
    pub cmyk: [i32; 4],
    /// Grayscale: K %.
    pub gray: i32,
    /// Hue 0–359°, saturation %, brightness %.
    pub hsb: [i32; 3],
    /// Hue 0–359°, saturation %, lightness %.
    pub hsl: [i32; 3],
    /// L 0–100, a and b about −128..127.
    pub lab: [i32; 3],
    /// Six lowercase hex digits, `rrggbb`.
    pub web: String,
    /// The CMYK percentages added up.
    pub total_ink: i32,
    /// Composite alpha %.
    pub opacity: i32,
}

/// The readouts of straight-alpha `rgba` (0..1; 32-bit samples outside that are clamped, NaN
/// reads as 0) in `doc`. CMYK and Total Ink honor the source profile of RGB documents and
/// the destination profile of CMYK documents. Lab uses the RGB composite, so native Lab
/// values clipped during RGB compositing cannot be recovered here.
pub fn readouts(doc: &Document, rgba: [f32; 4]) -> Readouts {
    let unit = |v: f32| if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
    let rgb = [unit(rgba[0]), unit(rgba[1]), unit(rgba[2])];
    // Native CMYK documents composite to sRGB. Keep their own destination profile and the
    // existing sRGB conversion, also the fallback if a custom source profile will not link.
    let cmyk = source_cmyk(doc, rgb, craft_cms::Builtin::CoatedCmyk.profile())
        .unwrap_or_else(|| photocraft_color::convert::with_cmyk_space(photocraft_compose::cmyk_space(doc).as_ref(), || device_cmyk(rgb[0], rgb[1], rgb[2])));
    readouts_with(doc, rgba, cmyk)
}

/// [`readouts`] with the CMYK percentages already read, which Total Ink adds up.
fn readouts_with(doc: &Document, rgba: [f32; 4], cmyk: [i32; 4]) -> Readouts {
    let unit = |v: f32| if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
    let rgb = [unit(rgba[0]), unit(rgba[1]), unit(rgba[2])];
    let q = |v: f32| (v * 255.0).round() as i32;
    let pct = |v: f32| (v * 100.0).round() as i32;
    let [h, s, b] = photocraft_color::convert::rgb_to_hsb_sextant(rgb);
    let hue = ((h * 60.0).round() as i32).rem_euclid(360);
    let (mx, mn) = (rgb[0].max(rgb[1]).max(rgb[2]), rgb[0].min(rgb[1]).min(rgb[2]));
    let (l, d) = ((mx + mn) / 2.0, mx - mn);
    let sl = if d <= 0.0 { 0.0 } else { d / (1.0 - (2.0 * l - 1.0).abs()).max(f32::EPSILON) };
    Readouts {
        rgb: rgb.map(q),
        cmyk,
        gray: pct(1.0 - photocraft_color::convert::rgb_to_gray(rgb)),
        hsb: [hue, pct(s), pct(b)],
        hsl: [hue, pct(sl), pct(l)],
        lab: composite_lab(&crate::color_cmds::composite_profile(doc), rgb).map(|v| v.round() as i32),
        web: format!("{:02x}{:02x}{:02x}", q(rgb[0]), q(rgb[1]), q(rgb[2])),
        total_ink: cmyk.iter().sum(),
        opacity: pct(unit(rgba[3])),
    }
}

/// CIE Lab (D50) through the compositor's output profile, using the same transform as Color
/// Range. Fall back to sRGB maths if a transform cannot be built.
fn composite_lab(src: &craft_cms::Profile, rgb: [f32; 3]) -> [f32; 3] {
    let mut out = [0.0f32; 3];
    let converted =
        craft_cms::cached(src, craft_cms::Builtin::LabD50.profile(), craft_cms::TransformOptions::default()).ok().and_then(|t| t.eval(&rgb, &mut out).ok());
    match converted {
        // The Lab profile's normalised encoding (ICC v4) → L 0–100, a and b −128–127.
        Some(()) => [out[0] * 100.0, out[1] * 255.0 - 128.0, out[2] * 255.0 - 128.0],
        None => photocraft_color::convert::srgb_to_lab(rgb),
    }
}

/// One extra channel's reading at a pixel, as Photoshop shows a channel targeted on its own:
/// ink % for a spot channel (its stored value, 1 = solid ink), masked % for an alpha channel
/// (`1 − value`: white, selected, reads 0 %).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChannelReadout {
    pub name: String,
    pub spot: bool,
    pub percent: i32,
}

/// The reading of every extra (alpha and spot) channel of `doc` at pixel `(x, y)`, in
/// Channels-panel order: one pixel, no averaging. Empty off the canvas.
pub fn channel_readouts(doc: &Document, x: i32, y: i32) -> Vec<ChannelReadout> {
    if !doc.bounds().contains(x, y) {
        return Vec::new();
    }
    doc.channels
        .iter()
        .map(|ch| {
            let v = ch.surface.pixel(x, y).first().copied().unwrap_or(0.0);
            let v = if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
            let ink = if ch.spot.is_some() { v } else { 1.0 - v };
            ChannelReadout { name: ch.name.clone(), spot: ch.spot.is_some(), percent: (ink * 100.0).round() as i32 }
        })
        .collect()
}

/// The colour space a Proof Color readout is shown in: the proof profile's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProofSpace {
    Rgb,
    Cmyk,
    Gray,
    Lab,
}

/// The Proof Color readout: the sample converted to View › Proof Setup's profile with its intent
/// and black point compensation, in that profile's channels (RGB 0–255, CMYK %, K %, or Lab).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProofReadout {
    pub space: ProofSpace,
    pub values: Vec<i32>,
}

/// The space of `profile` as a Proof Color readout shows it; `None` for other spaces.
fn space_of(profile: &craft_cms::Profile) -> Option<ProofSpace> {
    match profile.color_space {
        craft_cms::ColorSpace::Rgb => Some(ProofSpace::Rgb),
        craft_cms::ColorSpace::Cmyk => Some(ProofSpace::Cmyk),
        craft_cms::ColorSpace::Gray => Some(ProofSpace::Gray),
        craft_cms::ColorSpace::Lab => Some(ProofSpace::Lab),
        _ => None,
    }
}

/// A View › Proof Setup as the readout uses it: profile, intent and black point compensation.
type ProofParts<'a> = (&'a craft_cms::Profile, craft_cms::Intent, bool);

/// `doc`'s View › Proof Setup as the readout uses it. Without a setup of its own a document
/// proofs to [`ProofSetup::default`]'s built-in coated CMYK, relative colorimetric with BPC,
/// borrowed rather than cloned per frame.
///
/// [`ProofSetup::default`]: crate::color_cmds::ProofSetup
fn proof_setup<'a>(color: &'a crate::color_cmds::ColorState, doc: &Document) -> ProofParts<'a> {
    match color.proof_ref(doc.id) {
        Some(pv) => (&pv.setup.profile, pv.setup.intent, pv.setup.bpc),
        None => default_proof(),
    }
}

fn default_proof<'a>() -> ProofParts<'a> {
    (craft_cms::Builtin::CoatedCmyk.profile(), craft_cms::Intent::RelativeColorimetric, true)
}

/// The space `doc`'s Proof Color readout is in (its View › Proof Setup profile's), so the panel
/// can label the rows without a sample.
pub fn proof_space(color: &crate::color_cmds::ColorState, doc: &Document) -> Option<ProofSpace> {
    space_of(proof_setup(color, doc).0)
}

/// What identifies `doc`'s Proof Setup for a cached readout: its profile, intent and black point
/// compensation.
pub fn proof_key(color: &crate::color_cmds::ColorState, doc: &Document) -> (u64, craft_cms::Intent, bool) {
    let (profile, intent, bpc) = proof_setup(color, doc);
    (profile.content_hash(), intent, bpc)
}

/// [`ProofReadout`] of composite `rgb` (0..1) in `doc` through its Proof Setup; `None` when the
/// proof profile has another colour space or no transform can be built.
pub fn proof_readout(color: &crate::color_cmds::ColorState, doc: &Document, rgb: [f32; 3]) -> Option<ProofReadout> {
    proof_readout_in(proof_setup(color, doc), doc, rgb)
}

fn proof_readout_in((profile, intent, bpc): ProofParts, doc: &Document, rgb: [f32; 3]) -> Option<ProofReadout> {
    let space = space_of(profile)?;
    let unit = |v: f32| if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
    let src = crate::color_cmds::composite_profile(doc);
    let opts = craft_cms::TransformOptions { intent, bpc, ..Default::default() };
    let t = craft_cms::cached(&src, profile, opts).ok()?;
    let mut out = [0.0f32; 4];
    t.eval(&rgb.map(unit), out.get_mut(..profile.channels())?).ok()?;
    let values = match space {
        ProofSpace::Rgb => out.iter().take(3).map(|v| (unit(*v) * 255.0).round() as i32).collect(),
        ProofSpace::Cmyk => out.iter().map(|v| (unit(*v) * 100.0).round() as i32).collect(),
        ProofSpace::Gray => vec![((1.0 - unit(out[0])) * 100.0).round() as i32],
        // The Lab profile's normalised encoding (ICC v4) → L 0–100, a and b −128–127.
        ProofSpace::Lab => {
            vec![(unit(out[0]) * 100.0).round() as i32, (unit(out[1]) * 255.0 - 128.0).round() as i32, (unit(out[2]) * 255.0 - 128.0).round() as i32]
        }
    };
    Some(ProofReadout { space, values })
}

/// The Info-panel values for a sample point at document pixel `pos`: composite RGB 0–255 and
/// colour-managed CMYK percentages (the document's CMYK profile when it has one), averaged over
/// the `size` × `size` box of document pixels centred on it (#11732: the Sample Size the Color
/// Sampler shares with the Eyedropper; 1 is Point Sample). The box is in document pixels, so the
/// zoom never changes it. Bitmap and Multichannel documents were not measured, so they keep the
/// Point Sample reading at every size.
pub fn readout(doc: &Document, pos: [f64; 2], size: u32) -> ([i32; 3], [i32; 4]) {
    let sample = sample(doc, pos, size, None);
    (sample.rgb(), sample.cmyk)
}

/// How points are read: the Sample Size and the spaces of the session's Color Settings.
struct Reader {
    size: u32,
    /// The working CMYK, for an RGB document.
    working: Option<CmykConverter>,
    /// What the composite RGB is described by; only there when a point reads Lab.
    profile: Option<std::sync::Arc<craft_cms::Profile>>,
    /// The active document's own View › Proof Setup (profile, intent, black point compensation); `None` proofs to the default.
    proof: Option<(std::sync::Arc<craft_cms::Profile>, craft_cms::Intent, bool)>,
}

impl Reader {
    fn new(s: &Session, size: u32, readouts: &[SamplerReadout]) -> Self {
        use crate::color_cmds::ColorExt;
        let profile = s.active().filter(|_| readouts.iter().any(|r| r.mode == SamplerMode::Lab)).map(|st| {
            // An automation session may not read a working space that is a file: it gets the built-in one.
            if s.authorize.is_some() && s.color().untagged_reads_file(&st.doc) {
                crate::color_cmds::composite_profile(&st.doc)
            } else {
                s.color().composite_profile(&st.doc)
            }
        });
        let proof = s.active().and_then(|st| s.color().proof_ref(st.doc.id)).map(|pv| (pv.setup.profile.clone(), pv.setup.intent, pv.setup.bpc));
        Self { size, working: working_for_rgb(s, working_cmyk), profile, proof }
    }

    fn proof_parts(&self) -> ProofParts<'_> {
        match &self.proof {
            Some((profile, intent, bpc)) => (profile, *intent, *bpc),
            None => default_proof(),
        }
    }
}

/// The colour under a point, from which its readouts are made.
struct Sample {
    /// Straight-alpha composite RGB.
    rgba: [f32; 4],
    /// Percent.
    cmyk: [i32; 4],
}

impl Sample {
    fn rgb(&self) -> [i32; 3] {
        [0, 1, 2].map(|i| (self.rgba[i].clamp(0.0, 1.0) * 255.0).round() as i32)
    }

    /// The composite RGB before it is rounded to levels. JSON has no infinity or NaN: an infinite channel reads as the
    /// largest finite value of its sign, NaN as 0.
    fn composite(&self) -> [f32; 3] {
        [0, 1, 2].map(|i| if self.rgba[i].is_nan() { 0.0 } else { self.rgba[i].clamp(f32::MIN, f32::MAX) })
    }
}

/// The sample's RGB clamped to 0..1, NaN as 0.
fn unit_rgb(rgba: [f32; 4]) -> [f32; 3] {
    [0, 1, 2].map(|i| if rgba[i].is_nan() { 0.0 } else { rgba[i].clamp(0.0, 1.0) })
}

fn sample(doc: &Document, pos: [f64; 2], size: u32, working: Option<&CmykConverter>) -> Sample {
    use crate::sample_cmds::{SampleLayers, sample_cmyk_at, sample_color};
    use photocraft_color::ColorMode;

    let size = if matches!(doc.mode, ColorMode::Bitmap | ColorMode::Multichannel) { 1 } else { size };

    let rgba = sample_color(doc, None, pos[0], pos[1], size, SampleLayers::All);

    let cmyk = if doc.mode == ColorMode::Cmyk {
        sample_cmyk_at(doc, None, pos[0], pos[1], size, None, SampleLayers::All)
            .map(|inks| inks.map(|v| (v.clamp(0.0, 1.0) * 100.0).round() as i32))
            .unwrap_or_else(|| {
                photocraft_color::convert::with_cmyk_space(photocraft_compose::cmyk_space(doc).as_ref(), || device_cmyk(rgba[0], rgba[1], rgba[2]))
            })
    } else if let Some(working) = working.filter(|_| doc.mode == ColorMode::Rgb) {
        // An RGB document's composite profile decides which inks its encoded values are; sRGB keeps the plain conversion.
        source_cmyk(doc, unit_rgb(rgba), working.profile()).unwrap_or_else(|| device_cmyk_in(working, [rgba[0], rgba[1], rgba[2]]))
    } else {
        source_cmyk(doc, unit_rgb(rgba), craft_cms::Builtin::CoatedCmyk.profile()).unwrap_or_else(|| {
            photocraft_color::convert::with_cmyk_space(photocraft_compose::cmyk_space(doc).as_ref(), || device_cmyk(rgba[0], rgba[1], rgba[2]))
        })
    };

    Sample { rgba, cmyk }
}

/// One point as the list command reports it, in its own `readout`.
fn point_json(doc: &Document, index: usize, pos: [f64; 2], reader: &Reader, readout: SamplerReadout) -> Value {
    let sample = sample(doc, pos, reader.size, reader.working.as_ref());
    let mut point = json!({
        "index": index,
        "number": index + 1,
        "position": [pos[0], pos[1]],
        "rgb": sample.rgb(),
        "composite": sample.composite(),
        "cmyk": sample.cmyk,
        "mode": readout.mode,
        "range": readout.range.bits(),
        "readout": readout::reading(doc, pos, &sample, reader, readout),
    });
    // Every other colour readout mode of the same sample, Proof Color in the document's Proof Setup and the extra
    // channels (one pixel, as a channel is read). Points sit on whole pixels inside the canvas, so the casts are exact.
    let modes = readouts_with(doc, sample.rgba, sample.cmyk);
    if let (Some(o), Ok(Value::Object(mut modes))) = (point.as_object_mut(), serde_json::to_value(modes)) {
        modes.remove("rgb");
        modes.remove("cmyk");
        o.extend(modes);
        o.insert("proof".into(), json!(proof_readout_in(reader.proof_parts(), doc, unit_rgb(sample.rgba))));
        o.insert("channels".into(), json!(channel_readouts(doc, pos[0] as i32, pos[1] as i32)));
    }
    point
}

/// Validate finite document-pixel coordinates before reading every extra channel; no document is an error.
fn sample_channels(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "document.sampleChannels";
    let c = |k: &str| -> Result<i32> {
        p.get(k)
            .and_then(Value::as_f64)
            .map(f64::floor)
            .filter(|v| v.is_finite() && *v >= f64::from(i32::MIN) && *v <= f64::from(i32::MAX))
            .map(|v| v as i32)
            .ok_or_else(|| bad(CMD, format!("`{k}` must be a finite number (document pixels)")))
    };
    let (x, y) = (c("x")?, c("y")?);
    let st = s.active().ok_or(EngineError::NoDocument)?;
    Ok(json!(channel_readouts(&st.doc, x, y)))
}

fn coord(cmd: &str, p: &Value, key: &str) -> Result<f64> {
    p.get(key).and_then(Value::as_f64).filter(|v| v.is_finite()).ok_or_else(|| bad(cmd, format!("`{key}` must be a finite number (document pixels)")))
}

/// The centre of the pixel a point at document coordinate `(x, y)` sits on, if it is inside the
/// canvas: the click's fractional position snaps to the middle of the pixel it lands on, so a
/// click anywhere in pixel 199,149 stores 199.5,149.5, as in Photoshop (#11725). The readout
/// floors it back to that pixel.
fn pixel(doc: &Document, x: f64, y: f64) -> Option<[f64; 2]> {
    let (px, py) = (x.floor(), y.floor());
    if px < f64::from(i32::MIN) || px > f64::from(i32::MAX) || py < f64::from(i32::MIN) || py > f64::from(i32::MAX) {
        return None;
    }
    doc.bounds().contains(px as i32, py as i32).then_some([px + 0.5, py + 0.5])
}

fn index_param(cmd: &str, p: &Value) -> Result<usize> {
    p.get("index").and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad(cmd, "pass `index` (0-based)"))
}

/// Validate the edit against a copy of the point list before touching History, so failed
/// commands leave the points, Undo and Redo intact. `dropped` is the sampler the edit takes out.
fn change(s: &mut Session, label: &str, dropped: Option<usize>, f: impl FnOnce(&Document, &mut Vec<[f64; 2]>) -> Result<Value>) -> Result<Value> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let mut points = st.color_samplers.clone();
    let result = f(&st.doc, &mut points)?;
    s.edit_color_samplers(label, points, dropped)?;
    Ok(result)
}

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "view.colorSamplers.add";
    let x = coord(CMD, p, "x")?;
    let y = coord(CMD, p, "y")?;
    let size = crate::sample_cmds::size_param(CMD, p)?;
    let reader = Reader::new(s, size, &[]);
    change(s, "New Color Sampler", None, |doc, points| {
        let pos = pixel(doc, x, y).ok_or_else(|| EngineError::Other("the sample point is outside the canvas".into()))?;
        if points.len() >= MAX_SAMPLERS {
            return Err(EngineError::Other(limit_message()));
        }
        let i = points.len();
        points.push(pos);
        Ok(json!({"index": i, "count": points.len(), "point": point_json(doc, i, pos, &reader, SamplerReadout::default())}))
    })
}

fn move_point(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "view.colorSamplers.move";
    let i = index_param(CMD, p)?;
    let x = coord(CMD, p, "x")?;
    let y = coord(CMD, p, "y")?;
    let size = crate::sample_cmds::size_param(CMD, p)?;
    let readout = s.active().map(|st| st.sampler_readout(i)).unwrap_or_default();
    let reader = Reader::new(s, size, &[readout]);
    change(s, "Drag Color Sampler", None, |doc, points| {
        let n = points.len();
        let point = points.get_mut(i).ok_or_else(|| bad(CMD, format!("no sample point {i} (the document has {n})")))?;
        let pos = pixel(doc, x, y).ok_or_else(|| EngineError::Other("the sample point is outside the canvas".into()))?;
        *point = pos;
        Ok(json!({"index": i, "point": point_json(doc, i, pos, &reader, readout)}))
    })
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "view.colorSamplers.delete";
    let i = index_param(CMD, p)?;
    change(s, "Delete Color Sampler", Some(i), |_, points| {
        let n = points.len();
        if i >= n {
            return Err(bad(CMD, format!("no sample point {i} (the document has {n})")));
        }
        points.remove(i);
        Ok(json!({"deleted": 1, "remaining": points.len()}))
    })
}

fn clear(s: &mut Session, _p: &Value) -> Result<Value> {
    if s.active().ok_or(EngineError::NoDocument)?.color_samplers.is_empty() {
        return Ok(json!({"deleted": 0, "remaining": 0}));
    }
    change(s, "Delete Color Sampler", None, |_, points| {
        let n = points.len();
        points.clear();
        Ok(json!({"deleted": n, "remaining": 0}))
    })
}

fn set_readout(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "view.colorSamplers.setReadout";
    let i = index_param(CMD, p)?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let n = st.color_samplers.len();
    if i >= n {
        return Err(bad(CMD, format!("no sample point {i} (the document has {n})")));
    }
    let mut readout = st.sampler_readout(i);
    let given = |key: &str| p.get(key).filter(|v| !v.is_null());
    let (mode, range) = (given("mode"), given("range"));
    if mode.is_none() && range.is_none() {
        return Err(bad(CMD, "pass `mode`, `range` or both"));
    }
    if let Some(mode) = mode {
        readout.mode = serde_json::from_value::<SamplerMode>(mode.clone()).map_err(|_| bad(CMD, format!("unknown `mode` {mode}")))?;
    }
    if let Some(range) = range {
        readout.range = range.as_u64().and_then(SamplerRange::from_bits).ok_or_else(|| bad(CMD, "`range` must be 8, 16 or 32"))?;
    }
    s.set_sampler_readout(i, readout)?;
    Ok(json!({"index": i, "mode": readout.mode, "range": readout.range.bits()}))
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let size = crate::sample_cmds::size_param("view.colorSamplers.list", p)?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    point_readouts(s, &st.color_samplers, size)
}

/// `view.colorSamplers.list`'s answer for `points` instead of the document's own: what the Info
/// panel shows while a drag carries a point that is not placed yet.
pub fn point_readouts(s: &Session, points: &[[f64; 2]], size: u32) -> Result<Value> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let modes: Vec<_> = (0..points.len()).map(|i| st.sampler_readout(i)).collect();
    let reader = Reader::new(s, size, &modes);
    let samplers: Vec<_> = points.iter().zip(modes).enumerate().map(|(i, (p, readout))| point_json(&st.doc, i, *p, &reader, readout)).collect();
    Ok(json!({"max": MAX_SAMPLERS, "size": size, "samplers": samplers}))
}

/// Register non-destructive sampler-point operations and document channel sampling with their parameter contracts.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "view.colorSamplers.add",
            label: "Add Color Sampler",
            menu: &[],
            shortcut: None,
            params: r##"{"x":f64,"y":f64,"size":1|3|5|11|31|51|101|"point"=1 (the Sample Size the readout averages over, in document pixels)} → the new point {index, number, position, rgb, composite, cmyk, gray, hsb, hsl, lab, web, totalInk, opacity, proof, channels, mode, range, readout}; errors at the 10-point limit or off the canvas"##,
            enabled: has_doc,
            run: add,
            journal: false,
        },
        CommandSpec {
            id: "view.colorSamplers.move",
            label: "Move Color Sampler",
            menu: &[],
            shortcut: None,
            params: r##"{"index":n,"x":f64,"y":f64,"size":1|3|5|11|31|51|101|"point"=1}"##,
            enabled: has_doc,
            run: move_point,
            journal: false,
        },
        CommandSpec {
            id: "view.colorSamplers.delete",
            label: "Delete Color Sampler",
            menu: &[],
            shortcut: None,
            params: r##"{"index":n}"##,
            enabled: has_doc,
            run: delete,
            journal: false,
        },
        CommandSpec {
            id: "view.colorSamplers.clear",
            label: "Clear Color Samplers",
            menu: &[],
            shortcut: None,
            params: "{}",
            enabled: has_doc,
            run: clear,
            journal: false,
        },
        CommandSpec {
            id: "view.colorSamplers.list",
            label: "Color Samplers",
            menu: &[],
            shortcut: None,
            params: r##"{"size":1|3|5|11|31|51|101|"point"=1 (Sample Size: each readout is the size × size average of document pixels around the point)} → {max, size, samplers:[{index, number, position, rgb (levels 0–255), composite (the unrounded composite RGB; an infinite channel reads as the largest finite value of its sign, NaN as 0), cmyk, gray (K %), hsb, hsl, lab, web (rrggbb), totalInk, opacity (composite alpha %), proof ({space, values} in View › Proof Setup's profile, or null), channels ([{name, spot, percent}] of every alpha and spot channel at that pixel), mode, range, readout:{space, values}}]}; `readout` is the colour in the mode and range set for that sampler, as the Info panel shows it: percent and degrees as whole numbers, two hex digits as text for Web Color"##,
            enabled: has_doc,
            run: list,
            journal: false,
        },
        CommandSpec {
            id: "view.colorSamplers.setReadout",
            label: "Color Sampler Readout",
            menu: &[],
            shortcut: None,
            params: r##"{"index":n,"mode":"actual|proof|gray|rgb|web|hsb|hsl|cmyk|lab|totalInk"?,"range":8|16|32?} → {index, mode, range}; how that sampler reads in the Info panel (a new one: actual, 8); 16 is 0-32768 and 32 is 0.0-1.0 (above 1 for the brighter values of a 32-bit document), both for RGB and Grayscale values only; no History step"##,
            enabled: has_doc,
            run: set_readout,
            journal: false,
        },
        CommandSpec {
            id: "document.sampleChannels",
            label: "Sample Channels",
            menu: &[],
            shortcut: None,
            params: r##"{"x":i32,"y":i32} → [{name, spot, percent}] (every alpha and spot channel's reading at that pixel, in Channels-panel order: ink % for a spot channel, masked % for an alpha channel with white = 0 %; [] off the canvas)"##,
            enabled: has_doc,
            run: sample_channels,
            journal: false,
        },
    ]
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod pixel_centre_tests;

#[cfg(test)]
mod sample_size_tests;

#[cfg(test)]
mod non_rgb_converter_tests;

#[cfg(test)]
mod history_tests;

#[cfg(test)]
mod readout_mode_tests;
