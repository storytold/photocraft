//! The number of channels a document can have (#29077): colour, alpha and spot channels and the
//! Quick Mask together. Transparency does not count.

use photocraft_color::ColorMode;
use photocraft_doc::{Document, MAX_CHANNELS};
use serde_json::Value;

use super::color_count;
use super::refs::doc_index;
use crate::{EngineError, Result, Session};

/// The colour channels that count towards the limit in `mode`: a Multichannel document's inks are
/// among its [`Document::channels`] already.
fn colors_in(mode: ColorMode, doc: &Document) -> usize {
    match mode {
        ColorMode::Multichannel => 0,
        m if m == doc.mode => color_count(doc),
        m => Document::pixel_format_for(m, doc.depth).mode.color_channels(),
    }
}

/// The channels of `doc` that count towards the limit.
fn used(doc: &Document) -> usize {
    colors_in(doc.mode, doc) + doc.channels.len() + usize::from(doc.quick_mask.is_some())
}

/// Refuses one more channel in a document that has all it can have.
pub(super) fn room_for_channel(doc: &Document) -> std::result::Result<(), String> {
    if used(doc) < MAX_CHANNELS { Ok(()) } else { Err(format!("the document already has the maximum of {MAX_CHANNELS} channels")) }
}

/// [`room_for_channel`] for the active document, as a command's enabled predicate.
pub(super) fn active_has_room(s: &Session) -> std::result::Result<(), String> {
    room_for_channel(&s.active().ok_or("no document open")?.doc)
}

/// [`room_for_channel`] inside a command, for the document it adds the channel to.
pub(super) fn admit_channel(doc: &Document) -> Result<()> {
    room_for_channel(doc).map_err(EngineError::Other)
}

/// Refuses a mode change of `doc` that needs more channels than a document can have: `colors`
/// colour channels (or inks) in the new mode beside the `extra` channels that stay. A document
/// opened with more than that can still change to a mode that needs no more than it has.
fn admit_mode_channels(doc: &Document, colors: usize, extra: usize) -> Result<()> {
    let needed = colors.saturating_add(extra);
    if needed <= MAX_CHANNELS.max(used(doc)) {
        return Ok(());
    }
    Err(EngineError::Other(format!("this mode change needs {needed} channels and a document can have {MAX_CHANNELS}: delete some channels first")))
}

/// Refuses an Image › Mode change of `doc` to `mode` that needs more channels than a document can have.
pub(crate) fn admit_mode(doc: &Document, mode: ColorMode) -> Result<()> {
    let extra = doc.channels.len() + usize::from(doc.quick_mask.is_some());
    match (doc.mode, mode) {
        (from, to) if from == to => Ok(()),
        // The Quick Mask ends with these conversions, so it needs no room.
        (_, ColorMode::Multichannel) => admit_mode_channels(doc, ink_count(doc), doc.channels.len()),
        (_, ColorMode::Indexed) => admit_mode_channels(doc, mode.color_channels(), doc.channels.len()),
        // The inks become the new mode's colour channels.
        (ColorMode::Multichannel, _) => admit_mode_channels(doc, mode.color_channels(), extra - doc.channels.iter().filter(|c| c.spot.is_some()).count()),
        _ => admit_mode_channels(doc, mode.color_channels(), extra),
    }
}

/// Refuses a profile conversion of `doc` to `mode` that needs more channels than a document can
/// have. Unlike Image › Mode, it keeps a Multichannel document's inks as spot channels.
pub(crate) fn admit_profile_mode(doc: &Document, mode: ColorMode) -> Result<()> {
    if doc.mode == mode {
        return Ok(());
    }
    admit_mode_channels(doc, mode.color_channels(), doc.channels.len() + usize::from(doc.quick_mask.is_some()))
}

/// Refuses Merge Channels of more documents than a document can have channels: each becomes one.
pub(super) fn admit_merge(sources: usize) -> Result<()> {
    if sources <= MAX_CHANNELS {
        return Ok(());
    }
    Err(EngineError::Other(format!("merging {sources} documents needs {sources} channels and a document can have {MAX_CHANNELS}")))
}

/// The inks `doc` has as a Multichannel document: a Duotone has one colour channel but as many
/// inks as it lists.
pub(crate) fn ink_count(doc: &Document) -> usize {
    match (&doc.duotone, doc.mode) {
        (Some(d), ColorMode::Duotone) if !d.inks.is_empty() => d.inks.len(),
        _ => doc.pixel_format().mode.color_channels(),
    }
}

/// The refusals above for command `id`, before dispatch drops a floating selection: a command
/// refused for the limit leaves the piece floating, without a History step. Params the command
/// itself refuses are left to it.
pub(crate) fn admit_command(s: &Session, id: &str, p: &Value) -> Result<()> {
    let Some(active) = s.active().map(|st| &st.doc) else { return Ok(()) };
    let text = |key: &str| p.get(key).and_then(Value::as_str);
    match id {
        "channel.duplicate" if text("document") == Some("new") => Ok(()),
        "select.saveSelection" if !p.get("channel").is_none_or(|c| c.is_null() || c == "new") && text("operation").is_some_and(|op| op != "new") => Ok(()),
        "channel.duplicate" | "select.saveSelection" => {
            let to = doc_index(s, p, "document")?;
            s.documents().get(to).map_or(Ok(()), |st| admit_channel(&st.doc))
        }
        "image.calculations" if text("result").is_none_or(|r| r == "newChannel") => admit_channel(active),
        "select.editInQuickMaskMode" if active.quick_mask.is_none() && p.get("on").and_then(Value::as_bool) != Some(false) => admit_channel(active),
        "image.mode.rgb" => admit_mode(active, ColorMode::Rgb),
        "image.mode.grayscale" => admit_mode(active, ColorMode::Grayscale),
        "image.mode.cmyk" => admit_mode(active, ColorMode::Cmyk),
        "image.mode.lab" => admit_mode(active, ColorMode::Lab),
        // Multichannel without `documents` takes every matching document (#32100).
        "channel.merge" => admit_merge(match p.get("documents").and_then(Value::as_array) {
            Some(listed) => listed.len(),
            None if text("mode") == Some("multichannel") => super::mergeable(s).len(),
            None => 0,
        }),
        "image.mode.indexedColor" => admit_mode(active, ColorMode::Indexed),
        "image.mode.multichannel" => admit_mode(active, ColorMode::Multichannel),
        "edit.convertToProfile" | "color.profileMismatch" => crate::color_cmds::admit_profile_command(s, id, p),
        _ => Ok(()),
    }
}
