use super::content_aware::channel_mask;
use super::{
    Document, EngineError, LayerId, PixelFormat, Rect, Result, Session, Surface, Value, bad, bool_or, content_aware_scale_layer, f32_or, json, to_rgba,
    visible_pixel_layer, writable_surface,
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

/// A recorded transform uses a relative placement. The native command can also
/// supply scale percentages without opting into transform playback.
pub(crate) fn relative_content_aware_scale(p: &Value) -> bool {
    ["reference", "dx", "dy"].iter().any(|key| p.get(*key).is_some_and(|v| !v.is_null()))
}

/// A reopened selection can lose the rectangle recorded by a solid fill.
/// Prove solidity a tile at a time before using its bounding box as the edit boundary.
fn solid_selection(mask: &Surface) -> Result<bool> {
    if mask.readable_solid_selection().is_some() {
        return Ok(true);
    }
    let bounds = mask.content_bounds();
    mask.scratch_health().map_err(EngineError::Other)?;
    if bounds.is_empty() || bounds.tile_count() > mask.tile_count() as u64 || mask.default_pixel().first() != Some(&0.0) {
        return Ok(false);
    }
    for tile in bounds.tiles() {
        if !mask.try_read_region(tile.rect().intersect(&bounds))?.iter().all(|&v| v == 1.0) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn check_relative_target(s: &Session, p: &Value, doc: &Document, id: LayerId) -> Result<()> {
    if p.get("target").and_then(Value::as_str).is_some_and(|name| name != "pixels")
        || crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::Pixels
        || (p.get("target").is_none() && !crate::distort_cmds::names_layer(p) && crate::channel_cmds::targeted_channel(s).is_some())
    {
        return Err(EngineError::Other("Relative Content-Aware Scale requires a pixel layer target.".into()));
    }
    if doc.mode == photocraft_color::ColorMode::Indexed {
        return Err(EngineError::Other("Relative Content-Aware Scale cannot preserve the indexed colour table.".into()));
    }
    if crate::layer_multi_cmds::move_targets(doc, &[id]).iter().any(|&other| other != id) {
        return Err(EngineError::Other("Relative Content-Aware Scale cannot transform linked layers together.".into()));
    }
    Ok(())
}

// Refuse while dispatch can still restore a floating selection. Read at most
// one tile at a time and stop as soon as the first visible pixel is found.
fn check_selected_pixels(surf: &Surface, region: Rect) -> Result<()> {
    for tile in region.tiles() {
        let pixels = surf.try_read_region(tile.rect().intersect(&region))?;
        if pixels.chunks_exact(surf.format().channels()).any(|px| px.last().is_some_and(|a| *a > 0.0)) {
            return Ok(());
        }
    }
    Err(EngineError::Other("There are no layer pixels in the selection to scale.".into()))
}

fn amount_of(p: &Value) -> f32 {
    let amount = f32_or(p, "amount", 100.0).clamp(0.0, 100.0) / 100.0;
    if amount.is_finite() { amount } else { 1.0 }
}

/// Refuse a relative scale whose buffers together would pass the memory budget, before any is
/// allocated: each rectangle alone can fit while the source, the carved and resampled results, the
/// width pass and its transpose (when the height changes) and their blend do not. Saturating arithmetic: an overflow is a refusal.
fn check_working_set(region: Rect, dst: Rect, format: PixelFormat, p: &Value, amount: f32) -> Result<()> {
    let bpp = format.bytes_per_pixel() as u64;
    let px = |r: Rect| u64::from(r.width()).saturating_mul(u64::from(r.height()));
    let (src, out) = (px(region).saturating_mul(bpp), px(dst).saturating_mul(bpp));
    let (carves, resamples) = (amount > 0.0, amount < 1.0);
    let protects = p.get("protect").is_some_and(|v| !v.is_null() && v.as_str() != Some("none")) || bool_or(p, "protectSkinTones", false);
    let mut total = src;
    if protects {
        // The protection plane, and for skin tones an RGBA copy and the skin plane.
        total = total.saturating_add(px(region).saturating_mul(if bool_or(p, "protectSkinTones", false) { 24 } else { 4 }));
    }
    if carves {
        // The carve's working copy of the source, and its result.
        total = total.saturating_add(src).saturating_add(out);
        if region.height() != dst.height() {
            // The height pass: the width pass's result (new width at the old height) and its
            // transpose are both live, and the final transpose needs another result-sized buffer.
            let wide_px = u64::from(dst.width()).saturating_mul(u64::from(region.height()));
            let wide = wide_px.saturating_mul(bpp);
            total = total.saturating_add(wide.saturating_mul(2)).saturating_add(out);
            if protects {
                // The resampled protection plane and its transpose, 4 bytes per pixel each.
                total = total.saturating_add(wide_px.saturating_mul(8));
            }
        }
    }
    if resamples {
        total = total.saturating_add(out);
    }
    if carves && resamples {
        // The blend of the two.
        total = total.saturating_add(out);
    }
    let budget = crate::transform_cmds::active_budget();
    if total > budget {
        let mb = |b: u64| b.div_ceil(1 << 20);
        return Err(EngineError::Other(format!(
            "too large to scale: the buffers for a {} x {} px area scaled to {} x {} px would take {} MB, more than the {} MB Memory Usage allows (Preferences › Performance); the document was not changed",
            region.width(),
            region.height(),
            dst.width(),
            dst.height(),
            mb(total),
            budget >> 20
        )));
    }
    Ok(())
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
    // Relative action playback used to go through Free Transform. Preserve its position lock
    // and refuse a mask that the rectangular scale operation would erase outside the selection.
    let relative = relative_content_aware_scale(p);
    let layer = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    if relative {
        check_relative_target(s, p, &doc, id)?;
        if layer.mask.as_ref().is_some_and(|mask| mask.linked) || layer.vector_mask.as_ref().is_some_and(|mask| mask.linked) {
            return Err(EngineError::Other("Relative Content-Aware Scale cannot transform a linked mask.".into()));
        }
        match &doc.selection {
            None if doc.effective_locks(id).position => return Err(EngineError::Other("The layer position is locked.".into())),
            Some(mask) if !solid_selection(mask)? => {
                return Err(EngineError::Other("Relative Content-Aware Scale requires a solid rectangular selection or no selection.".into()));
            }
            _ => {}
        }
    }
    // Only the shown pixels would be scaled, and they must stay one of the layer's variations.
    if layer.generative.is_some() {
        return Err(EngineError::Other(crate::generative_cmds::PAINT_REFUSAL.into()));
    }
    let surf = layer.surface().ok_or(EngineError::NoLayer(id))?;
    let region = match &doc.selection {
        Some(sel) => sel.content_bounds().intersect(&doc.bounds()),
        None if relative => crate::transform_cmds::whole_layer_bounds(&doc, layer),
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
    // Recorded transforms keep a point of the old box fixed, then translate it (#30955).
    // The ordinary command keeps its top-left default and absolute placement.
    let (ax, ay) = match p.get("reference") {
        None | Some(Value::Null) => (0.0, 0.0),
        Some(Value::String(name)) => crate::image_cmds::anchor_factors(cmd, name).map_err(|_| bad(cmd, "`reference` must name a point on the box"))?,
        _ => return Err(bad(cmd, "`reference` must name a point on the box")),
    };
    let at = |key: &str, delta: &str, cur: i32, shift: f64| -> Result<i32> {
        let absolute = p.get(key).filter(|v| !v.is_null());
        let offset = p.get(delta).filter(|v| !v.is_null());
        let number = |name: &str, v: &Value| v.as_f64().ok_or_else(|| bad(cmd, format!("`{name}` must be a number")));
        let pos = match (absolute, offset) {
            (Some(_), Some(_)) => return Err(bad(cmd, format!("use either `{key}` or `{delta}`"))),
            (Some(v), None) => number(key, v)?,
            (None, Some(v)) => f64::from(cur) + shift + number(delta, v)?,
            (None, None) if !relative && shift == 0.0 => return Ok(cur),
            (None, None) => f64::from(cur) + shift,
        };
        // An absolute coordinate on one axis keeps native rounding even when the
        // other axis is an offset from a recorded reference point.
        let relative_axis = relative && absolute.is_none();
        if !(-CAS_POSITION_LIMIT..=CAS_POSITION_LIMIT).contains(&pos) {
            // Without a parameter for this axis, the layer's own position is what is out of reach.
            let message = match (absolute, offset) {
                (None, None) => format!("the box must stay within ±300000 px: its `{key}` position is out of reach"),
                (Some(_), _) => format!("`{key}` must place the box within ±300000 px"),
                (None, Some(_)) => format!("`{delta}` must place the box within ±300000 px"),
            };
            return Err(bad(cmd, message));
        }
        Ok(if relative_axis { (pos + 0.5).floor() as i32 } else { pos.round() as i32 })
    };
    let x = at("x", "dx", region.x0, (w as f64 - f64::from(nw)) * ax)?;
    let y = at("y", "dy", region.y0, (h as f64 - f64::from(nh)) * ay)?;
    let dst = Rect::from_xywh(x, y, nw, nh);
    if relative {
        // Both rectangles become dense float buffers, even when the stored layer is sparse.
        let format = PixelFormat::new(surf.format().mode, photocraft_color::SampleType::F32, true);
        let identity = crate::smart_cmds::affine_homography(&photocraft_geom::Affine::IDENTITY);
        crate::transform_cmds::check_budget(region, &identity, "scale source", format)?;
        crate::transform_cmds::check_budget(dst, &identity, "scale result", format)?;
        check_working_set(region, dst, format, p, amount_of(p))?;
        if doc.selection.is_some() && surf.format().alpha {
            check_selected_pixels(surf, region)?;
        }
    }
    let amount = amount_of(p);
    // Protection: an alpha channel and/or skin tones.
    let protect = match p.get("protect").filter(|v| !v.is_null() && v.as_str() != Some("none")) {
        Some(v) => Some(channel_mask(&doc, v).cloned().ok_or_else(|| bad(cmd, "`protect` must name an alpha channel (index or name) or \"none\""))?),
        None => None,
    };
    let skin_tones = bool_or(p, "protectSkinTones", false);
    Ok(CasPlan { doc, layer: id, region, dst, amount, protect, skin_tones })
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
    use photocraft_algo::seam::{carve_with, resize_bilinear, skin_mask};
    let n = fmt.channels();
    if skin_tones {
        let rgba: Vec<f32> = img.chunks_exact(n).flat_map(|px| to_rgba(&fmt, px)).collect();
        let skin = skin_mask(w, h, 4, &rgba);
        protect = Some(match protect {
            Some(pm) => pm.iter().zip(&skin).map(|(a, b)| a.max(*b)).collect(),
            None => skin,
        });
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
        _ => {
            let mut blended = Vec::new();
            blended.try_reserve_exact(carved.len().min(plain.len())).map_err(|_| EngineError::Other("not enough memory to blend the scaled pixels".into()))?;
            blended.extend(carved.iter().zip(&plain).map(|(c, l)| l + (c - l) * amount));
            blended
        }
    })
}

pub(super) fn content_aware_scale(s: &mut Session, p: &Value) -> Result<Value> {
    let CasPlan { doc, layer: id, region, dst, amount, protect: protect_mask, skin_tones } = cas_plan(s, p)?;
    let (w, h) = (region.width() as usize, region.height() as usize);
    let (nw, nh) = (dst.width() as usize, dst.height() as usize);
    let label = "Content-Aware Scale";
    let background = s.tools.background;
    let selected_transform = doc.selection.is_some() && relative_content_aware_scale(p);
    // A background job when started with `Session::start` (#210): seam carving runs on a worker
    // against the document snapshot and checks for cancellation before every seam.
    crate::jobs::run(
        s,
        label,
        true,
        move |ctx| {
            ctx.progress(0.0, label);
            let surf = doc.layer(id).and_then(|l| l.surface()).ok_or(EngineError::NoLayer(id))?;
            let img = surf.try_read_region(region)?;
            let protect: Option<Vec<f32>> =
                protect_mask.map(|m| (0..w * h).map(|i| m.sample_channel(region.x0 + (i % w) as i32, region.y0 + (i / w) as i32, 0)).collect());
            cas_pixels(ctx, label, &img, (w, h), surf.format(), protect, skin_tones, (nw, nh), amount)
        },
        move |s, out| {
            s.edit(label, |doc, _| {
                // The scaled area is vacated as Delete leaves it: transparent, or on the Background,
                // which can't hold transparency, the background colour (Photoshop).
                writable_surface(doc, id)?;
                crate::edit_cmds::clear_area(doc, id, region, None, background)?;
                let surf = writable_surface(doc, id)?;
                if selected_transform && surf.format().alpha {
                    // A transformed selection floats over the remaining layer pixels.
                    let mut moved = Surface::new(surf.format());
                    moved.try_write_region(dst, &out)?;
                    crate::transform_cmds::composite_over_checked(surf, &moved, &Default::default())?;
                } else {
                    surf.try_write_region(dst, &out)?;
                }
                surf.prune();
                // A rectangular selection outlines the scaled box afterwards (#30949). Only a proven
                // solid rectangle does; any other selection stays as it was. An unreadable scratch
                // tile in another document neither hides this proof nor stops the new one.
                if selected_transform || doc.selection.as_ref().and_then(Surface::readable_solid_selection).is_some() {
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
        let out = cas_pixels(ctx, "Content-Aware Scale", &img, (pw, ph), fmt, protect, *skin_tones, (pnw, pnh), *amount)?;
        let mut s = Surface::new(fmt);
        s.write_region(Rect::from_xywh(0, 0, pnw as u32, pnh as u32), &out);
        Ok(s)
    }
}

#[cfg(test)]
#[path = "content_aware_scale_background_tests.rs"]
mod content_aware_scale_background_tests;
