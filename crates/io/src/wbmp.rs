//! Wireless Bitmap (type 0) saves. The reference application's Save a Copy offers the format for
//! Bitmap mode documents only, and writes it at once, with no options dialog (#30977).

use photocraft_color::ColorMode;
use photocraft_doc::Document;
use photocraft_raster::Interrupt;

use crate::{ExportResult, IoError};

/// The most pixels a save holds as one flag each before packing them (256 MiB); a larger Bitmap
/// document is refused with a message instead of exhausting memory.
const MAX_PIXELS: u64 = 1 << 28;

/// The Wireless Bitmap file of the Bitmap mode document `doc`: `00 00`, the width and height as
/// multi-byte integers, then 1 bit per pixel in rows padded to bytes, 0 = black. Other modes fail
/// with a message naming the way out.
pub(crate) fn export(doc: &Document, ctl: &Interrupt) -> Result<ExportResult, IoError> {
    if doc.mode != ColorMode::Bitmap {
        return Err(IoError::Unsupported("Wireless Bitmap needs a Bitmap mode document; convert with Image > Mode > Bitmap first".into()));
    }
    let (w, h) = (doc.size.width, doc.size.height);
    let area = u64::from(w) * u64::from(h);
    if w == 0 || h == 0 {
        return Err(IoError::Unsupported("Wireless Bitmap can't hold an empty image".into()));
    }
    if area > MAX_PIXELS {
        return Err(IoError::Unsupported(format!("a Wireless Bitmap of {w} x {h} px is too large to write; the limit is {MAX_PIXELS} pixels")));
    }
    let area = usize::try_from(area).map_err(|_| IoError::Unsupported("image too large".into()))?;
    let mut white: Vec<bool> = Vec::new();
    white.try_reserve_exact(area).map_err(|_| IoError::Unsupported("not enough memory to write the Wireless Bitmap".into()))?;
    ctl.check().map_err(|_| IoError::Cancelled)?;
    photocraft_compose::render_bands(doc, doc.bounds(), 0, |band| -> Result<(), IoError> {
        ctl.check().map_err(|_| IoError::Cancelled)?;
        for p in &band.px {
            // Transparent pixels are white, as the paper under a flattened image is.
            let gray = 0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2];
            let value = gray * p[3] + (1.0 - p[3]);
            white.push(value > 0.5);
        }
        Ok(())
    })?;
    ctl.check().map_err(|_| IoError::Cancelled)?;
    let bytes = photocraft_codecs::web::encode_wbmp(w, h, &white)?;
    Ok(ExportResult { bytes, warnings: Vec::new() })
}
