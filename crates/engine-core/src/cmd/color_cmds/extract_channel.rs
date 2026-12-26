//! Image › Mode › Grayscale with one channel active: that channel becomes the grey picture and everything else goes
//! (#29064), as in the reference application. The channel's own samples are kept and tagged with the grey profile, with
//! no colour conversion.

use std::sync::Arc;

use craft_cms::{Intent, Profile};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer};
use photocraft_raster::Surface;
use serde_json::{Value, json};

use super::{cms_err, convert_document_from, flatten_for_conversion, linear_variant, profile_from_bytes};
use crate::channel_cmds::{
    ChannelTarget, ChannelView, RedoView, color_count, color_names, fix_view, joint_alpha, keep_view_for_undo_and_redo, view_before_step,
};
use crate::{DocState, EngineError, Result, Session};

const COMMAND: &str = "image.mode.grayscale";

/// The one channel the conversion keeps.
#[derive(Clone, Copy)]
pub(super) enum Source {
    Color(usize),
    Alpha(usize),
}

/// The channel Grayscale would keep: the single colour, alpha or spot channel active in the Channels panel. `None`
/// converts the picture: the composite, several channels of any kind (#28470) or a mask is active, or the document is in Quick Mask
/// or in a mode with no colour to discard.
pub(super) fn source(st: &DocState) -> Option<Source> {
    let doc = &st.doc;
    if !matches!(doc.mode, ColorMode::Rgb | ColorMode::Cmyk | ColorMode::Lab | ColorMode::Indexed) || doc.quick_mask.is_some() {
        return None;
    }
    if st.channel_view.several_alphas().is_some() || joint_alpha(st).is_some() {
        return None;
    }
    match st.channel_view.target {
        ChannelTarget::Alpha(i) if i < doc.channels.len() => Some(Source::Alpha(i)),
        // An Indexed document's one colour channel is its picture; a mask shown on the canvas is the target itself.
        ChannelTarget::Color(k) if doc.mode != ColorMode::Indexed && crate::mask_view_cmds::current(st).is_none() => {
            st.channel_view.color_selection(color_count(doc)).filter(|colors| colors.len() == 1).map(|_| Source::Color(k))
        }
        _ => None,
    }
}

/// Whether Image › Mode › Grayscale keeps only the active channel of `st` and discards the others.
pub fn grayscale_keeps_one_channel(st: &DocState) -> bool {
    source(st).is_some()
}

/// Makes `source` the only channel of the active document, as one history step.
pub(super) fn run(s: &mut Session, source: Source, untagged: &Profile, dst: &Arc<Profile>, intent: Intent, bpc: bool) -> Result<Value> {
    let before = view_before_step(s);
    let (dst, name) = s.edit("Extract Channel", |doc, active| {
        // 32-bit samples are linear, so the kept ones need the linear variant of the grey profile.
        let dst = if doc.depth == SampleType::F32 { profile_from_bytes(&linear_variant(dst)?).map_err(cms_err)? } else { dst.clone() };
        let (name, plane, ink) = take_plane(doc, active, source)?;
        let grey = background_surface(doc, &plane, ink)?;
        // An empty Background takes the document through the mode change; the channel's samples then go in untouched.
        let mut background = Layer::raster("Background", doc.pixel_format());
        background.locks.transparency = true;
        background.locks.position = true;
        *active = Some(background.id);
        doc.layers = vec![background].into();
        doc.channels.clear();
        convert_document_from(doc, untagged, &dst, intent, bpc)?;
        let background = doc.background_mut().ok_or_else(|| EngineError::Other("the converted document has no Background".into()))?;
        *crate::pixels_mut(background)? = grey;
        Ok((dst, name))
    })?;
    if let Some(st) = s.active_mut() {
        st.channel_view = ChannelView::default();
        fix_view(st);
    }
    // Undo makes the composite active, as in the reference application, unlike the undo of a conversion.
    let before = before.map(|(from, _)| (from, ChannelView::default()));
    keep_view_for_undo_and_redo(s, before, RedoView::Whole(Box::default()));
    Ok(json!({ "profile": dst.description, "intent": intent.id(), "bpc": bpc, "extracted": name }))
}

/// The name of `source`, its plane and whether that plane stores ink, which the Channels panel shows inverted (white =
/// no ink). A colour channel is the flattened picture's, already as the panel shows it.
fn take_plane(doc: &mut Document, active: &mut Option<photocraft_doc::LayerId>, source: Source) -> Result<(String, Surface, bool)> {
    match source {
        Source::Color(k) => {
            let name = color_names(doc.mode).get(k).copied().unwrap_or_default().to_string();
            flatten_for_conversion(doc, active, COMMAND)?;
            let flat = doc.background().and_then(Layer::surface).ok_or_else(|| EngineError::Other("the flattened document has no pixels".into()))?;
            Ok((name, crate::color_channels::extract(flat, k)?, false))
        }
        Source::Alpha(i) => {
            let channel = doc.channels.get(i).ok_or_else(|| EngineError::Other(format!("no alpha channel {i}")))?;
            Ok((channel.name.clone(), channel.surface.clone(), channel.spot.is_some()))
        }
    }
}

/// `plane` over the canvas, inverted when it stores `ink`, as an opaque grey Background at the document's depth, tile by
/// tile.
fn background_surface(doc: &Document, plane: &Surface, ink: bool) -> Result<Surface> {
    let bounds = doc.bounds();
    let format = PixelFormat::new(ColorMode::Grayscale, doc.depth, true);
    crate::allocation::check_layer_tiles(bounds, &format, "extracting a channel")?;
    let mut out = Surface::new(format);
    let step = plane.channels().max(1);
    for coord in bounds.tiles() {
        let area = coord.rect().intersect(&bounds);
        let opaque: Vec<f32> = plane.read_region(area).chunks_exact(step).flat_map(|px| [if ink { 1.0 - px[0] } else { px[0] }, 1.0]).collect();
        out.try_write_region(area, &opaque)?;
    }
    Ok(out)
}
