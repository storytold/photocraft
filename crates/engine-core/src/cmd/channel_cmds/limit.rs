//! The number of channels a document can have (#29077): colour, alpha and spot channels and the
//! Quick Mask together. Transparency does not count.

use photocraft_color::ColorMode;
use photocraft_doc::{Document, MAX_CHANNELS};

use super::color_count;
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

/// Refuses one more channel in a document that has all it can have.
pub(super) fn room_for_channel(doc: &Document) -> std::result::Result<(), String> {
    let used = colors_in(doc.mode, doc) + doc.channels.len() + usize::from(doc.quick_mask.is_some());
    if used < MAX_CHANNELS { Ok(()) } else { Err(format!("the document already has the maximum of {MAX_CHANNELS} channels")) }
}

/// [`room_for_channel`] for the active document, as a command's enabled predicate.
pub(super) fn active_has_room(s: &Session) -> std::result::Result<(), String> {
    room_for_channel(&s.active().ok_or("no document open")?.doc)
}

/// [`room_for_channel`] inside a command, for the document it adds the channel to.
pub(super) fn admit_channel(doc: &Document) -> Result<()> {
    room_for_channel(doc).map_err(EngineError::Other)
}

/// Refuses a mode change that needs more channels than a document can have: `colors` colour
/// channels (or inks) in the new mode beside the `extra` channels that stay.
pub(crate) fn admit_mode_channels(colors: usize, extra: usize) -> Result<()> {
    let needed = colors.saturating_add(extra);
    if needed <= MAX_CHANNELS {
        return Ok(());
    }
    Err(EngineError::Other(format!("this mode change needs {needed} channels and a document can have {MAX_CHANNELS}: delete some channels first")))
}

/// The extra channels a mode change keeps: alpha and spot channels and the Quick Mask.
pub(crate) fn extra_channels(doc: &Document) -> usize {
    doc.channels.len() + usize::from(doc.quick_mask.is_some())
}
