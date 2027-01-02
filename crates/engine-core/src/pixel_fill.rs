//! Filling and blending pixels into a surface: Edit › Fill's compositing, which Edit › Clear,
//! Edit › Stroke, pastes into masks and channels, a floating selection and the painting tools share.

use photocraft_color::blend::parse_blend;
use photocraft_color::{BlendMode, ColorMode, SampleType};
use photocraft_compose::psblend;
use photocraft_doc::Document;
use photocraft_geom::{Rect, TILE_SIZE, TileCoord};
use photocraft_raster::{Surface, Tile, from_rgba_into, to_rgba};
use serde_json::Value;

use crate::{EngineError, Result};

/// The blend modes the reference application greys in its Fill, Stroke and Fade Mode lists for a document of `mode`
/// at `depth` (#13806, #14647, #17477); Duotone and Multichannel 8-bit grey the same as Grayscale 8-bit. Indexed keeps
/// only Normal (listed as Threshold there) and Dissolve, Bitmap also Darken and Lighten (#17476); the Paint.NET modes,
/// which those lists never show, are refused there too. Combinations it wasn't measured in (Grayscale 16/32, Lab 16,
/// CMYK 16, Duotone and Multichannel 16…) grey none.
pub fn greyed_modes(mode: ColorMode, depth: SampleType) -> &'static [BlendMode] {
    use BlendMode::*;
    match (mode, depth) {
        (ColorMode::Indexed, _) => &[
            Darken,
            Multiply,
            ColorBurn,
            LinearBurn,
            DarkerColor,
            Lighten,
            Screen,
            ColorDodge,
            LinearDodge,
            LighterColor,
            Overlay,
            SoftLight,
            HardLight,
            VividLight,
            LinearLight,
            PinLight,
            HardMix,
            Difference,
            Exclusion,
            Subtract,
            Divide,
            Hue,
            Saturation,
            Color,
            Luminosity,
            Reflect,
            Glow,
            Negation,
            Xor,
            PaintNetColorBurn,
            PaintNetColorDodge,
        ],
        (ColorMode::Bitmap, _) => &[
            Multiply,
            ColorBurn,
            LinearBurn,
            DarkerColor,
            Screen,
            ColorDodge,
            LinearDodge,
            LighterColor,
            Overlay,
            SoftLight,
            HardLight,
            VividLight,
            LinearLight,
            PinLight,
            HardMix,
            Difference,
            Exclusion,
            Subtract,
            Divide,
            Hue,
            Saturation,
            Color,
            Luminosity,
            Reflect,
            Glow,
            Negation,
            Xor,
            PaintNetColorBurn,
            PaintNetColorDodge,
        ],
        (ColorMode::Grayscale | ColorMode::Duotone | ColorMode::Multichannel, SampleType::U8) => {
            &[DarkerColor, LighterColor, Hue, Saturation, Color, Luminosity]
        }
        (ColorMode::Lab, SampleType::U8) => &[Darken, ColorBurn, Lighten, ColorDodge, Difference, Exclusion, Subtract, Divide],
        (ColorMode::Rgb, SampleType::F32) => {
            &[ColorBurn, LinearBurn, Screen, ColorDodge, Overlay, SoftLight, HardLight, VividLight, LinearLight, PinLight, HardMix, Exclusion]
        }
        _ => &[],
    }
}

/// The blend modes the reference application greys in its New Layer dialog's Mode list (also the reduced one of
/// Layer › New › Layer from Background…) for a document of `mode` at `depth` (#17369, #18166). RGB 32-bit and Lab 8-bit
/// grey as in [`greyed_modes`]; Grayscale greys the colour modes at every depth, plus the 32-bit set at 32 bits, and
/// Lab 16-bit greys the same as Lab 8-bit. Combinations it wasn't measured in (Duotone, Multichannel, Indexed, Bitmap…)
/// grey none.
pub fn greyed_layer_modes(mode: ColorMode, depth: SampleType) -> &'static [BlendMode] {
    use BlendMode::*;
    match (mode, depth) {
        (ColorMode::Grayscale, SampleType::F32) => &[
            ColorBurn,
            LinearBurn,
            DarkerColor,
            Screen,
            ColorDodge,
            LighterColor,
            Overlay,
            SoftLight,
            HardLight,
            VividLight,
            LinearLight,
            PinLight,
            HardMix,
            Exclusion,
            Hue,
            Saturation,
            Color,
            Luminosity,
        ],
        (ColorMode::Grayscale, _) => greyed_modes(ColorMode::Grayscale, SampleType::U8),
        (ColorMode::Lab, _) => greyed_modes(ColorMode::Lab, SampleType::U8),
        (ColorMode::Rgb, SampleType::F32) => greyed_modes(mode, depth),
        _ => &[],
    }
}

/// The blend modes New Group / New Group from Layers grey for `mode` at `depth` (#18278, #25804): Grayscale 8 and 32,
/// Lab 8 and 16, and RGB 32.
/// Pass Through is never greyed. Separate from [`greyed_modes`] so Fill / Stroke / Fade stay as measured.
pub fn group_greyed_modes(mode: ColorMode, depth: SampleType) -> &'static [BlendMode] {
    use BlendMode::*;
    match (mode, depth) {
        (ColorMode::Grayscale, SampleType::U8) => &[DarkerColor, LighterColor, Hue, Saturation, Color, Luminosity],
        (ColorMode::Grayscale, SampleType::F32) => &[
            DarkerColor,
            LighterColor,
            Hue,
            Saturation,
            Color,
            Luminosity,
            ColorBurn,
            LinearBurn,
            Screen,
            ColorDodge,
            Overlay,
            SoftLight,
            HardLight,
            VividLight,
            LinearLight,
            PinLight,
            HardMix,
            Exclusion,
        ],
        (ColorMode::Lab, SampleType::U8 | SampleType::U16) => &[Darken, ColorBurn, Lighten, ColorDodge, Difference, Exclusion, Subtract, Divide],
        (ColorMode::Rgb, SampleType::F32) => {
            &[ColorBurn, LinearBurn, Screen, ColorDodge, Overlay, SoftLight, HardLight, VividLight, LinearLight, PinLight, HardMix, Exclusion]
        }
        _ => &[],
    }
}

/// An error for `cmd` when `blend` is one of [`group_greyed_modes`] for `doc`.
pub fn check_group_mode_available(cmd: &str, doc: &Document, blend: BlendMode) -> Result<()> {
    if blend == BlendMode::PassThrough || !group_greyed_modes(doc.mode, doc.depth).contains(&blend) {
        return Ok(());
    }
    Err(EngineError::BadParams { cmd: cmd.into(), msg: format!("{} is not available for a new group in this document", blend.label()) })
}

/// An error for `cmd` when `blend` is one of [`greyed_modes`] for `doc`: the dialogs never offer it there.
pub fn check_mode_available(cmd: &str, doc: &Document, blend: BlendMode) -> Result<()> {
    if !greyed_modes(doc.mode, doc.depth).contains(&blend) {
        return Ok(());
    }
    Err(unavailable(cmd, doc, blend))
}

/// Whether a document of `mode` lists Normal as Threshold: its pixels are snapped to its colours, not blended (#17476).
pub fn normal_is_threshold(mode: ColorMode) -> bool {
    matches!(mode, ColorMode::Indexed | ColorMode::Bitmap)
}

/// The `mode` param: a blend mode, or one of the two painting modes that are not layer modes (as on the Brush,
/// #3439). `threshold` names Normal in a document whose list shows it so ([`normal_is_threshold`]).
pub fn parse_fill_mode(cmd: &str, p: &Value, doc: Option<ColorMode>) -> Result<(BlendMode, Option<AlphaPaint>)> {
    let bad = |msg| EngineError::BadParams { cmd: cmd.into(), msg };
    match p.get("mode") {
        None | Some(Value::Null) => Ok((BlendMode::Normal, None)),
        Some(Value::String(m)) if m.eq_ignore_ascii_case("behind") => Ok((BlendMode::Normal, Some(AlphaPaint::Behind))),
        Some(Value::String(m)) if m.eq_ignore_ascii_case("clear") => Ok((BlendMode::Normal, Some(AlphaPaint::Clear))),
        Some(Value::String(m)) if m.eq_ignore_ascii_case("threshold") && doc.is_some_and(normal_is_threshold) => Ok((BlendMode::Normal, None)),
        Some(Value::String(m)) => {
            parse_blend(m).filter(|m| *m != BlendMode::PassThrough).map(|m| (m, None)).ok_or_else(|| bad(format!("unknown blend mode `{m}`")))
        }
        Some(v) => Err(bad(format!("`mode` must be a blend mode name, not {v}"))),
    }
}

/// Convert percent opacity to blend strength. Dissolve fills take a whole percent (#17480).
pub fn fill_opacity(mode: BlendMode, percent: f64) -> f32 {
    let percent = if mode == BlendMode::Dissolve { percent.round() } else { percent };
    (percent.clamp(0.0, 100.0) / 100.0) as f32
}

/// Fill commands refuse colour-only blend modes on grayscale targets such as masks and channels.
pub fn check_gray_target_mode(cmd: &str, place: &str, mode: BlendMode) -> Result<()> {
    use BlendMode::*;
    if matches!(mode, Hue | Saturation | Color | Luminosity | DarkerColor | LighterColor) {
        return Err(EngineError::BadParams { cmd: cmd.into(), msg: format!("{} is not available on {place}", mode.label()) });
    }
    Ok(())
}

/// An error for `cmd` when `blend` is one of [`greyed_layer_modes`] for `doc`: the New Layer dialogs never offer it.
pub fn check_layer_mode_available(cmd: &str, doc: &Document, blend: BlendMode) -> Result<()> {
    if !greyed_layer_modes(doc.mode, doc.depth).contains(&blend) {
        return Ok(());
    }
    Err(unavailable(cmd, doc, blend))
}

fn unavailable(cmd: &str, doc: &Document, blend: BlendMode) -> EngineError {
    let model = match doc.mode {
        ColorMode::Rgb => "RGB".to_string(),
        ColorMode::Cmyk => "CMYK".to_string(),
        // Their greyed modes hold at every depth, so the depth is not named.
        ColorMode::Indexed => {
            return EngineError::BadParams { cmd: cmd.into(), msg: format!("{} is not available in Indexed Color documents", blend.label()) };
        }
        ColorMode::Bitmap => return EngineError::BadParams { cmd: cmd.into(), msg: format!("{} is not available in Bitmap documents", blend.label()) },
        other => format!("{other:?}"),
    };
    EngineError::BadParams { cmd: cmd.into(), msg: format!("{} is not available in {model} {}-bit documents", blend.label(), doc.depth.bits()) }
}

/// What a pixel of the filled area gets before blending.
pub enum Source<'a> {
    Color([f32; 4]),
    /// An opaque colour that was picked as CMYK inks: `rgba` is its sRGB stand-in (what other
    /// colour models and blend modes use), `cmyk` the inks a CMYK target gets as they are.
    Cmyk {
        rgba: [f32; 4],
        cmyk: [f32; 4],
    },
    /// An opaque colour that was picked as Lab: `rgba` is its sRGB stand-in (clipped to sRGB), `lab` the L (0..100),
    /// a and b (-128..127) a Lab target gets as they are.
    Lab {
        rgba: [f32; 4],
        lab: [f32; 3],
    },
    /// An opaque colour (straight RGBA, with the values it was picked as when that was in Lab) that fully covered
    /// pixels of an 8-bit Lab target store as [`photocraft_color::lab8`] has it: Edit › Fill at 100 % in Normal
    /// mode (#28550).
    Lab8 {
        rgba: [f32; 4],
        lab: Option<[f32; 3]>,
    },
    /// Straight RGBA per pixel of `rect` (row-major).
    Pixels(Rect, Vec<[f32; 4]>),
    /// Another surface's pixels. [`blend_into`] reads them a tile at a time,
    /// so no buffer the size of the filled area is ever held (#9332).
    Surface(&'a Surface),
}

impl Source<'_> {
    /// The straight RGBA the pixel at (`x`, `y`) gets before blending.
    pub fn at(&self, x: i32, y: i32) -> [f32; 4] {
        match self {
            Source::Color(c) => *c,
            Source::Cmyk { rgba, .. } | Source::Lab { rgba, .. } | Source::Lab8 { rgba, .. } => *rgba,
            Source::Pixels(r, px) => {
                if !r.contains(x, y) {
                    return [0.0; 4];
                }
                let i = (y - r.y0) as usize * r.width() as usize + (x - r.x0) as usize;
                px.get(i).copied().unwrap_or([0.0; 4])
            }
            Source::Surface(src) => src.rgba(x, y),
        }
    }
}

/// `source`'s opaque colour as samples of `fmt` (alpha last, as in [`from_rgba_into`]), or `None`
/// for a source that is not one colour. A CMYK pick keeps its inks in a CMYK target.
pub fn encode_color(fmt: &photocraft_color::PixelFormat, source: &Source, enc: &mut [f32; 8]) -> Option<usize> {
    let (rgba, cmyk, lab) = match source {
        Source::Color(c) if c[3] >= 1.0 => (*c, None, None),
        Source::Cmyk { rgba, cmyk } => (*rgba, Some(*cmyk), None),
        Source::Lab { rgba, lab } => (*rgba, None, Some(*lab)),
        Source::Lab8 { rgba, lab } => (*rgba, None, *lab),
        _ => return None,
    };
    let n = from_rgba_into(fmt, rgba, enc);
    if let Some(l) = lab
        && fmt.mode == ColorMode::Lab
    {
        enc[..3].copy_from_slice(&[l[0] / 100.0, (l[1] + 128.0) / 255.0, (l[2] + 128.0) / 255.0]);
    }
    if matches!(source, Source::Lab8 { .. }) && (fmt.mode, fmt.sample) == (ColorMode::Lab, SampleType::U8) {
        let levels = photocraft_color::lab8::stored_samples([enc[0], enc[1], enc[2]]);
        enc[..3].copy_from_slice(&levels);
    }
    if let Some(k) = cmyk
        && fmt.mode == photocraft_color::ColorMode::Cmyk
    {
        enc[..4].copy_from_slice(&k);
    }
    Some(n)
}

/// `src`'s straight RGBA over `tr`, which lies in one tile (so the buffer is at most a tile's).
fn read_tile_rgba(src: &Surface, tr: Rect) -> Result<Vec<[f32; 4]>> {
    let len = tr.width() as usize * tr.height() as usize;
    let mut px = Vec::new();
    px.try_reserve_exact(len).map_err(|_| EngineError::Other("not enough memory while reading a pixel tile; the document was not changed".into()))?;
    px.resize(len, [0.0f32; 4]);
    src.read_rgba_into(tr, &mut px);
    Ok(px)
}

/// `src` over `surf` across `area` (Normal, 100 %), each pixel weighted by `limit` when given:
/// a paste into a layer mask or channel, which keeps the pasted pixels' luminosity (#1035).
pub fn composite_over(surf: &mut Surface, src: &Surface, area: Rect, limit: Option<&Surface>) -> Result<()> {
    blend_into(
        surf,
        area,
        &Source::Surface(src),
        limit,
        Blend { mode: BlendMode::Normal, opacity: 1.0, keep_alpha: false, restore: false, threshold: false, mask_target: false, opacity_steps: false },
    )
}

/// [`composite_over`] as it read its source before #9332: the whole area as one straight-RGBA
/// buffer. The oracle the per-tile reads are checked against.
#[cfg(test)]
pub(crate) fn composite_over_area_buffer(surf: &mut Surface, src: &Surface, area: Rect, limit: Option<&Surface>) -> Result<()> {
    let mut px = vec![[0.0f32; 4]; area.width() as usize * area.height() as usize];
    src.read_rgba_into(area, &mut px);
    blend_into(
        surf,
        area,
        &Source::Pixels(area, px),
        limit,
        Blend { mode: BlendMode::Normal, opacity: 1.0, keep_alpha: false, restore: false, threshold: false, mask_target: false, opacity_steps: false },
    )
}

/// `area` of `surf` filled with an opaque `color` (Normal, 100 %), weighted by `sel` when given:
/// Clear on a targeted alpha channel or the Quick Mask (#2734).
pub fn fill_color(surf: &mut Surface, area: Rect, color: [f32; 4], sel: Option<&Surface>) -> Result<()> {
    blend_into(
        surf,
        area,
        &Source::Color(color),
        sel,
        Blend { mode: BlendMode::Normal, opacity: 1.0, keep_alpha: false, restore: false, threshold: false, mask_target: false, opacity_steps: false },
    )
}

/// Reuse Edit › Fill's compositing for Edit › Stroke. The stroke's rasterized band
/// is already a grayscale coverage mask; opacity, blend modes and alpha locking
/// must behave identically for both commands at 8/16/32-bit depth.
#[allow(clippy::too_many_arguments)]
pub fn blend_color_mask(
    surf: &mut Surface,
    area: Rect,
    color: [f32; 4],
    picked: Option<[f32; 4]>,
    coverage: &Surface,
    mode: BlendMode,
    opacity: f32,
    preserve_transparency: bool,
) -> Result<()> {
    let source = match picked {
        Some(cmyk) if color[3] >= 1.0 => Source::Cmyk { rgba: color, cmyk },
        _ => Source::Color(color),
    };
    blend_into(
        surf,
        area,
        &source,
        Some(coverage),
        Blend { mode, opacity, keep_alpha: preserve_transparency, restore: false, threshold: false, mask_target: false, opacity_steps: false },
    )
}

/// How the source goes onto the target.
#[derive(Clone, Copy)]
pub struct Blend {
    pub mode: BlendMode,
    pub opacity: f32,
    /// Leave every pixel's alpha as it was (Preserve Transparency, or locked transparency).
    pub keep_alpha: bool,
    /// Normal mode replaces the pixels, transparency included (History: back to that state).
    pub restore: bool,
    /// Each pixel is either fully painted or left as it is, at a coverage of one half (an Indexed
    /// Color document's fill, which never blends towards a colour outside the table).
    pub threshold: bool,
    /// The target is a mask or channel (Quick Mask, alpha channel, layer or filter mask), not layer
    /// pixels. Only there does an exact 8-bit half at 50 % coverage round down (#17486).
    pub mask_target: bool,
    /// Fully selected pixels take the opacity rounded to a step of 1/255 (a 16- or 32-bit RGB
    /// document's Quick Mask, #28218). Partly selected ones were not measured and take it exactly.
    pub opacity_steps: bool,
}

impl Blend {
    /// The opacity of a fully selected pixel.
    fn full_opacity(&self) -> f32 {
        if self.opacity_steps { (self.opacity * 255.0).round() / 255.0 } else { self.opacity }
    }
}

/// `d` moved towards `c` by `k`, in premultiplied space (straight RGBA in and out).
pub fn lerp(d: [f32; 4], c: [f32; 4], k: f32) -> [f32; 4] {
    let a = d[3] * (1.0 - k) + c[3] * k;
    if a <= 0.0 {
        return [0.0; 4];
    }
    let ch = |i: usize| (d[i] * d[3] * (1.0 - k) + c[i] * c[3] * k) / a;
    [ch(0), ch(1), ch(2), a]
}

/// Blend `source` into `surf` over `area`: per pixel, the selection coverage times the opacity,
/// in the blend mode.
/// Works tile by tile in parallel on the encoded pixels (no full-surface f32 round trip).
pub fn blend_into(surf: &mut Surface, area: Rect, source: &Source, sel: Option<&Surface>, b: Blend) -> Result<()> {
    blend_tiles_into(surf, area, source, sel, TileBlend { blend: b, float_quick_mask: false })
}

/// [`blend_into`] for the Quick Mask of a 32-bit RGB document, where Subtract keeps results below zero (#28221).
/// Every other mode, and pixels that are only partly covered (not measured), blend as [`blend_into`] does.
pub fn blend_into_float_quick_mask(surf: &mut Surface, area: Rect, source: &Source, sel: Option<&Surface>, b: Blend) -> Result<()> {
    blend_tiles_into(surf, area, source, sel, TileBlend { blend: b, float_quick_mask: true })
}

/// A [`Blend`] and whether it goes into the Quick Mask of a 32-bit RGB document.
#[derive(Clone, Copy)]
struct TileBlend {
    blend: Blend,
    float_quick_mask: bool,
}

fn blend_tiles_into(surf: &mut Surface, area: Rect, source: &Source, sel: Option<&Surface>, how: TileBlend) -> Result<()> {
    use rayon::prelude::*;
    let b = how.blend;
    let fmt = surf.format();
    // An opaque colour in Normal mode at 100 % that may replace alpha: fully covered tiles become
    // one shared solid tile (copy-on-write), which costs nothing per pixel.
    let mut enc = [0.0f32; 8];
    let solid = match encode_color(&fmt, source, &mut enc) {
        Some(n) if b.mode == BlendMode::Normal && b.opacity >= 1.0 && (!b.keep_alpha || !fmt.alpha) => Some(surf.solid_tile(enc.get(..n).unwrap_or(&[]))),
        _ => None,
    };
    let count = area.tiles().count();
    let done = crate::allocation::capacity(count, "blending pixels")?;
    let tiles = surf
        .try_take_tiles(area)
        .map_err(|e| EngineError::Other(format!("not enough memory while preparing pixel tiles ({e}); the document was not changed")))?;
    let done = std::sync::Mutex::new(done);
    // The document's CMYK profile is active per thread, so each tile enters it again (#28531).
    let cmyk = photocraft_color::convert::active_cmyk_space();
    let work = |(tc, tile): (TileCoord, std::sync::Arc<Tile>)| -> Result<()> {
        let tr = tc.rect().intersect(&area);
        let mask = sel.map(|m| Mask::of(m, tc));
        if let Some(s) = &solid
            && tr == tc.rect()
            // Read the mask tile first so an unreadable scratch copy still invalidates the proof.
            && (sel.and_then(Surface::known_solid_selection).is_some_and(|rect| rect.contains_rect(&tr))
                || mask.as_ref().is_none_or(|m| m.full(tr)))
        {
            done.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((tc, s.clone()));
            return Ok(());
        }
        // Nothing selected in this tile (or no opacity): `blend_tile` would leave every pixel as
        // it is, so keep the tile itself rather than a copy the history would hold again (#4517).
        if b.opacity <= 0.0 || mask.as_ref().is_some_and(|m| m.empty(tr)) {
            done.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((tc, tile));
            return Ok(());
        }
        let mut tile = match std::sync::Arc::try_unwrap(tile) {
            Ok(tile) => tile,
            Err(tile) => tile
                .try_clone()
                .map_err(|e| EngineError::Other(format!("not enough memory while blending a pixel tile ({e}); the document was not changed")))?,
        };
        // A Normal History fill needs the original separation or Lab samples. Going through
        // display RGB would re-separate the inks or clip the colour to the RGB gamut (#28264).
        let read;
        let mut history = None;
        let source = match source {
            Source::Surface(src)
                if b.restore
                    && b.mode == BlendMode::Normal
                    && matches!(fmt.mode, ColorMode::Cmyk | ColorMode::Lab)
                    && src.format().mode == fmt.mode
                    && src.format().sample == fmt.sample =>
            {
                let channels = src.channels();
                let mut samples = crate::allocation::filled(tr.width() as usize * tr.height() as usize * channels, 0.0, "reading a history tile")?;
                src.read_samples_into(tr, &mut samples);
                history = Some((samples, channels));
                source
            }
            Source::Surface(src) => {
                read = Source::Pixels(tr, read_tile_rgba(src, tr)?);
                &read
            }
            other => other,
        };
        let input = TileSource { source, history };
        blend_tile(&mut tile.bytes_mut(), &fmt, tc.rect(), tr, input, mask.as_ref(), how);
        done.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((tc, std::sync::Arc::new(tile)));
        Ok(())
    };
    tiles.into_par_iter().try_for_each(|t| photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || work(t)))?;
    let done = done.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
    surf.put_tiles(done);
    Ok(())
}

/// Fill's painting modes that work on the target's transparency instead of blending (#14646).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AlphaPaint {
    /// Paint beneath the pixels: only their transparent part takes the source.
    Behind,
    /// Take the pixels' alpha away by the source's coverage.
    Clear,
}

/// [`blend_into`] for Behind and Clear: per pixel the selection coverage times `opacity`, applied to the
/// transparency of a target that has an alpha channel (others are left as they are).
pub fn alpha_paint_into(surf: &mut Surface, area: Rect, source: &Source, sel: Option<&Surface>, paint: AlphaPaint, opacity: f32) -> Result<()> {
    use rayon::prelude::*;
    let fmt = surf.format();
    if !fmt.alpha || opacity <= 0.0 {
        return Ok(());
    }
    let count = area.tiles().count();
    let done = crate::allocation::capacity(count, "painting pixels")?;
    let tiles = surf
        .try_take_tiles(area)
        .map_err(|e| EngineError::Other(format!("not enough memory while preparing pixel tiles ({e}); the document was not changed")))?;
    let done = std::sync::Mutex::new(done);
    // The document's CMYK profile is active per thread, so each tile enters it again (#28531).
    let cmyk = photocraft_color::convert::active_cmyk_space();
    let work = |(tc, tile): (TileCoord, std::sync::Arc<Tile>)| -> Result<()> {
        let tr = tc.rect().intersect(&area);
        let mask = sel.map(|m| Mask::of(m, tc));
        if mask.as_ref().is_some_and(|m| m.empty(tr)) {
            done.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((tc, tile));
            return Ok(());
        }
        let mut tile = match std::sync::Arc::try_unwrap(tile) {
            Ok(tile) => tile,
            Err(tile) => tile
                .try_clone()
                .map_err(|e| EngineError::Other(format!("not enough memory while painting a pixel tile ({e}); the document was not changed")))?,
        };
        let read;
        let source = match source {
            Source::Surface(src) => {
                read = Source::Pixels(tr, read_tile_rgba(src, tr)?);
                &read
            }
            other => other,
        };
        alpha_paint_tile(&mut tile.bytes_mut(), &fmt, tc.rect(), tr, source, mask.as_ref(), (paint, opacity));
        done.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((tc, std::sync::Arc::new(tile)));
        Ok(())
    };
    tiles.into_par_iter().try_for_each(|t| photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || work(t)))?;
    let done = done.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
    surf.put_tiles(done);
    Ok(())
}

/// Behind or Clear over `tr` of one tile's encoded pixels (alpha last), as the Brush paints them: Behind puts
/// the source under what is there, so an opaque pixel keeps its colour; Clear takes the alpha away, and a pixel
/// left fully transparent keeps no colour either.
fn alpha_paint_tile(
    bytes: &mut [u8],
    fmt: &photocraft_color::PixelFormat,
    origin: Rect,
    tr: Rect,
    source: &Source,
    mask: Option<&Mask>,
    (paint, opacity): (AlphaPaint, f32),
) {
    let n = fmt.channels();
    let bpp = fmt.bytes_per_pixel();
    if n == 0 || n > 8 {
        return;
    }
    let a = n - 1;
    let mut src = [0.0f32; 8];
    // An opaque colour in the target's samples (a CMYK pick keeps its inks).
    let flat = encode_color(fmt, source, &mut src).is_some();
    for y in tr.y0..tr.y1 {
        let row = (y - origin.y0) as usize * TILE_SIZE as usize;
        for x in tr.x0..tr.x1 {
            let k = (mask.map_or(1.0, |m| m.at(x, y)) * opacity).min(1.0);
            if k <= 0.0 {
                continue;
            }
            let i = (row + (x - origin.x0) as usize) * bpp;
            let Some(pb) = bytes.get_mut(i..i + bpp) else { continue };
            let mut px = [0.0f32; 8];
            for (c, v) in px.iter_mut().enumerate().take(n) {
                *v = photocraft_color::read_sample(pb, fmt.sample, c);
            }
            let da = px[a];
            if paint == AlphaPaint::Clear {
                px[a] = da * (1.0 - k);
                if px[a] <= 0.0 {
                    px = [0.0; 8];
                }
            } else {
                if da >= 1.0 {
                    continue;
                }
                let sa = if flat {
                    1.0
                } else {
                    let c = source.at(x, y);
                    from_rgba_into(fmt, [c[0], c[1], c[2], 1.0], &mut src);
                    c[3]
                };
                let under = sa * k * (1.0 - da);
                let alpha = da + under;
                if alpha <= 0.0 {
                    continue;
                }
                for (d, s) in px.iter_mut().zip(src).take(a) {
                    *d = (*d * da + s * under) / alpha;
                }
                px[a] = alpha;
            }
            photocraft_raster::encode_pixel(fmt, &px[..n], pb);
        }
    }
}

/// The entries of `table` an opaque pixel may take: all but the transparent one, whose stored colour is
/// not a paint colour. A table with no other entry gives what it has.
pub fn paint_colors(table: &photocraft_doc::ColorTable) -> std::borrow::Cow<'_, [[u8; 3]]> {
    match table.transparent.map(usize::from) {
        Some(t) if table.colors.len() > 1 => table.colors.iter().enumerate().filter_map(|(i, c)| (i != t).then_some(*c)).collect(),
        _ => table.colors.as_slice().into(),
    }
}

/// One colour at 100 % in Normal mode over an 8-bit Lab target, whose covered pixels store it by a rule of their own
/// (#28550). Partial opacity and the other modes were not measured.
pub fn lab8_source(surf: &Surface, source: &Source, mode: BlendMode, opacity: f32) -> Option<Source<'static>> {
    let fmt = surf.format();
    if (fmt.mode, fmt.sample) != (ColorMode::Lab, SampleType::U8) || mode != BlendMode::Normal || opacity < 1.0 {
        return None;
    }
    match source {
        Source::Color(c) | Source::Cmyk { rgba: c, .. } if c[3] >= 1.0 => Some(Source::Lab8 { rgba: *c, lab: None }),
        Source::Lab { rgba, lab } => Some(Source::Lab8 { rgba: *rgba, lab: Some(*lab) }),
        _ => None,
    }
}

/// `c`'s colour as its nearest entry of `table`, keeping `c`'s alpha: Dissolve takes it as its odds,
/// and the per-pixel table step maps what a partly transparent colour blends to.
pub fn table_color(table: &photocraft_doc::ColorTable, c: [f32; 4]) -> [f32; 4] {
    let mut px = [[c[0], c[1], c[2], 1.0]];
    photocraft_algo::quantize::quantize(&mut px, 1, &paint_colors(table), photocraft_algo::quantize::Dither::None, 0.0, table.transparent.map(usize::from));
    let [[r, g, b, _]] = px;
    [r, g, b, c[3]]
}

/// Map the pixels of `r` that differ from `pre` to their nearest entry of `table`, with no dither,
/// so a fill in an Indexed Color document never leaves the colour table. One tile at a time. With
/// `keep_alpha` (Preserve Transparency, locked transparency) each pixel keeps its alpha and only its
/// colour snaps, as if opaque; otherwise a mostly clear pixel turns clear when the table has a transparent
/// entry. An opaque pixel never takes that entry's colour (see [`paint_colors`]).
pub fn keep_in_color_table(table: &photocraft_doc::ColorTable, pre: &Surface, surf: &mut Surface, r: Rect, keep_alpha: bool) {
    use photocraft_algo::quantize::{Dither, quantize};
    if table.colors.is_empty() {
        return;
    }
    let colors = paint_colors(table);
    let fmt = surf.format();
    let n = fmt.channels();
    let mut enc = [0.0f32; 8];
    for tc in r.tiles() {
        let t = tc.rect().intersect(&r);
        if t.is_empty() || !surf.has_tiles_in(t) {
            continue;
        }
        let (before, mut data) = (pre.read_region(t), surf.read_region(t));
        let (mut changed, mut px) = (Vec::new(), Vec::new());
        for (i, (q, b)) in data.chunks_exact(n).zip(before.chunks_exact(n)).enumerate() {
            if q != b {
                changed.push(i);
                px.push(to_rgba(&fmt, q));
            }
        }
        if px.is_empty() {
            continue;
        }
        let w = px.len();
        let alphas: Vec<f32> = if keep_alpha { px.iter_mut().map(|c| std::mem::replace(&mut c[3], 1.0)).collect() } else { Vec::new() };
        quantize(&mut px, w, &colors, Dither::None, 0.0, table.transparent.map(usize::from));
        if keep_alpha {
            px.iter_mut().zip(&alphas).for_each(|(c, a)| c[3] = *a);
        }
        let mut mapped = changed.into_iter().zip(px).peekable();
        let mut moved = false;
        for (i, q) in data.chunks_exact_mut(n).enumerate() {
            if let Some((_, c)) = mapped.next_if(|(j, _)| *j == i) {
                let m = from_rgba_into(&fmt, c, &mut enc);
                for (d, v) in q.iter_mut().zip(enc.iter().take(m)) {
                    moved |= (*d - *v).abs() > 1e-6;
                    *d = *v;
                }
            }
        }
        // Already table colours (a snapped fill colour's shared solid tiles): writing them back
        // would copy every shared tile for nothing.
        if moved {
            surf.write_region(t, &data);
        }
    }
}

/// Snap every pixel of `area` that `sel` covers (all of them without one) to black below 50 % grey and to white from
/// it, on the first sample: a Bitmap document's 1-bit pixels after a fill (#17475). Alpha is left as it is.
pub fn snap_black_white(surf: &mut Surface, area: Rect, sel: Option<&Surface>) -> Result<()> {
    let fmt = surf.format();
    let n = fmt.channels();
    let bpp = fmt.bytes_per_pixel();
    let snapped = |pb: &[u8]| {
        let v = photocraft_color::read_sample(pb, fmt.sample, 0);
        if v >= 0.5 { 1.0 } else { 0.0 }
    };
    let selected = |mask: Option<&Mask>, x: i32, y: i32| mask.is_none_or(|m| m.at(x, y) > 0.0);
    let tiles = surf
        .try_take_tiles(area)
        .map_err(|e| EngineError::Other(format!("not enough memory while preparing pixel tiles ({e}); the document was not changed")))?;
    let mut done = crate::allocation::capacity(tiles.len(), "snapping pixels to black or white")?;
    for (tc, tile) in tiles {
        let tr = tc.rect().intersect(&area);
        let mask = sel.map(|m| Mask::of(m, tc));
        let at = |x: i32, y: i32| ((y - tc.rect().y0) as usize * TILE_SIZE as usize + (x - tc.rect().x0) as usize) * bpp;
        // Tiles already black and white (a solid black or white fill, untouched pixels) stay shared.
        let grey = {
            let bytes = tile.bytes();
            (tr.y0..tr.y1).any(|y| {
                (tr.x0..tr.x1).any(|x| {
                    selected(mask.as_ref(), x, y)
                        && bytes.get(at(x, y)..at(x, y) + bpp).is_some_and(|pb| photocraft_color::read_sample(pb, fmt.sample, 0) != snapped(pb))
                })
            })
        };
        if !grey {
            done.push((tc, tile));
            continue;
        }
        let mut tile = match std::sync::Arc::try_unwrap(tile) {
            Ok(tile) => tile,
            Err(tile) => tile
                .try_clone()
                .map_err(|e| EngineError::Other(format!("not enough memory while snapping a pixel tile ({e}); the document was not changed")))?,
        };
        {
            let mut bytes = tile.bytes_mut();
            let mut px = [0.0f32; 8];
            for y in tr.y0..tr.y1 {
                for x in tr.x0..tr.x1 {
                    if !selected(mask.as_ref(), x, y) {
                        continue;
                    }
                    let i = at(x, y);
                    let Some(pb) = bytes.get_mut(i..i + bpp) else { continue };
                    for (c, v) in px.iter_mut().enumerate().take(n) {
                        *v = photocraft_color::read_sample(pb, fmt.sample, c);
                    }
                    px[0] = snapped(pb);
                    photocraft_raster::encode_pixel(&fmt, &px[..n.min(8)], pb);
                }
            }
        }
        done.push((tc, std::sync::Arc::new(tile)));
    }
    surf.put_tiles(done);
    Ok(())
}

/// The selection's coverage over one tile (its channel 0).
pub struct Mask<'a> {
    bytes: Option<photocraft_raster::TileBytes<'a>>,
    default: &'a [u8],
    fmt: photocraft_color::PixelFormat,
    origin: Rect,
}

impl<'a> Mask<'a> {
    /// `sel` over the tile at `tc` (its default pixel where it has no tile there).
    pub fn of(sel: &'a Surface, tc: photocraft_geom::TileCoord) -> Self {
        Mask { bytes: sel.tile(tc).map(|t| t.bytes()), default: sel.default_bytes(), fmt: sel.format(), origin: tc.rect() }
    }
    pub fn at(&self, x: i32, y: i32) -> f32 {
        let bytes = self.bytes.as_deref().unwrap_or(self.default);
        let bpp = self.fmt.bytes_per_pixel();
        // A default-pixel mask is one pixel long: every position reads it.
        let i = if bytes.len() == bpp { 0 } else { ((y - self.origin.y0) as usize * TILE_SIZE as usize + (x - self.origin.x0) as usize) * bpp };
        bytes.get(i..i + bpp).map_or(0.0, |px| photocraft_color::read_sample(px, self.fmt.sample, 0))
    }
    /// The coverage at `x`, `y` times `opacity`; a fully selected pixel uses `full_opacity`
    /// instead (the same product, so a coverage above 1.0 keeps scaling the opacity).
    fn weight(&self, x: i32, y: i32, opacity: f32, full_opacity: f32) -> f32 {
        let coverage = self.at(x, y);
        if coverage >= 1.0 { coverage * full_opacity } else { coverage * opacity }
    }
    /// Fully selected over `r`?
    pub fn full(&self, r: Rect) -> bool {
        (r.y0..r.y1).all(|y| (r.x0..r.x1).all(|x| self.at(x, y) >= 1.0))
    }
    /// Whether nothing in `r` is selected.
    pub fn empty(&self, r: Rect) -> bool {
        (r.y0..r.y1).all(|y| (r.x0..r.x1).all(|x| self.at(x, y) <= 0.0))
    }
}

/// The pixel `px` (its colour channels, then its alpha if `has_alpha`) painted with coverage `k` in the native colour
/// `values`, of which the first `colors` count.
fn mix_native(px: &[f32; 8], (values, colors): (&[f32; 4], usize), k: f32, keep_alpha: bool, has_alpha: bool) -> [f32; 8] {
    let mut out = *px;
    let alpha = if has_alpha { px[colors] } else { 1.0 };
    let out_alpha = k + alpha * (1.0 - k);
    let weight = if keep_alpha || !has_alpha {
        k
    } else if out_alpha > 0.0 {
        k / out_alpha
    } else {
        0.0
    };
    for (channel, value) in values.iter().enumerate().take(colors) {
        out[channel] = px[channel] * (1.0 - weight) + value * weight;
    }
    if has_alpha {
        out[colors] = if keep_alpha { alpha } else { out_alpha };
    }
    out
}

/// Restore a CMYK or Lab history pixel using the same premultiplied weights as an RGB restore.
fn restore_samples(fmt: &photocraft_color::PixelFormat, px: &mut [f32; 8], src: &[f32], k: f32, keep_alpha: bool) {
    let colors = fmt.mode.color_channels();
    let alpha = if fmt.alpha { px[colors] } else { 1.0 };
    let source_alpha = src.get(colors).copied().unwrap_or(1.0);
    if let Some((weight, out_alpha)) = normal_mix(alpha, source_alpha, k, keep_alpha, true) {
        for (d, s) in px.iter_mut().zip(src).take(colors) {
            *d = *d * (1.0 - weight) + s * weight;
        }
        px[colors] = out_alpha;
    } else {
        // A fully transparent mix restores black, even under a kept alpha.
        from_rgba_into(fmt, [0.0, 0.0, 0.0, if keep_alpha { alpha } else { 0.0 }], px);
    }
}

struct TileSource<'a> {
    source: &'a Source<'a>,
    /// Native samples and their stride. The source and destination may differ in alpha.
    history: Option<(Vec<f32>, usize)>,
}

/// Blend into one tile's encoded pixels (`bytes`, the tile at `origin`) over `tr`.
fn blend_tile(bytes: &mut [u8], fmt: &photocraft_color::PixelFormat, origin: Rect, tr: Rect, input: TileSource<'_>, mask: Option<&Mask>, how: TileBlend) {
    let TileSource { source, history } = input;
    let TileBlend { blend: b, float_quick_mask } = how;
    let Blend { mode, opacity, keep_alpha, restore, threshold, mask_target, .. } = b;
    let full_opacity = b.full_opacity();
    let n = fmt.channels();
    let bpp = fmt.bytes_per_pixel();
    let blend = if mode == BlendMode::Dissolve { BlendMode::Normal } else { mode };
    let mix = RgbMix {
        blend,
        // A 32-bit target fades the finished blend in these modes too, as measured (#27894).
        inside_blend: psblend::fill_is_special(blend) && fmt.sample != SampleType::F32,
        below_zero: float_quick_mask && blend == BlendMode::Subtract && fmt.sample == SampleType::F32,
        keep: keep_alpha || !fmt.alpha,
        restore,
    };
    let mut px = [0.0f32; 8];
    let mut enc = [0.0f32; 8];
    // An opaque colour at full coverage in Normal mode just replaces the colour (and the alpha
    // unless it is kept): copy its encoded bytes.
    let opaque = match encode_color(fmt, source, &mut enc) {
        Some(m) if mode == BlendMode::Normal => {
            let mut bytes = vec![0u8; bpp];
            photocraft_raster::encode_pixel(fmt, enc.get(..m.min(n)).unwrap_or(&[]), &mut bytes);
            // Keeping alpha: copy the colour samples only (alpha is the last sample).
            let keep = if keep_alpha && fmt.alpha { bpp - bpp / n.max(1) } else { bpp };
            Some((bytes, keep))
        }
        _ => None,
    };
    // Normal fills of a CMYK target blend the inks the colour was picked as directly. Converting through the display RGB
    // would discard them at partial opacity/coverage. Dissolve paints whole pixels in the picked inks or Lab values;
    // Normal fills of a Lab target mix in `LabMix`.
    let native: Option<([f32; 4], usize)> = match (source, fmt.mode) {
        (Source::Cmyk { cmyk, .. }, photocraft_color::ColorMode::Cmyk) if blend == BlendMode::Normal => Some((*cmyk, 4)),
        (Source::Lab { .. }, photocraft_color::ColorMode::Lab) if mode == BlendMode::Dissolve => Some(([enc[0], enc[1], enc[2], 0.0], 3)),
        _ => None,
    };
    let lab = LabMix::of(fmt, source, mode);
    for y in tr.y0..tr.y1 {
        let row = (y - origin.y0) as usize * TILE_SIZE as usize;
        for x in tr.x0..tr.x1 {
            let mut k = mask.map_or(full_opacity, |m| m.weight(x, y, opacity, full_opacity));
            if threshold {
                k = if k >= 0.5 { 1.0 } else { 0.0 };
            }
            if k <= 0.0 {
                continue;
            }
            let i = (row + (x - origin.x0) as usize) * bpp;
            let Some(pb) = bytes.get_mut(i..i + bpp) else { continue };
            if k >= 1.0
                && let Some((enc_px, keep)) = &opaque
            {
                if let (Some(dst), Some(src)) = (pb.get_mut(..*keep), enc_px.get(..*keep)) {
                    dst.copy_from_slice(src);
                }
                continue;
            }
            for (c, v) in px.iter_mut().enumerate().take(n) {
                *v = photocraft_color::read_sample(pb, fmt.sample, c);
            }
            if let Some((samples, stride)) = &history {
                let start = ((y - tr.y0) as usize * tr.width() as usize + (x - tr.x0) as usize) * stride;
                let Some(src) = samples.get(start..start + stride) else { continue };
                restore_samples(fmt, &mut px, src, k, keep_alpha);
                photocraft_raster::encode_pixel(fmt, &px[..n.min(8)], pb);
                continue;
            }
            if let Some((values, colors)) = &native {
                if mode == BlendMode::Dissolve {
                    if !photocraft_color::dissolve_paints(x, y, source.at(x, y)[3] * k) {
                        continue;
                    }
                    k = 1.0;
                }
                let mixed = mix_native(&px, (values, *colors), k, keep_alpha, fmt.alpha);
                photocraft_raster::encode_pixel(fmt, &mixed[..n.min(8)], pb);
                continue;
            }
            if let Some(lab) = &lab
                && lab.mix(&mut px, (x, y), k, keep_alpha, restore)
            {
                photocraft_raster::encode_pixel(fmt, &px[..n.min(8)], pb);
                continue;
            }
            let d = to_rgba(fmt, &px[..n.min(8)]);
            let mut c = source.at(x, y);
            if mode == BlendMode::Dissolve {
                // Dissolve: each pixel is either fully painted or untouched, with the coverage as odds.
                k = if photocraft_color::dissolve_paints(x, y, c[3] * k) { 1.0 } else { 0.0 };
                c[3] = 1.0;
                if k <= 0.0 {
                    continue;
                }
            }
            let o = mix.mix(d, c, k);
            let m = from_rgba_into(fmt, o, &mut enc);
            // An 8-bit mask or channel target (Quick Mask, alpha channel, mask) filled at 50 %
            // opacity and mixed at 50 % coverage takes an exact half between two levels down, as the reference application
            // does: Black at 50 % over 255 is 127, not 128 (#17486). Other coverages and pixel
            // layers (even a one-channel Grayscale layer) were not measured and keep rounding a
            // half up (30 % Black over 255 stays 179).
            if mask_target && n == 1 && fmt.sample == SampleType::U8 && (opacity - 0.5).abs() < 1e-6 && (k - 0.5).abs() < 1e-6 {
                enc[0] = half_down_u8(enc[0]);
            }
            photocraft_raster::encode_pixel(fmt, enc.get(..m.min(n)).unwrap_or(&[]), pb);
        }
    }
}

/// How a tile's pixels blend in RGB.
struct RgbMix {
    blend: BlendMode,
    /// The mode takes coverage and opacity inside the blend.
    inside_blend: bool,
    /// Subtract keeps results below zero (#28221).
    below_zero: bool,
    /// The pixel's alpha stays.
    keep: bool,
    restore: bool,
}

impl RgbMix {
    /// The source `c` over the pixel `d` at coverage `k`.
    fn mix(&self, d: [f32; 4], c: [f32; 4], k: f32) -> [f32; 4] {
        let mut o = if self.below_zero && k >= 1.0 && c[3] >= 1.0 {
            // The plain difference, bounded so that repeated fills cannot reach infinity.
            let sub = |i: usize| (d[i] - c[i]).clamp(-f32::MAX, f32::MAX);
            [sub(0), sub(1), sub(2), d[3]]
        } else if k < 1.0 && self.inside_blend {
            // These modes take coverage and opacity inside the blend, as a layer's Fill, instead
            // of fading the finished blend (#27894). Alpha kept is source atop: the colour an
            // opaque pixel gets.
            let backdrop = if self.keep { [d[0], d[1], d[2], 1.0] } else { d };
            psblend::composite_fill(self.blend, backdrop, c, 1.0, k, 1.0)
        } else if self.restore && self.blend == BlendMode::Normal {
            lerp(d, c, k)
        } else if self.keep {
            // Alpha kept: source atop, so a half-transparent pixel takes the new colour by the
            // source alpha alone (#5783).
            photocraft_color::blend::composite_atop(self.blend, d, c, k)
        } else {
            photocraft_color::blend::composite(self.blend, d, c, k)
        };
        if self.keep {
            o[3] = d[3];
        }
        o
    }
}

/// Normal mode in a Lab target: pixels mix on L, a and b, as the layers do (#27909).
struct LabMix<'a> {
    fmt: &'a photocraft_color::PixelFormat,
    source: &'a Source<'a>,
    /// The source's Lab samples when it is one opaque colour.
    flat: Option<[f32; 8]>,
}

impl<'a> LabMix<'a> {
    /// `None` for another colour model or blend mode.
    fn of(fmt: &'a photocraft_color::PixelFormat, source: &'a Source<'a>, mode: BlendMode) -> Option<Self> {
        if fmt.mode != ColorMode::Lab || mode != BlendMode::Normal {
            return None;
        }
        let mut enc = [0.0f32; 8];
        // A partly covered pixel mixes with the colour itself, not with the level a covered one stores (#28550).
        let flat = match source {
            Source::Lab8 { rgba, lab: Some(lab) } => encode_color(fmt, &Source::Lab { rgba: *rgba, lab: *lab }, &mut enc),
            Source::Lab8 { rgba, lab: None } => encode_color(fmt, &Source::Color(*rgba), &mut enc),
            source => encode_color(fmt, source, &mut enc),
        }
        .map(|_| enc);
        Some(LabMix { fmt, source, flat })
    }

    /// Mixes the source at `at` into the samples `px` at coverage `k`. `false`, with `px` untouched, when the mix has
    /// no alpha ([`normal_mix`]).
    fn mix(&self, px: &mut [f32; 8], at: (i32, i32), k: f32, keep_alpha: bool, restore: bool) -> bool {
        let (lab, source_alpha) = match self.flat {
            Some(lab) => (lab, 1.0),
            None => {
                let c = self.source.at(at.0, at.1);
                let mut lab = [0.0f32; 8];
                from_rgba_into(self.fmt, c, &mut lab);
                (lab, c[3])
            }
        };
        let alpha = if self.fmt.alpha { px[3] } else { 1.0 };
        let Some((weight, out_alpha)) = normal_mix(alpha, source_alpha, k, keep_alpha || !self.fmt.alpha, restore) else {
            return false;
        };
        for (d, s) in px.iter_mut().zip(lab).take(3) {
            *d = *d * (1.0 - weight) + s * weight;
        }
        if self.fmt.alpha {
            px[3] = out_alpha;
        }
        true
    }
}

/// The source's share of a Normal mix's colour, and the mix's alpha: a source of `source_alpha` at coverage `k` over
/// a pixel of `alpha`. `keep` leaves the alpha (source atop) and `restore` moves the pixel towards the source,
/// transparency included ([`lerp`]). `None` when the mix has no alpha, so no colour either: the caller's RGB path
/// clears it, also under a kept alpha.
fn normal_mix(alpha: f32, source_alpha: f32, k: f32, keep: bool, restore: bool) -> Option<(f32, f32)> {
    let painted = source_alpha * k;
    let mixed = if restore { alpha * (1.0 - k) + painted } else { painted + alpha * (1.0 - painted) };
    if mixed <= 0.0 {
        return None;
    }
    let weight = if keep && !restore { painted } else { painted / mixed };
    Some((weight, if keep { alpha } else { mixed }))
}

/// `v` (0..1) on the 8-bit grid with an exact half rounded down (within float noise: the blend's
/// rounding error is a few 1e-5 of a level, far under the 5e-4 a near-half colour can sit above one).
fn half_down_u8(v: f32) -> f32 {
    ((v * 255.0 - 0.5 - HALF_NOISE).ceil() / 255.0).max(0.0)
}

/// How far above a tie, in 8-bit levels, a blend result still counts as the tie.
const HALF_NOISE: f32 = 1e-4;

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "fill_quick_mask_subtract_32_bit_tests.rs"]
mod fill_quick_mask_subtract_32_bit_tests;

#[cfg(test)]
#[path = "fill_quick_mask_opacity_steps_tests.rs"]
mod fill_quick_mask_opacity_steps_tests;
