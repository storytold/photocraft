use photocraft_color::{ColorMode, SampleType};

use super::{
    BlendMode, Document, EngineError, FadeSource, FadeTarget, Layer, LayerContent, Rect, Result, Session, Surface, Value, bad, f32_or, from_rgba_into, json,
    parse_blend, str_or, surface_of, surface_of_mut, to_rgba,
};

// ------------------------------------------------------------------ Fade

pub(super) fn can_fade(s: &Session) -> std::result::Result<(), String> {
    let st = s.active().ok_or("no document open")?;
    let f = s.edit_state.fade.as_ref().ok_or("nothing to fade")?;
    // Right after the step (or only visibility changes since), right after a Fade of it, which
    // fading again replaces, or right after the Undo of that Fade (#13804). Any other change since
    // (selecting a layer, a sampler, …) still disables it.
    let current = st.history.row_id(st.history.past_len());
    let available = f.revision == st.revision
        || f.faded
            .is_some_and(|(id, rev)| (current == Some(id) && st.revision == rev) || (current.is_some() && current == f.op_state && st.revision == rev + 1));
    if f.doc != st.doc.id || !available || before_state(st, f).is_none() {
        return Err("Fade is only available right after a filter, adjustment or painting step".into());
    }
    // A filter on a Smart Object became a Smart Filter: its own opacity and blend mode do what Fade would, so Fade is
    // not offered there (#28764).
    if let FadeTarget::Pixels(layer) = f.target
        && st.doc.layer(layer).is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Smart(_)))
    {
        return Err("Fade is not available after a Smart Filter: use the filter's Blending Options in the Layers panel".into());
    }
    let exists = match f.target {
        FadeTarget::Inks => st.doc.channels.iter().any(|c| c.spot.is_some()),
        target => surface_of(&st.doc, target).is_some(),
    };
    if !exists {
        return Err(match f.target {
            FadeTarget::Pixels(_) | FadeTarget::Mask(_) => "the faded layer no longer exists".into(),
            FadeTarget::Channel(_) | FadeTarget::Inks | FadeTarget::QuickMask => "the faded channel no longer exists".into(),
        });
    }
    Ok(())
}

/// The state before the faded step, which Fade blends back towards, while the history holds it.
pub(super) fn before_state(st: &crate::DocState, f: &FadeSource) -> Option<std::sync::Arc<Document>> {
    // No past row was left to name the state before the step (History States = 1): the document kept from its record.
    let Some(before) = f.before else { return f.before_doc.clone() };
    let i = st.history.row_of(before)?;
    if i < st.history.past_len() { st.history.state(i) } else { None }
}

/// The modes in which Fade's opacity acts as a layer's Fill does in them, not as a mix of the
/// 100 % result with the base: Color Burn, Color Dodge, Vivid Light, Hard Mix and Difference
/// (#13807, measured on an 8-bit RGB layer). Linear Burn, Linear Dodge and Linear Light, the
/// rest of [`photocraft_compose::psblend::fill_is_special`], measured the same either way and
/// keep the mix.
fn fades_as_fill(mode: BlendMode) -> bool {
    matches!(mode, BlendMode::ColorBurn | BlendMode::ColorDodge | BlendMode::VividLight | BlendMode::HardMix | BlendMode::Difference)
}

/// Blend `after` back towards `before` over `area`: `before + opacity × (B(before, after) − before)`
/// with blend mode `mode` (premultiplied, so alpha changes fade too). Dissolve instead takes, per
/// pixel, `after` or `before` whole, with `opacity` as the odds of `after`. Below 100 % in an
/// 8-bit RGB surface, the [`fades_as_fill`] modes blend `after` over `before` as a layer at that
/// Fill ([`photocraft_compose::psblend::composite_fill`]): the alpha is the mix's, and a pixel
/// transparent before or after the step comes out as the mix leaves it.
pub fn fade_surface(before: &Surface, after: &mut Surface, area: Rect, mode: BlendMode, opacity: f32) -> Result<()> {
    fade_surface_in(before, after, area, mode, opacity, None, false)
}

/// [`fade_surface`] for a step that ran inside `selection` (grey coverage, document pixels): a
/// blend mode's effect is weighted by the coverage, `before + opacity × s × (B(before, after) −
/// before)`, so pixels the selection kept out of the step stay as they are (#15603). Normal and
/// Dissolve need no weight: outside the step `after` is `before`, and a pixel blended with itself
/// is unchanged in those modes only.
fn fade_surface_in(before: &Surface, after: &mut Surface, area: Rect, mode: BlendMode, opacity: f32, selection: Option<&Surface>, ink: bool) -> Result<()> {
    let fmt = after.format();
    let n = fmt.channels();
    let k = opacity.clamp(0.0, 1.0);
    // Dissolve at 100 % keeps every pixel of the step's result.
    if area.is_empty() || n == 0 || (mode == BlendMode::Dissolve && k >= 1.0) {
        return Ok(());
    }
    let b = crate::allocation::read_region(before, area, "fading pixels")?;
    let mut a = crate::allocation::read_region(after, area, "fading pixels")?;
    if mode == BlendMode::Dissolve {
        // Dissolve: each pixel is the step's result or the pixel before it, alpha included, never
        // a mix; the opacity is the odds of the result. The noise follows the pixel's position,
        // so the pick is the same across tiles and between the preview and OK (#13809).
        let at = (area.y0..area.y1).flat_map(|y| (area.x0..area.x1).map(move |x| (x, y)));
        for ((pa, pb), (x, y)) in a.chunks_exact_mut(n).zip(b.chunks_exact(n)).zip(at) {
            if photocraft_color::dither_noise(x, y) >= k {
                pa.copy_from_slice(pb);
            }
        }
        after.try_write_region(area, &a)?;
        return Ok(());
    }
    let lerp_premul = |pb: &[f32], pa: &[f32], out: &mut [f32], alpha: bool, k: f32| {
        let m = out.len();
        if !alpha {
            for c in 0..m {
                out[c] = pb[c] + (pa[c] - pb[c]) * k;
            }
            return;
        }
        let (ab, aa) = (pb[m - 1], pa[m - 1]);
        let ao = ab + (aa - ab) * k;
        for c in 0..m - 1 {
            let pm = pb[c] * ab + (pa[c] * aa - pb[c] * ab) * k;
            out[c] = if ao > 1e-9 { pm / ao } else { 0.0 };
        }
        out[m - 1] = ao;
    };
    // 16- and 32-bit, Grayscale, Lab and CMYK weren't measured (#13807) and keep the mix.
    let as_fill = k < 1.0 && fades_as_fill(mode) && fmt.mode == ColorMode::Rgb && fmt.sample == SampleType::U8;
    let mut tmp = crate::allocation::filled(n, 0.0f32, "fading pixels")?;
    let plain = mode == BlendMode::Normal || (n == 1 && !ink);
    // The selection over `area` (its first channel is the coverage); only a blend mode reads it.
    let coverage = match selection {
        Some(sel) if !plain => Some((crate::allocation::read_region(sel, area, "fading pixels")?, sel.channels().max(1))),
        _ => None,
    };
    for (i, (pa, pb)) in a.chunks_exact_mut(n).zip(b.chunks_exact(n)).enumerate() {
        if plain {
            lerp_premul(pb, pa, &mut tmp, fmt.alpha, k);
            pa.copy_from_slice(&tmp);
        } else {
            let s = coverage.as_ref().map_or(1.0, |(c, m)| c.get(i * m).copied().unwrap_or(0.0).clamp(0.0, 1.0));
            // A pixel the step changed outside the selection (Content-Aware Fill's adjusted fill
            // area, Content-Aware Move's old place) fades in full, as before #15603.
            let s = if s <= 0.0 && pa != pb { 1.0 } else { s };
            if s <= 0.0 {
                // Outside the selection the step left the pixel alone; so does Fade.
                continue;
            }
            if ink {
                // Inks store coverage (1 is black). Blend the tones, then mix back in ink space.
                let tone = |v: f32| [1.0 - v, 1.0 - v, 1.0 - v, 1.0];
                let blended = photocraft_color::blend::composite(mode, tone(pb[0]), tone(pa[0]), 1.0);
                pa[0] = pb[0] + (1.0 - blended[0] - pb[0]) * k * s;
                continue;
            }
            let rb = to_rgba(&fmt, pb);
            let ra = to_rgba(&fmt, pa);
            let mut o = [0.0f32; 4];
            if as_fill {
                o = photocraft_compose::psblend::composite_fill(mode, rb, ra, 1.0, k * s, 1.0);
            } else {
                let blended = photocraft_color::blend::composite(mode, rb, ra, 1.0);
                lerp_premul(&rb, &blended, &mut o, true, k * s);
            }
            let mut enc = [0.0f32; 8];
            from_rgba_into(&fmt, o, &mut enc);
            pa.copy_from_slice(&enc[..n]);
        }
    }
    after.try_write_region(area, &a)?;
    Ok(())
}

/// Whether an ink blend in `mode` changes a pixel of coverage `v` that the step left as it was,
/// which Normal and Dissolve never do. Such pixels are not in the content bounds when `v` is the
/// channel's default.
fn ink_blend_moves_equal(mode: BlendMode, v: f32) -> bool {
    if matches!(mode, BlendMode::Normal | BlendMode::Dissolve) {
        return false;
    }
    let tone = [1.0 - v, 1.0 - v, 1.0 - v, 1.0];
    let blended = photocraft_color::blend::composite(mode, tone, tone, 1.0);
    (1.0 - blended[0] - v).abs() > 1e-6
}

/// One layer, mask or channel with its own pixels and bounds before the step.
struct FadePlane {
    target: FadeTarget,
    before: Surface,
    area: Rect,
}

/// Every plane of the last step shares one blend, preview and history state.
struct FadeJob {
    planes: Vec<FadePlane>,
    inks: bool,
    label: String,
    mode: BlendMode,
    opacity: f32,
    /// The document's selection, which is the step's: changing the selection disables Fade. `None`
    /// for a step that ignored the selection ([`FadeSource::ignored_selection`]).
    selection: Option<Surface>,
}

/// The document Fade blends: the current one, or right after a Fade of the step (which fading again
/// replaces) the step's own result before it (#13804).
fn fade_base(s: &Session) -> Option<std::sync::Arc<Document>> {
    let st = s.active()?;
    let current = st.history.row_id(st.history.past_len());
    let again = s.edit_state.fade.as_ref().is_some_and(|f| f.faded.is_some_and(|(id, _)| current == Some(id)));
    if !again {
        return Some(st.doc.clone());
    }
    // The document the earlier Fade was recorded over, which taking it back restores: in non-linear
    // history an undone Fade can sit right before it in the list, so not simply the row before.
    st.history.recorded_before().or_else(|| st.history.state(st.history.past_len().checked_sub(1)?))
}

/// The pixels of the faded target in the state before the step. A type layer that the step rasterized (Last Filter's one
/// step, #30213) has none of its own there: they are what rasterizing makes of it, its rendering in the document's pixel
/// format, which is drawn afresh when the layer has no cached one.
fn before_surface(prev: &Document, target: FadeTarget) -> Option<Surface> {
    if let FadeTarget::Pixels(id) = target
        && let Some(Layer { content: LayerContent::Text(text), .. }) = prev.layer(id)
    {
        let format = prev.pixel_format();
        let surface = match &text.cache {
            Some(cache) => cache.clone(),
            None => {
                let mut text = text.clone();
                crate::type_cmds::refresh_at(prev.resolution_dpi, format, &mut text);
                text.cache.take()?
            }
        };
        return Some(if surface.format() == format { surface } else { surface.convert(format) });
    }
    surface_of(prev, target).cloned()
}

fn fade_job(s: &Session, p: &Value) -> Result<FadeJob> {
    let cmd = "edit.fade";
    let src = s.edit_state.fade.clone().ok_or_else(|| bad(cmd, "nothing to fade"))?;
    let opacity = f32_or(p, "opacity", 100.0).clamp(0.0, 100.0) / 100.0;
    let mode = parse_blend(str_or(p, "mode", "normal")).ok_or_else(|| bad(cmd, "unknown blend mode"))?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let prev = before_state(st, &src).ok_or_else(|| bad(cmd, "no previous state"))?;
    let base = fade_base(s).ok_or(EngineError::NoDocument)?;
    let inks = src.target == FadeTarget::Inks;
    let mut planes = Vec::new();
    let mut add = |target| -> Result<()> {
        let before = before_surface(&prev, target).ok_or_else(|| EngineError::Other("the layer or channel did not exist before this step".into()))?;
        let now = surface_of(&base, target).ok_or_else(|| EngineError::Other("the faded layer or channel no longer exists".into()))?;
        if now.format() != before.format() {
            return Err(EngineError::Other("can't fade a step that changed the layer's pixel format".into()));
        }
        // A uniform mask can change every pixel without storing a single tile. So can an ink blend
        // that moves equal default pixels (Difference turns coverage 0 into 1), which then must be
        // blended over the whole canvas as the pixels inside the content bounds are.
        let (before_default, now_default) = (before.default_pixel(), now.default_pixel());
        let moves_default = inks && before_default.first().is_some_and(|&v| ink_blend_moves_equal(mode, v));
        let area = if before_default != now_default || moves_default { st.doc.bounds() } else { before.content_bounds().union(&now.content_bounds()) };
        planes.push(FadePlane { target, before, area });
        Ok(())
    };
    if inks {
        for (i, channel) in base.channels.iter().enumerate() {
            if channel.spot.is_some() {
                add(FadeTarget::Channel(i))?;
            }
        }
    } else {
        add(src.target)?;
    }
    // A step that changed the whole layer whatever was selected has no selection to weigh by.
    let selection = if src.ignored_selection { None } else { st.doc.selection.clone() };
    Ok(FadeJob { planes, inks, label: src.label, mode, opacity, selection })
}

fn apply_fade(doc: &mut Document, j: &FadeJob) -> Result<()> {
    for plane in &j.planes {
        let surf = surface_of_mut(doc, plane.target).ok_or_else(|| EngineError::Other("the faded layer or channel no longer exists".into()))?;
        fade_surface_in(&plane.before, surf, plane.area, j.mode, j.opacity, j.selection.as_ref(), j.inks)?;
        surf.prune();
    }
    Ok(())
}

pub(super) fn fade(s: &mut Session, p: &Value) -> Result<Value> {
    let current = |s: &Session| s.active().and_then(|st| st.history.row_id(st.history.past_len()));
    // Fading again right after a Fade replaces it: back to the step's state first, so the new Fade
    // blends the step's own result over the pixels before it, and the history keeps one Fade
    // state (#13804).
    let again = s.edit_state.fade.as_ref().is_some_and(|f| f.faded.is_some_and(|(id, _)| current(s) == Some(id)));
    // The job reads the state before an earlier Fade straight from the history, so everything that can
    // fail is done before that Fade is taken back: a bad parameter, a missing earlier state, a changed
    // pixel format.
    let j = fade_job(s, p)?;
    if again {
        // A dry run on the state the real one will start from, so a failure in the blend (an
        // allocation, say) also leaves the earlier Fade where it was.
        let base = fade_base(s).ok_or(EngineError::NoDocument)?;
        apply_fade(&mut Document::clone(&base), &j)?;
        s.rollback();
    }
    let label = format!("Fade {}", j.label);
    s.edit(&label, |doc, _| apply_fade(doc, &j))?;
    let (state, revision) = (current(s), s.active().map(|st| st.revision));
    if let Some(f) = s.edit_state.fade.as_mut() {
        f.faded = state.zip(revision);
    }
    Ok(json!({"faded": j.label, "opacity": j.opacity * 100.0, "mode": j.mode.label()}))
}

/// Edit › Fade with given params, captured from the session without a history step: the Fade
/// dialog's live preview (#8230). [`FadePreview::render`] does the blend and can run off the
/// session (the preview worker). The document copy shares its tiles with the session's, and
/// only the tiles in the faded area are blended and rewritten.
pub struct FadePreview {
    doc: Document,
    job: FadeJob,
}

impl FadePreview {
    /// The active document as Edit › Fade would leave it.
    pub fn render(mut self) -> Result<Document> {
        apply_fade(&mut self.doc, &self.job)?;
        Ok(self.doc)
    }
}

/// What Edit › Fade with `p` would do to the active document. `Err` when Fade isn't available
/// or `p` is invalid.
pub fn fade_preview(s: &Session, p: &Value) -> Result<FadePreview> {
    can_fade(s).map_err(|e| bad("edit.fade", e))?;
    let job = fade_job(s, p)?;
    let doc = Document::clone(&*fade_base(s).ok_or(EngineError::NoDocument)?);
    Ok(FadePreview { doc, job })
}

#[cfg(test)]
#[path = "fade_dissolve_tests.rs"]
mod dissolve_tests;

#[cfg(test)]
#[path = "fade_special_modes_tests.rs"]
mod special_modes_tests;
