//! View › Proof Setup simulations beyond a plain profile proof, and View › 32-bit Preview
//! Options. Both become the canvas display LUT (`ColorState::display_lut`).
//!
//! * Working Cyan/Magenta/Yellow/Black Plate: the composite is separated into the working CMYK
//!   (proof profile, its intent and BPC) and the plate's ink amount is shown as a neutral gray,
//!   white for no ink to black for full ink, linear in the ink (sRGB-encoded `1 - ink`, then sent
//!   through the monitor profile like the rest of the canvas). The gray does not depend on the
//!   profile's black curve; the ink amount still does. Working CMY Plate prints cyan, magenta
//!   and yellow with the black plate left out. A CMYK document in the proof's own profile shows the inks it
//!   has instead ([`InkProof`]).
//! * Legacy Macintosh RGB: the document's RGB numbers shown on an old Macintosh display (numbers
//!   preserved, gamma 1.8 and the primaries of Apple RGB, see [`legacy_mac_display`]; 16 and 32-bit documents and
//!   monitors other than sRGB keep sRGB's primaries).
//! * Color Blindness (protanopia / deuteranopia): Viénot, Brettel & Mollon (1999), "Digital
//!   video colourmaps for checking the legibility of displays by dichromats", Color Research &
//!   Application 24(4): linear RGB → LMS, the missing cone response replaced by its projection
//!   onto the dichromat's plane, back to RGB (gamut first reduced as in the paper).
//! * 32-bit Preview Options: exposure (stops) and gamma applied in linear light before the
//!   display transform, for 32-bit documents. Highlight Compression maps the canvas range to the
//!   display unchanged: the canvas texture is clamped to 0–1, so there is nothing above white
//!   to compress.

use crate::color_cmds::ColorExt;
use craft_cms::{Builtin, Curve, Intent, Lut3d, Profile, Transform, math};
use photocraft_color::SampleType;
use photocraft_color::convert::{linear_to_srgb, srgb_to_lab, srgb_to_linear};
use photocraft_doc::Document;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::color_cmds::ColorState;
use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

/// What a proof simulates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(rename_all = "camelCase")]
pub enum ProofKind {
    /// The proof profile (Working CMYK, Custom…).
    #[default]
    Profile,
    /// One plate of the proof profile (0 cyan, 1 magenta, 2 yellow, 3 black).
    Plate(u8),
    /// Cyan, magenta and yellow plates (no black).
    CmyPlate,
    LegacyMacintoshRgb,
    Protanopia,
    Deuteranopia,
}

impl ProofKind {
    pub fn id(self) -> &'static str {
        match self {
            ProofKind::Profile => "profile",
            ProofKind::Plate(0) => "workingCyanPlate",
            ProofKind::Plate(1) => "workingMagentaPlate",
            ProofKind::Plate(2) => "workingYellowPlate",
            ProofKind::Plate(_) => "workingBlackPlate",
            ProofKind::CmyPlate => "workingCmyPlate",
            ProofKind::LegacyMacintoshRgb => "legacyMacintoshRgb",
            ProofKind::Protanopia => "colorBlindnessProtanopia",
            ProofKind::Deuteranopia => "colorBlindnessDeuteranopia",
        }
    }
    pub fn from_id(s: &str) -> Option<ProofKind> {
        Some(match s {
            "profile" => ProofKind::Profile,
            "workingCyanPlate" => ProofKind::Plate(0),
            "workingMagentaPlate" => ProofKind::Plate(1),
            "workingYellowPlate" => ProofKind::Plate(2),
            "workingBlackPlate" => ProofKind::Plate(3),
            "workingCmyPlate" => ProofKind::CmyPlate,
            "legacyMacintoshRgb" => ProofKind::LegacyMacintoshRgb,
            "colorBlindnessProtanopia" => ProofKind::Protanopia,
            "colorBlindnessDeuteranopia" => ProofKind::Deuteranopia,
            _ => return None,
        })
    }
}

/// View › 32-bit Preview Options.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HdrPreview {
    /// "exposureGamma" | "highlightCompression".
    pub highlight_compression: bool,
    /// Stops, −20…20.
    pub exposure: f32,
    /// 0.1…9.99.
    pub gamma: f32,
}

impl Default for HdrPreview {
    fn default() -> Self {
        Self { highlight_compression: false, exposure: 0.0, gamma: 1.0 }
    }
}

impl HdrPreview {
    /// Whether the preview passes values through unchanged.
    pub fn is_identity(&self) -> bool {
        self.highlight_compression || (self.exposure == 0.0 && self.gamma == 1.0)
    }
    /// One encoded channel value through the 32-bit preview's exposure and gamma.
    fn apply(&self, v: f32) -> f32 {
        if self.is_identity() {
            return v;
        }
        let lin = srgb_to_linear(v) * 2f32.powf(self.exposure);
        srgb_encode(lin.max(0.0).powf(1.0 / self.gamma).min(1.0))
    }
}

/// Is a 32-bit preview adjustment active for `doc` (a 32-bit document with non-default options)?
pub fn hdr_active(c: &ColorState, doc: &Document) -> bool {
    doc.depth == SampleType::F32 && c.hdr.get(&doc.id).is_some_and(|h| !h.is_identity())
}

/// Changes whenever the display LUT of `doc` changes because of this module (for UI caches).
pub fn signature(c: &ColorState, doc: &Document) -> String {
    let pv = c.proof(doc.id);
    let h = if hdr_active(c, doc) { c.hdr.get(&doc.id).copied() } else { None };
    format!("{:?} {:?}", pv.setup.kind, h)
}

/// sRGB-encodes linear light after clamping it to 0..=1.
fn srgb_encode(v: f32) -> f32 {
    linear_to_srgb(v.clamp(0.0, 1.0))
}

/// Viénot et al. (1999): linear RGB → LMS.
const RGB_LMS: [[f32; 3]; 3] = [[17.8824, 43.5161, 4.11935], [3.45565, 27.1554, 3.86714], [0.0299566, 0.184309, 1.46709]];
/// LMS → linear RGB (the paper's values, kept verbatim).
#[allow(clippy::excessive_precision)]
const LMS_RGB: [[f32; 3]; 3] =
    [[0.080_944_45, -0.130_504_41, 0.116_721_07], [-0.010_248_533, 0.054_019_327, -0.113_614_71], [-0.000_365_297, -0.004_121_614_7, 0.693_511_4]];

fn mul(m: &[[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2])
}

/// Simulate a dichromat's view of a linear-RGB colour.
pub fn dichromat(rgb_lin: [f32; 3], protan: bool) -> [f32; 3] {
    // Gamut reduction so the simulated colours stay displayable.
    let v = rgb_lin.map(|c| 0.992_052 * c + 0.003_974);
    let [l, m, s] = mul(&RGB_LMS, v);
    let lms = if protan { [2.02344 * m - 2.52581 * s, m, s] } else { [l, 0.494_207 * l + 1.24827 * s, s] };
    mul(&LMS_RGB, lms).map(|c| c.clamp(0.0, 1.0))
}

/// Brettel, Viénot & Mollon (1997) linear-sRGB projection matrices for protanopia: two half-planes
/// hinged at the white point (yellow ~575 nm and sky blue ~475 nm), so neutrals and yellows stay
/// on-plane while saturated sRGB blues shift onto the dichromat's blue axis.
const BRETTEL_PROTAN: ([[f32; 3]; 3], [[f32; 3]; 3], [f32; 3]) = (
    [[0.14510, 1.20165, -0.34675], [0.10447, 0.85316, 0.04237], [0.00429, -0.00603, 1.00174]],
    [[0.14115, 1.16782, -0.30897], [0.10495, 0.85730, 0.03776], [0.00431, -0.00586, 1.00155]],
    [0.00048, 0.00416, -0.00464],
);

/// ΔE76 limit at [`craft_cms::gamut::DEFAULT_THRESHOLD`] above which a colour counts as outside
/// a dichromat's gamut (#30840).
const DICHROMAT_GAMUT_DELTA_E: f32 = 12.0;

fn brettel_protan(rgb_lin: [f32; 3]) -> [f32; 3] {
    let (a, b, sep) = &BRETTEL_PROTAN;
    let dot = rgb_lin[0] * sep[0] + rgb_lin[1] * sep[1] + rgb_lin[2] * sep[2];
    let m = if dot >= 0.0 { a } else { b };
    mul(m, rgb_lin).map(|c| c.clamp(0.0, 1.0))
}

/// Out-of-gamut test for [`ProofKind::Protanopia`]: flags colours whose protanopia simulation
/// (Brettel et al. 1997) moves away from the original colour in CIE L*a*b* (ΔE76) by more than the
/// gamut limit, independent of any CMYK proof profile (#30840).
///
/// [`ProofKind::Deuteranopia`] is not measured in #30840 and keeps the existing profile-based
/// gamut check until measured.
pub struct DichromatGamut {
    to_srgb: Option<Transform>,
    limit: f32,
}

impl DichromatGamut {
    /// Builds a dichromat gamut check for [`ProofKind::Protanopia`], else `Ok(None)`.
    pub fn for_kind(source: &Profile, kind: ProofKind, threshold: f32) -> Result<Option<Self>> {
        if kind != ProofKind::Protanopia {
            return Ok(None);
        }
        let srgb = Builtin::Srgb.profile();
        let to_srgb = if source.content_hash() == srgb.content_hash() {
            None
        } else {
            Some(Transform::new(source, srgb, Intent::RelativeColorimetric, true).map_err(|e| EngineError::Other(format!("colour management: {e}")))?)
        };
        let limit = threshold.max(0.0) * (DICHROMAT_GAMUT_DELTA_E / craft_cms::gamut::DEFAULT_THRESHOLD);
        Ok(Some(Self { to_srgb, limit }))
    }

    /// `true` when `rgb` (in the source profile) is outside the dichromat's gamut.
    pub fn out_of_gamut(&self, rgb: &[f32; 3]) -> bool {
        let clamped = rgb.map(|c| c.clamp(0.0, 1.0));
        let srgb = match &self.to_srgb {
            Some(t) => eval3(t, &clamped).map(|c| c.clamp(0.0, 1.0)),
            None => clamped,
        };
        let sim = brettel_protan(srgb.map(srgb_to_linear)).map(srgb_encode);
        let a = srgb_to_lab(srgb);
        let b = srgb_to_lab(sim);
        let de = (a[0] - b[0]).hypot(a[1] - b[1]).hypot(a[2] - b[2]);
        de > self.limit
    }

    /// Out-of-gamut mask for RGBA pixels: `255` where alpha > 0 and RGB is out of gamut, `0`
    /// elsewhere. Returns the number of flagged pixels among the first `min(px.len(), mask.len())`
    /// pixels. On native targets, processing at least 16,384 pixels uses the Rayon pool.
    pub fn mask_rgba(&self, px: &[[f32; 4]], mask: &mut [u8]) -> usize {
        let run = |px: &[[f32; 4]], mask: &mut [u8]| {
            let mut count = 0;
            for (p, m) in px.iter().zip(mask.iter_mut()) {
                let hit = p[3] > 0.0 && self.out_of_gamut(&[p[0], p[1], p[2]]);
                *m = if hit { 255 } else { 0 };
                count += usize::from(hit);
            }
            count
        };
        #[cfg(not(target_arch = "wasm32"))]
        if px.len().min(mask.len()) >= 16 * 1024 {
            use rayon::prelude::*;

            const CHUNK_PIXELS: usize = 4 * 1024;
            return px.par_chunks(CHUNK_PIXELS).zip(mask.par_chunks_mut(CHUNK_PIXELS)).map(|(px, mask)| run(px, mask)).sum();
        }
        run(px, mask)
    }
}

/// The display Legacy Macintosh RGB simulates: the published primaries of Apple RGB (those of the Trinitron tube of
/// the 13" Macintosh monitor), white D65, gamma 1.8 (#32405).
fn legacy_mac_display() -> std::result::Result<Profile, craft_cms::CmsError> {
    let white = math::xy_to_xyz(math::D65_XY);
    let primaries = math::rgb_to_xyz_matrix([0.625, 0.340], [0.280, 0.595], [0.155, 0.070], white);
    let primaries = primaries.ok_or_else(|| craft_cms::CmsError::InvalidArgument("the primaries are not independent".into()))?;
    Profile::from_source_matrix(white, primaries, [const { Curve::Gamma(1.8) }; 3])
}

/// The display LUT when a simulation or 32-bit preview applies (None = plain profile proof).
pub fn display_lut(c: &ColorState, doc: &Document, size: usize) -> Result<Option<Lut3d>> {
    display_lut_with(c, doc, size, true, c.main_display)
}

/// [`display_lut`], leaving the 32-bit preview out when `include_hdr` is false (the GPU canvas
/// applies it in its shader).
pub fn display_lut_with(c: &ColorState, doc: &Document, size: usize, include_hdr: bool, display: Option<u32>) -> Result<Option<Lut3d>> {
    let pv = c.proof(doc.id);
    let kind = if pv.enabled { pv.setup.kind } else { ProofKind::Profile };
    let hdr = if include_hdr { c.hdr_preview(doc) } else { None };
    if kind == ProofKind::Profile && hdr.is_none() {
        return Ok(None);
    }
    let err = |e: craft_cms::CmsError| EngineError::Other(format!("colour management: {e}"));
    let shown = c.canvas_display_for(doc, display)?;
    let (src, monitor_is_srgb) = (shown.source.clone(), shown.monitor_is_srgb);
    let mon = c.monitor_for(display);
    let srgb = Builtin::Srgb.profile();
    let setup = &pv.setup;
    // composite → display for the plain case (with the profile proof when on).
    let base: Box<dyn Fn([f32; 3]) -> [f32; 3]> = match kind {
        ProofKind::Profile => {
            let t = if pv.enabled {
                Transform::proof(&src, &setup.profile, &mon, setup.intent, setup.bpc, setup.simulate_paper)
            } else {
                Transform::new(&src, &mon, crate::display_color::DISPLAY_INTENT, crate::display_color::DISPLAY_BPC)
            }
            .map_err(err)?;
            Box::new(move |v| eval3(&t, &v))
        }
        ProofKind::Plate(_) | ProofKind::CmyPlate => {
            if setup.profile.channels() != 4 {
                return Err(EngineError::Other("plate previews need a CMYK proof profile".into()));
            }
            let sep = Transform::new(&src, &setup.profile, setup.intent, setup.bpc).map_err(err)?;
            let print = Transform::new(&setup.profile, &mon, Intent::RelativeColorimetric, true).map_err(err)?;
            let gray_to_mon = Transform::new(srgb, &mon, Intent::RelativeColorimetric, true).map_err(err)?;
            Box::new(move |v| {
                let mut ink = [0.0f32; 16];
                // RGB into a separation: never refused; were it, the plate shows no ink.
                let _ = sep.eval(&v, &mut ink);
                match kind {
                    ProofKind::Plate(p) => {
                        let g = (1.0 - ink[usize::from(p.min(3))]).clamp(0.0, 1.0);
                        eval3(&gray_to_mon, &[g, g, g])
                    }
                    _ => eval3(&print, &[ink[0], ink[1], ink[2], 0.0]),
                }
            })
        }
        ProofKind::LegacyMacintoshRgb => {
            // Numbers preserved: the document's own profile has no say. The primaries were measured for 8-bit documents on
            // an sRGB monitor (#32405). Elsewhere the numbers keep sRGB's, with a 1.8 gamma instead of its curve.
            if doc.depth == SampleType::U8 && monitor_is_srgb {
                let t = Transform::new(&legacy_mac_display().map_err(err)?, &mon, Intent::RelativeColorimetric, true).map_err(err)?;
                Box::new(move |v| eval3(&t, &v))
            } else {
                let t = Transform::new(srgb, &mon, Intent::RelativeColorimetric, true).map_err(err)?;
                Box::new(move |v| eval3(&t, &v.map(|x| srgb_encode(x.max(0.0).powf(1.8)))))
            }
        }
        ProofKind::Protanopia | ProofKind::Deuteranopia => {
            let to_srgb = Transform::new(&src, srgb, Intent::RelativeColorimetric, true).map_err(err)?;
            let to_mon = Transform::new(srgb, &mon, Intent::RelativeColorimetric, true).map_err(err)?;
            let protan = kind == ProofKind::Protanopia;
            Box::new(move |v| {
                let s = eval3(&to_srgb, &v);
                let sim = dichromat(s.map(srgb_to_linear), protan).map(srgb_encode);
                eval3(&to_mon, &sim)
            })
        }
    };
    let lut = Lut3d::from_fn(size.max(2), |mut v| {
        if let Some(h) = hdr {
            v = v.map(|x| h.apply(x));
        }
        base(v)
    });
    lut.map(Some).map_err(err)
}

fn eval3(t: &Transform, v: &[f32]) -> [f32; 3] {
    let mut out = [0.0f32; 16];
    // Callers pass RGB to transforms built from RGB; a refusal leaves black.
    let _ = t.eval(v, &mut out);
    if t.outputs() == 1 { [out[0]; 3] } else { [out[0], out[1], out[2]] }
}

/// The plate preview of a CMYK document, made from the inks it has (#32401). Its canvas picture is RGB already, so a table
/// over that would separate the colours again.
#[derive(Clone)]
pub struct InkProof {
    /// The plate shown; `None`: cyan, magenta and yellow together.
    plate: Option<u8>,
    /// A plate's gray, or the inks, as monitor values.
    to_monitor: std::sync::Arc<Transform>,
    desaturate: f32,
    /// Changes with what the preview shows of the same inks.
    pub key: u64,
}

/// The values of a pixel that [`InkProof`] reads: cyan, magenta, yellow, black and alpha.
const INK_PIXEL: usize = 5;

/// The plate preview `doc` shows on `display` from its own inks. `None` without one, for a document in another profile than
/// the preview's, which wasn't measured, for layers that only blend in RGB, and while the 32-bit preview changes the picture,
/// which has no meaning for inks: [`display_lut_with`] separates the picture. The canvas takes the 32-bit preview from
/// `current`, the active document, also for the opened image it compares that with.
pub fn ink_proof(c: &ColorState, doc: &Document, current: &Document, display: Option<u32>) -> Option<InkProof> {
    let setup = &c.proof_ref(doc.id).filter(|proof| proof.enabled)?.setup;
    let plate = match setup.kind {
        ProofKind::Plate(p) => Some(p.min(3)),
        ProofKind::CmyPlate => None,
        _ => return None,
    };
    if doc.mode != photocraft_doc::ColorMode::Cmyk || hdr_active(c, current) || !in_profile(doc, &setup.profile) || !blends_inks(doc) {
        return None;
    }
    let source = if plate.is_some() { Builtin::Srgb.profile() } else { &setup.profile };
    let options = craft_cms::TransformOptions { precise_float: false, ..Default::default() };
    let to_monitor = craft_cms::cached(source, &c.monitor_for(display), options).ok()?;
    Some(InkProof { plate, to_monitor, desaturate: c.settings.monitor_desaturation(), key: c.display_signature_for(doc, display) })
}

/// Whether the canvas shows the inks of `doc` in the CMYK `profile`.
fn in_profile(doc: &Document, profile: &Profile) -> bool {
    crate::color_cmds::document_profile(doc).content_hash() == profile.content_hash()
}

/// Whether the layers of the CMYK document `doc` blend as inks, so its composite has the inks they hold.
fn blends_inks(doc: &Document) -> bool {
    use photocraft_compose::{cmyk, native};
    native::flatten_cmyk(doc, photocraft_geom::Rect::EMPTY, doc.pixel_format(), false).is_some() || cmyk::renders_inks(doc)
}

impl InkProof {
    /// Area `area` of `doc` as straight-alpha monitor pixels, one per `factor` document pixels: their average, or the first
    /// one when `sampled`. Composited in bands, so no full-size ink composite is held.
    pub fn picture(&self, doc: &Document, area: photocraft_geom::Rect, factor: u32, sampled: bool) -> photocraft_raster::Rgba8Image {
        let factor = factor.max(1);
        let (width, height) = (area.width().div_ceil(factor), area.height().div_ceil(factor));
        let mut image = photocraft_raster::Rgba8Image::new(width, height);
        if area.is_empty() {
            return image;
        }
        let format = photocraft_color::PixelFormat { alpha: true, ..doc.pixel_format() };
        let cells = (photocraft_compose::band_rows_for(area.width(), 0) as usize).div_ceil(factor as usize);
        let rows = cells as i64 * i64::from(factor);
        let mut inks = Vec::new();
        for (band, texels) in image.pixels.chunks_mut(cells * width as usize * 4).enumerate() {
            let y0 = i64::from(area.y0) + band as i64 * rows;
            let band = photocraft_geom::Rect::new(area.x0, y0 as i32, area.x1, (y0 + rows).min(i64::from(area.y1)) as i32);
            photocraft_compose::composite_to_surface(doc, band, format, None).read_region_into(band, &mut inks);
            if factor > 1 {
                inks = reduce_inks(&inks, area.width() as usize, factor as usize, sampled);
            }
            self.show(&inks, texels);
        }
        image
    }

    /// Writes the monitor pixels of `inks` ([`INK_PIXEL`] values each) into `texels`.
    fn show(&self, inks: &[f32], texels: &mut [u8]) {
        let mut shown = vec![0.0f32; texels.len()];
        let done = match self.plate {
            Some(plate) => {
                for (ink, px) in inks.as_chunks::<INK_PIXEL>().0.iter().zip(shown.as_chunks_mut::<4>().0) {
                    px[..3].fill((1.0 - ink[usize::from(plate)]).clamp(0.0, 1.0));
                    px[3] = ink[4];
                }
                self.to_monitor.apply(&mut shown, 4)
            }
            None => {
                let mut colours = inks.to_vec();
                colours.iter_mut().skip(3).step_by(INK_PIXEL).for_each(|black| *black = 0.0);
                self.to_monitor.convert_f32(&colours, INK_PIXEL, &mut shown, 4, true)
            }
        };
        // Inks into a CMYK transform and gray into an RGB one: never refused.
        debug_assert!(done.is_ok(), "{done:?}");
        for (texel, value) in texels.iter_mut().zip(shown) {
            *texel = (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        }
        crate::display_color::desaturate_rgba8(texels, self.desaturate);
    }
}

/// `inks`, rows of `width` pixels, reduced to one pixel per `factor`: the average weighted by alpha, or the first one when
/// `sampled`.
fn reduce_inks(inks: &[f32], width: usize, factor: usize, sampled: bool) -> Vec<f32> {
    let row = width * INK_PIXEL;
    let mut out = Vec::with_capacity(inks.len().div_ceil(factor * factor));
    for rows in inks.chunks(row * factor) {
        for x in (0..width).step_by(factor) {
            if sampled {
                out.extend_from_slice(&rows[x * INK_PIXEL..][..INK_PIXEL]);
                continue;
            }
            let (mut sum, mut count) = ([0.0f32; INK_PIXEL], 0);
            for line in rows.chunks_exact(row) {
                for px in line[x * INK_PIXEL..].as_chunks::<INK_PIXEL>().0.iter().take(factor) {
                    for (s, ink) in sum.iter_mut().zip(&px[..4]) {
                        *s += ink * px[4];
                    }
                    sum[4] += px[4];
                    count += 1;
                }
            }
            let alpha = sum[4].max(f32::MIN_POSITIVE);
            out.extend(sum[..4].iter().map(|s| s / alpha));
            out.push(sum[4] / count.max(1) as f32);
        }
    }
    out
}

// ------------------------------------------------------------------ commands

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

fn is_32(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    if d.doc.depth == SampleType::F32 { Ok(()) } else { Err("32-bit Preview Options apply to 32-bit documents".into()) }
}

/// Select a simulated proof (`kind`) and turn Proof Colors on. Plates use the working CMYK.
pub fn set_kind(s: &mut Session, kind: ProofKind) -> Result<Value> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let (id, doc) = (st.doc.id, st.doc.clone());
    let plates = matches!(kind, ProofKind::Plate(_) | ProofKind::CmyPlate);
    let cmyk = photocraft_color::ColorMode::Cmyk;
    let working = if !plates {
        None
    } else if s.authorize.is_some() && s.color().working_reads_file(None, cmyk) {
        // Automation can't read a working space stored as a profile file (as in `session_proof`): the built-in profile
        // stands in, and the result names it.
        Some(crate::color_cmds::ProofSetup::default().profile)
    } else {
        Some(s.color().resolve("working-cmyk", Some(&doc), Some(cmyk))?)
    };
    let pv = match working {
        Some(w) => {
            let pv = s.color_mut().proof_mut_replacing(id);
            pv.setup.profile = w;
            pv.setup.name = "working-cmyk".into();
            pv
        }
        None => {
            crate::color_cmds::settle_proof(s, id);
            s.color_mut().proof_mut(id)
        }
    };
    pv.setup.kind = kind;
    pv.enabled = true;
    Ok(json!({"proof": kind.id(), "profile": pv.setup.profile.description, "proofColors": true}))
}

fn run_kind(s: &mut Session, id: &str) -> Result<Value> {
    let kind = id.strip_prefix("view.proofSetup.").and_then(ProofKind::from_id).ok_or_else(|| EngineError::UnknownCommand(id.into()))?;
    set_kind(s, kind)
}

/// View › 32-bit Preview Options for the active document.
fn preview_32(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "view.thirtyTwoBitPreviewOptions";
    let id = s.active().ok_or(EngineError::NoDocument)?.doc.id;
    let mut h = s.color().hdr.get(&id).copied().unwrap_or_default();
    if let Some(m) = p.get("method").and_then(Value::as_str) {
        h.highlight_compression = match m {
            "exposureGamma" | "exposureAndGamma" => false,
            "highlightCompression" => true,
            o => return Err(EngineError::BadParams { cmd: CMD.into(), msg: format!("method `{o}` (exposureGamma|highlightCompression)") }),
        };
    }
    if let Some(e) = p.get("exposure").and_then(Value::as_f64) {
        h.exposure = (e as f32).clamp(-20.0, 20.0);
    }
    if let Some(g) = p.get("gamma").and_then(Value::as_f64) {
        h.gamma = (g as f32).clamp(0.1, 9.99);
    }
    s.color_mut().hdr.insert(id, h);
    Ok(json!({"method": if h.highlight_compression { "highlightCompression" } else { "exposureGamma" }, "exposure": h.exposure, "gamma": h.gamma}))
}

macro_rules! kind_spec {
    ($id:literal, $label:literal) => {
        CommandSpec {
            id: $id,
            label: $label,
            menu: &["View", "Proof Setup"],
            shortcut: None,
            params: "{} (sets the proof and turns Proof Colors on)",
            enabled: has_doc,
            run: |s, _| run_kind(s, $id),
            journal: false,
        }
    };
}

/// The View › Proof Setup commands.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        kind_spec!("view.proofSetup.workingCyanPlate", "Working Cyan Plate"),
        kind_spec!("view.proofSetup.workingMagentaPlate", "Working Magenta Plate"),
        kind_spec!("view.proofSetup.workingYellowPlate", "Working Yellow Plate"),
        kind_spec!("view.proofSetup.workingBlackPlate", "Working Black Plate"),
        kind_spec!("view.proofSetup.workingCmyPlate", "Working CMY Plates"),
        kind_spec!("view.proofSetup.legacyMacintoshRgb", "Legacy Macintosh RGB (Gamma 1.8)"),
        kind_spec!("view.proofSetup.colorBlindnessProtanopia", "Color Blindness - Protanopia-type"),
        kind_spec!("view.proofSetup.colorBlindnessDeuteranopia", "Color Blindness - Deuteranopia-type"),
        CommandSpec {
            id: "view.thirtyTwoBitPreviewOptions",
            label: "32-bit Preview Options…",
            menu: &["View"],
            shortcut: None,
            params: r##"{"method":"exposureGamma|highlightCompression"="exposureGamma","exposure":-20..20=0,"gamma":0.1..9.99=1}"##,
            enabled: is_32,
            run: preview_32,
            journal: true,
        },
    ]
}

#[cfg(test)]
#[path = "proof_color_blindness_gamut_tests.rs"]
mod color_blindness_gamut_tests;
#[cfg(test)]
#[path = "proof_sim_recording_tests.rs"]
mod recording_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color_cmds::ColorExt;

    /// The shared sRGB functions match the removed copies bit for bit.
    #[test]
    fn srgb_transfer_output_is_unchanged() {
        let decode = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        let encode = |v: f32| {
            let v = v.clamp(0.0, 1.0);
            if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
        };
        for i in -2000..=6000 {
            let v = i as f32 / 4000.0;
            assert_eq!(srgb_to_linear(v).to_bits(), decode(v).to_bits(), "decode {v}");
            assert_eq!(srgb_encode(v).to_bits(), encode(v).to_bits(), "encode {v}");
        }
    }

    fn session(mode: &str, depth: u32) -> Session {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth})).unwrap();
        s
    }

    fn sample(lut: &Lut3d, idx: [usize; 3]) -> [f32; 3] {
        let n = lut.size();
        let v = lut.data()[idx[0] + idx[1] * n + idx[2] * n * n];
        [v[0], v[1], v[2]]
    }

    #[test]
    fn dichromat_keeps_neutrals_and_merges_red_green() {
        for protan in [true, false] {
            let w = dichromat([1.0, 1.0, 1.0], protan);
            assert!(w.iter().all(|c| (c - 1.0).abs() < 0.02), "{w:?}");
            let g = dichromat([0.2, 0.2, 0.2], protan);
            assert!(g.iter().all(|c| (c - 0.2).abs() < 0.02), "{g:?}");
            // Red and green become (nearly) indistinguishable in hue: both yellowish/brown.
            let r = dichromat([1.0, 0.0, 0.0], protan);
            let gr = dichromat([0.0, 1.0, 0.0], protan);
            assert!((r[0] - r[1]).abs() < 0.15 && (gr[0] - gr[1]).abs() < 0.15, "{r:?} {gr:?}");
            // Blue stays blue.
            let b = dichromat([0.0, 0.0, 1.0], protan);
            assert!(b[2] > 0.8);
        }
        // Protanopes see red much darker than deuteranopes do.
        assert!(dichromat([1.0, 0.0, 0.0], true)[0] < dichromat([1.0, 0.0, 0.0], false)[0]);
    }

    #[test]
    fn plates_and_simulations_build_luts() {
        let ids = [
            "view.proofSetup.workingCyanPlate",
            "view.proofSetup.legacyMacintoshRgb",
            "view.proofSetup.workingBlackPlate",
            "view.proofSetup.colorBlindnessProtanopia",
            "view.proofSetup.workingCmyPlate",
            "view.proofSetup.colorBlindnessDeuteranopia",
        ];
        // Without a 32-bit preview option the LUTs don't depend on the depth; each id runs at least once, all of them at 32 bit.
        for (depth, ids) in [(8, &ids[..3]), (16, &ids[3..]), (32, &ids[..])] {
            let mut s = session("rgb", depth);
            for id in ids {
                let r = s.execute(id, json!({})).unwrap();
                assert_eq!(r["proofColors"], true);
                let d = s.active().unwrap().doc.clone();
                let pv = s.color().proof(d.id);
                assert_eq!(pv.setup.kind.id(), id.trim_start_matches("view.proofSetup."));
                let lut = s.color().display_lut(&d, 5).unwrap();
                assert_eq!(lut.data().len(), 125);
                let bytes = s.color().canvas_lut(&d, 5).unwrap().unwrap();
                assert_eq!(bytes.len(), 125 * 4);
            }
        }
    }

    #[test]
    fn plate_previews_are_gray_and_track_ink() {
        let mut s = session("rgb", 8);
        s.execute("view.proofSetup.workingCyanPlate", json!({})).unwrap();
        let d = s.active().unwrap().doc.clone();
        let lut = s.color().display_lut(&d, 5).unwrap();
        // Pure cyan: heavy cyan plate → dark gray; white: no ink → white; red: little cyan.
        let cyan = sample(&lut, [0, 4, 4]);
        let white = sample(&lut, [4, 4, 4]);
        let red = sample(&lut, [4, 0, 0]);
        for c in [cyan, white, red] {
            assert!((c[0] - c[1]).abs() < 0.03 && (c[1] - c[2]).abs() < 0.03, "plates are gray: {c:?}");
        }
        assert!(white[0] > 0.9, "{white:?}");
        assert!(cyan[0] < red[0] && cyan[0] < 0.6, "cyan {cyan:?} red {red:?}");
        // Back to the plain working CMYK proof via Proof Setup.
        s.execute("view.proofSetup", json!({"profile": "working-cmyk"})).unwrap();
        assert_eq!(s.color().proof(d.id).setup.kind, ProofKind::Profile);
    }

    /// A plate shows `1 - ink` as a neutral sRGB gray, whatever the profile's black curve is.
    #[test]
    fn plate_gray_is_linear_in_ink_and_neutral() {
        let mut s = session("rgb", 8);
        s.execute("view.proofSetup.workingMagentaPlate", json!({})).unwrap();
        let d = s.active().unwrap().doc.clone();
        let n = 9;
        let lut = s.color().display_lut(&d, n).unwrap();
        // Blue (0,0,255) is full magenta ink: black, not the old dark gray (34/255).
        let blue = sample(&lut, [0, 0, n - 1]);
        assert!(blue.iter().all(|c| *c < 0.02), "blue {blue:?}");
        let white = sample(&lut, [n - 1, n - 1, n - 1]);
        assert!(white.iter().all(|c| *c > 0.99), "white {white:?}");
        // Every patch: R = G = B and the gray is the sRGB-encoded 1 - magenta ink.
        let pv = s.color().proof(d.id);
        let src = s.color().canvas_display_for(&d, None).unwrap().source.clone();
        let sep = Transform::new(&src, &pv.setup.profile, pv.setup.intent, pv.setup.bpc).unwrap();
        let mut mid = 0;
        for (r, g, b) in [(0, 0, n - 1), (n - 1, 0, n - 1), (n - 1, 0, 0), (4, 4, 4), (n - 1, 4, 4), (2, 6, 3), (6, 2, 7)] {
            let v = [r, g, b].map(|i| i as f32 / (n - 1) as f32);
            let mut ink = [0.0f32; 16];
            sep.eval(&v, &mut ink).unwrap();
            let got = sample(&lut, [r, g, b]);
            let want = 1.0 - ink[1];
            assert!((got[0] - got[1]).abs() < 0.005 && (got[1] - got[2]).abs() < 0.005, "neutral {got:?}");
            assert!((got[0] - want).abs() < 0.01, "patch {v:?}: ink {} shows {got:?}, want {want}", ink[1]);
            if (0.4..0.6).contains(&ink[1]) {
                mid += 1;
            }
        }
        assert!(mid > 0, "no patch near 50 % ink");
    }

    #[test]
    fn legacy_mac_is_darker_in_midtones() {
        let mut s = session("rgb", 8);
        s.execute("view.proofSetup.legacyMacintoshRgb", json!({})).unwrap();
        let d = s.active().unwrap().doc.clone();
        let lut = s.color().display_lut(&d, 5).unwrap();
        let mid = sample(&lut, [2, 2, 2]);
        let white = sample(&lut, [4, 4, 4]);
        // 0.5^1.8 = 0.287 linear vs 0.214 for sRGB 0.5: the gamma-1.8 display is brighter.
        assert!(mid[0] > 0.52 && mid[0] < 0.62, "{mid:?}");
        assert!(white[0] > 0.99);
    }

    /// #32405: a legacy Macintosh display has its own primaries. The sRGB colours it showed for these numbers were
    /// measured in the reference application, on an sRGB monitor. The document's profile has no influence.
    #[test]
    fn legacy_mac_shows_the_numbers_with_its_own_primaries() {
        let mut s = session("rgb", 8);
        s.execute("view.proofSetup.legacyMacintoshRgb", json!({})).unwrap();
        for profile in ["srgb", "prophoto-compat"] {
            s.execute("edit.assignProfile", json!({"profile": profile})).unwrap();
            let d = s.active().unwrap().doc.clone();
            // What the screen gets: colours outside the monitor's gamut are cut off.
            let lut = s.color().canvas_lut(&d, 5).unwrap().unwrap();
            let shows = |[r, g, b]: [usize; 3]| {
                let at = 4 * (r + 5 * g + 25 * b);
                [lut[at], lut[at + 1], lut[at + 2]]
            };
            for (numbers, shown) in [([4, 0, 0], [255, 43, 6]), ([0, 4, 0], [0, 250, 48]), ([0, 0, 4], [25, 34, 251]), ([0, 4, 4], [0, 252, 255])] {
                let got = shows(numbers);
                assert!(got.into_iter().zip(shown).all(|(a, b)| a.abs_diff(b) < 3), "{profile} {numbers:?}: {got:?}, measured {shown:?}");
            }
            for i in 0..5 {
                let [r, g, b] = shows([i, i, i]);
                assert!(r.abs_diff(g) < 2 && g.abs_diff(b) < 2, "{profile}: greys stay neutral, {:?}", [r, g, b]);
            }
        }
    }

    /// The canvas keeps its LUT until the signature changes: a depth conversion that changes the picture must change it.
    #[test]
    fn legacy_mac_is_drawn_anew_after_a_depth_conversion() {
        let mut s = session("rgb", 8);
        s.execute("view.proofSetup.legacyMacintoshRgb", json!({})).unwrap();
        let now = |s: &Session| {
            let d = s.active().unwrap().doc.clone();
            (s.color().display_signature(&d), s.color().canvas_lut(&d, 5).unwrap())
        };
        let before = now(&s);
        s.execute("image.mode.bits16", json!({})).unwrap();
        let after = now(&s);
        assert!(before.1 != after.1, "the picture changes");
        assert_ne!(before.0, after.0, "so the canvas builds it again");
    }

    /// #32405: 16 and 32-bit documents and other monitors weren't measured. They keep the gamma alone, so pure red stays pure.
    #[test]
    fn legacy_mac_keeps_the_gamma_alone_where_it_was_not_measured() {
        for (depth, monitor) in [(8, "display-p3"), (16, "srgb"), (32, "srgb")] {
            let mut s = session("rgb", depth);
            s.execute("edit.colorSettings", json!({"monitorProfile": monitor})).unwrap();
            s.execute("view.proofSetup.legacyMacintoshRgb", json!({})).unwrap();
            let d = s.active().unwrap().doc.clone();
            let mon = s.color().monitor_for(None);
            let red = sample(&s.color().display_lut(&d, 5).unwrap(), [4, 0, 0]);
            let want = eval3(&Transform::new(Builtin::Srgb.profile(), &mon, Intent::RelativeColorimetric, true).unwrap(), &[1.0, 0.0, 0.0]);
            assert!(red.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.01), "{depth} bit, {monitor}: {red:?}, {want:?}");
        }
    }

    #[test]
    fn thirty_two_bit_preview_options() {
        let mut s = session("rgb", 8);
        assert!(s.execute("view.thirtyTwoBitPreviewOptions", json!({"exposure": 1})).is_err(), "8-bit: disabled");
        let mut s = session("rgb", 32);
        let d = s.active().unwrap().doc.clone();
        assert!(s.color().canvas_lut(&d, 5).unwrap().is_none());
        let r = s.execute("view.thirtyTwoBitPreviewOptions", json!({"exposure": 1.0, "gamma": 1.0})).unwrap();
        assert_eq!(r["exposure"], 1.0);
        assert!(hdr_active(s.color(), &d));
        let lut = s.color().display_lut(&d, 5).unwrap();
        // +1 stop doubles linear light: sRGB 0.25 (0.0508 linear) → 0.1016 linear ≈ 0.354 sRGB.
        let q = sample(&lut, [1, 1, 1]);
        assert!((q[0] - 0.354).abs() < 0.02, "{q:?}");
        assert!(s.color().canvas_lut(&d, 5).unwrap().is_some());
        // The GPU canvas applies it in its shader: its LUT leaves it out (none for sRGB).
        assert_eq!(s.color().hdr_preview(&d), Some(HdrPreview { highlight_compression: false, exposure: 1.0, gamma: 1.0 }));
        assert!(s.color().gpu_canvas_lut(&d, 5).unwrap().is_none());
        // Highlight Compression: identity mapping, so no LUT.
        s.execute("view.thirtyTwoBitPreviewOptions", json!({"method": "highlightCompression"})).unwrap();
        assert!(!hdr_active(s.color(), &d));
        assert!(s.execute("view.thirtyTwoBitPreviewOptions", json!({"method": "nope"})).is_err());
        // Clamped ranges.
        let r = s.execute("view.thirtyTwoBitPreviewOptions", json!({"method": "exposureGamma", "exposure": 99, "gamma": 0})).unwrap();
        assert_eq!(r["exposure"], 20.0);
        assert!((r["gamma"].as_f64().unwrap() - 0.1).abs() < 1e-6);
    }
}

#[cfg(test)]
#[path = "proof_plate_inks_tests.rs"]
mod plate_inks_tests;
