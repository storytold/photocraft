//! Color Sampler points in the image resources of PSD, TIFF and JPEG files (#11742): 1073 and the
//! legacy 1038, which the reference application writes side by side. The record layouts are
//! [`craft_psd::color_samplers`]'s; from storytold/photocraft#10449 by @FinnNk.

use craft_psd::ImageResource;
use craft_psd::color_samplers::{COLOR_SAMPLERS, COLOR_SAMPLERS_OLD, parse, to_bytes, to_legacy_bytes};
use photocraft_codecs::{Format, Metadata};
use photocraft_doc::Document;

use crate::{ExportOptions, IoError, XmpEmbed};

/// The resources that hold the points, the one to read first in front.
pub(crate) const IDS: [u16; 2] = [COLOR_SAMPLERS, COLOR_SAMPLERS_OLD];

/// Gives the document the points of its file, from the first resource that can be read; an empty
/// 1073 counts as read. The raw copies then go. When none can be read they stay (a PSD save writes
/// them back until the document has points), and the result is the warning to show.
pub(crate) fn import(resources: &[ImageResource], doc: &mut Document) -> Option<String> {
    let of = |id| resources.iter().filter(move |r| r.id == id);
    if let Some(points) = IDS.into_iter().flat_map(of).find_map(|r| parse(&r.data).ok()) {
        doc.set_color_samplers(points);
        doc.metadata.psd_resources.retain(|(id, _, _)| !IDS.contains(id));
        return None;
    }
    IDS.into_iter().flat_map(of).next().map(|_| UNREADABLE.into())
}

const UNREADABLE: &str = "the color sampler points could not be read; the file opened without them";

/// The warning for a document that opened without points while still holding sampler records
/// nobody could read (an older `.pcraft` that kept them from a PSD). A readable record has
/// become the document's points by then, so what is left with no points is unreadable.
pub(crate) fn unread_warning(doc: &Document) -> Option<String> {
    (doc.color_samplers.is_empty() && doc.metadata.psd_resources.iter().any(|(id, _, _)| IDS.contains(id))).then(|| UNREADABLE.into())
}

/// The document's points as resources; none without points.
pub(crate) fn resources(doc: &Document) -> Vec<ImageResource> {
    let points = &doc.color_samplers;
    if points.is_empty() {
        return Vec::new();
    }
    vec![ImageResource::new(COLOR_SAMPLERS_OLD, to_legacy_bytes(points)), ImageResource::new(COLOR_SAMPLERS, to_bytes(points))]
}

/// Adds the points to the image resources of a flat TIFF or JPEG. A file saved without all of its
/// metadata (Export As) gets none.
pub(crate) fn write_flat(doc: &Document, meta: &mut Metadata, format: Format, opts: &ExportOptions) -> Result<(), IoError> {
    if !matches!(format, Format::Tiff | Format::Jpeg) || opts.xmp != XmpEmbed::All || doc.color_samplers.is_empty() {
        return Ok(());
    }
    let mut all = match meta.photoshop_resources.as_deref().filter(|b| !b.is_empty()) {
        Some(bytes) => craft_psd::tiff::resources_from_bytes(bytes)?.0,
        None => Vec::new(),
    };
    all.retain(|r| !IDS.contains(&r.id));
    all.extend(resources(doc));
    meta.photoshop_resources = Some(craft_psd::tiff::resources_to_bytes(&all)?);
    Ok(())
}
