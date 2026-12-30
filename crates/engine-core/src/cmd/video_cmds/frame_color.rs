//! Float footage frames in the document's colours.
//!
//! A frame decoded as 32-bit float usually holds linear light: an OpenEXR or Radiance HDR file is
//! tagged linear sRGB or linear gray when it is read. Most documents hold display-encoded colour,
//! and flattened into one as raw numbers a mid grey lands far too dark. So a 32-bit float frame is
//! converted from its profile to the document's on its way into the document's pixel format. A
//! document of the frame's own mode and profile takes the numbers as they are. Frames at 8 or
//! 16 bits are taken as they are too, whatever their profile.
//!
//! A layered frame (a 32-bit PSD, layered TIFF or `.pcraft`) is flattened first, as the file is:
//! its layers blend and its adjustments work by the rules of a 32-bit document, on the linear
//! values they were made for. The picture that gives is then converted. Converting the layers
//! first would leave display-encoded values under those rules, which read them as linear light.

use photocraft_color::{PixelFormat, SampleType};
use photocraft_doc::{Document, Layer, LayerContent};
use photocraft_raster::Surface;

use crate::color_cmds::ColorExt;
use crate::{EngineError, Result, Session};

/// The picture of `frame`, decoded from the footage file `name`, in `fmt`, the pixel format of
/// `doc`, the document it is loaded into. A 32-bit float frame whose mode or profile is not
/// `doc`'s is converted to the colour space of `doc`.
pub(super) fn flatten(s: &Session, doc: &Document, name: &str, mut frame: Document, fmt: PixelFormat) -> Result<Surface> {
    if frame.depth != SampleType::F32 {
        return Ok(crate::file_cmds::flattened(&frame, fmt));
    }
    // The profile the importer gave the file, or the one File Handling's ACEScg option gives an
    // OpenEXR that states none.
    crate::file_cmds::tag_exr_colorspace(s, name, &mut frame);
    if (frame.mode, &frame.icc_profile) == (doc.mode, &doc.icc_profile) {
        return Ok(crate::file_cmds::flattened(&frame, fmt));
    }
    // A frame or a document without a profile is taken in Color Settings' working space. Automation can't read one that
    // is a profile file, as in Image › Mode.
    if s.authorize.is_some() {
        let (mode, remedy) = if s.color().untagged_reads_file(&frame) {
            (Some(frame.mode), "the footage file has no profile: save it with one, or choose a built-in working space in Color Settings")
        } else if s.color().untagged_reads_file(doc) {
            (Some(doc.mode), "the document has no profile: assign it a built-in one first (`edit.assignProfile`)")
        } else {
            (None, "")
        };
        if let Some(mode) = mode {
            return Err(EngineError::Other(format!(
                "`{name}`: converting it to the document's colours needs the working {mode:?} space in Color Settings, which is a profile file that automation can't read; {remedy}"
            )));
        }
    }
    let picture = crate::file_cmds::flattened(&frame, frame.pixel_format());
    frame.layers = vec![Layer::new("", LayerContent::Raster(picture))].into();
    let color = s.color();
    // The frame's own profile when it has one: the working space, which can be a file, is only read for a frame without.
    let (untagged, dst) = (color.document_profile(&frame), color.document_profile(doc));
    crate::color_cmds::convert_document_from(&mut frame, &untagged, &dst, color.settings.intent(), color.settings.bpc)
        .map_err(|e| EngineError::Other(format!("`{name}`: {e}")))?;
    Ok(crate::file_cmds::flattened(&frame, fmt))
}
