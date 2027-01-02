use photocraft_color::SampleType;

use super::manage::{fix_view_now, gray_document, multichannel_document_of};
use super::planes::{channel_format, edit_mode, plane_surface, read_plane, tone};
use super::refs::{ChanRef, alpha_index, bad, gray_plane, native_pixels};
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

/// Split Channels: one grayscale document per colour and alpha channel; closes the original.
pub(super) fn split(s: &mut Session, p: &Value) -> Result<Value> {
    let idx = s.active_index().ok_or(EngineError::NoDocument)?;
    if !s.documents().get(idx).is_some_and(|d| is_flat(&d.doc)) {
        return Err(bad("channel.split", NOT_FLAT));
    }
    let doc = s.documents()[idx].doc.clone();
    let area = doc.bounds();
    let mode = edit_mode(&doc);
    // A CMYK composite's channels are its inks: mixed on ink values where the stack allows, since
    // a trip through RGB moves them by a few levels (#9236).
    let inks = if mode == ColorMode::Cmyk { photocraft_compose::cmyk::render_cmyk(&doc, doc.bounds()) } else { None };
    let (px, n) = match inks {
        Some(buf) => {
            let n = doc.pixel_format().channels();
            let px: Vec<f32> = buf.px.iter().flat_map(|p| p.iter().copied().take(n)).collect();
            if px.len() != buf.px.len() * n {
                return Err(EngineError::Other(format!("Split Channels: an ink pixel has fewer than {n} values")));
            }
            (px, n)
        }
        None => native_pixels(&doc, None)?,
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
/// document (extra documents become alpha channels), or of a Multichannel one; the sources close.
pub(super) fn merge(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "channel.merge";
    let mode = match p.get("mode").and_then(Value::as_str).unwrap_or("rgb") {
        "rgb" => ColorMode::Rgb,
        "cmyk" => ColorMode::Cmyk,
        "lab" => ColorMode::Lab,
        "multichannel" => ColorMode::Multichannel,
        other => return Err(bad(cmd, format!("unknown mode `{other}`"))),
    };
    // Multichannel takes every document it is given, one channel each, from two (#32100); the
    // other modes one document per colour channel, and extra ones become alpha channels.
    let multichannel = mode == ColorMode::Multichannel;
    let fewest = if multichannel { MULTICHANNEL_FEWEST } else { mode.color_channels() };
    let srcs: Vec<usize> = match p.get("documents").and_then(Value::as_array) {
        Some(a) => a
            .iter()
            .map(|v| v.as_u64().map(|i| i as usize).filter(|i| *i < s.documents().len()).ok_or_else(|| bad(cmd, "bad document index")))
            .collect::<Result<_>>()?,
        None if multichannel => mergeable(s),
        None => mergeable(s).into_iter().take(mode.color_channels()).collect(),
    };
    if srcs.len() < fewest {
        // A call without `mode` is RGB; point at Multichannel when it would take these documents.
        let multichannel_fits = p.get("mode").and_then(Value::as_str).is_none()
            && srcs.len() >= MULTICHANNEL_FEWEST
            && srcs.first().and_then(|&i| s.documents().get(i)).is_some_and(|d| d.doc.depth != SampleType::F32);
        let hint = if multichannel_fits { r#"; "mode":"multichannel" merges two or more"# } else { "" };
        return Err(bad(cmd, format!("{mode:?} needs {fewest} grayscale documents, got {}{hint}", srcs.len())));
    }
    // Each source closes by its *current* index, so a repeated index would shift the later
    // removals onto a document that was never named (#934). Refuse it rather than guess.
    let mut seen = std::collections::HashSet::new();
    if let Some(dup) = srcs.iter().find(|i| !seen.insert(**i)) {
        return Err(bad(cmd, format!("document {dup} is listed more than once")));
    }
    // A source another job still works on would be read from its old pixels and closed under the job.
    // So would a source other than the active document with a floating piece, losing the move: only the
    // active document's piece drops before a command (and comes back if the merge is refused).
    for &i in &srcs {
        let Some(d) = s.documents().get(i) else { continue };
        if let Some(job) = s.job_on(d.doc.id) {
            return Err(bad(cmd, format!("\"{}\": “{}” is still running; wait for it to finish or cancel it (Esc)", d.doc.name, job.label)));
        }
        if s.active_index() != Some(i) && crate::float_cmds::floating(d).is_some() {
            return Err(bad(cmd, format!("\"{}\" has a floating selection; drop it first", d.doc.name)));
        }
    }
    super::limit::admit_merge(srcs.len())?;
    let Some(first) = srcs.first().and_then(|&i| s.documents().get(i)).map(|d| d.doc.clone()) else {
        return Err(bad(cmd, "bad document index"));
    };
    if multichannel && first.depth == SampleType::F32 {
        return Err(bad(cmd, "Multichannel is not available for 32-bit documents"));
    }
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
    if multichannel {
        let planes: Vec<&[f32]> = planes.iter().map(Vec::as_slice).collect();
        let out = multichannel_document_of(&name, &first, &planes);
        return Ok(json!({ "document": add_merged(s, &srcs, out, true) }));
    }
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
    Ok(json!({ "document": add_merged(s, &srcs, out, false) }))
}

/// The fewest documents a Multichannel merge takes (#32100).
pub(super) const MULTICHANNEL_FEWEST: usize = 2;

/// Closes the sources `srcs` and opens the merged document `out`, its first state "Merge Channels";
/// its index. A Multichannel result (`inks`) shows only its first channel, "Alpha 1", which is the
/// target, as the reference application leaves it (#32100).
fn add_merged(s: &mut Session, srcs: &[usize], out: Document, inks: bool) -> usize {
    let mut close: Vec<usize> = srcs.to_vec();
    close.sort_unstable();
    for i in close.into_iter().rev() {
        s.close(i);
    }
    let i = s.add_unsaved_document(out);
    if let Some(result) = s.active_mut() {
        result.history.set_current_label("Merge Channels");
        if inks {
            let n = result.doc.channels.len();
            result.channel_view.alpha_visible = (0..n).map(|k| k == 0).collect();
            result.channel_view.target = ChannelTarget::Alpha(0);
            result.channel_view.all_inks = false;
            fix_view_now(result);
        }
    }
    i
}

#[cfg(test)]
#[path = "merge_name_history_tests.rs"]
mod merge_name_history_tests;

#[cfg(test)]
#[path = "merge_candidates_tests.rs"]
mod merge_candidates_tests;

#[cfg(test)]
#[path = "merge_multichannel_tests.rs"]
mod merge_multichannel_tests;
