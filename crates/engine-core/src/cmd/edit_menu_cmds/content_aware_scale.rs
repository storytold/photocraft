use super::content_aware::channel_mask;
use super::{
    Document, EngineError, LayerId, PixelFormat, Rect, Result, Session, Surface, Value, bad, bool_or, content_aware_scale_layer, content_aware_scale_locked,
    f32_or, json, to_rgba, visible_pixel_layer,
};

// ------------------------------------------------------------------ Content-Aware Scale

/// Reach of Content-Aware Scale's `x`/`y`: the largest document side.
const CAS_POSITION_LIMIT: f64 = 300_000.0;

/// What Content-Aware Scale does, read from its params against the active document: the
/// command and the transform box's live preview ([`ContentAwareScalePreview`]) share it.
struct CasPlan {
    doc: std::sync::Arc<Document>,
    layer: LayerId,
    /// The area scaled: the selection's bounds, else the layer's content.
    region: Rect,
    /// Where the result goes: `x`, `y` (default: the region's corner), `width`, `height`.
    dst: Rect,
    amount: f32,
    protect: Option<Surface>,
    skin_tones: bool,
}

fn cas_plan(s: &Session, p: &Value) -> Result<CasPlan> {
    let cmd = "edit.contentAwareScale";
    // A call naming its `"layer"` (the open box's commit) scales that layer whatever else is selected.
    let id = if crate::distort_cmds::names_layer(p) {
        crate::commands::layer_param(s, p)?
    } else {
        crate::distort_cmds::one_layer_distort(s).map_err(EngineError::Other)?;
        visible_pixel_layer(s).map_err(EngineError::Other)?
    };
    let id = content_aware_scale_layer(s, id).map_err(EngineError::Other)?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let doc = st.doc.clone();
    // Only the shown pixels would be scaled, and they must stay one of the layer's variations.
    if doc.layer(id).is_some_and(|l| l.generative.is_some()) {
        return Err(EngineError::Other(crate::generative_cmds::PAINT_REFUSAL.into()));
    }
    let surf = doc.layer(id).and_then(|l| l.surface()).ok_or(EngineError::NoLayer(id))?;
    let region = match &doc.selection {
        Some(sel) => sel.content_bounds().intersect(&doc.bounds()),
        None => surf.content_bounds(),
    };
    if region.is_empty() {
        return Err(EngineError::Other("nothing to scale: the layer is empty".into()));
    }
    let (w, h) = (region.width() as usize, region.height() as usize);
    let dim = |k: &str, pct: &str, cur: usize| -> Result<u32> {
        let v = match (p.get(k).and_then(Value::as_f64), p.get(pct).and_then(Value::as_f64)) {
            (Some(px), _) => px,
            (None, Some(pc)) => cur as f64 * pc / 100.0,
            (None, None) => cur as f64,
        };
        if !(1.0..=60_000.0).contains(&v) {
            return Err(bad(cmd, format!("`{k}` must be 1..60000 px")));
        }
        Ok(v.round() as u32)
    };
    let (nw, nh) = (dim("width", "scaleX", w)?, dim("height", "scaleY", h)?);
    let at = |k: &str, cur: i32| -> Result<i32> {
        match p.get(k).filter(|v| !v.is_null()) {
            None => Ok(cur),
            Some(v) => match v.as_f64() {
                Some(x) if (-CAS_POSITION_LIMIT..=CAS_POSITION_LIMIT).contains(&x) => Ok(x.round() as i32),
                _ => Err(bad(cmd, format!("`{k}` must be a number of px within ±300000"))),
            },
        }
    };
    let dst = Rect::from_xywh(at("x", region.x0)?, at("y", region.y0)?, nw, nh);
    let amount = f32_or(p, "amount", 100.0).clamp(0.0, 100.0) / 100.0;
    // Protection: an alpha channel and/or skin tones.
    let protect = match p.get("protect").filter(|v| !v.is_null() && v.as_str() != Some("none")) {
        Some(v) => Some(channel_mask(&doc, v).cloned().ok_or_else(|| bad(cmd, "`protect` must name an alpha channel (index or name) or \"none\""))?),
        None => None,
    };
    let skin_tones = bool_or(p, "protectSkinTones", false);
    Ok(CasPlan { doc, layer: id, region, dst, amount: if amount.is_finite() { amount } else { 1.0 }, protect, skin_tones })
}

/// The scaled pixels: `img` (`w`×`h`, `fmt`) seam-carved to `nw`×`nh` where the protection
/// (`protect`, one value per pixel, and the skin tones when asked) steers the seams, blended with
/// a plain resample by `amount` (0..1). Checks `ctx` for cancellation before every seam.
#[allow(clippy::too_many_arguments)]
fn cas_pixels(
    ctx: &crate::jobs::JobCtx,
    label: &str,
    img: &[f32],
    (w, h): (usize, usize),
    fmt: PixelFormat,
    mut protect: Option<Vec<f32>>,
    skin_tones: bool,
    (nw, nh): (usize, usize),
    amount: f32,
) -> Result<Vec<f32>> {
    use photocraft_algo::seam::{carve_with, resize_bilinear};
    let n = fmt.channels();
    if skin_tones {
        protect = Some(with_skin_tones(img, (w, h), fmt, protect));
    }
    ctx.check()?;
    let carved = if amount > 0.0 {
        ctx.stage(0.05, 0.95, label, |ctl| carve_with(w, h, n, img, protect.as_deref(), nw, nh, ctl)).map_err(|_| EngineError::Cancelled)?
    } else {
        Vec::new()
    };
    let plain = if amount < 1.0 { resize_bilinear(w, h, n, img, nw, nh) } else { Vec::new() };
    Ok(match (carved.is_empty(), plain.is_empty()) {
        (false, true) => carved,
        (true, false) => plain,
        _ => carved.iter().zip(&plain).map(|(c, l)| l + (c - l) * amount).collect::<Vec<f32>>(),
    })
}

/// The protection map `protect` with the skin tones of `img` (`fmt`, `w` x `h`) added.
fn with_skin_tones(img: &[f32], (w, h): (usize, usize), fmt: PixelFormat, protect: Option<Vec<f32>>) -> Vec<f32> {
    let rgba: Vec<f32> = img.chunks_exact(fmt.channels().max(1)).flat_map(|px| to_rgba(&fmt, px)).collect();
    let skin = photocraft_algo::seam::skin_mask(w, h, 4, &rgba);
    match protect {
        Some(pm) => pm.iter().zip(&skin).map(|(a, b)| a.max(*b)).collect(),
        None => skin,
    }
}

pub(super) fn content_aware_scale(s: &mut Session, p: &Value) -> Result<Value> {
    let CasPlan { doc, layer: id, region, dst, amount, protect: protect_mask, skin_tones } = cas_plan(s, p)?;
    let (w, h) = (region.width() as usize, region.height() as usize);
    let (nw, nh) = (dst.width() as usize, dst.height() as usize);
    let label = "Content-Aware Scale";
    let background = s.tools.background;
    // With a selection only the selected pixels are scaled, and the rest of the layer stays (#30947).
    let selection = doc.selection.clone();
    let picked = selection.clone();
    // A background job when started with `Session::start` (#210): seam carving runs on a worker
    // against the document snapshot and checks for cancellation before every seam.
    crate::jobs::run(
        s,
        label,
        true,
        move |ctx| {
            ctx.progress(0.0, label);
            let surf = doc.layer(id).and_then(|l| l.surface()).ok_or(EngineError::NoLayer(id))?;
            let protect: Option<Vec<f32>> =
                protect_mask.map(|m| (0..w * h).map(|i| m.sample_channel(region.x0 + (i % w) as i32, region.y0 + (i / w) as i32, 0)).collect());
            match &picked {
                Some(sel) => {
                    let (img, fmt) = lift(&surf.read_region(region), surf.format(), &sel.read_region(region));
                    scale_lifted(ctx, label, img, (w, h), fmt, protect, skin_tones, (nw, nh), amount)
                }
                None => cas_pixels(ctx, label, &surf.read_region(region), (w, h), surf.format(), protect, skin_tones, (nw, nh), amount),
            }
        },
        move |s, out| {
            s.edit(label, |doc, _| {
                scaled_surface(doc, id)?;
                // The area unchanged in size and place is the pixels as they are: split at a soft selection edge and
                // put back over what is left, a pixel would lose alpha (#30947).
                if dst != region {
                    vacate(doc, id, region, selection.as_ref(), background)?;
                    let surf = scaled_surface(doc, id)?;
                    match &selection {
                        // The scaled piece goes over what is left: its transparent parts erase nothing (#30947).
                        Some(_) => place_over(surf, dst, &out)?,
                        None => surf.write_region(dst, &out),
                    }
                    surf.prune();
                }
                // A rectangular selection outlines the scaled box afterwards (#30949). Only a proven
                // solid rectangle does; any other selection stays as it was. An unreadable scratch
                // tile in another document neither hides this proof nor stops the new one.
                if doc.selection.as_ref().and_then(Surface::readable_solid_selection).is_some() {
                    let moved = dst.intersect(&doc.bounds());
                    // A box wholly off the canvas leaves no selection, never an empty one.
                    doc.selection = if moved.is_empty() {
                        None
                    } else {
                        // A solid fill shares its full tiles: no buffer the size of the box.
                        let mut sel = Surface::new(PixelFormat::GRAY8);
                        sel.fill_rect(moved, &[1.0]);
                        if sel.readable_solid_selection() != Some(moved) {
                            return Err(EngineError::Other("the selection could not be moved with the scaled pixels".into()));
                        }
                        Some(sel)
                    };
                }
                Ok(())
            })?;
            Ok(json!({"from": [w, h], "to": [nw, nh], "bounds": [dst.x0, dst.y0, nw, nh]}))
        },
    )
}

/// Vacates the area Content-Aware Scale scales, as Delete leaves it: transparent, or on the Background, which can't
/// hold transparency, the background colour (Photoshop). With a selection only the selected pixels go, by their
/// coverage (#30947).
fn vacate(doc: &mut Document, id: LayerId, region: Rect, selection: Option<&Surface>, background: [f32; 4]) -> Result<()> {
    let on_background = doc.is_background(id);
    let surf = doc.layer_mut(id).and_then(|l| l.surface_mut()).ok_or(EngineError::NoLayer(id))?;
    if on_background {
        crate::pixels::try_fill_surface(surf, region, background, selection, true)
    } else {
        crate::pixels::try_clear_surface(surf, region, selection)
    }
}

/// The layer `id` of `doc` with the area `region` vacated as Content-Aware Scale's commit vacates it, under the
/// document's selection, for the transform box's preview. `background` is the background colour, straight RGBA.
pub fn content_aware_scale_vacate(doc: &mut Document, id: LayerId, region: Rect, background: [f32; 4]) -> Result<()> {
    let selection = doc.selection.clone();
    vacate(doc, id, region, selection.as_ref(), background)?;
    if let Some(surf) = doc.layer_mut(id).and_then(|l| l.surface_mut()) {
        surf.prune();
    }
    Ok(())
}

/// The pixels the transform box of Content-Aware Scale starts from when the document has a selection: the layer's
/// selected pixels in `region`, lifted as the command lifts them ([`lift`]), at their place. `None` without a
/// selection, where the layer's own pixels are the source.
///
/// Lifted a band of rows at a time, so opening the box holds no buffer the size of the area. `Ok(None)` without a
/// selection or a pixel layer; `Err` when the lifted pixels can't be stored.
pub fn content_aware_scale_source(doc: &Document, id: LayerId, region: Rect) -> Result<Option<Surface>> {
    let (Some(sel), Some(surf)) = (doc.selection.as_ref(), doc.layer(id).and_then(|l| l.surface())) else { return Ok(None) };
    let fmt = PixelFormat { alpha: true, ..surf.format() };
    // A scratch read that fails reads as zeros: refuse pixels that were unreadable before the lift or failed during it,
    // as the commit does.
    surf.region_health(region).and_then(|()| sel.region_health(region)).map_err(EngineError::Other)?;
    let generation = photocraft_raster::spill::read_error_generation();
    let mut out = Surface::new(fmt);
    let mut y = region.y0;
    while y < region.y1 {
        let band = Rect::new(region.x0, y, region.x1, region.y1.min(y.saturating_add(SOURCE_BAND_ROWS)));
        let (px, _) = lift(&surf.read_region(band), surf.format(), &sel.read_region(band));
        out.try_write_region(band, &px).map_err(|e| EngineError::Other(e.to_string()))?;
        y = band.y1;
    }
    photocraft_raster::spill::check_since(generation).map_err(EngineError::Other)?;
    Ok(Some(out))
}

/// Rows of the area [`content_aware_scale_source`] lifts at a time.
const SOURCE_BAND_ROWS: i32 = 64;

/// [`cas_pixels`] on lifted pixels (`fmt` has alpha): scaled premultiplied, so the colours of unselected,
/// transparent pixels don't bleed into the selected ones where resampling or an inserted seam averages them (#30947).
#[allow(clippy::too_many_arguments)]
fn scale_lifted(
    ctx: &crate::jobs::JobCtx,
    label: &str,
    mut img: Vec<f32>,
    size: (usize, usize),
    fmt: PixelFormat,
    protect: Option<Vec<f32>>,
    skin_tones: bool,
    new_size: (usize, usize),
    amount: f32,
) -> Result<Vec<f32>> {
    let n = fmt.channels().max(1);
    // Skin tones are found in the pixels' own colours, before they are premultiplied.
    let mut protect = if skin_tones { Some(with_skin_tones(&img, size, fmt, protect)) } else { protect };
    // Protection counts as much as the pixel is in the piece: an unselected pixel (alpha 0) protects nothing, a partly
    // selected or translucent one protects less (its alpha is the layer's alpha times the selection coverage), whether
    // the protection comes from a channel or from skin tones.
    if let Some(pm) = protect.as_mut() {
        pm.iter_mut().zip(img.chunks_exact(n)).for_each(|(p, px)| *p *= px[n - 1].clamp(0.0, 1.0));
    }
    for px in img.chunks_exact_mut(n) {
        if let Some((a, colour)) = px.split_last_mut() {
            colour.iter_mut().for_each(|c| *c *= *a);
        }
    }
    let mut out = cas_pixels(ctx, label, &img, size, fmt, protect, false, new_size, amount)?;
    // No clamp: a 32-bit layer keeps colour values above 1.
    for px in out.chunks_exact_mut(n) {
        if let Some((a, colour)) = px.split_last_mut() {
            let alpha = *a;
            colour.iter_mut().for_each(|c| {
                let straight = *c / alpha;
                *c = if alpha > 0.0 && straight.is_finite() { straight } else { 0.0 };
            });
        }
    }
    Ok(out)
}

/// The selected pixels of `img` (`fmt`, one pixel per value of `cov`): each pixel's alpha times its selection
/// coverage `cov`, in `fmt` with alpha. A format without alpha takes the coverage as its alpha, so the piece's
/// unselected pixels are transparent there too (#30947).
fn lift(img: &[f32], fmt: PixelFormat, cov: &[f32]) -> (Vec<f32>, PixelFormat) {
    let n = fmt.channels().max(1);
    let lifted = PixelFormat { alpha: true, ..fmt };
    let mut out = Vec::with_capacity(cov.len().saturating_mul(lifted.channels()));
    for (px, &k) in img.chunks_exact(n).zip(cov) {
        let k = if k.is_nan() { 0.0 } else { k.clamp(0.0, 1.0) };
        match px.split_last() {
            Some((a, colour)) if fmt.alpha => {
                out.extend_from_slice(colour);
                out.push(a * k);
            }
            _ => {
                out.extend_from_slice(px);
                out.push(k);
            }
        }
    }
    (out, lifted)
}

/// Puts `piece` (the scaled lifted pixels, the layer's format with alpha as [`lift`] makes it) over `surf` at `dst`:
/// straight-alpha "over" on a layer with transparency, a blend by the piece's alpha on one without.
fn place_over(surf: &mut Surface, dst: Rect, piece: &[f32]) -> Result<()> {
    let fmt = surf.format();
    let n = fmt.channels().max(1);
    let pn = PixelFormat { alpha: true, ..fmt }.channels();
    let mut under = surf.read_region(dst);
    for (u, p) in under.chunks_exact_mut(n).zip(piece.chunks_exact(pn)) {
        let Some((&sa, colour)) = p.split_last() else { continue };
        let sa = if sa.is_nan() { 0.0 } else { sa.clamp(0.0, 1.0) };
        if fmt.alpha {
            let Some((da, under_colour)) = u.split_last_mut() else { continue };
            let oa = sa + *da * (1.0 - sa);
            for (d, &c) in under_colour.iter_mut().zip(colour) {
                *d = if oa > 0.0 { (c * sa + *d * *da * (1.0 - sa)) / oa } else { 0.0 };
            }
            *da = oa;
        } else {
            for (d, &c) in u.iter_mut().zip(colour) {
                *d += (c - *d) * sa;
            }
        }
    }
    surf.try_write_region(dst, &under).map_err(|e| EngineError::Other(e.to_string()))
}

/// The pixels the commit scales, under Content-Aware Scale's own lock rule ([`content_aware_scale_locked`]): Lock
/// image pixels lets a scale without a selection through, which the rule of other pixel edits refuses (#30944).
fn scaled_surface(doc: &mut Document, id: LayerId) -> Result<&mut Surface> {
    if let Some(why) = content_aware_scale_locked(doc, id) {
        return Err(EngineError::Other(format!("Could not complete your request because {why}")));
    }
    let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
    if l.generative.is_some() {
        return Err(EngineError::Other(crate::generative_cmds::PAINT_REFUSAL.into()));
    }
    l.surface_mut().ok_or_else(|| EngineError::Other("not a pixel layer".into()))
}

/// Content-Aware Scale on a reduced copy, for the transform box's live preview (#3096): the
/// command's own carving, on the area scaled down so the longer of its sides before and after
/// is at most `max_side` px. Prepared from the session ([`ContentAwareScalePreview::new`]) and
/// [`run`](ContentAwareScalePreview::run) on any thread.
pub struct ContentAwareScalePreview {
    plan: CasPlan,
    max_side: u32,
}

impl ContentAwareScalePreview {
    /// `p` takes `edit.contentAwareScale`'s params; the same ones fail the same way.
    pub fn new(s: &Session, p: &Value, max_side: u32) -> Result<Self> {
        Ok(Self { plan: cas_plan(s, p)?, max_side: max_side.max(1) })
    }

    /// The area scaled, in document px.
    pub fn region(&self) -> Rect {
        self.plan.region
    }

    /// The reduced sizes of the area before and after: `[w, h, new w, new h]`.
    fn reduced(&self) -> [usize; 4] {
        let (region, dst) = (self.plan.region, self.plan.dst);
        let (w, h, nw, nh) = (region.width(), region.height(), dst.width(), dst.height());
        let k = (f64::from(w.max(h).max(nw).max(nh)) / f64::from(self.max_side)).max(1.0);
        let side = |v: u32| ((f64::from(v) / k).round() as usize).max(1);
        [side(w), side(h), side(nw), side(nh)]
    }

    /// The size of [`run`](Self::run)'s result, px.
    pub fn size(&self) -> [u32; 2] {
        let [_, _, w, h] = self.reduced();
        [w as u32, h as u32]
    }

    /// The scaled pixels at the reduced size ([`size`](Self::size)), in the layer's format, as a
    /// surface with its corner at the origin. Checks `ctx` for cancellation before every seam.
    pub fn run(&self, ctx: &crate::jobs::JobCtx) -> Result<Surface> {
        let CasPlan { doc, layer, region, dst: _, amount, protect, skin_tones } = &self.plan;
        let surf = doc.layer(*layer).and_then(|l| l.surface()).ok_or(EngineError::NoLayer(*layer))?;
        let fmt = surf.format();
        let n = fmt.channels();
        let (w, h) = (region.width(), region.height());
        let [pw, ph, pnw, pnh] = self.reduced();
        // Nearest samples of the area (and of the protecting channel) at the reduced size.
        let src_x: Vec<i32> = (0..pw).map(|i| region.x0 + (((i as f64 + 0.5) * f64::from(w) / pw as f64) as i32).min(w as i32 - 1)).collect();
        let src_y = |j: usize| region.y0 + (((j as f64 + 0.5) * f64::from(h) / ph as f64) as i32).min(h as i32 - 1);
        let mut img = Vec::with_capacity(pw * ph * n);
        for j in 0..ph {
            ctx.check()?;
            let row = surf.read_region(Rect::from_xywh(region.x0, src_y(j), w, 1));
            for &x in &src_x {
                let at = (x - region.x0) as usize * n;
                img.extend_from_slice(row.get(at..at + n).ok_or_else(|| EngineError::Other("preview read out of bounds".into()))?);
            }
        }
        let protect = protect.as_ref().map(|m| (0..pw * ph).map(|i| m.sample_channel(src_x[i % pw], src_y(i / pw), 0)).collect());
        // With a selection only the selected pixels, as the command scales them (#30947).
        let (out, fmt) = match &doc.selection {
            Some(sel) => {
                let cov: Vec<f32> = (0..pw * ph).map(|i| sel.sample_channel(src_x[i % pw], src_y(i / pw), 0)).collect();
                let (img, fmt) = lift(&img, fmt, &cov);
                (scale_lifted(ctx, "Content-Aware Scale", img, (pw, ph), fmt, protect, *skin_tones, (pnw, pnh), *amount)?, fmt)
            }
            None => (cas_pixels(ctx, "Content-Aware Scale", &img, (pw, ph), fmt, protect, *skin_tones, (pnw, pnh), *amount)?, fmt),
        };
        let mut s = Surface::new(fmt);
        s.write_region(Rect::from_xywh(0, 0, pnw as u32, pnh as u32), &out);
        Ok(s)
    }
}

#[cfg(test)]
#[path = "content_aware_scale_selection_shape_tests.rs"]
mod content_aware_scale_selection_shape_tests;

#[cfg(test)]
#[path = "content_aware_scale_background_tests.rs"]
mod content_aware_scale_background_tests;
