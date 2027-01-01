//! Channel display on the canvas: alpha / Quick Mask colour overlays, spot inks printed over the
//! composite, single colour channel views (grayscale) and hidden colour channels.
//!
//! The document composite (GPU or CPU) is untouched. When the Channels panel shows anything other
//! than the plain composite, one extra picture is drawn over it: transparent overlay pixels when
//! the composite stays visible, an opaque picture with hidden colour channels. Visible spot
//! channels of an RGB or CMYK document print over the sampled composite where they have ink
//! (opaque, through the canvas display transform); elsewhere the picture stays transparent, so the
//! normal canvas shows. This is a screen approximation, not a press proof: each ink is its stored
//! display colour blended by the Multichannel overprint formula (multiply at solidity 0, cover at
//! solidity 1) over the sampled composite. A solo spot (all colour channels hidden) shows as its
//! grayscale values instead. The only ink of a Multichannel document, visible alone, is a grayscale
//! picture too, dark where the ink is solid (`lone_ink_px`). The canvas draws the view as a raster
//! source (`raster_source::ChannelOverlay`), which redraws only the damage of each change.

use egui::Color32;
use photocraft_color::PixelFormat;
use photocraft_doc::{AlphaChannel, ColorMode, Document};
use photocraft_engine::channel_cmds::{ChannelTarget, ChannelView, color_count};
use photocraft_engine::color_cmds::ColorExt;
use photocraft_engine::mask_view_cmds::MaskViewMode;
use photocraft_geom::Rect;
use photocraft_raster::{Surface, from_rgba, to_rgba};

use crate::PhotocraftApp;

struct CompositeSource<'a> {
    display: Option<&'a photocraft_engine::display_color::CanvasDisplay>,
    band_rows: i32,
    /// What printed spot inks go through on their way to the screen.
    screen: &'a Screen,
}

fn sample(s: &Surface, r: Rect, factor: u32) -> Vec<f32> {
    let (w, h) = (r.width().div_ceil(factor), r.height().div_ceil(factor));
    if factor == 1 {
        let mut v = Vec::new();
        s.read_region_into(r, &mut v);
        let ch = s.channels();
        return if ch > 1 { v.chunks_exact(ch).map(|p| p[0]).collect() } else { v };
    }
    let mut out = Vec::with_capacity((w * h) as usize);
    let mut row = vec![0.0f32; w as usize];
    for y in 0..h {
        s.sample_row_strided(r.y0 + (y * factor) as i32, r.x0, factor as i32, 0, &mut row);
        out.extend_from_slice(&row);
    }
    out
}

/// How the view draws what it shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// Single colour channels tinted instead of grayscale (Photoshop's "Show Channels in Color").
    pub in_color: bool,
    /// The layer mask rubylith's colour and opacity (0..1): Layer Mask Display Options.
    pub mask_rgb: [f32; 3],
    pub mask_opacity: f32,
}

impl Default for Look {
    /// Photoshop's: grayscale channels, a red rubylith at 50 %.
    fn default() -> Self {
        Self { in_color: false, mask_rgb: AlphaChannel::DEFAULT_COLOR.to_rgb(), mask_opacity: 0.5 }
    }
}

impl Look {
    /// The current preferences of `s`, with the Layer Mask Display Options of document `st`.
    pub fn of(s: &photocraft_engine::Session, st: &photocraft_engine::DocState) -> Self {
        let o = st.mask_overlay;
        Self { in_color: s.prefs().interface.show_channels_in_color, mask_rgb: o.color.to_rgb(), mask_opacity: o.opacity.clamp(0.0, 1.0) }
    }
}

/// What the canvas does to composite values on their way to the screen: the sRGB encoding of
/// linear composites, then the monitor transform (with the soft proof under View › Proof Colors).
/// Spot inks printed over the composite go through it, so they match the canvas around them.
#[derive(Clone, Default)]
pub struct Screen {
    pub encode_srgb: bool,
    pub transform: Option<std::sync::Arc<craft::cms::Transform>>,
}

impl Screen {
    /// How the canvas shows `doc` on `display` (`None`: the main window's).
    pub fn of(color: &photocraft_engine::color_cmds::ColorState, doc: &Document, display: Option<u32>) -> Screen {
        let display = display.or(color.main_display);
        let Ok(d) = color.canvas_display_for(doc, display) else { return Screen::default() };
        let proof = color.proof_ref(doc.id).is_some_and(|p| p.enabled);
        let transform = if proof || d.transform.is_some() { color.display_transform_for(doc, display).ok() } else { None };
        Screen { encode_srgb: d.encode_srgb, transform }
    }

    /// A key that changes with [`Screen::of`].
    pub fn key(color: &photocraft_engine::color_cmds::ColorState, doc: &Document, display: Option<u32>) -> u64 {
        color.display_signature_for(doc, display.or(color.main_display))
    }

    /// Opaque composite pixels `px` as monitor values.
    fn apply(&self, px: &mut [[f32; 4]]) {
        if self.encode_srgb {
            for p in px.iter_mut() {
                for v in &mut p[..3] {
                    *v = photocraft_color::convert::linear_to_srgb(v.clamp(0.0, 1.0));
                }
            }
        }
        if let Some(t) = &self.transform {
            // The display transform is RGB → RGB; were it refused, the pixels stay unconverted.
            let _ = t.apply(px.as_flattened_mut(), 4);
        }
    }
}

/// The proxy [`composite`] and [`inks`] sample the whole canvas from at `factor` (#10249): it
/// picks the same pixels (`downsample` keeps every factor-th one) for ~1/factor² of the
/// compositing. `None` unless `r` is the whole canvas and a proxy composites the same.
fn proxy(doc: &Document, r: Rect, factor: u32) -> Option<Document> {
    if factor <= 1 || r != doc.bounds() || !proxy_matches(doc) {
        return None;
    }
    // Only Multichannel composites read the extra channels; the selection and Quick Mask never
    // show in a composite. Left out, they cost nothing to shrink.
    let mut layers_only = doc.clone();
    if doc.mode != ColorMode::Multichannel {
        layers_only.channels.clear();
    }
    layers_only.selection = None;
    layers_only.quick_mask = None;
    Some(photocraft_compose::proxy::proxy_document(&layers_only, factor))
}

/// Composite RGBA (over white, like Photoshop's channel views) at `factor` stride.
/// Render in bands instead of allocating a full-resolution float composite to sample a preview.
fn composite(doc: &Document, r: Rect, factor: u32, band_rows: i32) -> Vec<[f32; 4]> {
    map_composite(doc, r, factor, band_rows, over_white)
}

fn over_white(p: [f32; 4]) -> [f32; 4] {
    let a = p[3].clamp(0.0, 1.0);
    [p[0] * a + 1.0 - a, p[1] * a + 1.0 - a, p[2] * a + 1.0 - a, 1.0]
}

/// Convert each band straight to the caller's output format, on the same grid for proxy and full composites.
fn map_composite<T>(doc: &Document, r: Rect, factor: u32, band_rows: i32, pixel: impl Fn([f32; 4]) -> T) -> Vec<T> {
    let (w, h) = (r.width().div_ceil(factor), r.height().div_ceil(factor));
    if band_rows == 0
        && let Some(p) = proxy(doc, r, factor)
    {
        let out = map_sampled(&p, Rect::new(0, 0, w as i32, h as i32), 1, band_rows, &pixel);
        if out.len() == (w * h) as usize {
            return out;
        }
    }
    map_sampled(doc, r, factor, band_rows, &pixel)
}

/// A CMYK document's inks (see [`ink_samples`]) of `r` at `factor` stride, from the [`proxy`]
/// when there is one.
fn inks(doc: &Document, r: Rect, factor: u32, band_rows: i32) -> Vec<[f32; 4]> {
    if band_rows == 0
        && let Some(p) = proxy(doc, r, factor)
    {
        let (w, h) = (r.width().div_ceil(factor) as i32, r.height().div_ceil(factor) as i32);
        let (xs, ys): (Vec<i32>, Vec<i32>) = ((0..w).collect(), (0..h).collect());
        return ink_samples_banded(&p, &xs, &ys, band_rows);
    }
    let f = factor as usize;
    let xs: Vec<i32> = (r.x0..r.x1).step_by(f).collect();
    let ys: Vec<i32> = (r.y0..r.y1).step_by(f).collect();
    ink_samples_banded(doc, &xs, &ys, band_rows)
}

/// The C, M, Y and K inks of `doc` flattened onto white paper (no ink) at document pixels `xs` ×
/// `ys` (both ascending), row by row. These are the document's own inks, as Photoshop's channel
/// views show them, not the composite separated again from RGB: a 100/100/100/0 black has no K
/// (#8359). Composited in bands, so no full-size ink composite is held.
pub(crate) fn ink_samples(doc: &Document, xs: &[i32], ys: &[i32]) -> Vec<[f32; 4]> {
    ink_samples_banded(doc, xs, ys, 0)
}

fn ink_samples_banded(doc: &Document, xs: &[i32], ys: &[i32], band_rows: i32) -> Vec<[f32; 4]> {
    let mut out = Vec::with_capacity(xs.len() * ys.len());
    let (Some(&x0), Some(&x1)) = (xs.first(), xs.last()) else {
        return out;
    };
    let fmt = PixelFormat { alpha: false, ..doc.pixel_format() };
    let rows = photocraft_compose::band_rows_for((x1 - x0 + 1) as u32, band_rows);
    let mut row = Vec::new();
    let mut i = 0;
    while i < ys.len() {
        let y0 = ys[i];
        let end = i + ys[i..].iter().take_while(|&&y| y < y0.saturating_add(rows)).count();
        let band = Rect::new(x0, y0, x1 + 1, ys[end - 1] + 1);
        let inks = photocraft_compose::composite_to_surface(doc, band, fmt, Some([1.0; 3]));
        for &y in &ys[i..end] {
            inks.read_region_into(Rect::new(x0, y, x1 + 1, y + 1), &mut row);
            out.extend(xs.iter().map(|&x| {
                let p = &row[(x - x0) as usize * 4..];
                [p[0], p[1], p[2], p[3]]
            }));
        }
        i = end;
    }
    out
}

/// Whether `v` shows some but not all colour channels of a CMYK document: that view reads the
/// document's inks (see [`inks`]), every other one the composite.
fn shows_inks(doc: &Document, v: &ChannelView) -> bool {
    let colors = color_count(doc);
    let vis = v.visible_colors(colors);
    doc.mode == ColorMode::Cmyk && vis > 0 && vis < colors
}

/// [`composite`] sampled from the full-resolution composite, rendered in bands.
fn composite_sampled(doc: &Document, r: Rect, factor: u32, band_rows: i32) -> Vec<[f32; 4]> {
    map_sampled(doc, r, factor, band_rows, &over_white)
}

fn map_sampled<T>(doc: &Document, r: Rect, factor: u32, band_rows: i32, pixel: &impl Fn([f32; 4]) -> T) -> Vec<T> {
    let (w, h) = (r.width().div_ceil(factor), r.height().div_ceil(factor));
    let mut out = Vec::with_capacity((w * h) as usize);
    let f = factor as i32;
    let _ = photocraft_compose::render_bands(doc, r, band_rows, |band| -> Result<(), ()> {
        if factor == 1 {
            out.extend(band.px.iter().copied().map(pixel));
            return Ok(());
        }
        let first = band.rect.y0 + (r.y0 - band.rect.y0).rem_euclid(f);
        for y in (first..band.rect.y1).step_by(factor as usize) {
            for x in (r.x0..r.x1).step_by(factor as usize) {
                out.push(pixel(band.get(x, y)));
            }
        }
        Ok(())
    });
    out
}

/// The samples of `r` (see [`composite`]) at the grid indices `inked` (ascending), in that order.
/// A few inked pixels of a big document render just their bounding box; when that costs no less
/// than the whole composite (a proxy renders it at about 1/factor² of the pixels), the whole one
/// is used. The framework raster source caches the rendered overlay by revision.
fn composite_at(doc: &Document, r: Rect, factor: u32, inked: &[usize], band_rows: i32) -> Vec<[f32; 4]> {
    let w = r.width().div_ceil(factor) as usize;
    let pick = |px: &[[f32; 4]]| -> Vec<[f32; 4]> { inked.iter().filter_map(|&k| px.get(k).copied()).collect() };
    let (Some(&first), Some(&last)) = (inked.first(), inked.last()) else { return Vec::new() };
    if w == 0 {
        return Vec::new();
    }
    // The inked samples' bounding box, in samples, then in document pixels (on the same grid).
    let (bx0, bx1) = inked.iter().fold((usize::MAX, 0), |(lo, hi), &k| (lo.min(k % w), hi.max(k % w + 1)));
    let (by0, by1) = (first / w, last / w + 1);
    let f = factor as usize;
    let at = |o: i32, s: usize| o.saturating_add((s * f) as i32);
    let area = Rect::new(at(r.x0, bx0), at(r.y0, by0), at(r.x0, bx1 - 1).saturating_add(1).min(r.x1), at(r.y0, by1 - 1).saturating_add(1).min(r.y1));
    let proxy = band_rows == 0 && factor > 1 && r == doc.bounds() && proxy_matches(doc);
    let whole_cost = r.size().area() / if proxy { u64::from(factor) * u64::from(factor) } else { 1 };
    if area.size().area() < whole_cost {
        let (px, bw) = (composite_sampled(doc, area, factor, band_rows), bx1 - bx0);
        return inked.iter().filter_map(|&k| px.get((k / w - by0) * bw + k % w - bx0).copied()).collect();
    }
    pick(&composite(doc, r, factor, band_rows))
}

/// Whether `v` prints spot inks of `doc` over its composite, through the [`Screen`].
pub(crate) fn prints_inks(doc: &Document, v: &ChannelView) -> bool {
    let colors = color_count(doc);
    v.visible_colors(colors) == colors && (0..doc.channels.len()).any(|i| v.alpha_shown(i) && photocraft_compose::multichannel::is_overprint_spot(doc, i))
}

/// Whether a proxy composite picks the full composite's pixels: no layer effects or vector masks
/// ([`proxy_faithful`](photocraft_compose::proxy::proxy_faithful)), no feathered masks, whose
/// radius is in document pixels, and no pattern fills, whose tiles keep their size on a proxy
/// unless a cache of the same fill is shrunk with it. The ink thumbnails use it too.
pub(crate) fn proxy_matches(doc: &Document) -> bool {
    use photocraft_doc::{Fill, LayerContent};
    // A stack, not recursion: groups can nest deeply. Hidden layers (and what they hold) are not
    // composited, so they don't count.
    let mut stack: Vec<&photocraft_doc::Layer> = doc.layers.iter().filter(|l| l.visible).collect();
    while let Some(l) = stack.pop() {
        if photocraft_compose::masks::has_feather(l) {
            return false;
        }
        if let LayerContent::Fill(fill @ Fill::Pattern { .. }) = &l.content
            && l.fill_cache.as_ref().is_none_or(|c| c.fill != *fill)
        {
            return false;
        }
        if let LayerContent::Group(g) = &l.content {
            stack.extend(g.children.iter().filter(|c| c.visible));
        }
    }
    photocraft_compose::proxy::proxy_faithful(doc)
}

/// Whether `v` shows just the composite of `doc`. The only ink of a Multichannel document is the
/// picture outside Quick Mask whatever its eye says, and one visible channel is grayscale.
fn shows_composite(doc: &Document, v: &ChannelView) -> bool {
    v.is_plain(doc) && ((doc.quick_mask.is_some() && !v.suppress_mask_fallback) || lone_ink(doc).is_none())
}

/// The ink of a Multichannel document that has no other channel.
fn lone_ink(doc: &Document) -> Option<&AlphaChannel> {
    match doc.channels.as_slice() {
        [ink] if doc.mode == ColorMode::Multichannel && ink.spot.is_some() => Some(ink),
        _ => None,
    }
}

/// The view `v` of `doc` whose only channel is `ink` (#28410). One visible channel is a grayscale
/// picture: the ink, dark where it is solid, or the Quick Mask with the ink's eye off. With both
/// visible, only the Quick Mask tint is drawn: the composite below already prints the ink in its own
/// colour. The colour channels have no rows here, so their eyes say nothing.
fn lone_ink_px(doc: &Document, ink: &AlphaChannel, v: &ChannelView, r: Rect, factor: u32) -> Option<Vec<Color32>> {
    // A transform may hide the last eye. Cover the printed ink underneath, also after cancel.
    if v.suppress_mask_fallback && !v.alpha_shown(0) && (doc.quick_mask.is_none() || v.quick_mask_hidden) {
        let n = (r.width().div_ceil(factor) as usize).checked_mul(r.height().div_ceil(factor) as usize)?;
        let mut blank = Vec::new();
        blank.try_reserve_exact(n).ok()?;
        blank.resize(n, Color32::WHITE);
        return Some(blank);
    }
    let Some(quick) = doc.quick_mask.as_ref().filter(|_| !v.quick_mask_hidden) else {
        return Some(mask_px(&ink.surface, r, factor, |x| Color32::from_gray(q(1.0 - x))));
    };
    if !v.alpha_shown(0) {
        return Some(mask_px(&quick.surface, r, factor, |x| Color32::from_gray(q(x))));
    }
    let c = quick.color.to_rgb();
    Some(mask_px(&quick.surface, r, factor, |x| {
        let a = (quick.overlay_coverage(x.clamp(0.0, 1.0)) * quick.opacity).clamp(0.0, 1.0);
        Color32::from_rgba_premultiplied(q(c[0] * a), q(c[1] * a), q(c[2] * a), q(a))
    }))
}

/// A change of Gray or monitor also invalidates a filter pane's two cached pictures.
pub(crate) fn preview_gray_profiles(app: &PhotocraftApp, st: &photocraft_engine::DocState) -> Option<(u64, u64)> {
    solo_gray(&st.doc, &st.channel_view)?;
    Some(GrayRamp::of(app, None)?.profiles)
}

/// The view in a filter pane uses the same working Gray and monitor as the main window.
pub(crate) fn preview(app: &PhotocraftApp, st: &photocraft_engine::DocState, doc: &Document, factor: u32) -> Option<Vec<Color32>> {
    Overlay::for_state(app, st, doc, None)?.render(doc, doc.bounds(), factor)
}

/// The channel view of `r` (document pixels, sampled every `factor` px) as premultiplied pixels,
/// or `None` when the plain composite is all there is to show. Without a session, use the default
/// working Gray and sRGB display.
pub fn render(doc: &Document, v: &ChannelView, r: Rect, factor: u32, look: Look, active: Option<photocraft_doc::LayerId>) -> Option<Vec<Color32>> {
    if !r.is_empty()
        && let Some(channel) = solo_gray(doc, v)
        && let Some(gray) = GrayRamp::new(craft::cms::Builtin::DotGain20Compat.profile(), craft::cms::Builtin::Srgb.profile())
    {
        return Some(gray.render(channel, r, factor));
    }
    render_with_source(doc, v, r, factor, look, active, CompositeSource { display: None, band_rows: 0, screen: &Screen::default() })
}

/// As [`render`], but colour-manage the opaque colour-component base before screen-space alpha,
/// Quick Mask and layer-mask overlays are composited onto it.
#[cfg(test)]
pub(crate) fn render_for_display(
    doc: &Document,
    v: &ChannelView,
    r: Rect,
    factor: u32,
    look: Look,
    display: Option<&photocraft_engine::display_color::CanvasDisplay>,
    screen: &Screen,
) -> Option<Vec<Color32>> {
    render_with_source(doc, v, r, factor, look, None, CompositeSource { display, band_rows: 0, screen })
}

/// Channel-transform previews bound native band storage even when sampling an unreduced document.
pub(crate) fn render_for_display_bounded(
    doc: &Document,
    v: &ChannelView,
    r: Rect,
    factor: u32,
    look: Look,
    display: Option<&photocraft_engine::display_color::CanvasDisplay>,
    screen: &Screen,
) -> Option<Vec<Color32>> {
    render_with_source(doc, v, r, factor, look, None, CompositeSource { display, band_rows: 1, screen })
}

fn render_with_source(
    doc: &Document,
    v: &ChannelView,
    r: Rect,
    factor: u32,
    look: Look,
    active: Option<photocraft_doc::LayerId>,
    source: CompositeSource<'_>,
) -> Option<Vec<Color32>> {
    if shows_composite(doc, v) || r.is_empty() {
        return None;
    }
    if let Some(ink) = lone_ink(doc).filter(|_| v.shown_layer_mask(doc).is_none()) {
        return lone_ink_px(doc, ink, v, r, factor);
    }
    let in_color = look.in_color;
    let (mask_rgb, mask_opacity) = (look.mask_rgb, look.mask_opacity.clamp(0.0, 1.0));
    let layer_mask = v.shown_layer_mask(doc);
    // ⌥-click mask view (#196): the pixel mask alone, in grayscale (white reveals); ⇧⌥ with
    // nothing else shown: just the rubylith. Use the compositor's cached feather for the pixel
    // mask, but leave vector masks out: this view targets the pixel mask channel by itself.
    let feathered_mask = v.layer_mask.and_then(|view| {
        let layer = doc.layer(view.layer)?;
        let mask = photocraft_engine::mask_view_cmds::viewed_mask(layer, view.filter)?;
        if !mask.enabled || photocraft_compose::masks::feather_sigma(mask.feather) <= 0.0 {
            return None;
        }
        let mut pixel_mask_layer = layer.clone();
        pixel_mask_layer.mask = Some(mask.clone());
        pixel_mask_layer.vector_mask = None;
        photocraft_compose::masks::combined_mask(&pixel_mask_layer, doc.bounds())
    });
    let shown_mask = layer_mask.map(|(m, mode)| (feathered_mask.as_ref().unwrap_or(&m.surface), mode));
    let only_mask = ChannelView { layer_mask: None, ..v.clone() }.is_plain(doc);
    match shown_mask {
        Some((m, MaskViewMode::Gray)) => return Some(mask_px(m, r, factor, |g| Color32::from_gray(q(g)))),
        Some((m, MaskViewMode::Overlay)) if only_mask => {
            let c = mask_rgb;
            return Some(mask_px(m, r, factor, |g| {
                let a = mask_opacity * (1.0 - g.clamp(0.0, 1.0));
                Color32::from_rgba_premultiplied(q(c[0] * a), q(c[1] * a), q(c[2] * a), q(a))
            }));
        }
        _ => {}
    }
    if shown_mask.is_none()
        && let Some(picture) = LoneAlpha::of(doc, v)
    {
        return Some(picture.px(r, factor));
    }
    let colors = color_count(doc);
    let vis = v.visible_colors(colors);
    let (w, h) = (r.width().div_ceil(factor), r.height().div_ceil(factor));
    let n = (w * h) as usize;
    let mut overlays: Vec<usize> = (0..doc.channels.len()).filter(|i| v.alpha_shown(*i)).collect();
    let gray = |s: &Surface| sample(s, r, factor).into_iter().map(|g| [g, g, g, 1.0]).collect();
    // Spot inks preview with Color Settings › Spot's dot gain, as Photoshop shows them.
    let gain = photocraft_compose::multichannel::spot_dot_gain();
    // Visible spot channels of an RGB or CMYK document print over the picture as inks, in panel
    // order, before the alpha channel and Quick Mask tints.
    let spots: Vec<(photocraft_compose::multichannel::Ink, Vec<f32>)> = if vis > 0 {
        let spot_ids: Vec<usize> = overlays.iter().copied().filter(|&i| photocraft_compose::multichannel::is_overprint_spot(doc, i)).collect();
        overlays.retain(|i| !spot_ids.contains(i));
        // The ink colours are converted once per render, and only when there are inks to print.
        let space = (!spot_ids.is_empty()).then(|| photocraft_compose::multichannel::InkSpace::of(doc));
        space.iter().flat_map(|space| spot_ids.iter().filter_map(|&i| doc.channels.get(i)).map(|ch| (space.ink(ch), sample(&ch.surface, r, factor)))).collect()
    } else {
        Vec::new()
    };
    // Over the whole composite, spot inks print (#10249) only where they have ink.
    let inked: Vec<usize> = if vis == colors && !spots.is_empty() {
        (0..n).filter(|&k| spots.iter().any(|(_, vals)| vals.get(k).is_some_and(|v| *v > 0.0))).collect()
    } else {
        Vec::new()
    };
    // No ink, and no alpha channel, Quick Mask or layer mask shown over the composite: nothing to
    // draw, so no all-transparent texture either.
    if vis == colors && inked.is_empty() && overlays.is_empty() && (doc.quick_mask.is_none() || v.quick_mask_hidden) && shown_mask.is_none() {
        return None;
    }
    // Several alphas and masks with no colour channel left are tints over white, as they are over
    // the composite (#29069). Next to an ink the first channel stays the picture.
    let shown = overlays.len() + usize::from(doc.quick_mask.is_some() && !v.quick_mask_hidden) + usize::from(shown_mask.is_some());
    // Keep native precision until the display conversion, especially for linear 32-bit samples.
    let display = source.display.filter(|display| !display.is_identity());
    // A solo RGB channel needs no float image for later tints or inks. Pack each band directly
    // into the display pixels instead of keeping two full-size RGBA images (#16488).
    if doc.mode == ColorMode::Rgb
        && vis == 1
        && display.is_none()
        && shown == 0
        && spots.is_empty()
        && let Some(k) = (0..3).find(|&k| v.color_visible(k))
    {
        return Some(map_composite(doc, r, factor, source.band_rows, |p| {
            let g = q(over_white(p)[k]);
            if !in_color {
                return Color32::from_gray(g);
            }
            let mut rgb = [0; 3];
            rgb[k] = g;
            Color32::from_rgb(rgb[0], rgb[1], rgb[2])
        }));
    }
    let has_ink = doc.mode == ColorMode::Multichannel || overlays.iter().any(|&i| doc.channels.get(i).is_some_and(|c| c.spot.is_some()));
    // Premultiplied RGBA accumulator. With no colour channel left, the only channel shown
    // (alpha, spot, Quick Mask, or layer mask) is the picture — grayscale, not a rubylith over nothing.
    let mut solo_quick = false;
    let mut solo_mask = false;
    let mut out: Vec<[f32; 4]> = if vis == 0 && shown > 1 && !has_ink {
        vec![[1.0; 4]; n]
    } else if vis == 0 {
        if !overlays.is_empty() {
            let first = overlays.remove(0);
            let ch = doc.channels.get(first)?;
            // A spot channel or ink stores ink and reads dark where it prints (#28466).
            let shown = |g: f32| if ch.spot.is_some() { 1.0 - g } else { g };
            sample(&ch.surface, r, factor).into_iter().map(|g| [shown(g), shown(g), shown(g), 1.0]).collect()
        } else if let Some(q) = doc.quick_mask.as_ref().filter(|_| !v.quick_mask_hidden) {
            solo_quick = true;
            gray(&q.surface)
        } else if let Some((m, _)) = shown_mask {
            solo_mask = true;
            gray(m)
        } else if let Some(m) = v.fallback_layer_mask(doc, active) {
            solo_mask = true;
            gray(&m.surface)
        } else {
            // Every eye may be off during a channel transform and after commit/cancel.
            // Cover the composite so hidden channels never leak through.
            vec![[1.0; 4]; n]
        }
    } else if vis < colors {
        let fmt = doc.pixel_format();
        let mode = fmt.mode;
        let shown: Vec<usize> = (0..colors).filter(|k| v.color_visible(*k)).collect();
        let ink = shows_inks(doc, v);
        let pixels = if ink { inks(doc, r, factor, source.band_rows) } else { composite(doc, r, factor, source.band_rows) };
        // The inks show through the document's own CMYK profile, as in its composite.
        let space = photocraft_compose::cmyk_space(doc);
        photocraft_color::convert::with_cmyk_space(space.as_ref(), || {
            pixels
                .iter()
                .map(|&px| {
                    // CMYK samples are inks already (opaque: flattened onto paper).
                    let mut native = if ink { px.into_iter().chain(fmt.alpha.then_some(1.0)).collect() } else { from_rgba(&fmt, px) };
                    if shown.len() == 1 && !in_color {
                        let x = native[shown[0]];
                        // Ink channels read dark where there is ink.
                        let g = if mode == ColorMode::Cmyk { 1.0 - x } else { x };
                        return [g, g, g, 1.0];
                    }
                    for (k, x) in native[..colors].iter_mut().enumerate() {
                        if !v.color_visible(k) {
                            // Hidden channels contribute nothing (Lab: neutral a/b, and a neutral
                            // Lightness under Show Channels in Color, so an isolated a/b channel
                            // tints over mid gray instead of black, as the reference editor does).
                            *x = if mode == ColorMode::Lab && (k > 0 || in_color) { 0.5 } else { 0.0 };
                        }
                    }
                    let c = to_rgba(&fmt, &native);
                    [c[0], c[1], c[2], 1.0]
                })
                .collect()
        })
    } else {
        vec![[0.0; 4]; n]
    };
    if !inked.is_empty() {
        // The inked pixels become the opaque printed picture, the rest stay transparent so the
        // normal canvas (display LUT, proofing, full resolution) shows. Only the inked area of the
        // composite is rendered.
        let mut printed = composite_at(doc, r, factor, &inked, source.band_rows);
        if printed.len() == inked.len() {
            for (ink, vals) in &spots {
                ink.apply_with_gain(&mut printed, inked.iter().map(|&k| vals.get(k).copied().unwrap_or(0.0)), gain);
            }
            source.screen.apply(&mut printed);
            for (&k, p) in inked.iter().zip(printed) {
                if let Some(o) = out.get_mut(k) {
                    *o = p;
                }
            }
        }
    } else if vis < colors {
        for (ink, vals) in &spots {
            ink.apply_with_gain(&mut out, vals.iter().copied(), gain);
        }
    }
    if vis > 0
        && vis < colors
        && let Some(display) = display
    {
        // Partial colour views are in the document's composite profile. Convert their base
        // before adding channel/mask overlays, whose UI colours are screen-space values.
        let converted = display.composite_pixels_to_rgba8(&out);
        for (pixel, converted) in out.iter_mut().zip(converted) {
            for (component, value) in pixel.iter_mut().zip(converted) {
                *component = f32::from(value) / 255.0;
            }
        }
    }
    let overlays: Vec<&AlphaChannel> = overlays.into_iter().filter_map(|i| doc.channels.get(i)).collect();
    // Rubylith: `color` at `opacity` × coverage over the accumulated pixels.
    let mut tint = |values: Vec<f32>, color: photocraft_color::Color, opacity: f32, coverage: &dyn Fn(f32) -> f32| {
        let c = color.to_rgb();
        for (o, val) in out.iter_mut().zip(values) {
            let a = (coverage(val.clamp(0.0, 1.0)) * opacity).clamp(0.0, 1.0);
            for j in 0..3 {
                o[j] = c[j] * a + o[j] * (1.0 - a);
            }
            o[3] = a + o[3] * (1.0 - a);
        }
    };
    let quick = doc.quick_mask.as_ref().filter(|_| !v.quick_mask_hidden && !solo_quick);
    let saved = overlays.len();
    for (k, ch) in overlays.into_iter().chain(quick).enumerate() {
        // Saved channels store the gray they show; the Quick Mask stores selection strength.
        let coverage = |x: f32| if k < saved { ch.saved_overlay_coverage(x) } else { ch.overlay_coverage(x) };
        // Spot channels reach here only in Multichannel documents, whose composite already prints
        // them: they show more solid as solidity rises.
        let (color, opacity) = match ch.spot {
            Some((ink, solidity)) => (ink, 0.5 + 0.5 * solidity),
            None => (ch.color, ch.opacity),
        };
        if ch.spot.is_some() {
            tint(sample(&ch.surface, r, factor), color, opacity, &|x| photocraft_compose::multichannel::dot_gain(coverage(x), gain));
        } else {
            tint(sample(&ch.surface, r, factor), color, opacity, &coverage);
        }
    }
    // ⇧⌥-click mask view (#196): the layer mask tinted over the hidden areas in the Layer Mask
    // Display Options colour and opacity (red at 50 % unless set).
    if !solo_mask && let Some((m, MaskViewMode::Overlay)) = shown_mask {
        let [cr, cg, cb] = mask_rgb;
        tint(sample(m, r, factor), photocraft_color::Color::rgb(cr, cg, cb), mask_opacity, &|x| 1.0 - x);
    }
    Some(out.into_iter().map(|p| Color32::from_rgba_premultiplied(q(p[0]), q(p[1]), q(p[2]), q(p[3]))).collect())
}

/// What the view of a Multichannel document draws whose only channel is an alpha channel (#28416).
/// The composite prints that channel as black ink, so this picture is opaque and covers it.
enum LoneAlpha<'a> {
    /// The alpha channel alone: its grayscale picture.
    Gray(&'a AlphaChannel),
    /// In Quick Mask: the alpha channel's own overlay on white, or its grayscale picture while it is `edited`, and the
    /// Quick Mask's overlay over that.
    Overlays { alpha: &'a AlphaChannel, quick: &'a AlphaChannel, edited: bool },
}

impl<'a> LoneAlpha<'a> {
    /// `None` for every other document and where the alpha channel's eye was switched off (that shows
    /// the Quick Mask alone or the plain composite). In Quick Mask an eye that is off only because the
    /// document was opened still shows the overlay.
    fn of(doc: &'a Document, v: &ChannelView) -> Option<Self> {
        let [alpha] = doc.channels.as_slice() else { return None };
        if doc.mode != ColorMode::Multichannel || alpha.spot.is_some() {
            return None;
        }
        let shown = v.alpha_shown(0);
        let edited = v.target == ChannelTarget::Alpha(0);
        match doc.quick_mask.as_ref().filter(|_| !v.quick_mask_hidden) {
            // An opened document's alpha eye starts off while the composite shows the channel. An
            // eye off after a click, or with the colour channels hidden (targeting the channel
            // hides them), was switched off.
            Some(quick) if shown || (!v.alpha_eye_was_set(0) && v.visible_colors(color_count(doc)) > 0) => Some(Self::Overlays { alpha, quick, edited }),
            None if shown => Some(Self::Gray(alpha)),
            _ => None,
        }
    }

    fn px(&self, r: Rect, factor: u32) -> Vec<Color32> {
        match self {
            Self::Gray(alpha) => mask_px(&alpha.surface, r, factor, |x| Color32::from_gray(q(x))),
            Self::Overlays { alpha, quick, edited } => {
                let (alpha_rgb, quick_rgb) = (alpha.color.to_rgb(), quick.color.to_rgb());
                let over = |under: [f32; 3], rgb: [f32; 3], a: f32| std::array::from_fn(|j| rgb[j] * a + under[j] * (1.0 - a));
                sample(&alpha.surface, r, factor)
                    .into_iter()
                    .zip(sample(&quick.surface, r, factor))
                    .map(|(x, m)| {
                        let a = (alpha.saved_overlay_coverage(x.clamp(0.0, 1.0)) * alpha.opacity).clamp(0.0, 1.0);
                        let b = (quick.overlay_coverage(m.clamp(0.0, 1.0)) * quick.opacity).clamp(0.0, 1.0);
                        let under = if *edited { [x; 3] } else { over([1.0; 3], alpha_rgb, a) };
                        let [red, green, blue] = over(under, quick_rgb, b);
                        Color32::from_rgb(q(red), q(green), q(blue))
                    })
                    .collect()
            }
        }
    }
}

/// `r` of a one-channel surface sampled every `factor` px, mapped to colours row by row (in
/// parallel off the web).
pub(crate) fn mask_px(s: &Surface, r: Rect, factor: u32, color: impl Fn(f32) -> Color32 + Sync) -> Vec<Color32> {
    let (w, h) = (r.width().div_ceil(factor) as usize, r.height().div_ceil(factor) as usize);
    let mut px = vec![Color32::TRANSPARENT; w * h];
    let row = |y: usize, out: &mut [Color32]| {
        let mut vals = vec![0.0f32; out.len()];
        s.sample_row_strided(r.y0 + (y as u32 * factor) as i32, r.x0, factor as i32, 0, &mut vals);
        for (o, v) in out.iter_mut().zip(vals) {
            *o = color(v);
        }
    };
    if w == 0 {
        return px;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        px.par_chunks_mut(w).enumerate().for_each(|(y, out)| row(y, out));
    }
    #[cfg(target_arch = "wasm32")]
    for (y, out) in px.chunks_mut(w).enumerate() {
        row(y, out);
    }
    px
}

/// Composite screen-space channel pixels over an already display-converted canvas.
pub(crate) fn blend_overlay(base: &mut [Color32], overlay: Vec<Color32>) {
    for (base, over) in base.iter_mut().zip(overlay) {
        let weight = u32::from(255 - over.a());
        let b = base.to_array();
        let o = over.to_array();
        let result = std::array::from_fn::<_, 4, _>(|i| (u32::from(o[i]) + (u32::from(b[i]) * weight + 127) / 255).min(255) as u8);
        *base = Color32::from_rgba_premultiplied(result[0], result[1], result[2], result[3]);
    }
}

/// A float in 0..=1 as an 8-bit channel value.
fn q(x: f32) -> u8 {
    (x.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

fn view_key(v: &ChannelView, look: Look) -> u64 {
    let s = serde_json::to_string(&(v, look.mask_rgb, look.mask_opacity)).unwrap_or_default();
    // Spot overlays follow Color Settings › Spot: a new dot gain redraws them.
    let seed = (look.in_color as u64 + 1) ^ u64::from(photocraft_compose::multichannel::spot_dot_gain().to_bits()) << 8;
    s.bytes().fold(seed, |h, b| h.wrapping_mul(1_099_511_628_211).wrapping_add(b as u64))
}

/// The grayscale views measured in #30113. A Quick Mask or layer mask, a spot over the image
/// and a single colour component keep their own display rules; `None` too while the plain composite shows.
fn solo_gray<'a>(doc: &'a Document, view: &ChannelView) -> Option<&'a AlphaChannel> {
    if shows_composite(doc, view)
        || doc.depth != photocraft_color::SampleType::U8
        || view.shown_layer_mask(doc).is_some()
        || (doc.quick_mask.is_some() && !view.quick_mask_hidden)
    {
        return None;
    }
    if let Some(ink) = lone_ink(doc) {
        return (!view.suppress_mask_fallback || view.alpha_shown(0)).then_some(ink);
    }
    if let Some(LoneAlpha::Gray(alpha)) = LoneAlpha::of(doc, view) {
        return Some(alpha);
    }
    if view.visible_colors(color_count(doc)) != 0 {
        return None;
    }
    let mut visible = doc.channels.iter().enumerate().filter(|(i, _)| view.alpha_shown(*i));
    let (_, channel) = visible.next()?;
    (visible.next().is_none() && channel.spot.is_none()).then_some(channel)
}

/// What a display's kept [`GrayRamp`] was built from, all of it known without reading the working Gray profile.
#[derive(Clone, PartialEq)]
struct RampKey {
    gray: Option<String>,
    /// Changes when the profile file the setting names is replaced or appears.
    stamp: Option<(std::time::SystemTime, u64)>,
    /// Changes when that file's server stops or starts answering.
    revision: u64,
    monitor: u64,
}

/// One lookup per channel sample, kept for each display and shared across canvas tiles and frames.
pub(super) struct GrayRamp {
    profiles: (u64, u64),
    levels: [Color32; 256],
}

impl GrayRamp {
    pub(super) fn for_view(app: &PhotocraftApp, doc: &Document, view: &ChannelView, display: Option<u32>) -> Option<std::sync::Arc<Self>> {
        solo_gray(doc, view)?;
        Self::of(app, display)
    }

    pub(super) fn key(&self) -> u64 {
        self.profiles.0.rotate_left(7) ^ self.profiles.1.rotate_left(37)
    }

    pub(super) fn pixels(&self, doc: &Document, view: &ChannelView, r: Rect, factor: u32) -> Option<Vec<Color32>> {
        if r.is_empty() {
            return None;
        }
        Some(self.render(solo_gray(doc, view)?, r, factor))
    }

    fn of(app: &PhotocraftApp, display: Option<u32>) -> Option<std::sync::Arc<Self>> {
        let color = app.session.color();
        let display = display.or(color.main_display);
        // The engine keeps each display's resolved monitor profile, so asking every time reads no file.
        let monitor = color.monitor_for(display);
        // The stamp and then the revision are read before `working` resolves the profile.
        let key = RampKey {
            gray: color.working_space_spec(ColorMode::Grayscale).map(str::to_owned),
            stamp: color.working_space_stamp(ColorMode::Grayscale),
            revision: color.working_space_revision(),
            monitor: monitor.content_hash(),
        };
        let id = egui::Id::unique(("channel_view.gray_ramp", display));
        if let Some((kept, ramp)) = app.ctx().data(|d| d.get_temp::<(RampKey, Option<std::sync::Arc<Self>>)>(id))
            && kept == key
        {
            return ramp;
        }
        // A refused transform is kept too, so it doesn't read the profile again every frame.
        let ramp = Self::new(&color.working(ColorMode::Grayscale), &monitor).map(std::sync::Arc::new);
        app.ctx().data_mut(|d| d.insert_temp(id, (key, ramp.clone())));
        ramp
    }

    fn new(gray: &craft::cms::Profile, monitor: &craft::cms::Profile) -> Option<Self> {
        let options = craft::cms::TransformOptions { intent: craft::cms::Intent::RelativeColorimetric, bpc: true, ..Default::default() };
        let transform = craft::cms::cached(gray, monitor, options).ok()?;
        let mut levels = [Color32::BLACK; 256];
        levels[255] = Color32::WHITE;
        for (i, level) in levels.iter_mut().enumerate().take(255).skip(1) {
            let mut rgb = [0.0; 3];
            transform.eval(&[i as f32 / 255.0], &mut rgb).ok()?;
            *level = Color32::from_rgb(q(rgb[0]), q(rgb[1]), q(rgb[2]));
        }
        Some(Self { profiles: (gray.content_hash(), monitor.content_hash()), levels })
    }

    fn render(&self, channel: &AlphaChannel, r: Rect, factor: u32) -> Vec<Color32> {
        let ink = channel.spot.is_some();
        mask_px(&channel.surface, r, factor, |x| self.levels[usize::from(q(if ink { 1.0 - x } else { x }))])
    }
}

/// A channel or mask view as the canvas's raster source draws it over the composite, for any region at any factor.
pub(crate) struct Overlay {
    view: ChannelView,
    look: Look,
    active: Option<photocraft_doc::LayerId>,
    screen: Screen,
    display: Option<std::sync::Arc<photocraft_engine::display_color::CanvasDisplay>>,
    gray: Option<std::sync::Arc<GrayRamp>>,
    /// Changes with the view, its look and, for printed spot inks, the display transform.
    pub(crate) key: u64,
}

impl Overlay {
    /// The view document `idx` shows of `doc` (its committed or previewed composite) on `display` (`None`: the main
    /// window's); `None` while the plain composite shows.
    pub(crate) fn of(app: &PhotocraftApp, idx: usize, doc: &Document, display: Option<u32>) -> Option<Overlay> {
        Self::for_state(app, app.session.documents().get(idx)?, doc, display)
    }

    fn for_state(app: &PhotocraftApp, st: &photocraft_engine::DocState, doc: &Document, display: Option<u32>) -> Option<Overlay> {
        let view = st.channel_view.clone();
        if shows_composite(&st.doc, &view) {
            return None;
        }
        let look = Look::of(&app.session, st);
        let inks = prints_inks(doc, &view);
        let gray = GrayRamp::for_view(app, doc, &view, display);
        let (screen, screen_key) =
            if inks { (Screen::of(app.session.color(), doc, display), Screen::key(app.session.color(), doc, display)) } else { (Screen::default(), 0) };
        let (display, display_key) = crate::canvas::canvas_display(app, doc, display);
        let key = view_key(&view, look) ^ screen_key.rotate_left(17) ^ display_key ^ u64::from(lone_ink(doc).is_some()).rotate_left(63);
        let key = gray.as_ref().map_or(key, |ramp| key ^ ramp.key());
        Some(Overlay { view, look, active: st.active_layer, screen, display, gray, key })
    }

    /// The view's pixels over `r` of `doc`, one sample every `factor` pixels from `r`'s origin, row by row
    /// (`r`'s size divided by `factor`, rounded up); `None` where it draws nothing.
    pub(crate) fn render(&self, doc: &Document, r: Rect, factor: u32) -> Option<Vec<Color32>> {
        if let Some(pixels) = self.gray.as_ref().and_then(|gray| gray.pixels(doc, &self.view, r, factor)) {
            return Some(pixels);
        }
        render_with_source(
            doc,
            &self.view,
            r,
            factor,
            self.look,
            self.active,
            CompositeSource { display: self.display.as_deref(), band_rows: 0, screen: &self.screen },
        )
    }
}

#[cfg(test)]
#[path = "channel_view_alpha_only_tests.rs"]
mod alpha_only_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "channel_view_lone_ink_tests.rs"]
mod lone_ink_tests;

#[test]
fn working_gray_changes_solo_alpha_and_single_ink_tones_without_editing_the_channel() {
    use serde_json::json;
    for ink in [false, true] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 3, "height": 1})).unwrap();
        if ink {
            app.run("image.mode.multichannel", json!({})).unwrap();
            for index in [2, 1] {
                app.run("channel.delete", json!({"channel":index})).unwrap();
            }
        } else {
            app.run("channel.new", json!({})).unwrap();
        }
        app.run("channel.target", json!({"channel":0})).unwrap();
        app.session
            .edit("levels", |doc, _| {
                let b = doc.bounds();
                let samples = if ink { [1.0, 0.6, 0.0] } else { [0.0, 0.5, 1.0] };
                doc.channels[0].surface.write_region(b, &samples);
                Ok(())
            })
            .unwrap();
        let stored = |app: &PhotocraftApp| {
            let doc = &app.session.active().unwrap().doc;
            doc.channels[0].surface.read_region(doc.bounds())
        };
        let before = stored(&app);
        let view = |app: &PhotocraftApp| {
            let doc = &app.session.active().unwrap().doc;
            let overlay = Overlay::of(app, 0, doc, None).unwrap();
            let px = overlay.render(doc, doc.bounds(), 1).unwrap();
            assert_eq!(preview(app, app.session.active().unwrap(), doc, 1).unwrap(), px);
            assert_eq!((px[0], px[2]), (Color32::BLACK, Color32::WHITE));
            assert_eq!(px[1], Color32::from_gray(px[1].r()));
            (overlay.key, px[1].r())
        };
        app.run("edit.colorSettings", json!({"workingGray":"dot-gain-20-compat","monitorProfile":"srgb"})).unwrap();
        let (key, dot) = view(&app);
        app.run("edit.colorSettings", json!({"workingGray":"gray-gamma-2.2"})).unwrap();
        let (new_key, gamma) = view(&app);
        assert_ne!(key, new_key);
        assert!(gamma < dot, "ink {ink}: {gamma} vs {dot}");
        app.run("edit.colorSettings", json!({"spotDotGain":30})).unwrap();
        assert_eq!(view(&app).1, gamma);
        assert_eq!(stored(&app), before);
    }
}

#[test]
fn a_replaced_working_gray_file_changes_the_solo_channel_tones() {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("gray.icc");
    let write = |id: &str| std::fs::write(&file, craft::cms::Builtin::from_id(id).unwrap().profile().to_bytes().as_slice()).unwrap();
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1, "height": 1})).unwrap();
    app.run("channel.new", json!({})).unwrap();
    app.run("channel.target", json!({"channel":0})).unwrap();
    app.session
        .edit("levels", |doc, _| {
            let b = doc.bounds();
            doc.channels[0].surface.write_region(b, &[0.5]);
            Ok(())
        })
        .unwrap();
    write("dot-gain-20-compat");
    app.run("edit.colorSettings", json!({"workingGray": file.to_str().unwrap(), "monitorProfile":"srgb"})).unwrap();
    let tone = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        preview(app, st, &st.doc, 1).unwrap()[0].r()
    };
    let dot = tone(&app);
    write("gray-gamma-2.2");
    assert!(tone(&app) < dot);
}
