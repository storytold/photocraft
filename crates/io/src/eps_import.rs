//! EPS import: craft-ps runs the PostScript and writes what it paints as a one-page PDF the size
//! of its bounding box, which the PDF importer then renders. Plain EPS, DOS EPS with a binary
//! header and PostScript-based AI documents take this path, so they open and serve as
//! smart-object contents like a PDF does.
//!
//! An EPS has no page: what it does not paint stays transparent, so it places over other layers
//! as a smart object. Features the interpreter does not draw are reported as import warnings.

use crate::{ImportOptions, ImportResult, IoError};
use photocraft_raster::Interrupt;

/// EPS import is not available in the web build (the PDF renderer it feeds is desktop only).
#[cfg(target_arch = "wasm32")]
pub fn import(_name: &str, _bytes: &[u8], _opts: &ImportOptions, _ctl: &Interrupt) -> Result<ImportResult, IoError> {
    Err(IoError::Unsupported("EPS import needs the desktop build".into()))
}

/// Converts the EPS to PDF and renders that page as one artboard, transparent where unpainted.
#[cfg(not(target_arch = "wasm32"))]
pub fn import(name: &str, bytes: &[u8], opts: &ImportOptions, ctl: &Interrupt) -> Result<ImportResult, IoError> {
    ctl.check().map_err(|_| IoError::Cancelled)?;
    let converted =
        craft_ps::read::eps_to_pdf(bytes, craft_ps::read::Limits::default()).map_err(|e| IoError::Unsupported(format!("can't read the EPS file: {e}")))?;
    ctl.check().map_err(|_| IoError::Cancelled)?;
    // The PDF wrapper only carries EPS artwork; a PDF page range or Import PDF answers do not apply to it.
    let options = ImportOptions { pdf_pages: None, pdf: None, ..opts.clone() };
    let mut result = crate::pdf_import::import_transparent(name, &converted.pdf, &options, ctl)?;
    result.warnings.extend(converted.warnings.into_iter().map(|w| format!("EPS: {w}")));
    // Nothing writes EPS back: Save asks for a new file instead of replacing the artwork, whatever
    // the source is named.
    result.source_read_only = true;
    Ok(result)
}
