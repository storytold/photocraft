use super::{Document, GlobalLayerMask, ImageResource, TaggedBlock};

pub(crate) fn legacy_name(s: &str) -> Vec<u8> {
    craft_psd::resources::encode_legacy_name(s)
}

pub(crate) fn unicode_names_resource(names: &[&str]) -> Vec<u8> {
    craft_psd::unicode_names::write(names.iter().copied())
}

pub(crate) fn pascal_names_resource(names: &[&str]) -> Vec<u8> {
    craft_psd::channel_resources::pascal_names(names.iter().copied())
}

/// The global layer mask info: the document's Layer Mask Display Options as an RGB colour with
/// 16-bit components and the opacity in percent, kind 128 (use the per-layer setting) and the filler
/// byte, as Photoshop writes it. A document without them keeps the empty record.
pub(crate) fn global_layer_mask(doc: &Document) -> GlobalLayerMask {
    let Some(o) = doc.mask_overlay else { return GlobalLayerMask::default() };
    let mut data = vec![0, 0];
    for v in o.color.to_rgb() {
        data.extend_from_slice(&((v.clamp(0.0, 1.0) * 65535.0).round() as u16).to_be_bytes());
    }
    data.extend_from_slice(&[0, 0]);
    let opacity = if o.opacity.is_finite() { (o.opacity.clamp(0.0, 1.0) * 100.0).round() as u16 } else { 50 };
    data.extend_from_slice(&opacity.to_be_bytes());
    data.extend_from_slice(&[128, 0]);
    GlobalLayerMask { data }
}

pub(crate) fn guides_resource(doc: &Document) -> Vec<u8> {
    let n = doc.guides.horizontal.len() + doc.guides.vertical.len();
    let mut v = Vec::with_capacity(16 + n * 5);
    v.extend_from_slice(&craft_psd::guides::header_v1(576, 576, n as u32));
    for (list, direction) in [(&doc.guides.vertical, 0u8), (&doc.guides.horizontal, 1u8)] {
        for p in list {
            v.extend_from_slice(&craft_psd::guides::GuideV1 { location: (p * 32.0).round() as i32, direction }.to_bytes());
        }
    }
    v
}

/// Path resources: saved paths (2000+), the work path (1025) and the clipping path name (2999),
/// the last only when the imported one doesn't already name the document's clipping path.
pub(crate) fn path_resources(doc: &Document, warnings: &mut Vec<String>) -> Vec<ImageResource> {
    use crate::vector_map::{CLIPPING_PATH, WORK_PATH, path_from_resource, path_to_records};
    let mut out = Vec::new();
    let (w, h) = (doc.size.width, doc.size.height);
    let max = (*crate::vector_map::SAVED_PATHS.end() - *crate::vector_map::SAVED_PATHS.start() + 1) as usize;
    if doc.paths.len() > max {
        warnings.push(format!("only {max} saved paths fit in PSD; the rest were dropped"));
    }
    for (i, p) in doc.paths.iter().take(max).enumerate() {
        let data = match &p.psd_raw {
            Some(r) if path_from_resource(r, w, h).as_ref() == Some(&p.path) => r.to_vec(),
            _ => path_to_records(&p.path, w, h).to_bytes(),
        };
        let mut r = ImageResource::new(crate::vector_map::SAVED_PATHS.start() + i as u16, data);
        r.name = legacy_name(&p.name);
        out.push(r);
    }
    if let Some(wp) = &doc.work_path {
        out.push(ImageResource::new(WORK_PATH, path_to_records(wp, w, h).to_bytes()));
    }
    let raw_clip = doc.metadata.psd_resources.iter().find(|(id, _, _)| *id == CLIPPING_PATH);
    let raw_name = raw_clip.map(|(_, _, d)| crate::psd_import::clipping_path_name(d, doc));
    if let Some(c) = &doc.clipping_path
        && raw_name.as_deref() != Some(c.name.as_str())
    {
        // Pascal name, then flatness as 16.16 fixed (best effort; see vector_map docs).
        out.push(ImageResource::new(CLIPPING_PATH, craft_psd::path::clipping_path_resource(&c.name, c.flatness)));
    }
    out
}

/// Whether an imported (unmodelled) resource still describes the document and is written back.
pub(crate) fn keep_imported_resource(doc: &Document, id: u16, data: &[u8]) -> bool {
    // Measurement scale / count resources: only while they still describe the document.
    if !crate::annotations_map::keep_resource(doc, id) {
        return false;
    }
    // Guides v2 and guide GUIDs: only while they still describe the document's guides.
    if !crate::guides_map::keep_resource(doc, id, data) {
        return false;
    }
    // A preserved clipping-path resource is only valid while it names the current one.
    if id == crate::vector_map::CLIPPING_PATH {
        let raw_name = crate::psd_import::clipping_path_name(data, doc);
        return doc.clipping_path.as_ref().is_some_and(|c| c.name == raw_name);
    }
    true
}

/// Find an explicit flatness edit relative to the last matching imported resource, once per
/// export. Import applies resources in order, so earlier duplicate resources cannot establish
/// that the model changed.
pub(crate) fn imported_clipping_flatness_edit(doc: &Document) -> Option<f32> {
    let c = doc.clipping_path.as_ref()?;
    let (_, _, data) = doc.metadata.psd_resources.iter().rfind(|(id, _, data)| {
        *id == crate::vector_map::CLIPPING_PATH
            && craft_psd::path::clipping_path_name(data).is_some()
            && c.name == crate::psd_import::clipping_path_name(data, doc)
    })?;
    (c.flatness != crate::vector_map::clipping_flatness(data)).then_some(c.flatness)
}

/// Photoshop image resource 1059 (`0x0423`): EXIF data 3.
const EXIF_DATA_3: u16 = 1059;
const TAG_EXIF_IFD: u16 = 34665;
const TAG_PIXEL_X: u16 = 40962;
const TAG_PIXEL_Y: u16 = 40963;
const TYPE_SHORT: u16 = 3;
const TYPE_LONG: u16 = 4;

/// Copy a kept resource for export, or return `None` to drop it when it can no longer be written
/// safely. An edit to clipping flatness must not discard the original Pascal name, fill-rule bytes
/// or any other trailing bytes in the resource. Retained EXIF data 3 (resource 1059) has its
/// `PixelXDimension`/`PixelYDimension` rewritten to the saved document's size, or is dropped if
/// the block is malformed or its pixel-size tags could not be updated safely (#15124).
pub(crate) fn imported_resource_data(doc: &Document, id: u16, data: &[u8], clipping_flatness: Option<f32>) -> Option<Vec<u8>> {
    if id == EXIF_DATA_3 {
        return exif_data_3_for_export(data, (doc.size.width, doc.size.height));
    }
    let mut out = data.to_vec();
    if id == crate::vector_map::CLIPPING_PATH
        && let Some(flatness) = clipping_flatness
        && let Some(start) = crate::vector_map::clipping_flatness_offset(data)
    {
        // Use the shared writer's representation. An empty name leaves one Pascal length byte.
        let encoded = craft_psd::path::clipping_path_resource("", flatness);
        if let Some(field) = encoded.get(1..5) {
            if let Some(target) = out.get_mut(start..start + 4) {
                target.copy_from_slice(field);
            } else {
                // On editing a legacy name-only resource, supply its missing field.
                out.truncate(start);
                out.extend_from_slice(field);
            }
        }
    }
    Some(out)
}

/// Rewrite `PixelXDimension`/`PixelYDimension` in retained resource 1059 (EXIF data 3) to `size`,
/// or return `None` if the block is malformed or any pixel-size tag could not be corrected safely.
fn exif_data_3_for_export(data: &[u8], size: (u32, u32)) -> Option<Vec<u8>> {
    let rewritten = craft_metadata::edit::exif_with_pixel_size(data, size);
    exif_pixel_size_is_valid(&rewritten, size).then(|| rewritten.into_owned())
}

/// Whether `exif` is a structurally valid TIFF/BigTIFF EXIF block whose Exif IFD (if present)
/// has no `PixelXDimension`/`PixelYDimension` entry that disagrees with `(width, height)` or
/// could not be rewritten in place.
fn exif_pixel_size_is_valid(exif: &[u8], (width, height): (u32, u32)) -> bool {
    let body = craft_metadata::strip_exif_header(exif);
    let Some((big_endian, big_tiff)) = (match body.get(0..4) {
        Some([b'I', b'I', 42, 0]) => Some((false, false)),
        Some([b'M', b'M', 0, 42]) => Some((true, false)),
        Some([b'I', b'I', 43, 0]) => Some((false, true)),
        Some([b'M', b'M', 0, 43]) => Some((true, true)),
        _ => None,
    }) else {
        return false;
    };
    let read_u16 = |at: usize| -> Option<u16> {
        let s: [u8; 2] = body.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if big_endian { u16::from_be_bytes(s) } else { u16::from_le_bytes(s) })
    };
    let read_u32 = |at: usize| -> Option<u32> {
        let s: [u8; 4] = body.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if big_endian { u32::from_be_bytes(s) } else { u32::from_le_bytes(s) })
    };
    let read_u64 = |at: usize| -> Option<u64> {
        let s: [u8; 8] = body.get(at..at.checked_add(8)?)?.try_into().ok()?;
        Some(if big_endian { u64::from_be_bytes(s) } else { u64::from_le_bytes(s) })
    };

    let (ifd0, count_bytes, entry_bytes, next_ifd_bytes, header_bytes, value_offset) = if big_tiff {
        if read_u16(4) != Some(8) || read_u16(6) != Some(0) {
            return false;
        }
        let Some(off) = read_u64(8).and_then(|v| usize::try_from(v).ok()) else {
            return false;
        };
        (off, 8usize, 20usize, 8usize, 16usize, 12usize)
    } else {
        let Some(off) = read_u32(4).and_then(|v| usize::try_from(v).ok()) else {
            return false;
        };
        (off, 2usize, 12usize, 4usize, 8usize, 8usize)
    };
    if ifd0 < header_bytes {
        return false;
    }
    let Some(ifd0_count) = (if big_tiff { read_u64(ifd0).and_then(|n| usize::try_from(n).ok()) } else { read_u16(ifd0).map(usize::from) }) else {
        return false;
    };
    let Some(ifd0_first) = ifd0.checked_add(count_bytes) else {
        return false;
    };
    let Some(ifd0_end) = ifd0_count.checked_mul(entry_bytes).and_then(|len| ifd0_first.checked_add(len)).and_then(|next| next.checked_add(next_ifd_bytes))
    else {
        return false;
    };
    if ifd0_end > body.len() {
        return false;
    }

    // Locate the Exif IFD pointer in IFD0. Reject duplicate or malformed pointers.
    let mut exif_dir: Option<usize> = None;
    for i in 0..ifd0_count {
        let Some(e) = i.checked_mul(entry_bytes).and_then(|off| ifd0_first.checked_add(off)) else {
            return false;
        };
        if read_u16(e) != Some(TAG_EXIF_IFD) {
            continue;
        }
        if exif_dir.is_some() {
            return false;
        }
        let Some(ty) = e.checked_add(2).and_then(read_u16) else {
            return false;
        };
        let Some(n) = e.checked_add(4).and_then(|at| if big_tiff { read_u64(at) } else { read_u32(at).map(u64::from) }) else {
            return false;
        };
        if n != 1 {
            return false;
        }
        let Some(at) = e.checked_add(value_offset) else {
            return false;
        };
        let Some(offset) = (match ty {
            4 | 13 => read_u32(at).map(u64::from),
            16 | 18 if big_tiff => read_u64(at),
            _ => None,
        })
        .and_then(|v| usize::try_from(v).ok()) else {
            return false;
        };
        exif_dir = Some(offset);
    }

    let Some(dir) = exif_dir else {
        // Valid TIFF/EXIF header and IFD0 with no Exif IFD: no PixelX/YDimension to be stale.
        return true;
    };
    if dir < header_bytes {
        return false;
    }
    let Some(exif_count) = (if big_tiff { read_u64(dir).and_then(|n| usize::try_from(n).ok()) } else { read_u16(dir).map(usize::from) }) else {
        return false;
    };
    let Some(exif_first) = dir.checked_add(count_bytes) else {
        return false;
    };
    let Some(exif_end) = exif_count.checked_mul(entry_bytes).and_then(|len| exif_first.checked_add(len)) else {
        return false;
    };
    if exif_end > body.len() {
        return false;
    }

    for i in 0..exif_count {
        let Some(e) = i.checked_mul(entry_bytes).and_then(|off| exif_first.checked_add(off)) else {
            return false;
        };
        let want = match read_u16(e) {
            Some(TAG_PIXEL_X) => width,
            Some(TAG_PIXEL_Y) => height,
            Some(_) => continue,
            None => return false,
        };
        let Some(ty) = e.checked_add(2).and_then(read_u16) else {
            return false;
        };
        let Some(n) = e.checked_add(4).and_then(|at| if big_tiff { read_u64(at) } else { read_u32(at).map(u64::from) }) else {
            return false;
        };
        if n != 1 {
            return false;
        }
        let Some(at) = e.checked_add(value_offset) else {
            return false;
        };
        let actual = match ty {
            TYPE_SHORT => read_u16(at).map(u32::from),
            TYPE_LONG => read_u32(at),
            _ => None,
        };
        if actual != Some(want) {
            return false;
        }
    }
    true
}

/// A document-level (global) tagged block. Photoshop pads these to a multiple of 4, and readers
/// such as psd-tools step to the next block that way: an even pad after `CAI ` (77 bytes)
/// misaligned every block after it (#200).
pub(crate) fn global_block(signature: [u8; 4], key: [u8; 4], data: &[u8]) -> TaggedBlock {
    let mut tb = TaggedBlock::new(key, data.to_vec());
    tb.signature = signature;
    tb.padding = Some(vec![0; (4 - data.len() % 4) % 4]);
    tb
}
