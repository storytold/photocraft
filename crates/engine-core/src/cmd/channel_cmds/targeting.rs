use super::manage::fix_view_now;
use super::planes::{GraySurface, color_count, materialize};
use super::refs::{ChanRef, bad, parse_ref};
use super::view::{ChannelTarget, can_join_colors, color_names, display_mode, joint_alpha, touch};
use super::{ColorMode, DocState, Document, EngineError, Layer, LayerId, Rect, Result, Session, Surface, Value, from_rgba, json, list};
use photocraft_paint::BrushSettings;

#[cfg(test)]
#[path = "../../eraser_selected_areas_channel_tests.rs"]
mod eraser_selected_areas_channel_tests;

// ---------------------------------------------------------------------------------------------
// Targets for pixel commands

/// Where a pixel command writes, from its `"target"` param.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Pixels,
    Mask,
    /// A smart object's filter mask (`"target":"filterMask"`): where it is black the smart
    /// filters don't show (FILE-215-3).
    FilterMask,
    Alpha(usize),
    QuickMask,
}

impl Target {
    /// A gray target takes the Eraser's background as paint. A saved channel stores the gray it
    /// shows, so the background goes in as it is under either Color Indicates (#17641).
    pub fn erase_with_background(self, s: &Session, brush: BrushSettings) -> BrushSettings {
        BrushSettings { erase: false, color: crate::color_cmds::swatch_in_doc(s, s.tools.background), ..brush }
    }
}

/// An alpha index that cannot fit this platform stays an unaddressable alpha target. Using
/// usize::MAX makes the later checked lookup fail instead of wrapping or falling back to pixels.
pub fn target_of(p: &Value) -> Target {
    match p.get("target") {
        Some(Value::String(s)) => match s.as_str() {
            "mask" => Target::Mask,
            "filterMask" => Target::FilterMask,
            "quickMask" => Target::QuickMask,
            _ => Target::Pixels,
        },
        Some(Value::Object(o)) => o.get("channel").and_then(Value::as_u64).map_or(Target::Pixels, |i| Target::Alpha(usize::try_from(i).unwrap_or(usize::MAX))),
        _ => Target::Pixels,
    }
}

/// The target is an alpha channel or the Quick Mask (no layer involved).
pub fn is_channel_target(p: &Value) -> bool {
    matches!(target_of(p), Target::Alpha(_) | Target::QuickMask)
}

/// The grayscale plane named by an explicit pixel-command target. Unlike the dialog metadata,
/// this also identifies missing targets, so preview dispatch can report the command's error.
pub fn gray_target(p: &Value) -> Option<GraySurface> {
    match target_of(p) {
        Target::Mask => Some(GraySurface::LayerMask),
        Target::FilterMask => Some(GraySurface::FilterMask),
        Target::Alpha(i) => Some(GraySurface::Alpha(i)),
        Target::QuickMask => Some(GraySurface::QuickMask),
        Target::Pixels => None,
    }
}

/// The target is a spot channel: it stores ink but takes tone, as it reads.
pub fn is_spot_target(doc: &Document, p: &Value) -> bool {
    matches!(target_of(p), Target::Alpha(i) if doc.channels.get(i).is_some_and(|c| c.spot.is_some()))
}

/// The grey a colour paints on the inks of a Multichannel document (#17479, #19721, #28466): in the working Gray space
/// of Color Settings (RGB 200,30,30 gives 82 with the default Dot Gain 20 % and 104 with Gray Gamma 2.2; the Spot
/// working space plays no part). A failed conversion keeps the colour.
pub fn multichannel_grey(s: &Session, c: [f32; 4]) -> [f32; 4] {
    use crate::color_cmds::ColorExt;
    let dst = s.color().working(ColorMode::Grayscale);
    let opts = craft_cms::TransformOptions { intent: craft_cms::Intent::RelativeColorimetric, bpc: true, ..Default::default() };
    let Ok(t) = craft_cms::cached(&s.color().working(ColorMode::Rgb), &dst, opts) else { return c };
    let mut out = [0.0f32; 16];
    if t.eval(&[c[0], c[1], c[2]], &mut out).is_err() || !out[0].is_finite() {
        return c;
    }
    let g = out[0].clamp(0.0, 1.0);
    [g, g, g, c[3]]
}

/// Whether `p` targets an ink of a Multichannel document, where a colour paints its [`multichannel_grey`].
pub fn is_multichannel_ink(doc: &Document, p: &Value) -> bool {
    doc.mode == ColorMode::Multichannel && is_spot_target(doc, p)
}

/// The reference flat 8-bit grey level for an RGB colour painted onto a mask or channel of an 8-
/// or 16-bit RGB document (#17704): `0.30 R + 0.59 G + 0.11 B` rounded ties-to-even onto an 8-bit
/// level, so green `0,200,0` writes flat 118, blue `0,0,255` writes 28, red `255,0,0` writes 76,
/// and every neutral grey stays unchanged at the document's precision (and 8-bit stroke
/// dithering preserves exact 8-bit levels).
pub fn mask_rgb_gray(c: [f32; 4]) -> [f32; 4] {
    if c[0] == c[1] && c[1] == c[2] {
        return c;
    }
    let level = ((0.30 * f64::from(c[0]) + 0.59 * f64::from(c[1]) + 0.11 * f64::from(c[2])) * 255.0).round_ties_even();
    let g = (level / 255.0).clamp(0.0, 1.0) as f32;
    [g, g, g, c[3]]
}

/// The grey level the Pencil writes for `c` onto a 16- or 32-bit mask or channel of an RGB document
/// (#28555): the weights of [`mask_rgb_gray`] without its 8-bit rounding (blue 0,0,255 writes 7208 of 65535
/// and 0.1100) and without a gamma step. Neutral greys stay as they are.
pub fn mask_rgb_gray_deep(c: [f32; 4]) -> [f32; 4] {
    if c[0] == c[1] && c[1] == c[2] {
        return c;
    }
    let g = (0.30 * f64::from(c[0]) + 0.59 * f64::from(c[1]) + 0.11 * f64::from(c[2])).clamp(0.0, 1.0) as f32;
    [g, g, g, c[3]]
}

/// Whether the grey a colour paints on the spot channel or ink that `p` targets is known ([`ink_grey`]). A spot channel
/// of a Duotone, a 16-bit CMYK or Lab, or a 32-bit Grayscale, CMYK, Lab or Multichannel document was not measured.
pub fn paints_ink_grey(doc: &Document, p: &Value) -> bool {
    use photocraft_color::SampleType;
    is_spot_target(doc, p)
        && match doc.mode {
            ColorMode::Rgb | ColorMode::Indexed => true,
            ColorMode::Grayscale | ColorMode::Multichannel => doc.depth != SampleType::F32,
            ColorMode::Cmyk | ColorMode::Lab => doc.depth == SampleType::U8,
            _ => false,
        }
}

/// The one grey the colour `c`, as picked, paints on the spot channel or ink that `p` targets (#28466, #28467): the RGB
/// weights in an RGB or Indexed document and the working gray in the others. `None`, the colour stays, on other
/// targets and where [`paints_ink_grey`] says it was not measured.
pub fn ink_grey(s: &Session, p: &Value, c: [f32; 4]) -> Option<[f32; 4]> {
    let doc = &s.active().filter(|st| paints_ink_grey(&st.doc, p))?.doc;
    Some(match doc.mode {
        ColorMode::Rgb | ColorMode::Indexed if doc.depth == photocraft_color::SampleType::U8 => mask_rgb_gray(c),
        ColorMode::Rgb => mask_rgb_gray_deep(c),
        _ => multichannel_grey(s, c),
    })
}

/// Inverts `r` of a channel surface (ink to tone and back).
pub fn invert_region(s: &mut Surface, r: Rect) -> Result<()> {
    let mut v = crate::allocation::read_region(s, r, "inverting a channel")?;
    v.iter_mut().for_each(|x| *x = 1.0 - *x);
    s.try_write_region(r, &v)?;
    Ok(())
}

/// A spot channel or Multichannel ink while a tool paints it (#28466): the channel stores ink (1 = solid), the tools
/// work on its tone (black = full ink), so they paint this copy and [`store`](Self::store) turns the result back.
/// Tiles are turned over as the tool gets to them ([`reach`](Self::reach)): a stroke costs what it covers, not the channel.
pub struct InkTone {
    ink: Surface,
    before: Surface,
    /// The tone the tool paints on.
    pub painted: Surface,
    turned: TurnedTiles,
}

impl InkTone {
    /// The tone of `ink` with no tile turned over yet: the tool must [`reach`](Self::reach) what it reads or writes first,
    /// as every other stored tile reads as blank paper here.
    pub fn lazy(ink: &Surface) -> Result<Self> {
        crate::allocation::checkpoint("painting an ink channel")?;
        let blank: Vec<f32> = ink.default_pixel().into_iter().map(|v| 1.0 - v).collect();
        let before = Surface::with_default(ink.format(), &blank);
        Ok(Self { ink: ink.clone(), painted: before.clone(), before, turned: TurnedTiles::default() })
    }

    /// The tone of the whole channel, for a tool that can read any of it.
    pub fn of(ink: &Surface) -> Result<Self> {
        Self::within(ink, ink.tile_bounds())
    }

    /// The tone of the tiles of `area` only, for a tool that reads and writes nothing outside it.
    /// [`store`](Self::store) must then be given `area` or a part of it.
    pub fn within(ink: &Surface, area: Rect) -> Result<Self> {
        let mut tone = Self::lazy(ink)?;
        tone.reach([area])?;
        Ok(tone)
    }

    /// Turns over the stored tiles under `areas` that are not yet. A tile that can't be read back or allocated is an
    /// error, not invented pixels; the tiles before it stay turned over, and the call can be repeated.
    pub fn reach(&mut self, areas: impl IntoIterator<Item = Rect>) -> Result<()> {
        self.reach_with(areas, || Ok(()))
    }

    pub(crate) fn reach_with(&mut self, areas: impl IntoIterator<Item = Rect>, check: impl Fn() -> Result<()>) -> Result<()> {
        for area in areas {
            // The smaller of the two: the tiles of `area`, or the stored ones it reaches.
            let coords: Vec<_> = if area.tile_count() <= self.ink.tile_count() as u64 {
                area.tiles().collect()
            } else {
                self.ink.tiles().map(|(c, _)| *c).filter(|c| !c.rect().intersect(&area).is_empty()).collect()
            };
            for c in coords {
                check()?;
                if let (Some(tile), None) = (self.ink.tile(c), self.before.tile(c)) {
                    let tile = self.turned.of(&self.before, tile)?;
                    self.before.put_tiles([(c, tile.clone())]);
                    self.painted.put_tiles([(c, tile)]);
                }
            }
        }
        Ok(())
    }

    /// The tone before the tool painted, and the tone it paints on.
    pub fn split(&mut self) -> (&Surface, &mut Surface) {
        (&self.before, &mut self.painted)
    }

    /// An error when the tone the tool started from could not be read back over `area` since `generation`
    /// ([`read_error_generation`](photocraft_raster::spill::read_error_generation)): the tool then painted over
    /// placeholder pixels, so what it painted must be dropped.
    pub fn check_read(&self, area: Rect, generation: u64) -> Result<()> {
        photocraft_raster::spill::check_since(generation)
            .and_then(|()| self.before.region_health(area))
            .map_err(|e| photocraft_raster::AllocationError::ScratchRead(e).into())
    }

    /// Writes the painted tone over `area` into `to`, a copy of the channel, as ink. Only tiles the tool wrote are
    /// touched. A 32-bit sample it left alone goes back as it was stored: turning it over twice can move it by a
    /// rounding step.
    pub fn store(&self, to: &mut Surface, area: Rect) -> Result<()> {
        self.store_with(to, area, || Ok(()))
    }

    pub(crate) fn store_with(&self, to: &mut Surface, area: Rect, check: impl Fn() -> Result<()>) -> Result<()> {
        // Only tiles of `area`: its own tiles when it holds fewer than the channel stores, else the stored ones it reaches,
        // so the cost of a push follows the smaller of the two.
        let stored = self.painted.tile_count() + self.before.tile_count();
        let coords: std::collections::BTreeSet<_> = if area.tile_count() <= stored as u64 {
            area.tiles().collect()
        } else {
            self.painted.tiles().chain(self.before.tiles()).map(|(c, _)| *c).filter(|c| !c.rect().intersect(&area).is_empty()).collect()
        };
        let mut turned = TurnedTiles::default();
        for c in coords {
            check()?;
            let r = c.rect().intersect(&area);
            let (now, was) = (self.painted.tile(c), self.before.tile(c));
            if r.is_empty() || now.map(std::sync::Arc::as_ptr) == was.map(std::sync::Arc::as_ptr) {
                continue;
            }
            if to.format().sample == photocraft_color::SampleType::F32 {
                let (mut out, tone, ink) = (self.painted.try_read_region(r)?, self.before.try_read_region(r)?, self.ink.try_read_region(r)?);
                for ((now, tone), ink) in out.iter_mut().zip(&tone).zip(&ink) {
                    *now = if *now == *tone { *ink } else { 1.0 - *now };
                }
                to.try_write_region(r, &out)?;
            } else if let Some(now) = now {
                to.put_tiles([(c, turned.of(to, now)?)]);
            } else {
                // The tool dropped the tile: it is blank paper, which the channel doesn't store.
                to.take_tiles(c.rect());
            }
        }
        Ok(())
    }
}

/// `s` with the samples of its tiles that reach `area` turned over (ink to tone and back), what its missing tiles read as
/// included. The other tiles are left out, so they read as blank paper: the caller reads nothing outside `area`. A failed
/// read or allocation is an error.
pub fn turned_over_within(s: &Surface, area: Rect) -> Result<Surface> {
    Ok(InkTone::within(s, area)?.before)
}

/// The tone of `area` of an ink channel as straight RGBA8, for a tool that has to look at the canvas before it knows
/// which tiles it paints (the Paint Bucket's flood). Each tile is turned over, read and let go, so no tone tile is kept
/// and only one is held at a time; a tile that can't be read back or allocated is an error, not invented pixels.
pub fn tone_rgba8(ink: &Surface, area: Rect) -> Result<Vec<[u8; 4]>> {
    crate::allocation::checkpoint("painting an ink channel")?;
    let (w, h) = (area.width() as usize, area.height() as usize);
    let mut img = vec![[0u8; 4]; w.saturating_mul(h)];
    let blank: Vec<f32> = ink.default_pixel().into_iter().map(|v| 1.0 - v).collect();
    let paper = Surface::with_default(ink.format(), &blank);
    let mut turned = TurnedTiles::default();
    let mut part = Vec::new();
    for c in area.tiles() {
        let r = c.rect().intersect(&area);
        if r.is_empty() {
            continue;
        }
        // A missing tile reads as the blank paper's default, which is the turned default of the ink.
        let mut one = paper.clone();
        if let Some(tile) = ink.tile(c) {
            turned.0.retain(|k, _| *k == std::sync::Arc::as_ptr(tile) as usize);
            one.put_tiles([(c, turned.of(&paper, tile)?)]);
        }
        let rw = r.width() as usize;
        part.clear();
        part.resize(rw * r.height() as usize, [0u8; 4]);
        one.read_rgba8_into(r, &mut part);
        for (row, from) in part.chunks_exact(rw).enumerate() {
            let at = (r.y0 - area.y0) as usize + row;
            let o = at * w + (r.x0 - area.x0) as usize;
            img[o..o + rw].copy_from_slice(from);
        }
    }
    Ok(img)
}

/// Tiles turned over once each: coordinates that share a tile keep sharing it. The sources outlive the map, so an
/// address (a number, so that a live stroke can move to its thread) stands for one tile.
#[derive(Default)]
struct TurnedTiles(std::collections::HashMap<usize, std::sync::Arc<photocraft_raster::Tile>>);

impl TurnedTiles {
    /// `tile` turned over, for a surface of the format of `like`; an error when `tile` can't be read back from
    /// the scratch disk (its placeholder pixels must not become real ones) or the new tile can't be allocated.
    fn of(&mut self, like: &Surface, tile: &std::sync::Arc<photocraft_raster::Tile>) -> Result<std::sync::Arc<photocraft_raster::Tile>> {
        let key = std::sync::Arc::as_ptr(tile) as usize;
        if let Some(done) = self.0.get(&key) {
            return Ok(done.clone());
        }
        let from = tile.try_bytes().map_err(photocraft_raster::AllocationError::ScratchRead)?;
        let float = like.format().sample == photocraft_color::SampleType::F32;
        let turn = |out: &mut [u8]| {
            if float {
                for (o, v) in out.as_chunks_mut::<4>().0.iter_mut().zip(from.as_chunks::<4>().0) {
                    *o = (1.0 - f32::from_ne_bytes(*v)).to_ne_bytes();
                }
            } else {
                // 255 - v and 65535 - v are the bits turned over.
                for (o, v) in out.iter_mut().zip(from.iter()) {
                    *o = !*v;
                }
            }
        };
        let done = like.try_filled_tile(turn)?;
        self.0.insert(key, done.clone());
        Ok(done)
    }
}

/// The surface a pixel command writes to and whether the layer's transparency is locked.
pub fn target_surface<'a>(doc: &'a mut Document, layer: Option<LayerId>, p: &Value) -> Result<(&'a mut Surface, bool)> {
    match target_of(p) {
        Target::Alpha(i) => {
            let n = doc.channels.len();
            doc.channels.get_mut(i).map(|c| (&mut c.surface, false)).ok_or_else(|| EngineError::Other(format!("no alpha channel {i} (document has {n})")))
        }
        Target::QuickMask => doc.quick_mask.as_mut().map(|c| (&mut c.surface, false)).ok_or_else(|| EngineError::Other("not in Quick Mask mode".into())),
        t => {
            let id = layer.ok_or_else(|| EngineError::Other("no active layer".into()))?;
            let lock = doc.effective_locks(id).transparency && t == Target::Pixels;
            Ok((crate::commands::paint_surface(doc, id, p)?, lock))
        }
    }
}

/// Read the explicitly targeted layer pixels, layer mask, saved channel or Quick Mask.
pub fn read_target_surface<'a>(doc: &'a Document, layer: Option<LayerId>, p: &Value) -> Result<&'a Surface> {
    match target_of(p) {
        Target::Alpha(i) => {
            let n = doc.channels.len();
            doc.channels.get(i).map(|c| &c.surface).ok_or_else(|| EngineError::Other(format!("no alpha channel {i} (document has {n})")))
        }
        Target::QuickMask => doc.quick_mask.as_ref().map(|c| &c.surface).ok_or_else(|| EngineError::Other("not in Quick Mask mode".into())),
        Target::Pixels => {
            let id = layer.ok_or_else(|| EngineError::Other("no active layer".into()))?;
            doc.layer(id).and_then(Layer::surface).ok_or(EngineError::NoLayer(id))
        }
        Target::Mask => {
            let id = layer.ok_or_else(|| EngineError::Other("no active layer".into()))?;
            doc.layer(id).and_then(|l| l.mask.as_ref()).map(|m| &m.surface).ok_or(EngineError::NoLayer(id))
        }
        Target::FilterMask => {
            let id = layer.ok_or_else(|| EngineError::Other("no active layer".into()))?;
            doc.layer(id)
                .and_then(|l| crate::mask_view_cmds::viewed_mask(l, true))
                .map(|m| &m.surface)
                .ok_or_else(|| EngineError::Other("the layer has no filter mask".into()))
        }
    }
}

/// The grayscale surface filters and adjustments edit instead of the layer's pixels (made explicit
/// over the canvas), if the params target one: an alpha channel, the Quick Mask, or the mask of
/// `layer`.
pub(crate) fn channel_surface_for_filter<'a>(doc: &'a mut Document, layer: Option<LayerId>, p: &Value) -> Result<Option<&'a mut Surface>> {
    if target_of(p) == Target::Pixels {
        return Ok(None);
    }
    let b = doc.bounds();
    let (surf, _) = target_surface(doc, layer, p)?;
    materialize(surf, b);
    Ok(Some(surf))
}

/// The fill-key commands (Edit › Fill shortcuts with the foreground, background or history),
/// routed to the Channels panel target like `edit.fill`.
pub const FILL_KEY_IDS: [&str; 5] =
    ["edit.fillForeground", "edit.fillBackground", "edit.fillForegroundPreserve", "edit.fillBackgroundPreserve", "edit.fillHistory"];

/// Commands that edit a targeted layer mask in place of the layer: the Image › Adjustments table,
/// Apply Image, the filters, Edit › Fill and its keys, and Edit › Stroke. A mask target enables them on any layer
/// with a mask, so ⌘I inverts an adjustment layer's mask (#780), Fill fills it (#2456)
/// and Stroke strokes it (#20560) as in Photoshop.
fn edits_mask(id: &str) -> bool {
    id.strip_prefix("image.adjustments.").is_some_and(|kind| crate::adjust_params::default_for(kind, ColorMode::Rgb).is_ok())
        || crate::filters::params_for(id, &Value::Null).is_some()
        || matches!(id, "edit.fill" | "edit.stroke" | "image.applyImage")
        // Copying a targeted mask (#2928).
        || matches!(id, "edit.copy" | "edit.cut" | "edit.clear")
        || FILL_KEY_IDS.contains(&id)
        // Liquify (#10457) and Puppet Warp deform a targeted mask.
        || id == crate::distort_cmds::LIQUIFY
        || id == crate::distort_cmds::PUPPET
}

fn has_mask(s: &Session, p: &Value) -> std::result::Result<(), String> {
    addressed_layer(s, p).and_then(|l| if l.mask.is_some() { Ok(()) } else { Err("the target layer has no layer mask".into()) })
}

/// Filters that work on a layer's pixels only: Lens Correction, Adaptive Wide Angle and Vanishing
/// Point, which Photoshop greys out while a mask or channel is targeted (#10457).
fn refuses_masks(id: &str) -> bool {
    matches!(id, crate::lens_cmds::LENS | crate::lens_cmds::WIDE | crate::vp_cmds::VP)
}

/// The Blur Gallery and Last Filter on the mask of an adjustment layer (#30210): it takes no Blur Gallery filter,
/// and Last Filter where the filter it repeats is available. None for other commands and layers.
fn adjustment_mask_enabled(s: &Session, id: &str, p: &Value) -> Option<std::result::Result<(), String>> {
    let blur_gallery = id.starts_with("filter.blurGallery.");
    if !blur_gallery && id != "filter.lastFilter" || !addressed_layer(s, p).is_ok_and(|l| matches!(l.content, photocraft_doc::LayerContent::Adjustment(_))) {
        return None;
    }
    if blur_gallery {
        return Some(Err("the Blur Gallery is not available on an adjustment layer's mask".into()));
    }
    match crate::filters::last_filter(s) {
        Some((last, _)) => mask_target_enabled(s, &last, p),
        None => Some(Err("no filter applied yet".into())),
    }
}

/// The precondition of `id` for the target in `p` (named by the caller or filled in from the
/// Channels panel), when the target decides it: Lens Correction, Adaptive Wide Angle and Vanishing
/// Point refuse any mask or channel; what edits a smart object's filter mask needs one; and what
/// edits a targeted layer mask (`"target":"mask"`) needs the layer to have a mask, whatever its
/// content (but see [`adjustment_mask_enabled`]), plus an RGB or Grayscale document for the Camera
/// Raw Filter; and Liquify and Camera
/// Raw on an alpha channel or the Quick Mask need that channel, not a pixel layer. None when the
/// command's own precondition applies. Channel Mixer and Hue/Saturation check every target but the
/// filter mask itself, a layer mask included (#14406, #14749).
pub(crate) fn mask_target_enabled(s: &Session, id: &str, p: &Value) -> Option<std::result::Result<(), String>> {
    // Black & White's mode/visibility rule applies only to the resolved pixel target (#14401).
    // A mask or channel named in the call must keep its existing path, even over hidden pixels.
    if id == crate::adjust_cmds::BLACK_WHITE_ID
        && let Some(r) = crate::adjust_cmds::black_white_enabled_with(s, p)
    {
        return Some(r);
    }
    if id == crate::adjust_cmds::PHOTO_FILTER_ID
        && let Some(r) = crate::adjust_cmds::photo_filter_enabled_with(s, p)
    {
        return Some(r);
    }
    // Hue/Saturation refuses a targeted layer mask (#14749).
    if id == crate::adjust_cmds::HUE_SATURATION_ID
        && let Some(r) = crate::adjust_cmds::hue_saturation_enabled_with(s, p)
    {
        return Some(r);
    }
    // Shadows/Highlights refuses some modes, a hidden pixel layer and several layers (#26564).
    if id == crate::adjust_cmds::SHADOWS_HIGHLIGHTS_ID
        && let Some(r) = crate::adjust_cmds::shadows_highlights_enabled_with(s, p)
    {
        return Some(r);
    }
    // Brightness/Contrast refuses a hidden pixel layer, judged on the call's own params so that a
    // channel target or a `"layer"` they name counts, not only the active layer (#14359).
    if id == crate::adjust_cmds::BRIGHTNESS_CONTRAST_ID
        && let Some(r) = crate::adjust_cmds::brightness_contrast_enabled_with(s, p)
    {
        return Some(r);
    }
    if id == crate::adjust_cmds::CHANNEL_MIXER_ID
        && let Some(r) = crate::adjust_cmds::channel_mixer_enabled_with(s, p)
    {
        return Some(r);
    }
    // Posterize greys a 32-bit document and a hidden pixel layer, a named one included (#25893).
    if id == crate::adjust_cmds::POSTERIZE_ID
        && let Some(r) = crate::adjust_cmds::posterize_enabled_with(s, p)
    {
        return Some(r);
    }
    // Color Lookup greys some modes, a layer mask and a hidden pixel layer, a named one included
    // (#14429).
    if id == crate::adjust_cmds::COLOR_LOOKUP_ID
        && let Some(r) = crate::adjust_cmds::color_lookup_enabled_with(s, p)
    {
        return Some(r);
    }
    // Replace Color greys RGB 32-bit, multi-selection and a hidden pixel layer, a named one
    // included (#26054).
    if id == crate::adjust_cmds::REPLACE_COLOR_ID
        && let Some(r) = crate::adjust_cmds::replace_color_enabled_with(s, p)
    {
        return Some(r);
    }
    // Selective Color greys some modes, a layer mask, a single colour channel and a hidden pixel
    // layer (#26545).
    if id == crate::adjust_cmds::SELECTIVE_COLOR_ID
        && let Some(r) = crate::adjust_cmds::selective_color_enabled_with(s, p)
    {
        return Some(r);
    }
    // NTSC Colors and HSB/HSL need every colour channel (#30256, #30244).
    if let Some(r) = crate::filters_ext::colour_target_enabled(s, id, p) {
        return Some(r);
    }
    // Auto Tone and Auto Contrast take any mask or channel, Auto Color none (#30420).
    if let Some(r) = crate::edit_cmds::auto_target_enabled(s, id, p) {
        return Some(r);
    }
    if id == crate::adjust_cmds::VIBRANCE_ID
        && let Some(r) = crate::adjust_cmds::vibrance_enabled_with(s, p)
    {
        return Some(r);
    }
    // Threshold greys a 32-bit document and a hidden pixel layer; masks and channels keep their
    // own checks (#26665).
    if id == crate::adjust_cmds::THRESHOLD_ID
        && let Some(r) = crate::adjust_cmds::threshold_enabled_with(s, p)
    {
        return Some(r);
    }
    match target_of(p) {
        // Photoshop greys these out on a targeted mask or channel, so a target named in the params
        // is refused as one from the Channels panel is (#10457).
        t if t != Target::Pixels && refuses_masks(id) => Some(Err("not available while a mask or channel is targeted".into())),
        // The commands that paint, fill, filter or adjust the filter mask need a smart object with
        // smart filters, not a pixel layer. Paste keeps its own check (something to paste).
        Target::FilterMask if follows_filter_mask(id) && !PASTE_IDS.contains(&id) => {
            Some(addressed_layer(s, p).and_then(crate::smart_cmds::filter_mask_paintable))
        }
        Target::Mask if let Some(r) = adjustment_mask_enabled(s, id, p) => Some(r),
        Target::Mask if edits_mask(id) => Some(has_mask(s, p)),
        // The Camera Raw Filter filters a targeted mask too (#10457), in the document modes it
        // takes on a layer.
        Target::Mask if id == crate::lens_cmds::RAW => Some(has_mask(s, p).and_then(|()| crate::lens_cmds::raw_mode(s))),
        // An alpha channel or the Quick Mask named in the params takes Liquify and the Camera Raw
        // Filter on any layer, as one targeted in the Channels panel does (#10457).
        t @ (Target::Alpha(_) | Target::QuickMask) if id == crate::distort_cmds::LIQUIFY || id == crate::lens_cmds::RAW => {
            let st = s.active()?;
            let exists = match t {
                Target::Alpha(i) => i < st.doc.channels.len(),
                _ => st.doc.quick_mask.is_some(),
            };
            if !exists {
                return Some(Err("the targeted channel doesn't exist".into()));
            }
            Some(if id == crate::lens_cmds::RAW { crate::lens_cmds::raw_mode(s) } else { Ok(()) })
        }
        // Cut takes the area out of the channel itself, so it needs no pixel layer. In Quick Mask it
        // is greyed until something is selected there (#31169).
        Target::Alpha(i) if id == "edit.cut" => {
            Some(if i < s.active()?.doc.channels.len() { Ok(()) } else { Err("the targeted channel doesn't exist".into()) })
        }
        Target::QuickMask if id == "edit.cut" => {
            let doc = &s.active()?.doc;
            Some(match (&doc.quick_mask, &doc.selection) {
                (None, _) => Err("not in Quick Mask mode".into()),
                (_, None) => Err("nothing is selected in the Quick Mask".into()),
                _ => Ok(()),
            })
        }
        // The plain filters (`has_filterable_layer`) judge the target the call runs with, not
        // only the Channels panel's (#17243): an alpha channel or the Quick Mask the call names is
        // filtered on any layer, as one targeted in the panel is, and the layer's pixels it names
        // need a layer that takes the filter even while the panel targets a channel.
        t if crate::filters::is_plain_filter(id) => {
            let st = s.active()?;
            match t {
                Target::Pixels => Some(crate::filters::pixel_layer_filterable(s)),
                Target::Alpha(i) if i < st.doc.channels.len() => Some(Ok(())),
                Target::QuickMask if st.doc.quick_mask.is_some() => Some(Ok(())),
                _ => None,
            }
        }
        // The all-ink filters outside the plain filter table, and the 8-bit Invert and Equalize. Tiles can work without a selected layer (#32178).
        Target::Alpha(i)
            if (is_ink_filter(id) && ink_filter_layer_ready(s, id, p) || ink_adjustment(id) && fans_out_over_inks(s, id, p))
                && s.active().is_some_and(|st| st.channel_view.all_inks && i < st.doc.channels.len()) =>
        {
            Some(Ok(()))
        }
        _ => None,
    }
}

/// The mask receiver resolved by the same layer selector as the eventual edit.
fn addressed_layer<'a>(s: &'a Session, p: &Value) -> std::result::Result<&'a Layer, String> {
    let id = crate::commands::layer_param(s, p).map_err(|e| e.to_string())?;
    s.active().and_then(|st| st.doc.layer(id)).ok_or_else(|| format!("no layer {}", id.0))
}

/// Whether command `id` edits the targeted channel or mask when its params name no `"target"`
/// (filters, adjustments, paint and fill commands); the shell adds its mask target to these.
pub fn follows_target(id: &str) -> bool {
    // Moving the selected pixels (⌘-drag, Move tool) moves the targeted mask's, not the layer's.
    // Moving a layer with its unlinked mask targeted moves the mask alone (`layer.translate`).
    routed(id) || id == "select.float" || id == "layer.translate"
}

/// Whether command `id` edits a smart object's targeted filter mask (`"target":"filterMask"`):
/// every routed command but those that act on the smart object itself while its filter mask is
/// targeted (Edit › Transform, Apply Image, Convert for Smart Filters, Last Filter, Liquify, the
/// lens filters and Vanishing Point, which add a smart filter, the render filters that make a new
/// layer, Desaturate and the Image menu's Auto items), so neither the shell nor the engine sends those the filter mask.
pub fn follows_filter_mask(id: &str) -> bool {
    routed(id)
        && !id.starts_with("edit.transform.")
        && !crate::edit_cmds::is_auto_item(id)
        && !matches!(
            id,
            "image.applyImage"
                | "image.adjustments.desaturate"
                | "filter.vanishingPoint"
                | "filter.render.flame"
                | "filter.render.tree"
                | "filter.render.pictureFrame"
                | "filter.convertForSmartFilters"
                | "filter.lastFilter"
                | crate::distort_cmds::LIQUIFY
                | crate::lens_cmds::LENS
                | crate::lens_cmds::WIDE
                | crate::lens_cmds::RAW
        )
}

/// Edit › Transform's Rotate/Flip presets can turn a targeted vector mask's path (#12283), and
/// `layer.translate` moves an unlinked one alone (#1123).
pub fn follows_vector_mask_target(id: &str) -> bool {
    matches!(
        id,
        "layer.translate"
            | "edit.transform.rotate180"
            | "edit.transform.rotate90Cw"
            | "edit.transform.rotate90Ccw"
            | "edit.transform.flipHorizontal"
            | "edit.transform.flipVertical"
    )
}

/// The paint and retouch tools that follow the targeted channel or mask.
const PAINT_IDS: &[&str] = &[
    "paint.stroke",
    "paint.pencil",
    "paint.bucket",
    "paint.outlineFill",
    "paint.gradient",
    "paint.mixerBrush",
    "paint.cloneStamp",
    "paint.patternStamp",
    "paint.healingBrush",
    "paint.spotHealing",
    "paint.dodge",
    "paint.burn",
    "paint.sponge",
    "paint.blur",
    "paint.sharpen",
    "paint.smudge",
    "paint.historyBrush",
    "paint.artHistoryBrush",
    "paint.redEye",
    "paint.remove",
    "paint.patch",
    "paint.contentAwareMove",
];

/// Pasting into a targeted mask or channel (#1035).
const PASTE_IDS: &[&str] = &["edit.paste", "edit.pasteSpecial.pasteInPlace", "edit.pasteSpecial.pasteInto", "edit.pasteSpecial.pasteOutside"];

/// Commands whose target follows the Channels panel.
pub(crate) fn routed(id: &str) -> bool {
    // An allow-list, not a `paint.` prefix: Symmetry and the Mixer Brush's ⌥-click load
    // (`paint.mixerLoad`) don't edit pixels, so they never follow or refuse a channel target.
    id.starts_with("filter.")
        || id == "edit.stroke"
        || id == "plugin.run"
        || matches!(id, "paint.magicEraser" | "paint.backgroundEraser" | "paint.colorReplacement" | "shape.paint" | "path.fill" | "path.stroke" | "edit.clear" | "edit.cut")
        || id.starts_with("image.adjustments.")
        || matches!(id, "edit.fill" | "image.applyImage")
        || crate::edit_cmds::is_auto_item(id)
        || FILL_KEY_IDS.contains(&id)
        || PAINT_IDS.contains(&id)
        // Pasting into a targeted mask or channel (#1035); Copy takes a targeted mask (#2928).
        // Whole layers pass it by ([`whole_layers_pass_mask`]).
        || id == "edit.copy"
        || PASTE_IDS.contains(&id)
        // Edit › Transform › Rotate/Flip turn a targeted mask or channel (#2835).
        || matches!(
            id,
            "edit.transform.rotate180"
                | "edit.transform.rotate90Cw"
                | "edit.transform.rotate90Ccw"
                | "edit.transform.flipHorizontal"
                | "edit.transform.flipVertical"
        )
}

/// Whether the Remove tool fills the layer's pixels although the layer's mask is the target (#32972). Measured on a
/// pixel layer with its mask thumbnail selected. A mask shown on the canvas (alone in black and white, or as the red
/// overlay over the composite) and the masks of other layer kinds were not measured and stay the target, and so does a
/// mask the call names itself (`"target":"mask"`).
pub fn remove_fills_pixels(s: &Session, params: &Value) -> bool {
    s.active().is_some_and(|st| crate::mask_view_cmds::current(st).is_none())
        && addressed_layer(s, params).is_ok_and(|l| matches!(l.content, photocraft_doc::LayerContent::Raster(_)))
}

/// Whether Copy or Paste acts on whole layers although the active layer's mask is targeted (#22344): Copy without a
/// selection takes the layer with its mask, and Paste and Paste in Place add a clip of whole layers as layers.
/// A new adjustment layer targets its mask, so Copy and Paste there made a white pixel layer. A mask in the mask view
/// (⌥-click, or as an overlay) stays the target, and so does any mask in a document without ordinary layers. The UI
/// also keeps a mask that is the picture only because every colour channel is off as the target (`with_mask_target`).
pub fn whole_layers_pass_mask(s: &Session, id: &str) -> bool {
    let whole_layers = |st: &&crate::DocState| crate::layer_copy_cmds::layered(st.doc.mode) && crate::mask_view_cmds::current(st).is_none();
    let Some(st) = s.active().filter(whole_layers) else { return false };
    match id {
        "edit.copy" => crate::edit_cmds::copies_whole_layers(st),
        "edit.paste" | "edit.pasteSpecial.pasteInPlace" => s.clipboard.as_ref().is_some_and(|clip| clip.layers.is_some()),
        _ => false,
    }
}

/// Fill in `"target"` from the targeted channel (or Quick Mask mode) when the caller gave none.
pub fn inject_target(s: &Session, id: &str, mut params: Value) -> Value {
    // Every ink targeted: the canvas and the Fill dialog send the first ink's target, as for the brushes
    // (`ink_fan_out`). Fill writes every ink through the composite, so that target is the composite for it;
    // so does the Eraser, which writes the background's grey into every ink itself (#17684).
    if (id == "edit.fill" || erases_every_ink(id, &params)) && names_first_ink_while_all_are_targeted(s, &params) {
        if let Value::Object(m) = &mut params {
            m.remove("target");
        }
        return params;
    }
    // Transform presets resolve named layers and panel targets in `channel_transform::command_params`.
    if id.starts_with("edit.transform") {
        return params;
    }
    let plane_move = id == "layer.translate" && params.get("layer").is_none_or(Value::is_null) && edits_channel(s);
    if !(routed(id) || plane_move) || params.get("target").is_some() {
        return params;
    }
    let Some(st) = s.active() else { return params };
    // Every ink targeted: the commands that don't fan out over the plates see the composite, as they did before.
    if st.channel_view.all_inks && st.doc.mode == ColorMode::Multichannel && !fans_out_over_inks(s, id, &params) {
        return params;
    }
    let t = match st.channel_view.target {
        ChannelTarget::Alpha(i) if i < st.doc.channels.len() => json!({ "channel": i }),
        ChannelTarget::Composite if st.channel_view.quick_mask_takes_composite(&st.doc) => json!("quickMask"),
        ChannelTarget::LayerMask if id == "paint.remove" && remove_fills_pixels(s, &params) => return params,
        ChannelTarget::LayerMask if whole_layers_pass_mask(s, id) => return params,
        ChannelTarget::LayerMask => json!("mask"),
        ChannelTarget::Color(_) if crate::mask_view_cmds::current(st).is_some_and(|v| v.filter) => {
            if !follows_filter_mask(id) {
                return params;
            }
            json!("filterMask")
        }
        ChannelTarget::Color(_) if crate::mask_view_cmds::current(st).is_some() => json!("mask"),
        ChannelTarget::Color(_) => match crate::color_channels::selected(s).filter(|c| c.len() > 1) {
            Some(c) => c.params(),
            None => return params,
        },
        // Viewing the active layer's mask (⌥-click): pixel commands edit the mask.
        // A shown filter mask takes only the commands that edit it; the rest act on the smart object.
        ChannelTarget::Composite if crate::mask_view_cmds::current(st).is_some_and(|v| v.filter) => {
            if !follows_filter_mask(id) {
                return params;
            }
            json!("filterMask")
        }
        ChannelTarget::Composite if crate::mask_view_cmds::current(st).is_some() => json!("mask"),
        ChannelTarget::VectorMask if follows_vector_mask_target(id) => json!("vectorMask"),
        _ => return params,
    };
    match params {
        Value::Object(mut m) => {
            m.insert("target".into(), t);
            Value::Object(m)
        }
        _ => json!({ "target": t }),
    }
}

pub(crate) fn ink_adjustment(id: &str) -> bool {
    matches!(id, "image.adjustments.invert" | "image.adjustments.equalize")
}

/// The commands that run once per ink plate while every ink of a Multichannel document is
/// targeted (#19850): the brush-style paint tools, which have no composite behaviour there (the Art History Brush keeps its own refusal),
/// the filters of [`INK_FILTERS`] and two 8-bit adjustments. Every
/// other command keeps treating that target as the composite: Edit › Fill writes its grey into
/// every ink itself (#17479, and refuses 16- and 32-bit), and the other filters, other adjustments and Clear
/// stay refused on the empty Background row until a channel is picked
/// (`pixel_edits_of_the_background_are_refused_and_the_inks_stay`).
fn fans_out_over_inks(s: &Session, id: &str, params: &Value) -> bool {
    // The Art History Brush paints only into one channel or all default channels and answers with its own alert while every ink is targeted (#18510).
    PAINT_IDS.contains(&id) && id != "paint.artHistoryBrush" && !erases_every_ink(id, params)
        || filters_every_ink(s, id, params)
        || ink_adjustment(id) && s.active().is_some_and(|st| st.doc.depth == photocraft_color::SampleType::U8 && st.doc.is_multichannel_inks_only())
}

/// The filters that run on every ink of a Multichannel document without a channel picked first (#27246; the distort
/// filters #32320 #31824 #31940 #32058 #32489 #32488; Trace Contour, Emboss, Unsharp Mask, Offset, Mosaic, Facet and
/// Fragment #32294 #29783 #32391 #31299 #31133 #30224; Pointillize #31670; Minimum, Maximum, Median and Dust & Scratches #30897 #30779
/// #30823 #29597; Wind #32467; Clouds and Difference Clouds #30235; Tiles #32178). For membership including tone
/// filters, use [`is_ink_filter`].
pub const INK_FILTERS: [&str; 30] = [
    "filter.blur.boxBlur",
    "filter.blur.gaussianBlur",
    "filter.blur.motionBlur",
    "filter.blur.radialBlur",
    "filter.blur.shapeBlur",
    "filter.blur.surfaceBlur",
    "filter.distort.displace",
    "filter.distort.pinch",
    "filter.distort.ripple",
    "filter.distort.shear",
    "filter.distort.spherize",
    "filter.distort.twirl",
    "filter.distort.wave",
    "filter.distort.zigZag",
    "filter.other.offset",
    "filter.pixelate.facet",
    "filter.pixelate.fragment",
    "filter.pixelate.mosaic",
    "filter.pixelate.pointillize",
    "filter.render.clouds",
    "filter.render.differenceClouds",
    "filter.sharpen.unsharpMask",
    "filter.stylize.emboss",
    "filter.stylize.tiles",
    "filter.stylize.traceContour",
    "filter.stylize.wind",
    "filter.noise.dustAndScratches",
    "filter.noise.median",
    "filter.other.maximum",
    "filter.other.minimum",
];

/// These filters use the tone of even a lone ink when the composite is targeted (#30266).
pub fn ink_tone_filter(id: &str) -> bool {
    matches!(id, "filter.stylize.findEdges" | "filter.stylize.solarize")
}

/// Membership shared by dispatch and previews. Keep the original public array type.
pub fn is_ink_filter(id: &str) -> bool {
    ink_tone_filter(id) || INK_FILTERS.contains(&id)
}

fn targets_all_inks(s: &Session, id: &str) -> bool {
    is_ink_filter(id)
        && s.active().is_some_and(|st| {
            st.channel_view.all_inks && st.doc.is_multichannel_inks_only() && (st.doc.depth == photocraft_color::SampleType::U8 || !ink_tone_filter(id))
        })
}

/// Tiles edits each plate without a layer unless the call addresses one explicitly (#32178).
fn ink_filter_layer_ready(s: &Session, id: &str, params: &Value) -> bool {
    id == "filter.stylize.tiles" && params.get("layer").is_none_or(Value::is_null) || addressed_layer(s, params).is_ok()
}

/// Whether filter `id` runs on every ink of the active document. The target must be every ink,
/// the image must be in the inks alone, and any required layer must exist. Displace also needs
/// a map other than the active document, which each ink would change for the next.
pub(crate) fn filters_every_ink(s: &Session, id: &str, params: &Value) -> bool {
    targets_all_inks(s, id) && ink_filter_layer_ready(s, id, params) && !crate::filters_ext::maps_by_active_document(s, params)
}

/// Why one of [`INK_FILTERS`] is refused while every ink is targeted, for its preview, which would
/// otherwise show the first ink alone.
pub fn ink_filter_refusal(s: &Session, id: &str, params: &Value) -> Option<String> {
    if targets_all_inks(s, id) && !filters_every_ink(s, id, params) { s.disabled_reason_with(id, params) } else { None }
}

/// An Eraser stroke (`paint.stroke` or `paint.pencil` with `"erase": true`): with every ink targeted it
/// takes the composite target, where it writes the background colour's grey into each ink and refuses
/// Symmetry, Build-up, `fill` and 16-bit (#17684), instead of erasing each plate as a single channel.
fn erases_every_ink(id: &str, params: &Value) -> bool {
    matches!(id, "paint.stroke" | "paint.pencil") && params.get("erase").and_then(Value::as_bool) == Some(true)
}

/// Whether `params` name the first ink as their target while every ink of a Multichannel document is targeted: the
/// target the panels and canvas send then.
fn names_first_ink_while_all_are_targeted(s: &Session, params: &Value) -> bool {
    let Some(st) = s.active() else { return false };
    let ChannelTarget::Alpha(first) = st.channel_view.target else { return false };
    st.channel_view.all_inks
        && st.doc.mode == ColorMode::Multichannel
        && params.get("target").and_then(|t| t.get("channel")).and_then(Value::as_u64) == Some(first as u64)
}

/// The ink plates a pixel command runs on, one after the other, when every ink of a Multichannel
/// document is targeted (#19850): the engine's real target there is all of them, as it is every
/// colour channel while the composite is targeted in RGB. `None` for any other target, for a
/// call that names a different one, and for commands that don't paint on the plates (see
/// [`fans_out_over_inks`]).
pub(crate) fn ink_fan_out(s: &Session, id: &str, params: &Value) -> Option<Vec<usize>> {
    let st = s.active()?;
    if !st.channel_view.all_inks || st.doc.mode != ColorMode::Multichannel || !fans_out_over_inks(s, id, params) {
        return None;
    }
    if params.get("list").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    // No target, or the one the panel and canvas send for the first ink.
    let ChannelTarget::Alpha(first) = st.channel_view.target else { return None };
    match params.get("target") {
        None | Some(Value::Null) => {}
        // Filters and adjustments that explicitly name the first ink mean it alone.
        Some(t) if !is_ink_filter(id) && !ink_adjustment(id) && t.get("channel").and_then(Value::as_u64) == Some(first as u64) => {}
        Some(_) => return None,
    }
    let inks: Vec<usize> = st.doc.channels.iter().enumerate().filter(|(_, c)| c.spot.is_some()).map(|(i, _)| i).collect();
    (inks.len() > 1 || inks.len() == 1 && ink_tone_filter(id)).then_some(inks)
}

/// The alpha channel a stroke with `params` paints besides the colour channels (#28560): the one targeted
/// with them, when the call names no other target or layer. The canvas sends the colour target it shows.
pub fn joint_alpha_of_stroke(s: &Session, params: &Value) -> Option<usize> {
    let st = s.active()?;
    let alpha = joint_alpha(st)?;
    let same_target = target_of(params) == Target::Pixels
        && crate::color_channels::target(s, params).is_ok_and(|colors| colors == crate::color_channels::selected(s))
        && !params.get("target").is_some_and(|t| t.as_str().is_some_and(|name| name != "pixels"));
    let same_layer = crate::commands::layer_param(s, params).ok() == st.active_layer;
    (same_target && same_layer).then_some(alpha)
}

/// The smart object whose filter mask command `id` with `params` edits (`"target":"filterMask"`):
/// its `"layer"` param, else the active layer. None for a command that doesn't edit the filter
/// mask, so moving the smart object doesn't re-render its filters.
pub(crate) fn filter_mask_layer(s: &Session, id: &str, params: &Value) -> Option<LayerId> {
    if target_of(params) != Target::FilterMask || !follows_filter_mask(id) {
        return None;
    }
    crate::commands::layer_param(s, params).ok()
}

/// The colour channel pixel commands are limited to, if a single colour channel is targeted.
pub fn color_restriction(s: &Session, id: &str, params: &Value) -> Option<crate::color_channels::Restriction> {
    if id.starts_with("edit.transform") || !routed(id) || is_channel_target(params) || crate::commands::is_mask_target(params) {
        return None;
    }
    // Native plane implementations already write only the selected encoded samples. Avoid a
    // second full-layer restore pass after these commands (painting still needs the guard).
    if id.strip_prefix("image.adjustments.").is_some_and(|kind| crate::adjust_params::default_for(kind, ColorMode::Rgb).is_ok())
        || crate::filters::params_for(id, params).is_some()
        || crate::edit_cmds::is_auto_item(id)
    {
        return None;
    }
    let colors = crate::color_channels::target(s, params).ok().flatten()?;
    let layer = crate::commands::layer_param(s, params).ok()?;
    Some(crate::color_channels::Restriction { colors, layer })
}

/// After a pixel edit with colour channel `k` targeted, put the other channels (and the layer's
/// transparency) of layer `id` back as they were. Only changed tiles are touched.
pub fn restrict_to_color(before: &Document, after: &mut Document, id: LayerId, colors: crate::color_channels::ColorChannels) -> Result<()> {
    let Some(old) = before.layer(id).and_then(Layer::surface) else { return Ok(()) };
    let Some(new) = after.layer_mut(id).and_then(Layer::surface_mut) else { return Ok(()) };
    let extent = before.bounds().union(&old.content_bounds()).union(&new.content_bounds());
    crate::color_channels::restrict_surface_in(old, new, colors, extent)
}

/// The Move tool with colour channel `k` targeted (#6068): shift that channel of layer `id` by
/// (`dx`, `dy`) and leave the other channels and the layer's transparency where they are, as
/// Photoshop moves one channel. Where the channel moves away from it takes the background colour's
/// value for it, as Clear does with a channel targeted (#2720). Shifted samples may extend past
/// the original content; transparency and other components remain stationary.
pub fn move_color_channel(doc: &mut Document, id: LayerId, k: usize, dx: i32, dy: i32, background: [f32; 4]) -> Result<()> {
    let count = doc.layer(id).and_then(Layer::surface).map_or_else(|| color_count(doc), |s| s.format().mode.color_channels());
    let colors = crate::color_channels::ColorChannels::from_indices([k], count)?;
    move_color_channels(doc, id, colors, dx, dy, background)
}

/// Shift a native colour set in one tile pass, preserving every other encoded sample.
pub fn move_color_channels(
    doc: &mut Document,
    id: LayerId,
    colors: crate::color_channels::ColorChannels,
    dx: i32,
    dy: i32,
    background: [f32; 4],
) -> Result<()> {
    move_color_channels_wrapping(doc, id, colors, dx, dy, background, None)
}

/// The same native Move with Pattern Preview's canvas wrapping. Samples already outside
/// the canvas stay put, matching whole-layer wrapping; transparency never moves with them.
pub fn move_color_channels_wrapping(
    doc: &mut Document,
    id: LayerId,
    colors: crate::color_channels::ColorChannels,
    dx: i32,
    dy: i32,
    background: [f32; 4],
    wrap: Option<Rect>,
) -> Result<()> {
    let generation = photocraft_raster::spill::read_error_generation();
    crate::channel_transform::retry_capture(doc)?;
    let result = move_color_channels_inner(doc, id, colors, dx, dy, background, wrap);
    crate::channel_transform::check_capture(doc, generation)?;
    result
}

fn move_color_channels_inner(
    doc: &mut Document,
    id: LayerId,
    colors: crate::color_channels::ColorChannels,
    dx: i32,
    dy: i32,
    background: [f32; 4],
    wrap: Option<Rect>,
) -> Result<()> {
    if let Some(tile) = wrap {
        if tile.is_empty() {
            return Err(bad("layer.translate", "a wrapping channel move requires a nonempty canvas"));
        }
        color_move_destination(tile, 0, 0)?;
    }
    if (dx != 0 || dy != 0) && doc.selection.is_some() {
        return crate::channel_transform::channel_move::MoveTarget::Color(id, colors).apply(doc, (dx, dy), background, wrap, false);
    }
    let space = photocraft_compose::cmyk_space(doc);
    let surf = crate::commands::paint_surface(doc, id, &Value::Null)?;
    let fmt = surf.format();
    if colors.indices().any(|k| k >= fmt.mode.color_channels()) {
        return Err(EngineError::Other("colour channel index is out of range".into()));
    }
    if let Some(tile) = wrap {
        crate::channel_transform::validate_area(tile.union(&photocraft_compose::bounds::content_bounds(surf)))?;
        let source = surf.clone();
        let mut moved = crate::layer_multi_cmds::wrap_surface(&source, dx, dy, tile);
        crate::color_channels::restrict_surface(&source, &mut moved, colors)?;
        *surf = moved;
        return Ok(());
    }
    let area = surf.content_bounds();
    if area.is_empty() || (dx == 0 && dy == 0) {
        return Ok(());
    }
    let destination = color_move_destination(area, dx, dy)?;
    let work = area.union(&destination);
    let native = photocraft_color::convert::with_cmyk_space(space.as_ref(), || from_rgba(&fmt, background));
    let bpp = fmt.bytes_per_pixel();
    let bytes = fmt.sample.bytes();
    let offsets: Vec<_> = colors.indices().map(|k| k * bytes).collect();
    let mut encoded = [0u8; 20];
    let pixel = encoded.get_mut(..bpp).ok_or_else(|| bad("layer.translate", "invalid pixel format"))?;
    photocraft_raster::encode_pixel(&fmt, &native, pixel);
    let fill = pixel;
    // The snapshot keeps source samples intact while changed tiles copy on write. Work a tile at
    // a time so a large channel move never needs two full-document pixel buffers.
    let source = surf.clone();
    for tile in work.tiles() {
        let tile_rect = tile.rect();
        let r = tile_rect.intersect(&destination);
        let cleared = tile_rect.intersect(&area);
        if r.is_empty() && cleared.is_empty() {
            continue;
        }
        // Widen before subtracting: a hostile command may provide i32::MIN as an offset.
        let sx0 = (i64::from(r.x0) - i64::from(dx)).max(i64::from(area.x0));
        let sy0 = (i64::from(r.y0) - i64::from(dy)).max(i64::from(area.y0));
        let sx1 = (i64::from(r.x1) - i64::from(dx)).min(i64::from(area.x1));
        let sy1 = (i64::from(r.y1) - i64::from(dy)).min(i64::from(area.y1));
        let shifted = if sx0 < sx1 && sy0 < sy1 {
            let src = Rect::new(sx0 as i32, sy0 as i32, sx1 as i32, sy1 as i32);
            Some((src, source.try_to_interleaved(src)?))
        } else {
            None
        };
        let mut data = surf.try_tile_mut(tile)?.bytes_mut();
        let tile_width = photocraft_geom::TILE_SIZE as usize;
        let width = cleared.width() as usize;
        for y in cleared.y0..cleared.y1 {
            let base = (((y - tile_rect.y0) as usize) * tile_width + (cleared.x0 - tile_rect.x0) as usize) * bpp;
            let row = data.get_mut(base..base + width * bpp).ok_or_else(|| bad("layer.translate", "missing destination row"))?;
            for &offset in &offsets {
                let end = offset + bytes;
                let value = fill.get(offset..end).ok_or_else(|| bad("layer.translate", "missing background component"))?;
                for pixel in row.chunks_exact_mut(bpp) {
                    pixel.get_mut(offset..end).ok_or_else(|| bad("layer.translate", "missing colour component"))?.copy_from_slice(value);
                }
            }
        }
        if let Some((src, values)) = shifted {
            let sw = src.width() as usize;
            let ox = (sx0 + i64::from(dx) - i64::from(tile_rect.x0)) as usize;
            let oy = (sy0 + i64::from(dy) - i64::from(tile_rect.y0)) as usize;
            for (y, row) in values.chunks_exact(sw * bpp).enumerate() {
                let base = ((oy + y) * tile_width + ox) * bpp;
                let dest = data.get_mut(base..base + sw * bpp).ok_or_else(|| bad("layer.translate", "missing shifted destination row"))?;
                for &offset in &offsets {
                    let end = offset + bytes;
                    for (pixel, from) in dest.chunks_exact_mut(bpp).zip(row.chunks_exact(bpp)) {
                        let sample = from.get(offset..end).ok_or_else(|| bad("layer.translate", "missing source component"))?;
                        pixel.get_mut(offset..end).ok_or_else(|| bad("layer.translate", "missing destination component"))?.copy_from_slice(sample);
                    }
                }
            }
        }
    }
    surf.prune();
    Ok(())
}

/// Validate native Move reach and the complete writeback area before either preview or edit.
pub fn color_move_destination(area: Rect, dx: i32, dy: i32) -> Result<Rect> {
    crate::channel_transform::validate_area(area)?;
    let shifted = |value: i32, offset: i32| value.checked_add(offset).ok_or_else(|| bad("layer.translate", "channel move coordinates are out of range"));
    let destination = Rect::new(shifted(area.x0, dx)?, shifted(area.y0, dy)?, shifted(area.x1, dx)?, shifted(area.y1, dy)?);
    if [area.x0, area.y0, area.x1, area.y1, destination.x0, destination.y0, destination.x1, destination.y1]
        .iter()
        .any(|v| i64::from(*v).unsigned_abs() > 1 << 28)
    {
        return Err(bad("layer.translate", "channel move coordinates are out of range"));
    }
    crate::channel_transform::validate_area(area.union(&destination))?;
    Ok(destination)
}

/// Clear (Delete) with colour channel `k` of layer `id` targeted (#2720): fill the selected area
/// (or the canvas) of that channel only with the background colour's value for it, as Photoshop
/// does. A channel has no transparency of its own, so the other channels and the layer's alpha
/// stay; partly selected pixels blend.
pub(crate) fn clear_color_channel(doc: &mut Document, id: LayerId, k: usize, background: [f32; 4]) -> Result<()> {
    fill_color_channel(doc, id, k, background, false)
}

/// [`clear_color_channel`] for Cut: a fully transparent pixel keeps its stored colour, because the
/// copy Cut makes doesn't hold it.
pub(crate) fn cut_color_channel(doc: &mut Document, id: LayerId, k: usize, background: [f32; 4]) -> Result<()> {
    fill_color_channel(doc, id, k, background, true)
}

fn fill_color_channel(doc: &mut Document, id: LayerId, k: usize, background: [f32; 4], keep_empty: bool) -> Result<()> {
    let canvas = doc.bounds();
    let sel = doc.selection.clone();
    let area = sel.as_ref().map_or(canvas, |m| m.content_bounds().intersect(&canvas));
    let surf = crate::commands::paint_surface(doc, id, &Value::Null)?;
    let fmt = surf.format();
    let n = fmt.channels();
    // The background colour in the layer's colour model, so `k` picks the right component.
    let Some(v) = from_rgba(&fmt, [background[0], background[1], background[2], 1.0]).get(k).copied().filter(|_| k < n) else {
        return Err(EngineError::Other(format!("no colour channel {k} in this layer")));
    };
    if area.is_empty() {
        return Ok(());
    }
    let cover =
        sel.as_ref().map(|m| crate::allocation::read_region(m, area, "clearing a channel selection").map(|v| (v, m.format().channels().max(1)))).transpose()?;
    let mut px = crate::allocation::read_region(surf, area, "clearing a channel")?;
    for (i, p) in px.chunks_exact_mut(n).enumerate() {
        if keep_empty && crate::channel_clip::pixel_opacity(p, fmt.alpha) <= 0.0 {
            continue;
        }
        let w = cover.as_ref().map_or(1.0, |(m, mk)| m.get(i * mk).copied().unwrap_or(0.0));
        if let Some(c) = p.get_mut(k) {
            *c += (v - *c) * w.clamp(0.0, 1.0);
        }
    }
    surf.try_write_region(area, &px)?;
    surf.prune();
    Ok(())
}

/// The alpha channel or Quick Mask the Channels panel targets, as `"target"` params: Clear
/// (Delete) fills it instead of the layer (#2734).
pub(crate) fn targeted_channel(s: &Session) -> Option<Value> {
    let st = s.active()?;
    // In Multichannel, the composite is represented by the first ink plus `all_inks`.
    // Clear and transform callers must keep their ordinary composite/layer semantics here.
    if st.channel_view.all_inks && st.doc.mode == ColorMode::Multichannel {
        return None;
    }
    let t = match st.channel_view.target {
        ChannelTarget::Alpha(i) if i < st.doc.channels.len() => json!({ "channel": i }),
        ChannelTarget::Composite if st.channel_view.quick_mask_takes_composite(&st.doc) => json!("quickMask"),
        _ => return None,
    };
    Some(json!({ "target": t }))
}

/// Clear (Delete) with an alpha channel or the Quick Mask targeted (`target` from
/// [`targeted_channel`]): fill the selected area (or the canvas) of it with the background colour,
/// as gray, as Photoshop does. Partly selected pixels blend. A spot channel or ink takes it as tone:
/// black clears to full ink (#28466).
pub(crate) fn clear_channel(doc: &mut Document, target: &Value, background: [f32; 4]) -> Result<()> {
    let canvas = doc.bounds();
    let sel = doc.selection.clone();
    let area = sel.as_ref().map_or(canvas, |m| m.content_bounds().intersect(&canvas));
    if area.is_empty() {
        return Ok(());
    }
    let [r, g, b, _] = background;
    let color = if is_spot_target(doc, target) { [1.0 - r, 1.0 - g, 1.0 - b, 1.0] } else { [r, g, b, 1.0] };
    let (surf, _) = target_surface(doc, None, target)?;
    crate::pixel_fill::fill_color(surf, area, color, sel.as_ref())
}

/// Whether a filter would edit a mask or channel instead of the layer's pixels: a targeted layer
/// mask, alpha channel or Quick Mask (what [`inject_target`] adds to a filter's params). Photoshop
/// greys out Lens Correction, Adaptive Wide Angle and Vanishing Point then (#10457). A set of
/// colour channels is still the layer's pixels.
pub(crate) fn filters_target_a_channel(s: &Session) -> bool {
    target_of(&inject_target(s, "filter.liquify", Value::Null)) != Target::Pixels
}

/// The active document targets an alpha channel or is in Quick Mask mode, so pixel commands
/// work without a pixel layer. With every ink of a Multichannel document targeted (#19850) it is
/// `false`: that target is the composite for the commands that don't fan out over the plates, and
/// the empty Background still refuses them.
pub fn edits_channel(s: &Session) -> bool {
    s.active().is_some_and(|st| {
        st.channel_view.quick_mask_targeted(&st.doc)
            || !st.channel_view.all_inks && matches!(st.channel_view.target, ChannelTarget::Alpha(i) if i < st.doc.channels.len())
    })
}

/// Target the active layer's mask, as clicking its thumbnail does.
pub fn target_layer_mask(s: &mut Session) {
    target(s, ChannelTarget::LayerMask);
}

/// Target the layers and show every colour channel, as clicking the composite row does.
pub fn target_composite(s: &mut Session) {
    target(s, ChannelTarget::Composite);
}

/// Make `t` the edit target and show it the way Photoshop does when its row is clicked.
pub(super) fn target(s: &mut Session, t: ChannelTarget) {
    if let Some(st) = s.active_mut() {
        let colors = color_count(&st.doc);
        let n = st.doc.channels.len();
        let quick = st.doc.quick_mask.is_some();
        // A Multichannel document's only channel stands in for the composite it doesn't have (#28411). In Quick
        // Mask the composite target is the Quick Mask row.
        let lone = is_lone_channel(&st.doc);
        let t = if lone && !quick && t == ChannelTarget::Composite { ChannelTarget::Alpha(0) } else { t };
        let show_inks = t == ChannelTarget::Composite && st.doc.mode == ColorMode::Multichannel && st.doc.quick_mask.is_none();
        let first_ink = show_inks.then(|| st.doc.channels.iter().position(|channel| channel.spot.is_some())).flatten();
        let keep_ink_visibility = st.doc.mode == ColorMode::Multichannel && st.doc.quick_mask.is_some();
        let ink_visibility = if show_inks { st.doc.channels.iter().map(|channel| channel.spot.is_some()).collect() } else { Vec::new() };
        let icon = if t == ChannelTarget::Composite { st.active_layer } else { None };
        let hide_quick_mask = super::view::hides_quick_mask(&st.doc, t);
        let v = &mut st.channel_view;
        v.leave_alpha_target();
        if hide_quick_mask {
            v.hide_quick_mask_for_alpha();
        }
        v.target = first_ink.map_or(t, ChannelTarget::Alpha);
        v.all_inks = first_ink.is_some();
        v.joint_alpha = None;
        v.selected_colors.clear();
        v.adjustment_icon = icon;
        match t {
            // Like clicking RGB in Photoshop: the alpha overlays go away with their eyes.
            ChannelTarget::Composite => {
                v.layer_mask = None;
                v.color_hidden.clear();
                // A Quick Mask row uses Composite without replacing the suspended ink view.
                if !keep_ink_visibility {
                    v.alpha_visible = ink_visibility;
                }
            }
            ChannelTarget::LayerMask | ChannelTarget::VectorMask => v.color_hidden.clear(),
            ChannelTarget::Color(k) => {
                v.layer_mask = None;
                v.color_hidden = (0..colors).map(|c| c != k).collect();
                v.alpha_visible.clear();
            }
            // Picking the only channel in Quick Mask leaves both rows' eyes alone and keeps the ink in colour
            // under the overlay: the colour planes have no rows here, so none stays hidden.
            ChannelTarget::Alpha(_) if lone && quick => v.color_hidden.clear(),
            ChannelTarget::Alpha(i) => v.target_alpha_alone(i, n, colors),
        }
    }
    fix_view_now(s);
    s.set_tools_mask_target(t == ChannelTarget::LayerMask);
}

fn parse_target(s: &Session, p: &Value, cmd: &str) -> Result<ChannelTarget> {
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    match p.get("channel").map_or(Some(ChanRef::Composite), |v| parse_ref(v, doc)) {
        Some(ChanRef::Composite) => Ok(ChannelTarget::Composite),
        Some(ChanRef::Color(k)) if k < color_count(doc) && color_count(doc) > 1 => Ok(ChannelTarget::Color(k)),
        Some(ChanRef::Alpha(i)) if i < doc.channels.len() => Ok(ChannelTarget::Alpha(i)),
        Some(ChanRef::LayerMask) => {
            let active = crate::active_layer_of(s).map_err(|e| bad(cmd, e))?;
            if active.mask.is_none() {
                return Err(bad(cmd, "the active layer has no layer mask"));
            }
            Ok(ChannelTarget::LayerMask)
        }
        Some(ChanRef::VectorMask) => {
            let active = crate::active_layer_of(s).map_err(|e| bad(cmd, e))?;
            if active.vector_mask.is_none() {
                return Err(bad(cmd, "the active layer has no vector mask"));
            }
            Ok(ChannelTarget::VectorMask)
        }
        _ => Err(bad(cmd, "`channel` must be \"composite\", \"mask\", \"vectorMask\", a colour channel name or an alpha channel")),
    }
}

/// Whether `t` can be added to (or taken out of) the current target, as Shift-click asks: a colour channel
/// always; the composite and an alpha channel only together with each other or with colour channels, on the
/// Background (#28560). Otherwise a Shift-click targets the clicked row alone.
pub fn can_extend_target(st: &DocState, t: ChannelTarget) -> bool {
    match (t, st.channel_view.target) {
        (ChannelTarget::Color(_), _) => true,
        (ChannelTarget::Composite, ChannelTarget::Alpha(i)) => can_join_colors(st, i),
        (ChannelTarget::Composite, _) => joint_alpha(st).is_some(),
        (ChannelTarget::Alpha(i), ChannelTarget::Composite | ChannelTarget::Color(_)) => {
            can_join_colors(st, i) && joint_alpha(st).is_none_or(|joint| joint == i)
        }
        _ => false,
    }
}

/// Add `t` to the targeted channels, or take it out when it is one of them.
fn extend_target(s: &mut Session, t: ChannelTarget, count: usize) -> Result<Value> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    if !can_extend_target(st, t) {
        return Err(bad(
            "channel.target",
            "only colour channels can be selected together, or one alpha channel with them while the Background of an RGB or Lab document is active",
        ));
    }
    let view = &st.channel_view;
    let mut alpha = match view.target {
        ChannelTarget::Alpha(i) => Some(i).filter(|i| can_join_colors(st, *i)),
        _ => joint_alpha(st),
    };
    let mut indices: Vec<usize> = match crate::color_channels::selected(s) {
        Some(colors) => colors.indices().collect(),
        None if view.target == ChannelTarget::Composite => (0..count).collect(),
        None => Vec::new(),
    };
    match t {
        ChannelTarget::Alpha(i) => alpha = if alpha == Some(i) { None } else { Some(i) },
        ChannelTarget::Color(k) if !indices.contains(&k) => indices.push(k),
        // The last targeted channel stays.
        ChannelTarget::Color(k) if indices.len() > 1 || alpha.is_some() => indices.retain(|i| *i != k),
        ChannelTarget::Composite if indices.len() == count => indices.clear(),
        ChannelTarget::Composite => indices = (0..count).collect(),
        _ => {}
    }
    if let (true, Some(i)) = (indices.is_empty(), alpha) {
        target(s, ChannelTarget::Alpha(i));
        return Ok(list(s));
    }
    target_colors(s, crate::color_channels::ColorChannels::from_indices(indices, count)?, count);
    if let (Some(i), Some(st)) = (alpha, s.active_mut()) {
        st.channel_view.joint_alpha = Some(i);
        st.channel_view.set_alpha_visible(i, true);
        touch(st);
    }
    Ok(list(s))
}

/// Target a set of colour channels; all of them are the composite.
fn target_colors(s: &mut Session, colors: crate::color_channels::ColorChannels, count: usize) {
    if colors.len() == count {
        target(s, ChannelTarget::Composite);
    } else if let Some(first) = colors.indices().next() {
        target(s, ChannelTarget::Color(first));
        if let Some(st) = s.active_mut() {
            st.channel_view.selected_colors = colors.indices().collect();
            st.channel_view.color_hidden = (0..count).map(|i| !colors.contains(i)).collect();
            touch(st);
        }
    }
}

pub(super) fn target_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let count = s.active().map_or(0, |st| color_count(&st.doc));
    let colors = p.get("colors").or_else(|| p.get("channel").and_then(|c| c.get("colors")));
    let extend = match p.get("extend") {
        None => false,
        Some(v) => v.as_bool().ok_or_else(|| bad("channel.target", "extend must be a boolean"))?,
    };
    if let Some(indices) = colors {
        if let Some(colors) = crate::color_channels::explicit(&json!({"target":{"colors":indices}}), count)? {
            target_colors(s, colors, count);
        }
        return Ok(list(s));
    }
    // The Quick Mask row shares the composite target; naming it makes it the active one again (#28363).
    let quick_mask =
        s.active().filter(|st| st.doc.quick_mask.is_some()).is_some_and(|st| p.get("channel").and_then(|v| parse_ref(v, &st.doc)) == Some(ChanRef::QuickMask));
    if quick_mask && !extend {
        if let Some(st) = s.active_mut() {
            st.channel_view.activate_quick_mask();
        }
        target(s, ChannelTarget::Composite);
        return Ok(list(s));
    }
    let t = parse_target(s, p, "channel.target")?;
    if extend {
        return extend_target(s, t, count);
    }
    target(s, t);
    Ok(list(s))
}

/// The channel shortcuts' modifier as the platform writes it, for error messages (`⌘4`, `Ctrl+4`).
pub(super) const SLOT_KEY: &str = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl+" };

/// Number of component shortcuts before the alpha shortcuts, matching the channel rows in Indexed mode.
pub(super) fn shortcut_color_count(doc: &Document) -> usize {
    let count = color_names(display_mode(doc)).len();
    if count > 1 { count } else { 0 }
}

/// Multichannel documents number the displayed inks and alpha channels.
pub fn uses_multichannel_shortcuts(doc: &Document) -> bool {
    doc.mode == ColorMode::Multichannel
}

/// Whether `doc` is a Multichannel document with a single channel, an ink or an alpha channel.
fn is_lone_channel(doc: &Document) -> bool {
    doc.mode == ColorMode::Multichannel && doc.channels.len() == 1
}

/// The channel slot `slot` reaches in `doc`: 2 the composite, 3… the colour channels then the alpha channels, as
/// the default keys ⌘2, ⌘3… number them. `None` past the last channel.
pub(super) fn slot_target(doc: &Document, slot: usize) -> Option<ChannelTarget> {
    if uses_multichannel_shortcuts(doc) {
        if slot == 2 {
            // With one channel slot 2 is that channel, in Quick Mask too (#28411).
            return Some(if is_lone_channel(doc) { ChannelTarget::Alpha(0) } else { ChannelTarget::Composite });
        }
        let index = slot.checked_sub(3)?;
        if index < doc.channels.len() {
            return Some(ChannelTarget::Alpha(index));
        }
        // The Quick Mask row uses the composite target while the mask is active.
        return (index == doc.channels.len() && doc.quick_mask.is_some()).then_some(ChannelTarget::Composite);
    }
    let shown_colors = shortcut_color_count(doc);
    match slot.checked_sub(3) {
        _ if slot == 2 => Some(ChannelTarget::Composite),
        Some(n) if n < shown_colors => Some(ChannelTarget::Color(n)),
        Some(n) if n - shown_colors < doc.channels.len() => Some(ChannelTarget::Alpha(n - shown_colors)),
        _ => None,
    }
}

/// ⌘2 composite, ⌘3… colour channels then alpha channels (Photoshop CC defaults).
pub(super) fn target_slot(s: &mut Session, slot: usize) -> Result<Value> {
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let Some(t) = slot_target(doc, slot) else {
        return Err(EngineError::Other(format!("no channel for {SLOT_KEY}{slot}")));
    };
    target(s, t);
    Ok(list(s))
}
