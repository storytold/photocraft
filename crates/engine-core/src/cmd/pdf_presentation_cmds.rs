//! File › Automate › PDF Presentation… (#215, FILE-215-10): merge image files, PDFs and open
//! documents into one multi-page PDF, in the order the source list gives them.
//!
//! Every input is rasterised, as the reference application's presentation output is: an image
//! file is imported and flattened over white, a PDF contributes each of its pages rendered at
//! `pdfResolution` (its physical size kept), an open document contributes its flattened current
//! state. Pages carry 8-bit RGB samples, JPEG- or Flate-compressed by `encoding`, and print at
//! their own resolution, so the merged document mixes page sizes freely. The output is written
//! by the same [`crate::artboard_cmds::raster_pdf`] as Artboards to PDF.
//!
//! The merge is strict: any input that cannot be read, imported or rendered fails the command
//! and nothing is written — a merged PDF that silently dropped pages would pass for a complete
//! one. Render degradation inside an otherwise readable PDF (a missing image, a substituted
//! font) is a warning on the result instead.

use serde_json::{Value, json};

use crate::artboard_cmds::PageColours;
use crate::commands::CommandSpec;
use crate::file_cmds::{f64_param, file_name, read_file, write_file};
use crate::{EngineError, Result, Session};

/// The output page budget across every input. The writer paginates freely; the cap bounds the
/// memory of the payloads held at once, as the renderer's own per-document cap does.
const MAX_PAGES: usize = 1000;

/// Whether the compressed page bytes retained so far put the write past the engine's
/// dense-buffer allowance: raster_pdf clones every payload and copies them into the output
/// buffer, so the peak is about three times what `pages` holds — the aggregate is budgeted,
/// not only the page count.
fn over_payload_budget(total_bytes: u64) -> bool {
    total_bytes.saturating_mul(3) > crate::allocation::MAX_DENSE_BYTES
}

/// Push one encoded page, or fail the merge strictly when the aggregate payload memory passes
/// the budget: nothing is written then, as for any other unreadable input.
fn push_page(pages: &mut Vec<(u32, u32, f32, Vec<u8>)>, payload_bytes: &mut u64, page: (u32, u32, f32, Vec<u8>), label: &str, cmd: &str) -> Result<()> {
    *payload_bytes += page.3.len() as u64;
    if over_payload_budget(*payload_bytes) {
        return Err(bad(
            cmd,
            format!(
                "{label}: the merged pages already hold {} MB of compressed data and writing the PDF needs about three times that in memory (limit {} MB); split the merge or use jpeg encoding — nothing is written",
                *payload_bytes >> 20,
                (crate::allocation::MAX_DENSE_BYTES / 3) >> 20
            ),
        ));
    }
    pages.push(page);
    Ok(())
}

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

/// An input's own failure, with the input named, so the user knows which file to fix.
fn bad_input(cmd: &str, input: &str, e: impl std::fmt::Display) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: format!("{input}: {e}") }
}

/// One input of the merge: a file on disk, or a document open in the session.
enum Source {
    Path(String),
    Document(u64),
}

/// The `input` array as sources, in order. Strings are paths; `{"document": id}` names an open
/// document. Anything else is a bad parameter.
fn sources(p: &Value, cmd: &str) -> Result<Vec<Source>> {
    let list = match p.get("input") {
        Some(Value::Array(list)) if !list.is_empty() => list,
        Some(Value::Array(_)) => return Err(bad(cmd, "\"input\" is an empty list; there is nothing to merge")),
        _ => return Err(bad(cmd, "missing \"input\" (an array of file paths and {\"document\":id} entries)")),
    };
    let mut out = Vec::with_capacity(list.len());
    for entry in list {
        match entry {
            Value::String(path) if !path.is_empty() => out.push(Source::Path(path.clone())),
            Value::Object(_) => {
                let id = entry
                    .get("document")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| bad(cmd, format!("an input object must be {{\"document\":id}}, got {entry}")))?;
                out.push(Source::Document(id));
            }
            _ => return Err(bad(cmd, format!("an input must be a file path or {{\"document\":id}}, got {entry}"))),
        }
    }
    Ok(out)
}

/// A rendered PDF page (8-bit RGB samples) as the payload the writer embeds: a zlib stream of
/// the exact samples for `zip`, else a baseline JPEG at Photoshop's 0–12 quality scale, as the
/// artboards-to-PDF pages are encoded.
fn encode_rgb(rgb: Vec<u8>, width: u32, height: u32, zip: bool, quality: Option<f64>) -> Result<Vec<u8>> {
    if zip {
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        return std::io::Write::write_all(&mut z, &rgb).and_then(|()| z.finish()).map_err(|e| EngineError::Other(format!("compressing a PDF page: {e}")));
    }
    let image = photocraft_codecs::Image::from_u8(width, height, photocraft_codecs::ChannelLayout::Rgb, rgb)
        .map_err(|e| EngineError::Other(format!("encoding a PDF page: {e}")))?;
    let opts = photocraft_codecs::EncodeOptions {
        jpeg_quality: crate::file_cmds::jpeg_quality(quality.unwrap_or(10.0)),
        jpeg_chroma_subsampling: quality.unwrap_or(10.0) < 12.0,
        ..Default::default()
    };
    photocraft_codecs::encode(&image, photocraft_codecs::Format::Jpeg, &opts).map_err(|e| EngineError::Other(format!("encoding a PDF page as JPEG: {e}")))
}

fn pdf_presentation(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.automate.pdfPresentation";
    let inputs = sources(p, cmd)?;
    let path = match p.get("path") {
        Some(Value::String(path)) if !path.trim().is_empty() => path.clone(),
        _ => return Err(bad(cmd, "missing \"path\" (the .pdf file to write)")),
    };
    let zip = match p.get("encoding") {
        None | Some(Value::Null) => false,
        Some(v) => match v.as_str() {
            Some("jpeg") => false,
            Some("zip") => true,
            _ => return Err(bad(cmd, format!("\"encoding\" must be \"jpeg\" or \"zip\", not {v}"))),
        },
    };
    let colours = if zip { PageColours::Zip } else { PageColours::Jpeg };
    let quality = f64_param(p, "quality").or(Some(10.0));
    // Quality 12 writes the colour at full resolution, as Artboards to PDF (#13652).
    let save = crate::file_cmds::SaveOpts { quality, jpeg_chroma_subsampling: quality.is_some_and(|q| q >= 12.0).then_some(false), ..Default::default() };
    let pdf_dpi = f64_param(p, "pdfResolution").unwrap_or(300.0).clamp(1.0, 2400.0) as f32;

    // (width px, height px, dpi, payload) per merged page, as raster_pdf takes them.
    let mut pages: Vec<(u32, u32, f32, Vec<u8>)> = Vec::new();
    let mut payload_bytes: u64 = 0;
    let mut warnings: Vec<String> = Vec::new();
    for input in &inputs {
        // Everything one input yields is encoded before the next is read: the pages held at
        // once are compressed payloads, never two inputs' pixels.
        let label = match input {
            Source::Document(id) => format!("document {id}"),
            Source::Path(file) => file.clone(),
        };
        // The budget is checked before every source: images and documents count against it too,
        // and a PDF's `remaining` below never underflows.
        if pages.len() >= MAX_PAGES {
            return Err(bad(cmd, format!("{label}: the {MAX_PAGES}-page limit of one merged PDF is already reached")));
        }
        match input {
            Source::Document(id) => {
                let label = format!("document {id}");
                let doc = s.documents().iter().find(|d| d.doc.id.0 == *id).ok_or_else(|| bad(cmd, format!("{label} is not open")))?;
                let dpi = doc.doc.resolution_dpi.max(1.0);
                // A spilled tile that cannot reload flattens as zero pixels the encoder cannot
                // tell from content: the guard refuses before they reach a page, as Artboards
                // to PDF does for the same helper.
                let guard = crate::artboard_cmds::ScratchGuard::new(&doc.doc).map_err(|e| bad_input(cmd, &label, e))?;
                let payload = crate::artboard_cmds::jpeg_page_masked(&doc.doc, save.clone(), colours, false, cmd).map_err(|e| bad_input(cmd, &label, e))?.0;
                guard.check().map_err(|e| bad_input(cmd, &label, e))?;
                push_page(&mut pages, &mut payload_bytes, (doc.doc.size.width, doc.doc.size.height, dpi, payload), &label, cmd)?;
            }
            Source::Path(file) => {
                let bytes = read_file(file).map_err(|e| bad_input(cmd, file, e))?;
                if bytes.starts_with(b"%PDF-") {
                    let remaining = MAX_PAGES - pages.len();
                    // An encode failure inside the callback ends the rasterisation with a
                    // placeholder error; the real one surfaces here.
                    let mut failed: Option<EngineError> = None;
                    let outcome =
                        photocraft_io::pdf_raster::rasterize_pages(&bytes, pdf_dpi, remaining, &photocraft_raster::Interrupt::NONE, &mut |w, h, dpi, rgb| {
                            match encode_rgb(rgb, w, h, zip, quality) {
                                Ok(payload) => match push_page(&mut pages, &mut payload_bytes, (w, h, dpi as f32, payload), file, cmd) {
                                    Ok(()) => Ok(()),
                                    Err(e) => {
                                        failed = Some(e);
                                        Err(photocraft_io::IoError::Unsupported("stop after a page failure".into()))
                                    }
                                },
                                Err(e) => {
                                    failed = Some(e);
                                    Err(photocraft_io::IoError::Unsupported("stop after an encode failure".into()))
                                }
                            }
                        });
                    if let Some(e) = failed {
                        return Err(bad_input(cmd, file, e));
                    }
                    let report = outcome.map_err(|e| bad_input(cmd, file, e))?;
                    warnings.extend(report.warnings.iter().map(|w| format!("{}: {w}", file_name(file))));
                    if report.pages < report.total_pages {
                        warnings.push(format!(
                            "{}: the PDF has {} pages; the first {} were merged (the {}-page limit of one merged PDF)",
                            file_name(file),
                            report.total_pages,
                            report.pages,
                            MAX_PAGES
                        ));
                    }
                } else {
                    // The io call keeps the import's warnings: a readable file whose content
                    // degraded on import (a damaged channel, a substituted profile) is a warning
                    // on the merge, as it is for a PDF page — not silent.
                    let result = photocraft_io::import_with_options(&file_name(file), &bytes, &photocraft_io::ImportOptions::default())
                        .map_err(|e| bad_input(cmd, file, e))?;
                    // An auxiliary import must refuse a stand-in picture (an Affinity file whose
                    // native data could not be read): writing the preview as a successful page
                    // would pass a thumbnail off as the document.
                    if result.preview_only {
                        return Err(bad_input(cmd, file, "only this file's embedded preview could be read; open it with File › Open to see the warning, or export it from its editor before using it here".to_string()));
                    }
                    warnings.extend(result.warnings.iter().map(|w| format!("{}: {w}", file_name(file))));
                    let doc = result.document;
                    let dpi = doc.resolution_dpi.max(1.0);
                    let (w, h) = (doc.size.width, doc.size.height);
                    let guard = crate::artboard_cmds::ScratchGuard::new(&doc).map_err(|e| bad_input(cmd, file, e))?;
                    let payload = crate::artboard_cmds::jpeg_page_masked(&doc, save.clone(), colours, false, cmd).map_err(|e| bad_input(cmd, file, e))?.0;
                    guard.check().map_err(|e| bad_input(cmd, file, e))?;
                    push_page(&mut pages, &mut payload_bytes, (w, h, dpi, payload), file, cmd)?;
                }
            }
        }
    }
    if pages.is_empty() {
        return Err(bad(cmd, "the inputs produced no pages"));
    }

    let pdf = crate::artboard_cmds::raster_pdf(&pages);
    write_file(&path, &pdf)?;
    Ok(json!({"path": path, "pages": pages.len(), "inputs": inputs.len(), "warnings": warnings}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: "file.automate.pdfPresentation",
        label: "PDF Presentation…",
        menu: &["File", "Automate"],
        shortcut: None,
        params: r##"{"input":[path|{"document":id}…] (page order; a PDF contributes every page at pdfResolution, an image or document one flattened page),"path":str (.pdf to write),"encoding":"jpeg|zip"="jpeg" (zip: lossless Flate pages, quality ignored),"quality":0..12=10 (JPEG),"pdfResolution":ppi=300 (PDF input pages; lowered only to fit the renderer's bounds, physical sizes kept)} → {path, pages, inputs, warnings} (every input is rasterised: text and vectors do not survive, transparency composites over white. Strict: any unreadable input fails the merge and nothing is written; the output is at most 1000 pages)"##,
        enabled: crate::file_cmds::native,
        journal: true,
        run: pdf_presentation,
    }]
}

#[cfg(test)]
#[path = "pdf_presentation_cmds/tests.rs"]
mod tests;
