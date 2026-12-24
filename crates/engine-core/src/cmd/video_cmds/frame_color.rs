//! Float footage frames in the document's colours.
//!
//! A frame decoded as 32-bit float usually holds linear light: an OpenEXR or Radiance HDR file is
//! tagged linear sRGB or linear gray when it is read. Most documents hold display-encoded colour,
//! and flattened into one as raw numbers a mid grey lands far too dark. So a 32-bit float frame is
//! converted from its profile to the document's before it is flattened into the document's pixel
//! format, by the rule a layer copied from another document follows (`layer_copy_cmds`). A
//! document of the frame's own mode and profile takes the numbers as they are. Frames at 8 or
//! 16 bits are taken as they are too, whatever their profile.
//!
//! A layered frame (a 32-bit PSD, layered TIFF or `.pcraft`) is converted layer by layer, as a
//! copied layer is, so its layers then blend in the document's colour space, not in the file's.

use photocraft_color::SampleType;
use photocraft_doc::Document;

use crate::color_cmds::ColorExt;
use crate::{EngineError, Result, Session};

/// Converts `frame`, decoded from the footage file `name`, to the colour space of `doc`, the
/// document it is loaded into, when it is 32-bit float and its mode or profile is not `doc`'s.
pub(super) fn to_document(s: &Session, doc: &Document, name: &str, frame: &mut Document) -> Result<()> {
    if frame.depth != SampleType::F32 {
        return Ok(());
    }
    // The profile the importer gave the file, or the one File Handling's ACEScg option gives an
    // OpenEXR that states none.
    crate::file_cmds::tag_exr_colorspace(s, name, frame);
    if (frame.mode, &frame.icc_profile) == (doc.mode, &doc.icc_profile) {
        return Ok(());
    }
    let color = s.color();
    let (untagged, dst) = (color.untagged_profile(frame), color.document_profile(doc));
    crate::color_cmds::convert_document_from(frame, &untagged, &dst, color.settings.intent(), color.settings.bpc)
        .map_err(|e| EngineError::Other(format!("`{name}`: {e}")))
}
