//! Camera raw files via `photocraft-raw`: developed to a 16-bit RGB document
//! in ProPhoto RGB (the embedded profile is the built-in ProPhoto-compatible
//! profile), or, for raw variants not decoded yet, the camera's embedded
//! JPEG preview with a warning.
//!
//! Files without colour calibration (everything but DNG) get their colour
//! from the camera's own embedded JPEG: `photocraft-raw` cannot decode JPEG,
//! so the preview is decoded here and handed to [`photocraft_raw::fit_look`],
//! which fits a matrix and tone curve and keeps the neutral fallback when the
//! fit is not clearly better.

use std::borrow::Cow;
use std::sync::{Arc, Mutex};

use craft_cms::{Builtin, Intent, Profile, Transform};
use photocraft_algo::camera_raw::CameraRaw;
use photocraft_codecs::{self as codecs, ChannelLayout, Format, Image, SampleType};
pub use photocraft_raw::Demosaic;
use photocraft_raw::{CameraLook, DevelopOptions, Limits, PreviewColorSpace, RawError, RawFormat, Reference, Sensor, WhiteBalance};
pub use photocraft_raw::{EXTENSIONS, Tone, retone, retone_with_gains};

use crate::flat::image_to_document;
use crate::{ImportResult, IoError};

/// `true` if `bytes` are a camera raw file `photocraft-raw` recognises.
pub fn is_raw(bytes: &[u8]) -> bool {
    photocraft_raw::is_raw(bytes)
}

/// A camera model's EXIF identity. Keep make and model separate so identical model names from
/// two makers do not share a preference.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, serde::Deserialize, serde::Serialize)]
pub struct CameraModel {
    pub make: String,
    pub model: String,
}

impl CameraModel {
    pub fn from_exif(exif: &[u8]) -> Option<Self> {
        let info = photocraft_algo::exif::read(exif);
        let model = info.model.as_deref()?.trim();
        (!model.is_empty()).then(|| Self { make: info.make.as_deref().unwrap_or_default().trim().into(), model: model.into() })
    }

    pub fn name(&self) -> String {
        camera_name(Some(&self.make).filter(|make| !make.is_empty()).map(String::as_str), Some(&self.model))
    }
}

/// Request camera-matched color, globally or by camera. False keeps the factory rendering.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CameraMatching {
    pub global: bool,
    pub cameras: Vec<(CameraModel, bool)>,
}

impl CameraMatching {
    pub fn enabled_for(&self, exif: Option<&[u8]>) -> bool {
        if !self.cameras.is_empty()
            && let Some(camera) = exif.and_then(CameraModel::from_exif)
            && let Some((_, enabled)) = self.cameras.iter().find(|(model, _)| *model == camera)
        {
            return *enabled;
        }
        self.global
    }
}

/// The decode limits shared with the flat codecs.
fn limits() -> Limits {
    let l = codecs::Limits::default();
    Limits { max_width: l.max_width, max_height: l.max_height, max_pixels: l.max_pixels, max_alloc: l.max_alloc }
}

/// A raw file's embedded JPEG preview, turned upright. Its own EXIF orientation wins when it
/// has one; otherwise the raw's IFD0 orientation applies (TIFF-based raws record it there, and
/// their previews are usually stored as the sensor reads out). Developed raws are oriented by
/// `photocraft-raw` and their EXIF carries no orientation, so nothing is turned twice.
fn upright_preview(raw: &[u8], jpeg: &[u8], limits: &photocraft_raw::Limits) -> Result<Image, IoError> {
    // Decode the embedded preview under the caller's limits, not the codec defaults: an
    // embedded JPEG can declare far more decoded pixels than the raw development the caller
    // authorized, so the preview fallback must honor the same policy.
    let codec_limits =
        codecs::Limits { max_width: limits.max_width, max_height: limits.max_height, max_pixels: limits.max_pixels, max_alloc: limits.max_alloc };
    let img = codecs::decode_as_with(Format::Jpeg, jpeg, &codecs::DecodeOptions { keep_orientation: true, limits: codec_limits })?;
    let own = img.meta.exif.as_deref().map_or(1, codecs::exif_orientation);
    let o = if own != 1 { own } else { photocraft_raw::orientation(raw).unwrap_or_else(|| codecs::exif_orientation(raw)) };
    Ok(img.oriented(o)?)
}

/// Camera Raw's Temperature, Tint, Exposure, Shadows, Highlights, Clarity, Texture and Dehaze,
/// applied while developing the sensor data (the open-time Camera Raw dialog) instead of to the
/// developed RGB pixels, the demosaic method, and the crop.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RawTuning {
    /// −100…100, as `photocraft_algo::camera_raw::CameraRaw::temperature`.
    pub temperature: f32,
    /// −100…100, as `CameraRaw::tint`.
    pub tint: f32,
    /// EV, as `CameraRaw::exposure`.
    pub exposure: f32,
    pub demosaic: Demosaic,
    /// −100…100, as `CameraRaw::shadows`: in linear light before the tone curve, as Camera Raw
    /// does for raw files ([`photocraft_raw::Tone`]).
    pub shadows: f32,
    /// −100…100, as `CameraRaw::highlights`.
    pub highlights: f32,
    /// −100…100, as `CameraRaw::clarity`.
    pub clarity: f32,
    /// −100…100, as `CameraRaw::texture`.
    pub texture: f32,
    /// −100…100, as `CameraRaw::dehaze`.
    pub dehaze: f32,
    /// The crop of the raw's sidecar ([`crate::camera_raw_xmp::Crop`], in the stored
    /// orientation): the developed frame is cropped to it once it is upright.
    pub crop: Option<crate::camera_raw_xmp::Crop>,
    /// Keep the open's camera matching request when the raw is developed again.
    pub camera_matching: bool,
}

/// Develops a raw file with `tuning` applied at the raw stage: Exposure as develop exposure,
/// Shadows, Highlights, Clarity, Texture and Dehaze in linear light before the tone curve, Temperature / Tint as gains on the
/// camera's as-shot white-balance multipliers (the same gains the Camera Raw filter applies to
/// RGB). The second value is `false` when the file has
/// no as-shot white balance: Temperature / Tint were then not applied, and the caller keeps
/// them as RGB adjustments.
pub fn import_raw_tuned(name: &str, bytes: &[u8], tuning: &RawTuning) -> Result<(ImportResult, bool), IoError> {
    import_raw_tuned_inner(name, bytes, tuning, None)
}

/// [`import_raw_tuned`] from what the open already learned about `bytes` ([`preview_decode`],
/// [`RawDecode::new`]): the same pixels without decoding the file and fitting its look again.
/// A `decode` of another file is ignored.
pub fn import_raw_tuned_from(name: &str, bytes: &[u8], tuning: &RawTuning, decode: &RawDecode) -> Result<(ImportResult, bool), IoError> {
    import_raw_tuned_inner(name, bytes, tuning, Some(decode))
}

fn import_raw_tuned_inner(name: &str, bytes: &[u8], tuning: &RawTuning, decode: Option<&RawDecode>) -> Result<(ImportResult, bool), IoError> {
    let format = photocraft_raw::identify(bytes);
    let exposure = f64::from(tuning.exposure);
    if !exposure.is_finite() || !(-10.0..=10.0).contains(&exposure) {
        return Err(IoError::Raw(RawError::Malformed(format!("exposure {} EV is out of range", tuning.exposure))));
    }
    let fresh;
    let decode = match decode.filter(|d| d.is_of(bytes) && d.camera_matching == tuning.camera_matching) {
        Some(d) => d,
        None => {
            fresh = RawDecode::with_camera_matching(bytes, tuning.camera_matching)?;
            &fresh
        }
    };
    let sensor = &decode.sensor;
    let slider = |v: f32| if v.is_finite() { v.clamp(-100.0, 100.0) } else { 0.0 };
    let tone = photocraft_raw::Tone {
        shadows: slider(tuning.shadows),
        highlights: slider(tuning.highlights),
        clarity: slider(tuning.clarity),
        texture: slider(tuning.texture),
        dehaze: slider(tuning.dehaze),
    };
    // The colour rendering the default open used (a look fitted to the camera's JPEG for files
    // without colour calibration), so re-developing changes only what the sliders change.
    let camera_look = decode.look.clone();
    let mut opts = DevelopOptions { limits: limits(), exposure, demosaic: tuning.demosaic, tone, camera_look, ..Default::default() };
    let wb_applied = match sensor.camera_wb {
        Some(m) => {
            let g = wb_gains(tuning.temperature, tuning.tint);
            opts.white_balance = WhiteBalance::Multipliers([m[0] * g[0], m[1] * g[1], m[2] * g[2]]);
            true
        }
        None => false,
    };
    let mut dev = photocraft_raw::develop_sensor(sensor, &opts).map_err(IoError::Raw)?;
    let cropped = match tuning.crop {
        Some(crop) => {
            let o = if opts.orient { dev.info.orientation } else { 1 };
            crop_developed(&mut dev, crop.oriented(o))?;
            format!(", cropped to {}×{}", dev.width, dev.height)
        }
        None => String::new(),
    };
    let wb = if wb_applied {
        format!("as-shot white balance, temperature {:+.0}, tint {:+.0}", tuning.temperature, tuning.tint)
    } else {
        "estimated white balance".into()
    };
    let tone = [("shadows", tone.shadows), ("highlights", tone.highlights), ("clarity", tone.clarity), ("texture", tone.texture), ("dehaze", tone.dehaze)]
        .iter()
        .filter(|(_, v)| *v != 0.0)
        .map(|(k, v)| format!(", {k} {v:+.0}"))
        .collect::<String>();
    let matching = if tuning.camera_matching { format!(", {CAMERA_MATCH_REQUESTED}") } else { String::new() };
    let summary = format!("{TUNED_DEVELOPED_NOTE} (exposure {:+.2} EV{tone}, {wb}, {} demosaic{cropped}{matching})", tuning.exposure, tuning.demosaic.id());
    Ok((developed_document(name, bytes, format, dev, &summary)?, wb_applied))
}

/// Crops the upright developed frame to `crop` (fractions of it), as Camera Raw crops a raw.
fn crop_developed(dev: &mut photocraft_raw::Developed, crop: crate::camera_raw_xmp::Crop) -> Result<(), IoError> {
    let (w, h) = (dev.width as usize, dev.height as usize);
    let bad = || IoError::Raw(RawError::Malformed(format!("the developed {w}x{h} frame holds fewer samples than its size")));
    let Some((x0, y0, x1, y1)) = crop.pixels(w, h) else { return Ok(()) };
    let mut rgb = Vec::with_capacity((x1 - x0) * (y1 - y0) * 3);
    for y in y0..y1 {
        let row = y.checked_mul(w).ok_or_else(bad)?;
        rgb.extend_from_slice(dev.rgb.get((row + x0) * 3..(row + x1) * 3).ok_or_else(bad)?);
    }
    dev.rgb = rgb;
    dev.width = u32::try_from(x1 - x0).map_err(|_| bad())?;
    dev.height = u32::try_from(y1 - y0).map_err(|_| bad())?;
    Ok(())
}

/// The tone curve `bytes` develop with by default: the fitted look's for a file without colour
/// calibration (see [`import_raw_with`]), else the file's own: a DNG's stored curve, the default
/// curve of a DNG that states none, or the camera profile's (empty: none, or not a raw this
/// crate decodes). For previews of the open-time raw-stage sliders
/// ([`photocraft_raw::retone`]), in linear-light knots.
pub fn tone_curve(bytes: &[u8]) -> Vec<[f32; 2]> {
    RawDecode::new(bytes).map(|d| d.tone_curve).unwrap_or_default()
}

/// A raw file decoded once for the open-time Camera Raw dialog: the sensor data, the look fitted
/// to the camera's JPEG (see [`fitted_look`]) and the
/// tone curve the default develop uses. The dialog's preview and its Open re-develop
/// ([`import_raw_tuned_from`]) share one instead of decoding and fitting the file again each
/// (the sensor is 2 bytes per pixel: drop it when the dialog closes).
pub struct RawDecode {
    fingerprint: Fingerprint,
    sensor: Sensor,
    look: Option<CameraLook>,
    tone_curve: Vec<[f32; 2]>,
    camera_matching: bool,
}

impl std::fmt::Debug for RawDecode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Not the sensor data: tens of millions of samples.
        f.debug_struct("RawDecode").field("fingerprint", &self.fingerprint).field("look", &self.look.is_some()).finish_non_exhaustive()
    }
}

impl RawDecode {
    /// Decodes `bytes` and fits its look, as a default open does.
    pub fn new(bytes: &[u8]) -> Result<RawDecode, IoError> {
        RawDecode::with_camera_matching(bytes, false)
    }

    pub fn with_camera_matching(bytes: &[u8], camera_matching: bool) -> Result<RawDecode, IoError> {
        RawDecode::fingerprinted(bytes, Fingerprint::of(bytes), camera_matching)
    }

    /// [`Self::with_camera_matching`] for a caller that already has the fingerprint of `bytes`.
    fn fingerprinted(bytes: &[u8], fingerprint: Fingerprint, camera_matching: bool) -> Result<RawDecode, IoError> {
        let sensor = decode_sensor(bytes, &limits())?;
        let opts = DevelopOptions { limits: limits(), ..Default::default() };
        let look = fitted_look(bytes, &sensor, &opts, camera_matching);
        Ok(RawDecode::from_parts(fingerprint, sensor, look, camera_matching))
    }

    fn from_parts(fingerprint: Fingerprint, sensor: Sensor, look: Option<CameraLook>, camera_matching: bool) -> RawDecode {
        let tone_curve = match &look {
            Some(look) => look.tone.as_ref().map(look_knots).unwrap_or_default(),
            None => sensor.tone_curve.clone(),
        };
        RawDecode { fingerprint, sensor, look, tone_curve, camera_matching }
    }

    pub fn camera_matching(&self) -> bool {
        self.camera_matching
    }

    /// The tone curve a default develop uses, as [`tone_curve`] returns it.
    pub fn tone_curve(&self) -> &[[f32; 2]] {
        &self.tone_curve
    }

    /// What a preview of the raw-stage sliders needs of this raw.
    pub fn raw_stage(&self) -> RawStage {
        RawStage { curve: self.tone_curve.clone(), white_balance: self.sensor.camera_wb }
    }

    /// `true` if this was decoded from `bytes`.
    fn is_of(&self, bytes: &[u8]) -> bool {
        self.fingerprint == Fingerprint::of(bytes)
    }
}

/// How the open-time dialog's preview shows, on the developed picture, the settings Open applies while developing
/// ([`RawTuning`]): in linear light, under the tone curve the picture was developed with.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RawStage {
    /// The curve of a default develop ([`RawDecode::tone_curve`]).
    pub curve: Vec<[f32; 2]>,
    /// The file's as-shot white balance multipliers, which Open applies Temperature and Tint to while developing.
    pub white_balance: Option<[f64; 3]>,
}

/// The settings of a preview that [`RawStage`] applies.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RawStageSettings {
    /// White balance and Exposure, as a factor for each channel.
    pub gains: [f32; 3],
    pub tone: Tone,
}

impl RawStageSettings {
    pub fn is_neutral(&self) -> bool {
        self.gains == [1.0; 3] && self.tone.is_neutral()
    }
}

impl RawStage {
    /// What of `p` acts before the curve.
    pub fn settings(&self, p: &CameraRaw) -> RawStageSettings {
        let exposure = if p.exposure.is_finite() { p.exposure.clamp(-10.0, 10.0).exp2() } else { 1.0 };
        let wb = self.white_balance.map_or([1.0; 3], |m| {
            let g = wb_gains(p.temperature, p.tint);
            // A develop scales its multipliers so that the smallest is 1.
            let least = |m: [f64; 3]| m.into_iter().fold(f64::INFINITY, f64::min);
            let scale = least(m) / least([m[0] * g[0], m[1] * g[1], m[2] * g[2]]);
            g.map(|g| if scale.is_finite() { g * scale } else { g })
        });
        RawStageSettings {
            gains: wb.map(|g| g as f32 * exposure),
            tone: Tone { shadows: p.shadows, highlights: p.highlights, clarity: p.clarity, texture: p.texture, dehaze: p.dehaze },
        }
    }

    /// `p` without what [`settings`](Self::settings) took: the rest is applied to the developed picture, by Open too.
    pub fn rest(&self, p: &CameraRaw) -> CameraRaw {
        let mut rest = p.clone();
        (rest.exposure, rest.shadows, rest.highlights, rest.clarity, rest.texture, rest.dehaze) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        if self.white_balance.is_some() {
            (rest.temperature, rest.tint) = (0.0, 0.0);
        }
        rest
    }

    /// Applies `settings` to `px`, a `w` × `h` part of the developed picture: every pixel of that slice changes (unless
    /// the settings are neutral altogether), and neutral tone sliders only skip the maps of the picture
    /// ([`retone_with_gains`]).
    pub fn apply(&self, px: &mut [[f32; 4]], w: usize, h: usize, settings: RawStageSettings) {
        retone_with_gains(px, w, h, &self.curve, settings.gains, settings.tone);
    }
}

/// The sensor data of `bytes` under `limits`.
fn decode_sensor(bytes: &[u8], limits: &Limits) -> Result<Sensor, IoError> {
    DECODES.with(|n| n.set(n.get() + 1));
    photocraft_raw::decode(bytes, limits).map_err(IoError::Raw)
}

thread_local! {
    static DECODES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many raw files this thread has decoded so far (for tests that count decodes).
#[doc(hidden)]
pub fn decodes_on_this_thread() -> usize {
    DECODES.with(std::cell::Cell::get)
}

/// A file's length and a 64-bit digest of its bytes: tells the file a [`RawDecode`] was made
/// from from any other (not a cryptographic hash).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Fingerprint(usize, u64);

impl Fingerprint {
    fn of(bytes: &[u8]) -> Fingerprint {
        const K: u64 = 0x9E37_79B9_7F4A_7C15;
        let mix = |lane: u64, word: u64| (lane ^ word).wrapping_mul(K).rotate_left(29);
        let mut lanes = [0x243F_6A88_85A3_08D3u64, 0x1319_8A2E_0370_7344, 0xA409_3822_299F_31D0, 0x082E_FA98_EC4E_6C89];
        let (blocks, rest) = bytes.as_chunks::<32>();
        let mut absorb = |block: &[u8; 32]| {
            for (lane, word) in lanes.iter_mut().zip(block.as_chunks::<8>().0) {
                *lane = mix(*lane, u64::from_le_bytes(*word));
            }
        };
        blocks.iter().for_each(&mut absorb);
        let mut tail = [0u8; 32];
        tail[..rest.len()].copy_from_slice(rest);
        absorb(&tail);
        let digest = lanes.iter().fold(bytes.len() as u64, |acc, &lane| mix(acc, lane));
        Fingerprint(bytes.len(), digest)
    }
}

/// The decodes of the last opens that await their Camera Raw dialog (see
/// [`ImportOptions::keep_raw`](crate::ImportOptions::keep_raw)): at most two, so several raws
/// opened at once each find theirs, and the oldest goes first. The dialog takes its own out.
static KEPT: Mutex<Vec<Arc<RawDecode>>> = Mutex::new(Vec::new());

const KEPT_MAX: usize = 2;

fn kept() -> std::sync::MutexGuard<'static, Vec<Arc<RawDecode>>> {
    KEPT.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Hands over (removes) the decode a default open of exactly `bytes` kept for its dialog, if it
/// is still there. Whoever takes it owns the sensor data: dropping it frees it.
pub fn take_kept_decode(bytes: &[u8]) -> Option<Arc<RawDecode>> {
    take_kept(Fingerprint::of(bytes))
}

fn take_kept(want: Fingerprint) -> Option<Arc<RawDecode>> {
    let mut kept = kept();
    let at = kept.iter().position(|d| d.fingerprint == want)?;
    Some(kept.remove(at))
}

/// The raw-stage preview of the decode a default open of exactly `bytes` kept for its dialog, if it
/// is still there. Unlike [`take_kept_decode`] it leaves the decode in place for that dialog.
pub fn kept_raw_stage(bytes: &[u8]) -> Option<RawStage> {
    let want = Fingerprint::of(bytes);
    kept().iter().find(|d| d.fingerprint == want).map(|d| d.raw_stage())
}

/// The tone curves of the last raws opened for their dialog: a filmstrip raw whose decode is no longer
/// kept still previews with its curve (2 KB, the sensor data is up to 90 MB) without decoding the file.
static KEPT_CURVES: Mutex<Vec<(Fingerprint, RawStage)>> = Mutex::new(Vec::new());

const KEPT_CURVES_MAX: usize = 256;

fn kept_curves() -> std::sync::MutexGuard<'static, Vec<(Fingerprint, RawStage)>> {
    KEPT_CURVES.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn kept_curve(want: Fingerprint) -> Option<RawStage> {
    kept_curves().iter().find(|(of, _)| *of == want).map(|(_, stage)| stage.clone())
}

/// What [`preview_decode`] found for a file.
pub struct PreviewDecode {
    /// What the preview of the raw-stage sliders needs of the file ([`RawDecode::raw_stage`]): its tone curve
    /// ([`RawDecode::tone_curve`]) and white balance.
    pub stage: RawStage,
    /// The decode for Open's re-develop, if the open kept it or it was made now.
    pub decoded: Option<Arc<RawDecode>>,
}

/// What the dialog's preview of `bytes` needs. It is the decode the open kept (removed, as by
/// [`take_kept_decode`]); else the curve the open kept, with no decode; else a decode made now.
/// The whole file is fingerprinted once for all three: the caller is the UI thread.
pub fn preview_decode(bytes: &[u8]) -> Result<PreviewDecode, IoError> {
    let want = Fingerprint::of(bytes);
    let decode = match take_kept(want) {
        Some(decode) => decode,
        None => match kept_curve(want) {
            Some(stage) => return Ok(PreviewDecode { stage, decoded: None }),
            None => Arc::new(RawDecode::fingerprinted(bytes, want, false)?),
        },
    };
    Ok(PreviewDecode { stage: decode.raw_stage(), decoded: Some(decode) })
}

/// A fitted look's tone curve as knots for [`photocraft_raw::retone`] (which reads them
/// log-linearly): sampled densely enough that the two agree within a fraction of a code value.
fn look_knots(t: &photocraft_raw::ToneCurve) -> Vec<[f32; 2]> {
    const N: usize = 256;
    (1..=N).map(|i| (i as f64 / N as f64).powi(2)).map(|x| [x as f32, t.eval(x) as f32]).collect()
}

/// The look a default open develops `bytes` with: fitted to the embedded JPEG when the file has
/// no colour calibration, is not monochrome and the fit clearly helps (as [`import_raw_with`]
/// does), else `None`. It is fitted at the camera's own white balance and exposure, so a
/// re-develop's sliders are not fitted away.
fn fitted_look(bytes: &[u8], sensor: &Sensor, opts: &DevelopOptions, camera_matching: bool) -> Option<CameraLook> {
    if sensor.is_monochrome() || (!camera_matching && !sensor.color.calibrations.is_empty()) {
        return None;
    }
    fit_preview_look(bytes, sensor, opts).ok()
}

/// "Canon" + "Canon EOS 80D" and "NIKON CORPORATION" + "NIKON D3200" read as the model alone:
/// the model already starts with the make's first word.
fn camera_name(make: Option<&str>, model: Option<&str>) -> String {
    match (make, model) {
        (Some(make), Some(model))
            if make.split_whitespace().next().is_some_and(|brand| model.to_ascii_lowercase().starts_with(&brand.to_ascii_lowercase())) =>
        {
            model.to_string()
        }
        (make, model) => [make, model].into_iter().flatten().collect::<Vec<_>>().join(" "),
    }
}

/// Camera Raw's white-balance gains for Temperature / Tint (−100…100), the same the Camera
/// Raw filter applies ([`photocraft_algo::camera_raw::white_balance_gains`]).
fn wb_gains(temperature: f32, tint: f32) -> [f64; 3] {
    photocraft_algo::camera_raw::white_balance_gains(temperature.clamp(-100.0, 100.0), tint.clamp(-100.0, 100.0)).map(f64::from)
}

/// The raw's own EXIF (camera, lens, exposure, date), for File Info's Camera Data, for the
/// upright image of `size` opened from it: a TIFF-based raw's own directories, or what
/// `craft-metadata` reads from a CR3's CMT boxes or a RAF's camera JPEG. That carries the
/// camera's orientation and its sensor's or preview's size: they are set to upright and `size`.
fn camera_exif(bytes: &[u8], size: Option<(u32, u32)>) -> Option<Vec<u8>> {
    if let Some(exif) = codecs::raw_exif(bytes) {
        return Some(exif);
    }
    if !matches!(photocraft_raw::identify(bytes), Some(RawFormat::Cr3 | RawFormat::Raf)) {
        return None;
    }
    let exif = craft_metadata::embedded(bytes).exif?;
    // Opening policy needs the same camera identity before the developed size is known.
    let Some(size) = size else { return Some(exif) };
    let upright = craft_metadata::edit::upright_exif(&exif);
    Some(craft_metadata::edit::exif_with_pixel_size(&upright, size).into_owned())
}

/// A developed raw as a 16-bit ProPhoto document, with a note saying how it was developed.
fn developed_document(name: &str, bytes: &[u8], format: Option<RawFormat>, dev: photocraft_raw::Developed, summary: &str) -> Result<ImportResult, IoError> {
    let mut img = Image::from_u16(dev.width, dev.height, ChannelLayout::Rgb, &dev.rgb)?;
    img.meta.exif = camera_exif(bytes, Some((dev.width, dev.height)));
    let mut r = image_to_document(name, &img)?;
    r.document.icc_profile = Some(Arc::new(craft_cms::Builtin::ProPhotoCompat.profile().to_bytes().to_vec()));
    let camera = camera_name(dev.info.make.as_deref(), dev.info.model.as_deref());
    r.warnings.push(format!(
        "{}{} {summary} into 16-bit {}",
        format.map_or("camera raw", RawFormat::name),
        if camera.is_empty() { String::new() } else { format!(" from {camera}") },
        photocraft_raw::OUTPUT_SPACE
    ));
    r.warnings.extend(dev.warnings);
    keep_dng_metadata(format, bytes, &mut r);
    Ok(r)
}

/// Open IFD0 of a DNG file by reference without copying or decoding the raw image.
fn dng_ifd0(format: Option<RawFormat>, bytes: &[u8]) -> Option<(craft_tiff::classic::Tiff<'_>, craft_tiff::classic::Ifd)> {
    if format != Some(RawFormat::Dng) {
        return None;
    }
    let (tiff, first) = craft_tiff::classic::Tiff::new(bytes).ok()?;
    let (ifd, _) = tiff.read_ifd(first, 0).ok()?;
    Some((tiff, ifd))
}

/// Keep the descriptive packets beside Exif. Read the two IFD0 values by
/// reference so opening a DNG never copies or decodes the entire raw as metadata.
fn keep_dng_metadata(format: Option<RawFormat>, bytes: &[u8], result: &mut ImportResult) {
    let Some((tiff, ifd)) = dng_ifd0(format, bytes) else { return };
    // Match the shared extended XMP reader's budget for retained metadata packets.
    const MAX_PACKET_BYTES: usize = 16 * 1024 * 1024;
    const PSD_IPTC_RESOURCE: u16 = 1028;
    let mut packet = |tag, name| {
        let entry = ifd.get(tag)?;
        let Ok(data) = tiff.value_bytes(entry) else {
            result.warnings.push(format!("DNG {name} metadata could not be read"));
            return None;
        };
        if data.len() > MAX_PACKET_BYTES {
            result.warnings.push(format!("DNG {name} metadata exceeds the 16 MiB packet limit"));
            return None;
        }
        (!data.is_empty()).then_some(data)
    };
    let xmp = packet(craft_tiff::tags::XMP, "XMP");
    if let Some(iptc) = packet(craft_tiff::tags::IPTC_NAA, "IPTC") {
        // The tag holds an opaque IIM byte stream, including in files with a LONG entry.
        result.document.metadata.psd_resources.push((PSD_IPTC_RESOURCE, String::new(), Arc::new(iptc.to_vec())));
    }
    if let Some(xmp) = xmp {
        match std::str::from_utf8(xmp) {
            Ok(s) => {
                // Only trim trailing NULs on packets within the Camera Raw XMP cap so an
                // oversized zero-padded tag cannot shrink below the cap in the GUI path.
                let kept = if xmp.len() <= crate::camera_raw_xmp::MAX_XMP_BYTES { s.trim_end_matches('\0') } else { s };
                if !kept.is_empty() {
                    result.document.metadata.xmp = Some(Arc::from(kept));
                }
            }
            Err(_) => result.warnings.push("DNG XMP metadata is not UTF-8".into()),
        }
    }
}

/// Develop settings stored in a DNG's own XMP packet, if it carries any Camera Raw settings.
///
/// Returns `None` when the packet holds no Camera Raw settings (including descriptive-only XMP or
/// bookkeeping-only `crs:` entries such as `crs:HasSettings="False"`), exceeds
/// [`crate::camera_raw_xmp::MAX_XMP_BYTES`], or does not parse as Camera Raw XMP.
pub fn dng_stored_settings_from_xmp(xmp: &[u8]) -> Option<(photocraft_algo::camera_raw::CameraRaw, crate::camera_raw_xmp::LoadReport)> {
    if xmp.len() > crate::camera_raw_xmp::MAX_XMP_BYTES {
        return None;
    }
    let end = xmp.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
    let xmp = &xmp[..end];
    if xmp.is_empty() {
        return None;
    }
    let mut settings = photocraft_algo::camera_raw::CameraRaw::default();
    let report = crate::camera_raw_xmp::load(&mut settings, xmp).ok()?;
    if report.applied == 0 && report.ignored.is_empty() {
        return None;
    }
    Some((settings, report))
}

/// Develop settings stored inside a DNG file's IFD0 XMP metadata packet, if any.
///
/// Returns `None` for non-DNG files, DNGs without an XMP packet, or DNGs whose XMP packet holds
/// no Camera Raw settings, so a DNG without stored settings opens identically to today.
pub fn dng_stored_settings(bytes: &[u8]) -> Option<(photocraft_algo::camera_raw::CameraRaw, crate::camera_raw_xmp::LoadReport)> {
    let (tiff, ifd) = dng_ifd0(photocraft_raw::identify(bytes), bytes)?;
    let entry = ifd.get(craft_tiff::tags::XMP)?;
    let data = tiff.value_bytes(entry).ok()?;
    dng_stored_settings_from_xmp(data)
}

/// Develops a raw file with the default settings.
pub fn import_raw(name: &str, bytes: &[u8]) -> Result<ImportResult, IoError> {
    import_raw_demosaic(name, bytes, Demosaic::default())
}

/// Develops a raw file with the default settings and the `demosaic` method.
pub fn import_raw_demosaic(name: &str, bytes: &[u8], demosaic: Demosaic) -> Result<ImportResult, IoError> {
    import_raw_with(name, bytes, &DevelopOptions { limits: limits(), demosaic, ..Default::default() })
}

/// [`import_raw_demosaic`] that also keeps the sensor data and the fitted look for the file's
/// Camera Raw dialog ([`preview_decode`]).
pub fn import_raw_demosaic_keeping(name: &str, bytes: &[u8], demosaic: Demosaic) -> Result<ImportResult, IoError> {
    import_raw_with_inner(name, bytes, &DevelopOptions { limits: limits(), demosaic, ..Default::default() }, true, false)
}

pub(crate) fn import_raw_matching(name: &str, bytes: &[u8], demosaic: Demosaic, keep: bool, policy: Option<&CameraMatching>) -> Result<ImportResult, IoError> {
    let camera_matching = policy.is_some_and(|policy| {
        let exif = (!policy.cameras.is_empty()).then(|| camera_exif(bytes, None)).flatten();
        policy.enabled_for(exif.as_deref())
    });
    import_raw_with_inner(name, bytes, &DevelopOptions { limits: limits(), demosaic, ..Default::default() }, keep, camera_matching)
}

/// Smallest preview long edge preferred for the colour fit (a smaller preview decodes faster;
/// the fit grid is at most `PROXY_EDGE` cells and wants about two pixels per cell).
const FIT_PREVIEW_EDGE: u32 = 2 * photocraft_raw::PROXY_EDGE as u32;

/// The colour space of a raw's decoded preview when it is not sRGB: its own ICC profile, else the
/// one the raw's EXIF states (a Sony body set to Adobe RGB writes no profile into the JPEG).
/// `None` means sRGB.
fn preview_profile(raw: &[u8], icc: Option<&[u8]>) -> Result<Option<Cow<'static, Profile>>, String> {
    let src = match icc {
        Some(icc) => Cow::Owned(Profile::parse(icc).map_err(|e| format!("the preview's ICC profile does not parse: {e}"))?),
        None if photocraft_raw::embedded_preview_color_space(raw) == Some(PreviewColorSpace::AdobeRgb) => Cow::Borrowed(Builtin::AdobeRgbCompat.profile()),
        None => return Ok(None),
    };
    Ok((!src.same_colors(Builtin::Srgb.profile())).then_some(src))
}

/// Fits the colour of a decoded raw to the camera's embedded JPEG (see
/// [`photocraft_raw::fit_look`]): picks the smallest preview at least
/// `FIT_PREVIEW_EDGE` pixels long (else the largest), decodes it, turns it upright and
/// converts it to sRGB when it is in another colour space ([`preview_profile`]). `Err` says
/// why there is no fit.
pub fn fit_preview_look(raw: &[u8], sensor: &Sensor, opts: &DevelopOptions) -> Result<CameraLook, String> {
    let jpeg = photocraft_raw::embedded_jpeg_preview_covering(raw, FIT_PREVIEW_EDGE)
        .or_else(|| photocraft_raw::embedded_jpeg_preview(raw))
        .ok_or("no embedded JPEG preview")?;
    let img = upright_preview(raw, &jpeg, &opts.limits).map_err(|e| format!("the embedded preview does not decode: {e}"))?;
    if img.layout() != ChannelLayout::Rgb || img.sample_type() != SampleType::U8 {
        return Err("the embedded preview is not 8-bit RGB".into());
    }
    let (w, h) = img.dimensions();
    let mut rgb: Cow<[u8]> = Cow::Borrowed(img.data());
    if let Some(src) = preview_profile(raw, img.icc.as_deref())? {
        let t = Transform::new(&src, Builtin::Srgb.profile(), Intent::RelativeColorimetric, false).map_err(|e| e.to_string())?;
        let mut out = vec![0u8; rgb.len()];
        t.convert_u8(&rgb, 3, &mut out, 3, false).map_err(|e| e.to_string())?;
        rgb = Cow::Owned(out);
    }
    photocraft_raw::fit_look(sensor, opts, &Reference { width: w, height: h, rgb: &rgb }).map_err(|e| e.to_string())
}

/// A sensor and the look fitted to it, as [`develop_fitted`] hands them back.
type Kept = (Sensor, Option<CameraLook>);

/// Decodes and develops; a file without colour calibration gets a look fitted to its preview.
/// With `keep`, also hands back the sensor and the look it fitted (the default look, when
/// `opts` named none) instead of freeing them.
fn develop_fitted(bytes: &[u8], opts: &DevelopOptions, keep: bool, camera_matching: bool) -> Result<(photocraft_raw::Developed, Option<Kept>, bool), RawError> {
    let sensor = decode_sensor(bytes, &opts.limits).map_err(|e| match e {
        IoError::Raw(e) => e,
        e => RawError::Malformed(e.to_string()),
    })?;
    let mut opts = Cow::Borrowed(opts);
    let named_look = opts.camera_look.is_some();
    if !named_look && let Some(look) = fitted_look(bytes, &sensor, &opts, camera_matching) {
        opts.to_mut().camera_look = Some(look);
    }
    let dev = photocraft_raw::develop_sensor(&sensor, &opts)?;
    let matched = camera_matching && opts.camera_look.is_some();
    let kept = (keep && !named_look).then(|| (sensor, opts.into_owned().camera_look));
    Ok((dev, kept, matched))
}

/// The camera's embedded JPEG, upright, for opening in place of sensor data that can't be
/// developed. A preview without an ICC profile of its own is tagged with the colour space the
/// raw's EXIF states (a Sony body set to Adobe RGB writes no profile into the JPEG), as the colour
/// fit reads it ([`preview_profile`]); otherwise it opens as untagged sRGB.
fn preview_image(raw: &[u8], jpeg: &[u8], limits: &photocraft_raw::Limits) -> Result<Image, IoError> {
    let mut img = upright_preview(raw, jpeg, limits)?;
    if img.icc.is_none() && photocraft_raw::embedded_preview_color_space(raw) == Some(PreviewColorSpace::AdobeRgb) {
        img.icc = Some(Builtin::AdobeRgbCompat.profile().to_bytes().to_vec());
    }
    Ok(img)
}

/// A preview opened in place of the raw, with `note` saying why first among the warnings. The
/// raw's own camera data wins over the preview's EXIF, which may hold little more than the
/// orientation the preview has already been turned by.
fn preview_document(name: &str, raw: &[u8], mut img: Image, note: String) -> Result<ImportResult, IoError> {
    if let Some(exif) = camera_exif(raw, Some(img.dimensions())) {
        img.meta.exif = Some(exif);
    }
    let mut r = image_to_document(name, &img)?;
    r.warnings.insert(0, note);
    Ok(r)
}

/// In the import note of a raw developed from its sensor data with the default settings (not of
/// a preview fallback): what the open-time Camera Raw dialog looks for.
pub const DEVELOPED_NOTE: &str = "developed with default settings";

// Unlike DEVELOPED_NOTE, a tuned develop must not trigger the default-open workflow.
const TUNED_DEVELOPED_NOTE: &str = "developed in RAW Develop";
const CAMERA_MATCH_REQUESTED: &str = "camera matching requested";
pub const CAMERA_MATCH_UNAVAILABLE: &str = "Camera matching is unavailable for this raw. Used factory rendering.";

/// Whether the decode requested camera matching, retained across background opens and re-develops.
pub fn developed_camera_matching(warnings: &[String]) -> bool {
    warnings.iter().any(|line| (line.contains(DEVELOPED_NOTE) || line.contains(TUNED_DEVELOPED_NOTE)) && line.contains(CAMERA_MATCH_REQUESTED))
}

/// The demosaic method a default open developed with, read back from its [`DEVELOPED_NOTE`]
/// warning: the open-time dialog starts from it, whatever the preference says by the time the
/// (background) open lands.
pub fn developed_demosaic(warnings: &[String]) -> Option<Demosaic> {
    let note = warnings.iter().find(|w| w.contains(DEVELOPED_NOTE))?;
    let after = &note[note.find(DEVELOPED_NOTE)? + DEVELOPED_NOTE.len()..];
    let id = after.trim_start().strip_prefix('(')?.split(" demosaic").next()?;
    Demosaic::from_id(id)
}

/// Develops a raw file with explicit settings. Without `opts.camera_look`, a file without
/// colour calibration gets one fitted to its embedded JPEG when that clearly helps.
pub fn import_raw_with(name: &str, bytes: &[u8], opts: &DevelopOptions) -> Result<ImportResult, IoError> {
    import_raw_with_inner(name, bytes, opts, false, false)
}

fn import_raw_with_inner(name: &str, bytes: &[u8], opts: &DevelopOptions, keep: bool, camera_matching: bool) -> Result<ImportResult, IoError> {
    let raw_format = photocraft_raw::identify(bytes);
    let format = raw_format.map_or("camera raw", RawFormat::name);
    match develop_fitted(bytes, opts, keep, camera_matching) {
        Ok((dev, kept_parts, matched)) => {
            if let Some((sensor, look)) = kept_parts {
                let decode = Arc::new(RawDecode::from_parts(Fingerprint::of(bytes), sensor, look, camera_matching));
                let mut curves = kept_curves();
                curves.retain(|(of, _)| *of != decode.fingerprint);
                if curves.len() == KEPT_CURVES_MAX {
                    curves.remove(0);
                }
                curves.push((decode.fingerprint, decode.raw_stage()));
                drop(curves);
                let mut kept = kept();
                if kept.len() == KEPT_MAX {
                    kept.remove(0);
                }
                kept.push(decode);
            }
            let matching = if camera_matching { format!(", {CAMERA_MATCH_REQUESTED}") } else { String::new() };
            let summary = format!("{DEVELOPED_NOTE} ({} demosaic, as-shot white balance{matching})", opts.demosaic.id());
            let mut result = developed_document(name, bytes, raw_format, dev, &summary)?;
            if camera_matching && !matched {
                result.warnings.push(CAMERA_MATCH_UNAVAILABLE.into());
            }
            Ok(result)
        }
        Err(RawError::Unsupported(reason)) => {
            let jpeg = photocraft_raw::embedded_jpeg_preview(bytes).map(|jpeg| (jpeg,));
            // A DNG 1.7 converter keeps only its small thumbnail as JPEG and writes the larger
            // previews as JPEG XL, like the raw data (#8125): open the largest of either kind.
            let jpeg_img = jpeg.map(|(jpeg,)| preview_image(bytes, &jpeg, &opts.limits).map(|img| (jpeg, img)));
            let jpeg_area = jpeg_img.as_ref().and_then(|r| r.as_ref().ok()).map_or(0, |(_, img)| u64::from(img.width()) * u64::from(img.height()));
            let jxl = photocraft_raw::embedded_jxl_preview(bytes, &opts.limits).filter(|p| u64::from(p.width) * u64::from(p.height) > jpeg_area);
            let (img, kind, (w, h)) = match (jxl, jpeg_img) {
                (Some(p), _) => {
                    let size = (p.width, p.height);
                    (jxl_preview_image(bytes, p)?, "JPEG XL", size)
                }
                (None, Some(Ok((_, img)))) => {
                    let size = img.dimensions();
                    (img, "JPEG", size)
                }
                (None, Some(Err(error))) => return Err(error),
                (None, None) => return Err(IoError::Raw(RawError::Unsupported(reason))),
            };
            let depth = if img.sample_type() == SampleType::U8 { "8-bit" } else { "16-bit" };
            let note = format!(
                "{format}: {reason} is not supported yet; opened the camera's embedded {w}x{h} {kind} preview instead ({depth}, not the raw sensor data)"
            );
            let mut result = preview_document(name, bytes, img, note)?;
            keep_dng_metadata(raw_format, bytes, &mut result);
            Ok(result)
        }
        // A damaged DNG can still carry a valid JPEG, but opening that thumbnail as if it were
        // the photograph hides a corrupt raw source. Keep preview fallback for other camera
        // formats whose independent preview is the established recovery path.
        Err(RawError::Malformed(reason)) if raw_format == Some(RawFormat::Dng) => Err(IoError::Raw(RawError::Malformed(reason))),
        Err(RawError::Malformed(reason)) => match photocraft_raw::embedded_jpeg_preview(bytes).map(|jpeg| preview_image(bytes, &jpeg, &opts.limits)) {
            Some(Ok(img)) => {
                let (w, h) = img.dimensions();
                let note = format!(
                    "{format}: the raw sensor data is damaged ({reason}); opened the camera's embedded {w}x{h} JPEG preview instead (8-bit, not the raw sensor data)"
                );
                preview_document(name, bytes, img, note)
            }
            _ => Err(IoError::Raw(RawError::Malformed(reason))),
        },
        Err(e) => Err(IoError::Raw(e)),
    }
}

/// A decoded JPEG XL preview as an image: in its stated colour space (sRGB when it states
/// none), turned upright by the raw's orientation (DNG previews are stored as the raw is).
fn jxl_preview_image(raw: &[u8], p: photocraft_raw::DecodedPreview) -> Result<Image, IoError> {
    let img = if p.bits == 8 {
        Image::from_u8(p.width, p.height, ChannelLayout::Rgb, p.rgb.iter().map(|&v| v.min(255) as u8).collect())?
    } else {
        let max = f64::from((1u32 << p.bits.clamp(1, 16)) - 1);
        let rgb: Vec<u16> = p.rgb.iter().map(|&v| (f64::from(v).min(max) * 65535.0 / max).round() as u16).collect();
        Image::from_u16(p.width, p.height, ChannelLayout::Rgb, &rgb)?
    };
    let icc = match p.color_space {
        Some(PreviewColorSpace::AdobeRgb) => Some(Builtin::AdobeRgbCompat.profile().to_bytes().to_vec()),
        Some(PreviewColorSpace::ProPhoto) => Some(Builtin::ProPhotoCompat.profile().to_bytes().to_vec()),
        Some(PreviewColorSpace::Srgb) | None => None,
    };
    Ok(img.with_icc(icc).oriented(photocraft_raw::orientation(raw).unwrap_or(1))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A caller's tighter limits hold for the sensor decode, not only for the develop after it (#9462).
    #[test]
    fn import_raw_with_keeps_the_callers_decode_limits() {
        use photocraft_raw::testgen::{DngSpec, mosaic, scene};
        let (w, h) = (40, 24);
        let bytes = DngSpec::cfa(w, h, mosaic(&scene(w, h), w, [0, 1, 1, 2], 0, 65535)).build();
        assert!(import_raw_with("a.dng", &bytes, &DevelopOptions::default()).is_ok());
        let tight = DevelopOptions { limits: Limits { max_width: 8, max_height: 8, max_pixels: 64, max_alloc: 1 << 20 }, ..DevelopOptions::default() };
        assert!(matches!(import_raw_with("a.dng", &bytes, &tight), Err(IoError::Raw(RawError::LimitExceeded(_)))));
    }

    /// Open and the dialog's decode both take the default curve of a DNG that states none (#28599).
    #[test]
    fn a_dng_without_a_tone_curve_opens_with_the_default_one() {
        use photocraft_raw::testgen::DngSpec;
        let grey = |tone_curve| {
            let spec = DngSpec { tone_curve, ..DngSpec::monochrome(16, 16, vec![(0.18 * 65535.0) as u16; 256]) };
            let bytes = spec.build();
            let opened = import_raw("a.dng", &bytes).unwrap();
            let value = opened.document.layers[0].surface().unwrap().rgba(8, 8)[1];
            (value, RawDecode::new(&bytes).unwrap().tone_curve().last().copied())
        };
        let (plain, end) = grey(Some(vec![0.0, 0.0, 1.0, 1.0]));
        // 16-bit ProPhoto RGB, a 1.8 power: 0.18 as it is, and the measured 166 of 255.
        assert!((plain - 0.18f32.powf(1.0 / 1.8)).abs() < 0.005, "{plain}");
        assert_eq!(end, Some([1.0, 1.0]));
        let (lifted, end) = grey(None);
        let measured = photocraft_color::convert::srgb_to_linear(166.0 / 255.0).powf(1.0 / 1.8);
        assert!((lifted - measured).abs() < 0.005, "{lifted}, not {measured}");
        assert!(end.is_some_and(|end| end[0] > 7.9), "the curve goes on above diffuse white: {end:?}");
    }

    /// The preview of Temperature, Tint and Exposure on the default develop is as bright as Open's develop with them, which
    /// scales the file's white balance so that no channel is darkened (#28599).
    #[test]
    fn a_preview_of_the_raw_stage_is_as_bright_as_the_develop() {
        use photocraft_raw::testgen::{DngSpec, mosaic};
        let (w, h) = (24, 16);
        let mut spec = DngSpec::cfa(w, h, mosaic(&vec![[0.05, 0.1, 0.07]; w * h], w, [0, 1, 1, 2], 0, 65535));
        spec.as_shot_neutral = Some([0.5, 1.0, 0.7]);
        spec.tone_curve = None;
        let bytes = spec.build();
        let mut decode = RawDecode::new(&bytes).unwrap();
        decode.sensor.camera_wb = Some([2.0, 1.0, 1.0 / 0.7]);
        let open = |tuning: &RawTuning| {
            let (opened, white_balance) = import_raw_tuned_from("a.dng", &bytes, tuning, &decode).unwrap();
            assert!(white_balance, "Open applies Temperature and Tint while developing");
            opened.document.layers[0].surface().unwrap().rgba(12, 8)
        };
        let stage = decode.raw_stage();
        // Compared by brightness: the preview balances in the picture's colour space, the develop in the camera's.
        for (temperature, tint, exposure) in [(0.0, 0.0, 1.0), (0.0, 100.0, 0.0), (0.0, -100.0, 0.0), (-60.0, 0.0, -0.5), (60.0, 30.0, 0.0)] {
            let mut params = CameraRaw::default();
            (params.temperature, params.tint, params.exposure) = (temperature, tint, exposure);
            let mut px = [open(&RawTuning::default())];
            stage.apply(&mut px, 1, 1, stage.settings(&params));
            let opened = open(&RawTuning { temperature, tint, exposure, ..Default::default() });
            let rest = stage.rest(&params);
            assert_eq!((rest.temperature, rest.tint, rest.exposure), (0.0, 0.0, 0.0), "nothing is left to apply again");
            let mean = |p: [f32; 4]| (p[0] + p[1] + p[2]) / 3.0;
            assert!((mean(px[0]) - mean(opened)).abs() < 0.012, "{temperature} {tint} {exposure}: {:?} is not {opened:?}", px[0]);
        }
    }

    #[test]
    fn the_developed_note_says_which_demosaic_method_was_used() {
        let note = format!("NEF: {DEVELOPED_NOTE} (mhc demosaic, as-shot white balance) into 16-bit ProPhoto RGB");
        assert_eq!(developed_demosaic(&["unrelated".to_string(), note]), Some(Demosaic::Mhc));
        assert_eq!(developed_demosaic(&[format!("{DEVELOPED_NOTE} (amaze demosaic)")]), None);
        assert_eq!(developed_demosaic(&["opened the embedded preview".to_string()]), None);
    }

    #[test]
    fn camera_names_drop_a_repeated_make() {
        assert_eq!(camera_name(Some("Canon"), Some("Canon EOS 80D")), "Canon EOS 80D");
        assert_eq!(camera_name(Some("NIKON CORPORATION"), Some("NIKON D3200")), "NIKON D3200");
        assert_eq!(camera_name(Some("SONY"), Some("ILCE-7M3")), "SONY ILCE-7M3");
        assert_eq!(camera_name(None, Some("X")), "X");
        assert_eq!(camera_name(Some("Panasonic"), Some("DC-G9")), "Panasonic DC-G9");
    }

    /// A Sony body set to Adobe RGB says so only in the raw's EXIF (ColorSpace Uncalibrated, InteropIndex "R03"):
    /// its preview, which has no ICC profile, is read as Adobe RGB for the colour fit, not as sRGB.
    #[test]
    fn a_preview_without_a_profile_takes_the_raws_exif_colour_space() {
        use photocraft_raw::testgen::{TiffBuilder, Val};
        let raw = |color_space: u16, index: &str| {
            let mut t = TiffBuilder::default();
            let interop = t.ifd(vec![(0x0001, Val::Ascii(index.into()))]);
            let exif = t.ifd(vec![(0xA001, Val::Short(vec![color_space])), (0xA005, Val::Ifds(vec![interop]))]);
            t.chain = vec![t.ifd(vec![(271, Val::Ascii("SONY".into())), (34665, Val::Ifds(vec![exif]))])];
            t.build()
        };
        let adobe = raw(0xFFFF, "R03");
        let srgb = raw(1, "R98");
        assert!(preview_profile(&adobe, None).unwrap().unwrap().same_colors(Builtin::AdobeRgbCompat.profile()));
        assert!(preview_profile(&srgb, None).unwrap().is_none());
        assert!(preview_profile(b"not a raw", None).unwrap().is_none(), "unstated: sRGB");
        // the preview's own profile wins over the raw's EXIF
        let srgb_icc = Builtin::Srgb.profile().to_bytes().to_vec();
        assert!(preview_profile(&adobe, Some(srgb_icc.as_slice())).unwrap().is_none());
        let p3_icc = Builtin::DisplayP3.profile().to_bytes().to_vec();
        assert!(preview_profile(&srgb, Some(p3_icc.as_slice())).unwrap().unwrap().same_colors(Builtin::DisplayP3.profile()));
        assert!(preview_profile(&adobe, Some(b"not an ICC profile")).is_err());
    }

    #[test]
    fn dng_stored_settings_enforces_xmp_limit_before_padding_trim() {
        use photocraft_raw::testgen::{DngSpec, Val, mosaic, scene};
        let cap = crate::camera_raw_xmp::MAX_XMP_BYTES;
        let mut settings = photocraft_algo::camera_raw::CameraRaw::default();
        settings.exposure = 1.0;
        let base = crate::camera_raw_xmp::save(&settings).into_bytes();

        // Ordinary trailing-NUL padding within the limit is accepted.
        let mut with_nuls = base.clone();
        with_nuls.extend_from_slice(&[0u8; 8]);
        let (parsed, _) = dng_stored_settings_from_xmp(&with_nuls).expect("trailing NULs within limit");
        assert_eq!(parsed.exposure, 1.0);

        // Exact MAX_XMP_BYTES packet (padded with trailing NULs) is accepted.
        let mut exact = base.clone();
        exact.resize(cap, 0);
        let (parsed, _) = dng_stored_settings_from_xmp(&exact).expect("exact limit accepted");
        assert_eq!(parsed.exposure, 1.0);

        // One byte over MAX_XMP_BYTES (space-padded or zero-padded) is rejected.
        let mut over_zero = base.clone();
        over_zero.resize(cap + 1, 0);
        assert!(dng_stored_settings_from_xmp(&over_zero).is_none(), "oversized zero-padded packet must be rejected");

        let mut over_space = base;
        over_space.resize(cap + 1, b' ');
        assert!(dng_stored_settings_from_xmp(&over_space).is_none(), "one byte over limit must be rejected");

        // GUI metadata retention and direct DNG reader agree on oversized zero-padded IFD0 XMP tags.
        let (w, h) = (32, 24);
        let mut spec = DngSpec::cfa(w, h, mosaic(&scene(w, h), w, [0, 1, 1, 2], 0, 65535));
        spec.ifd0_extra.push((craft_tiff::tags::XMP, Val::Byte(over_zero)));
        let dng = spec.build();
        assert!(dng_stored_settings(&dng).is_none(), "direct DNG reader rejects oversized zero-padded tag");
        let imported = import_raw("oversized.dng", &dng).expect("import DNG");
        let gui_settings = imported.document.metadata.xmp.as_deref().and_then(|xmp| dng_stored_settings_from_xmp(xmp.as_bytes()));
        assert!(gui_settings.is_none(), "GUI metadata path also rejects oversized zero-padded tag");
    }
}
