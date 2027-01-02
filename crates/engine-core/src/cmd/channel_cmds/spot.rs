use super::manage::{fix_view_now, gray_document};
use super::planes::{channel_format, edit_mode, plane_surface, read_plane, tone};
use super::refs::{ChanRef, alpha_index, bad, gray_plane};
use super::view::{ChannelTarget, ChannelView, color_names};
use super::{AlphaChannel, ColorMode, DocState, Document, EngineError, LAST_CHANNEL, Layer, Result, Session, Value, from_rgba, is_last_channel, json};

/// Merge Spot Channel: flattens the image and prints the spot ink into the colour channels.
pub(super) fn merge_spot(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "channel.mergeSpot";
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let i = match p.get("channel") {
        Some(_) => alpha_index(doc, p, "channel", cmd)?,
        None => {
            let view = &s.active().ok_or(EngineError::NoDocument)?.channel_view;
            // With one channel left, every ink is that channel: the last-channel refusal below is the reason.
            if !is_last_channel(doc) {
                view.refuse_all_inks(cmd)?;
            }
            match view.target {
                ChannelTarget::Alpha(i) => i,
                _ => doc.channels.iter().position(|c| c.spot.is_some()).ok_or_else(|| bad(cmd, "no spot channel"))?,
            }
        }
    };
    let (ink, solidity) = doc.channels[i].spot.ok_or_else(|| bad(cmd, "not a spot channel"))?;
    if is_last_channel(doc) {
        return Err(bad(cmd, LAST_CHANNEL));
    }
    s.edit("Merge Spot Channel", |doc, active| {
        let area = doc.bounds();
        let fmt = doc.pixel_format();
        let comp = photocraft_compose::render(doc, area);
        let k = read_plane(&doc.channels[i].surface, area);
        let ink = ink.to_rgb();
        // Ink over the image: opaque at 100% solidity, multiplied (transparent ink) at 0%.
        let data: Vec<f32> = comp
            .px
            .iter()
            .zip(&k)
            .flat_map(|(c, &v)| {
                let rgb: [f32; 3] = std::array::from_fn(|j| {
                    let over = solidity * ink[j] + (1.0 - solidity) * c[j] * ink[j];
                    c[j] + (over - c[j]) * v.clamp(0.0, 1.0)
                });
                from_rgba(&fmt, [rgb[0], rgb[1], rgb[2], 1.0])
            })
            .collect();
        let mut bg = Layer::raster("Background", fmt);
        bg.locks.transparency = true;
        bg.locks.position = true;
        if let Some(sf) = bg.surface_mut() {
            sf.write_region(area, &data);
            sf.prune();
        }
        let id = bg.id;
        doc.layers = vec![bg].into();
        doc.channels.remove(i);
        *active = Some(id);
        Ok(())
    })?;
    if let Some(st) = s.active_mut() {
        st.channel_view = ChannelView::default();
        fix_view_now(st);
    }
    Ok(Value::Null)
}

/// Whether `doc` has a single layer (a Background or a normal one; a group counts as a layer,
/// so a lone group is refused too). As in the reference application only such an image can be
/// split: the split closes the original, so a layered one would lose its layers.
pub(super) fn is_flat(doc: &Document) -> bool {
    matches!(doc.layers.as_slice(), [l] if l.children().is_none())
}

pub(super) const NOT_FLAT: &str = "only a single-layer image can be split: flatten the image first";

/// Native white pixel in `mode`: zero ink for CMYK (which [`tone`] maps to 1.0), and sRGB white
/// converted through [`from_rgba`] for all other modes.
fn white_native(mode: ColorMode, fmt: &photocraft_color::PixelFormat) -> Vec<f32> {
    if mode == ColorMode::Cmyk {
        let mut out = vec![0.0; fmt.channels()];
        if fmt.alpha
            && let Some(a) = out.last_mut()
        {
            *a = 1.0;
        }
        out
    } else {
        from_rgba(fmt, [1.0, 1.0, 1.0, 1.0])
    }
}

/// Render `doc` into native pixel samples (substituting white where `alpha <= 0` when
/// `white_transparent` is true) and, when `want_alpha` is true, its coverage plane.
fn render_split_pixels(doc: &Document, mode: ColorMode, white_transparent: bool, want_alpha: bool) -> Result<(Vec<f32>, usize, Option<Vec<f32>>)> {
    let area = doc.bounds();
    let fmt = doc.pixel_format();
    let n = fmt.channels();
    let out = (n as u64).saturating_mul(4);
    let alpha_bytes = if want_alpha { 4u64 } else { 0u64 };
    // A CMYK composite's channels are its inks: mixed on ink values where the stack allows, since
    // a trip through RGB moves them by a few levels (#9236).
    if mode == ColorMode::Cmyk {
        crate::allocation::check_dense(area, 20u64.saturating_add(out).saturating_add(alpha_bytes), "reading this channel source")?;
        if let Some(buf) = photocraft_compose::cmyk::render_cmyk(doc, area) {
            let mut px = Vec::with_capacity(buf.px.len().saturating_mul(n));
            let mut alpha = want_alpha.then(|| Vec::with_capacity(buf.px.len()));
            for p in &buf.px {
                let a = p[4];
                if let Some(al) = alpha.as_mut() {
                    al.push(a);
                }
                if white_transparent && a <= 0.0 {
                    // Zero ink maps to white (1.0) under `tone(ColorMode::Cmyk, _)`.
                    px.extend(std::iter::repeat_n(0.0, n));
                } else {
                    px.extend(p.iter().copied().take(n));
                }
            }
            if px.len() != buf.px.len() * n {
                return Err(EngineError::Other(format!("Split Channels: an ink pixel has fewer than {n} values")));
            }
            return Ok((px, n, alpha));
        }
    }
    crate::allocation::check_dense(area, 16u64.saturating_add(out).saturating_add(alpha_bytes), "reading this channel source")?;
    let buf = photocraft_compose::render(doc, area);
    let white = white_native(mode, &fmt);
    let mut px = Vec::with_capacity(buf.px.len().saturating_mul(n));
    let mut alpha = want_alpha.then(|| Vec::with_capacity(buf.px.len()));
    for &p in &buf.px {
        let a = p[3];
        if let Some(al) = alpha.as_mut() {
            al.push(a);
        }
        if white_transparent && a <= 0.0 {
            px.extend_from_slice(&white);
        } else {
            px.extend(from_rgba(&fmt, p));
        }
    }
    Ok((px, n, alpha))
}

/// Whether the coverage render of `doc` goes through the native CMYK renderer: a CMYK document
/// whose stack [`photocraft_compose::cmyk::renders_inks`] takes. Any other CMYK document (such as
/// one with a Pattern Overlay) is rendered through RGB.
fn uses_ink_render(doc: &Document, mode: ColorMode) -> bool {
    mode == ColorMode::Cmyk && photocraft_compose::cmyk::renders_inks(doc)
}

/// Bytes per pixel held at the peak of the coverage render of `doc` ([`render_alpha_plane`]):
/// the retained colour samples plus 40 for `render_cmyk` (its output buffer and its rendered tile
/// buffers, 20 each) or 20 for the RGB render, plus 4 for each effect map the render keeps alive
/// over the canvas ([`photocraft_compose::effects::map_count`]: the shape and each effect's maps
/// of every visible layer with effects, held for the whole render).
fn alpha_plane_bytes_per_px(doc: &Document, mode: ColorMode, retained_bytes_per_px: u64) -> u64 {
    let render = if uses_ink_render(doc, mode) { 40u64 } else { 20u64 };
    let effect_maps: u64 = doc
        .layers
        .iter()
        .filter(|l| l.visible && photocraft_compose::effects::has_effects(l))
        .map(|l| (photocraft_compose::effects::map_count(l) as u64).saturating_mul(4))
        .fold(0u64, u64::saturating_add);
    render.saturating_add(retained_bytes_per_px).saturating_add(effect_maps)
}

/// Render `doc`'s final coverage (alpha) plane, including layer opacity, masks, and effects,
/// accounting for `retained_bytes_per_px` already held by the caller.
fn render_alpha_plane(doc: &Document, mode: ColorMode, retained_bytes_per_px: u64) -> Result<Vec<f32>> {
    let area = doc.bounds();
    crate::allocation::check_dense(area, alpha_plane_bytes_per_px(doc, mode, retained_bytes_per_px), "reading this channel source")?;
    if uses_ink_render(doc, mode)
        && let Some(buf) = photocraft_compose::cmyk::render_cmyk(doc, area)
    {
        return Ok(buf.px.iter().map(|p| p[4]).collect());
    }
    let buf = photocraft_compose::render(doc, area);
    Ok(buf.px.iter().map(|p| p[3]).collect())
}

/// Split Channels: one grayscale document per colour and alpha channel (plus a Transparency
/// document for a single non-Background layer); closes the original.
pub(super) fn split(s: &mut Session, p: &Value) -> Result<Value> {
    let idx = s.active_index().ok_or(EngineError::NoDocument)?;
    if !s.documents().get(idx).is_some_and(|d| is_flat(&d.doc)) {
        return Err(bad("channel.split", NOT_FLAT));
    }
    let doc = s.documents()[idx].doc.clone();
    let area = doc.bounds();
    let mode = edit_mode(&doc);
    let transparency_layer = match doc.layers.as_slice() {
        [layer] if !doc.is_background(layer.id) => Some(layer),
        _ => None,
    };
    let (px, n, transparency) = match transparency_layer {
        Some(layer) if !layer.visible => {
            let fmt = doc.pixel_format();
            let n = fmt.channels();
            let npx = (area.width() as usize).saturating_mul(area.height() as usize);
            // Account for `px` (n*4), transparency plane (4), extracted channel plane (4),
            // and `gray_document`'s 2-channel staging buffer (8) held simultaneously.
            crate::allocation::check_dense(area, ((n as u64).saturating_add(4)).saturating_mul(4), "reading this channel source")?;
            let white = white_native(mode, &fmt);
            let mut px = Vec::with_capacity(npx.saturating_mul(n));
            for _ in 0..npx {
                px.extend_from_slice(&white);
            }
            (px, n, Some((layer.name.as_str(), vec![0.0; npx])))
        }
        Some(layer) => {
            // Color documents hold the layer's own unmasked, unpremultiplied pixels without
            // effects, with white where the layer's own alpha is zero. The Transparency document
            // holds final coverage including opacity, masks, and effects (#32104).
            let unmasked_differs = layer.mask.as_ref().is_some_and(|m| m.enabled)
                || layer.vector_mask.as_ref().is_some_and(|m| m.enabled)
                || layer.opacity < 1.0
                || layer.fill_opacity < 1.0
                || photocraft_compose::effects::has_effects(layer);
            if unmasked_differs {
                let retained = (doc.pixel_format().channels() as u64).saturating_mul(4);
                crate::allocation::check_dense(area, alpha_plane_bytes_per_px(&doc, mode, retained), "reading this channel source")?;
                let mut color_doc = (*doc).clone();
                if let Some(l) = color_doc.layers.first_mut() {
                    l.mask = None;
                    l.vector_mask = None;
                    l.opacity = 1.0;
                    l.fill_opacity = 1.0;
                    l.effects.enabled = false;
                }
                let (px, n, _) = render_split_pixels(&color_doc, mode, true, false)?;
                let alpha = render_alpha_plane(&doc, mode, (n as u64).saturating_mul(4))?;
                (px, n, Some((layer.name.as_str(), alpha)))
            } else {
                let (px, n, alpha) = render_split_pixels(&doc, mode, true, true)?;
                (px, n, alpha.map(|a| (layer.name.as_str(), a)))
            }
        }
        None => {
            let (px, n, _) = render_split_pixels(&doc, mode, false, false)?;
            (px, n, None)
        }
    };
    let names = color_names(mode);
    // Duotone was not measured (#27575): it keeps the first letter of its channel and the state "Open".
    let duotone = doc.mode == ColorMode::Duotone;
    let mut docs: Vec<Document> = Vec::new();
    for (c, name) in names.iter().enumerate() {
        let plane: Vec<f32> = px.chunks_exact(n).map(|p| tone(mode, p[c])).collect();
        let name = if duotone { "G" } else { name };
        docs.push(gray_document(&format!("{}_{name}", doc.name), &doc, &plane));
    }
    for ch in &doc.channels {
        docs.push(gray_document(&format!("{}_{}", doc.name, ch.name), &doc, &read_plane(&ch.surface, area)));
    }
    if let Some((layer_name, alpha)) = transparency {
        docs.push(gray_document(&format!("{}_{layer_name} Transparency", doc.name), &doc, &alpha));
    }
    if p.get("closeOriginal").and_then(Value::as_bool).unwrap_or(true) {
        s.close(idx);
    }
    let mut made: Vec<usize> = Vec::with_capacity(docs.len());
    for d in docs {
        made.push(s.add_document(d, None));
        if !duotone && let Some(st) = s.active_mut() {
            st.history.set_current_label("Split Channels");
        }
    }
    Ok(json!({ "documents": made }))
}

/// Why `doc` can't be a channel of a merge with documents like `like`, or `None` when it can
/// (#32099). As in the reference application a source is a grayscale document of the same size and
/// bit depth holding a Background alone: the merge closes it, so a layered one would lose its
/// layers. Resolution and alpha channels don't matter (only the gray channel is used). A document
/// without layers, which the reference was not measured with, is still taken as before.
pub fn merge_misfit(doc: &Document, like: &Document) -> Option<&'static str> {
    let flat = match doc.layers.as_slice() {
        [] => true,
        [l] => doc.is_background(l.id),
        _ => false,
    };
    if doc.mode != ColorMode::Grayscale || doc.size != like.size {
        Some("is not a grayscale document of the same size")
    } else if doc.depth != like.depth {
        Some("has another bit depth")
    } else if !flat {
        Some("has more than a Background layer: flatten it first")
    } else {
        None
    }
}

/// The documents Merge Channels takes ([`merge_misfit`] against the active one), in the order they were
/// opened, as the reference fills Merge Channels (#32095): after Split Channels that is the channel order,
/// whichever document is active. None when the active document itself does not qualify.
pub fn mergeable(s: &Session) -> Vec<usize> {
    let Some(a) = s.active() else { return Vec::new() };
    if merge_misfit(&a.doc, &a.doc).is_some() {
        return Vec::new();
    }
    let ok = |d: &DocState| merge_misfit(&d.doc, &a.doc).is_none();
    let docs = s.documents();
    let opened = s.document_opening_order().iter().filter_map(|id| docs.iter().position(|d| d.doc.id == *id));
    // Every open document is in the opening order; one that is not would follow in tab order.
    let rest = (0..docs.len()).filter(|i| !s.document_opening_order().contains(&docs[*i].doc.id));
    opened.chain(rest).filter(|i| ok(&docs[*i])).collect()
}

/// Merge Channels: flat grayscale documents of one size and depth become the channels of an RGB, CMYK or Lab
/// document (extra documents become alpha channels); the sources close.
pub(super) fn merge(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "channel.merge";
    let mode = match p.get("mode").and_then(Value::as_str).unwrap_or("rgb") {
        "rgb" => ColorMode::Rgb,
        "cmyk" => ColorMode::Cmyk,
        "lab" => ColorMode::Lab,
        other => return Err(bad(cmd, format!("unknown mode `{other}`"))),
    };
    let srcs: Vec<usize> = match p.get("documents").and_then(Value::as_array) {
        Some(a) => a
            .iter()
            .map(|v| v.as_u64().map(|i| i as usize).filter(|i| *i < s.documents().len()).ok_or_else(|| bad(cmd, "bad document index")))
            .collect::<Result<_>>()?,
        None => mergeable(s).into_iter().take(mode.color_channels()).collect(),
    };
    if srcs.len() < mode.color_channels() {
        return Err(bad(cmd, format!("{mode:?} needs {} grayscale documents, got {}", mode.color_channels(), srcs.len())));
    }
    // Each source closes by its *current* index, so a repeated index would shift the later
    // removals onto a document that was never named (#934). Refuse it rather than guess.
    let mut seen = std::collections::HashSet::new();
    if let Some(dup) = srcs.iter().find(|i| !seen.insert(**i)) {
        return Err(bad(cmd, format!("document {dup} is listed more than once")));
    }
    super::limit::admit_merge(srcs.len())?;
    let Some(first) = srcs.first().and_then(|&i| s.documents().get(i)).map(|d| d.doc.clone()) else {
        return Err(bad(cmd, "bad document index"));
    };
    let mut planes = Vec::new();
    for &i in &srcs {
        let d = &s.documents()[i].doc;
        if let Some(why) = merge_misfit(d, &first) {
            return Err(bad(cmd, format!("\"{}\" {why}", d.name)));
        }
        planes.push(gray_plane(d, None, None, ChanRef::Composite)?);
    }
    let name = p
        .get("name")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| crate::file_cmds::untitled_name("Untitled", |n| s.documents().iter().any(|d| d.doc.name == n) || s.held_open_named(n)));
    let mut out = Document::new(name, first.size, mode, first.depth);
    out.resolution_dpi = first.resolution_dpi;
    let fmt = out.pixel_format();
    let cc = mode.color_channels();
    let npx = planes[0].len();
    let mut data = Vec::with_capacity(npx * fmt.channels());
    for i in 0..npx {
        for pl in &planes[..cc] {
            data.push(tone(mode, pl[i]).clamp(0.0, 1.0));
        }
        data.push(1.0);
    }
    let mut bg = Layer::raster("Background", fmt);
    bg.locks.transparency = true;
    bg.locks.position = true;
    if let Some(sf) = bg.surface_mut() {
        sf.write_region(out.bounds(), &data);
        sf.prune();
    }
    out.layers.push(bg);
    let area = out.bounds();
    let cf = channel_format(&out);
    for (k, pl) in planes[cc..].iter().enumerate() {
        out.channels.push(AlphaChannel::new(format!("Alpha {}", k + 1), plane_surface(pl, area, cf)));
    }
    let mut close: Vec<usize> = srcs.clone();
    close.sort_unstable();
    for i in close.into_iter().rev() {
        s.close(i);
    }
    let i = s.add_unsaved_document(out);
    if let Some(result) = s.active_mut() {
        result.history.set_current_label("Merge Channels");
    }
    Ok(json!({ "document": i }))
}

#[cfg(test)]
#[path = "merge_name_history_tests.rs"]
mod merge_name_history_tests;

#[cfg(test)]
#[path = "merge_candidates_tests.rs"]
mod merge_candidates_tests;

#[cfg(test)]
#[path = "split_transparency_tests.rs"]
mod split_transparency_tests;
