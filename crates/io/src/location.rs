//! A copy of a document without the place its photo was taken (#7435): the EXIF GPS directory, the
//! GPS and place properties of the XMP packets, the IPTC place fields and GPS text entries go; the
//! date, the camera and every other field stay. Metadata that can't be checked is left out whole.

use std::sync::Arc;

use craft_metadata::{parse_xmp, strip_exif_header};
use craft_tiff::{ByteOrder, Ifd, ParseOptions, Tiff, directory_entries, entry_span, tags::GPS_IFD};
use craft_xml::{El, Node};
use photocraft_doc::{Document, Layer, LayerContent, Metadata};

/// Bytes of a classic TIFF directory entry, and of the entry count before the first one.
const ENTRY: usize = 12;
const COUNT: usize = 2;
/// The PSD image resource that holds the IPTC fields.
const IPTC_RESOURCE: u16 = 1028;
/// The PSD image resource with a second EXIF block, beside the one the document keeps.
const EXIF_RESOURCE_3: u16 = 1059;
/// In every XMP packet, whatever it holds and whatever its prefixes: the namespace of RDF.
const RDF_NAMESPACE: &[u8] = b"22-rdf-syntax-ns";
/// The layer block whose items can hold the layer's XMP packet.
const LAYER_METADATA: &[u8; 4] = b"shmd";
/// IPTC application record: content location, city, sublocation, state, country code and country.
const IPTC_PLACES: [u8; 7] = [26, 27, 90, 92, 95, 100, 101];

const PHOTOSHOP_NS: &str = "http://ns.adobe.com/photoshop/1.0/";
const IPTC_CORE_NS: &str = "http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/";
const IPTC_EXT_NS: &str = "http://iptc.org/std/Iptc4xmpExt/2008-02-29/";

/// A metadata block that can't be read well enough to say its location is gone.
#[derive(Debug, PartialEq)]
struct Unreadable;

/// `doc` without its location, and what the caller should be told. `layered`: the file keeps the layers, and
/// with them what their smart objects embed.
pub fn without_location(doc: &Document, layered: bool) -> (Document, Vec<String>) {
    let mut copy = doc.clone();
    let mut left_out = remove_from(&mut copy.metadata);
    remove_from_layers(&mut copy.layers, &mut left_out);
    left_out.dedup();
    let mut warnings: Vec<_> = left_out.iter().map(|name| format!("{name} metadata left out: its location could not be removed")).collect();
    if layered && embeds_files(&copy) {
        warnings.push("location not removed from the files inside smart objects; save a flat copy to leave them out".into());
    }
    (copy, warnings)
}

/// Removes the location from `meta` and names the blocks that had to be left out whole.
fn remove_from(meta: &mut Metadata) -> Vec<&'static str> {
    let mut left_out = Vec::new();
    if let Some(exif) = meta.exif.take() {
        meta.exif = exif_without_gps(&exif).unwrap_or_else(|_| {
            left_out.push("EXIF");
            None
        });
    }
    if let Some(xmp) = meta.xmp.take() {
        meta.xmp = xmp_without_places(&xmp).unwrap_or_else(|_| {
            left_out.push("XMP");
            None
        });
    }
    meta.psd_resources.retain_mut(|(id, _, data)| {
        let (name, clean) = match *id {
            IPTC_RESOURCE => ("IPTC", iptc_without_places(data).map(|clean| Some(Arc::new(clean)))),
            EXIF_RESOURCE_3 => ("EXIF", exif_without_gps(data)),
            _ => return true,
        };
        if clean.is_err() {
            left_out.push(name);
        }
        clean.ok().flatten().map(|clean| *data = clean).is_some()
    });
    if meta.text.iter().any(|(key, _)| holds_a_whole_block(key)) {
        left_out.push("text profile");
    }
    meta.text.retain(|(key, _)| !holds_a_whole_block(key) && !key.to_ascii_lowercase().contains("gps"));
    left_out
}

/// The layers' own XMP packets, which a layered file stores.
fn remove_from_layers(layers: &mut [Layer], left_out: &mut Vec<&'static str>) {
    for layer in layers {
        if let Some(xmp) = layer.xmp.take() {
            layer.xmp = xmp_without_places(&xmp).unwrap_or_else(|_| {
                left_out.push("layer XMP");
                None
            });
        }
        // Opening a file moves a packet it can read out of this block: one that is left can't be checked.
        let blocks = layer.psd_blocks.len();
        layer.psd_blocks.retain(|(key, data)| key != LAYER_METADATA || !may_hold_xmp(data));
        if layer.psd_blocks.len() < blocks {
            left_out.push("layer XMP");
        }
        if let Some(children) = layer.children_mut() {
            remove_from_layers(children, left_out);
        }
    }
}

/// Whether a layer's metadata block is damaged, or has an item that names a GPS position or an XMP packet.
fn may_hold_xmp(block: &[u8]) -> bool {
    let Ok(items) = craft_psd::metadata::parse_shmd(block) else { return true };
    let names = |text: &[u8], word: &[u8]| text.windows(word.len()).any(|bytes| bytes.eq_ignore_ascii_case(word));
    items.iter().any(|item| {
        // Without its zeros, UTF-16 reads like UTF-8.
        let text: Vec<u8> = item.data.iter().copied().filter(|byte| *byte != 0).collect();
        [b"gps".as_slice(), b"layerXMP", RDF_NAMESPACE].iter().any(|word| names(&text, word))
    })
}

/// Whether the document holds whole files: in its smart objects, or left from ones it had before.
fn embeds_files(doc: &Document) -> bool {
    doc.walk().iter().any(|(_, _, layer)| matches!(layer.content, LayerContent::Smart(_))) || !crate::linked::embedded_uuids(&doc.metadata).is_empty()
}

/// `exif` without its GPS directory, whose bytes are blanked too. `None` when nothing else is left.
fn exif_without_gps(exif: &Arc<Vec<u8>>) -> Result<Option<Arc<Vec<u8>>>, Unreadable> {
    let body = strip_exif_header(exif);
    let before = parse_tiff(body)?;
    if !names_gps(&before) {
        return Ok(Some(exif.clone()));
    }
    if before.bigtiff {
        return Err(Unreadable);
    }
    if before.ifds.iter().flat_map(|ifd| &ifd.entries).all(|e| e.tag == GPS_IFD) {
        return Ok(None);
    }
    let mut out = body.to_vec();
    for ifd in &before.ifds {
        let at = usize::try_from(ifd.offset).map_err(|_| Unreadable)?;
        while let Some(entry) = gps_entry(&out, before.order, at) {
            blank_directory_at(&mut out, before.order, entry).ok_or(Unreadable)?;
            remove_entry(&mut out, before.order, at, entry).ok_or(Unreadable)?;
        }
    }
    let after = parse_tiff(&out)?;
    if names_gps(&after) || !same_apart_from_gps(&before, &after) {
        return Err(Unreadable);
    }
    out.splice(0..0, exif[..exif.len() - body.len()].iter().copied());
    Ok(Some(Arc::new(out)))
}

/// The block, read whole: an entry that can't be read could be the GPS pointer.
fn parse_tiff(body: &[u8]) -> Result<Tiff, Unreadable> {
    match Tiff::parse_with_status(body, &ParseOptions::default()) {
        Ok((tiff, true)) => Ok(tiff),
        _ => Err(Unreadable),
    }
}

fn names_gps(tiff: &Tiff) -> bool {
    tiff.ifds.iter().flat_map(Ifd::walk).any(|ifd| ifd.gps.is_some() || ifd.contains(GPS_IFD))
}

/// Whether the edit left every other value of the main directories and all their children alone.
fn same_apart_from_gps(before: &Tiff, after: &Tiff) -> bool {
    let same = |(b, a): (&Ifd, &Ifd)| {
        let kept = b.entries.iter().filter(|e| e.tag != GPS_IFD).map(|e| (e.tag, &e.value));
        kept.eq(a.entries.iter().map(|e| (e.tag, &e.value))) && b.sub_ifds == a.sub_ifds && b.exif == a.exif && b.interop == a.interop
    };
    before.ifds.len() == after.ifds.len() && before.ifds.iter().zip(&after.ifds).all(same)
}

/// Where the first GPS pointer of the directory at `ifd` is.
fn gps_entry(tiff: &[u8], order: ByteOrder, ifd: usize) -> Option<usize> {
    let entries = directory_entries(tiff, ifd as u64, order, false, usize::from(u16::MAX)).ok()?;
    entries.positions().find(|&at| order.read_u16(tiff, at) == Some(GPS_IFD))
}

/// Blanks the directory the pointer at `entry` names: its values first, then its table.
fn blank_directory_at(tiff: &mut [u8], order: ByteOrder, entry: usize) -> Option<()> {
    let ifd = usize::try_from(order.read_u32(tiff, entry.checked_add(8)?)?).ok()?;
    let entries = directory_entries(tiff, ifd as u64, order, false, usize::from(u16::MAX)).ok()?;
    let values: Vec<_> = entries.positions().map(|at| entry_span(tiff, at, order, false, 0)).collect::<Option<_>>()?;
    for value in values {
        let start = usize::try_from(value.start).ok()?;
        tiff.get_mut(start..start.checked_add(usize::try_from(value.len).ok()?)?)?.fill(0);
    }
    tiff.get_mut(ifd..ifd.checked_add(COUNT + entries.read() * ENTRY)?)?.fill(0);
    Some(())
}

/// Takes the entry at `entry` out of the directory at `ifd`. What follows it moves up inside the
/// table, so every offset in the file stays right.
fn remove_entry(tiff: &mut [u8], order: ByteOrder, ifd: usize, entry: usize) -> Option<()> {
    let count = order.read_u16(tiff, ifd)?;
    let end = ifd.checked_add(COUNT + usize::from(count) * ENTRY + 4)?;
    tiff.get_mut(entry..end)?.copy_within(ENTRY.., 0);
    tiff.get_mut(end - ENTRY..end)?.fill(0);
    let mut fewer = Vec::new();
    order.put_u16(&mut fewer, count.checked_sub(1)?);
    tiff.get_mut(ifd..ifd + COUNT)?.copy_from_slice(&fewer);
    Some(())
}

/// The packet without its GPS and place properties, or unchanged when it names no place.
fn xmp_without_places(xmp: &Arc<str>) -> Result<Option<Arc<str>>, Unreadable> {
    let mut root = craft_xml::parse(xmp.trim_start_matches('\u{feff}').as_bytes()).map_err(|_| Unreadable)?;
    let whole = root.clone();
    remove_places(&mut root, &mut Vec::new());
    if root == whole && names_no_place(xmp)? {
        return Ok(Some(xmp.clone()));
    }
    let out = format!("<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n{}\n<?xpacket end=\"w\"?>", root.to_xml());
    if names_no_place(&out)? { Ok(Some(out.into())) } else { Err(Unreadable) }
}

fn names_no_place(xmp: &str) -> Result<bool, Unreadable> {
    let data = parse_xmp(xmp).map_err(|_| Unreadable)?;
    if data.properties_truncated { Err(Unreadable) } else { Ok(!data.has_location_metadata()) }
}

/// Removes every place property under `el`, written as an element or as an attribute, and says
/// whether `el` itself stays. `scope` holds the prefixes bound so far, the nearest last.
fn remove_places(el: &mut El, scope: &mut Vec<(String, String)>) -> bool {
    let outer = scope.len();
    scope.extend(el.ns_decls().map(|(prefix, uri)| (prefix.to_string(), uri.to_string())));
    let stays = !names_place(&el.name, scope);
    if stays {
        el.attrs.retain(|(name, _)| !names_place(name, scope));
        el.children.retain_mut(|child| match child {
            Node::El(child) => remove_places(child, scope),
            _ => true,
        });
    }
    scope.truncate(outer);
    stays
}

fn names_place(name: &str, scope: &[(String, String)]) -> bool {
    // GPS properties go whatever their namespace: drones write their own.
    if name.rsplit(':').next().is_some_and(|local| local.get(..3).is_some_and(|start| start.eq_ignore_ascii_case("gps"))) {
        return true;
    }
    let Some((prefix, local)) = name.split_once(':') else { return false };
    let Some((_, uri)) = scope.iter().rev().find(|(bound, _)| bound == prefix) else { return false };
    match uri.as_str() {
        PHOTOSHOP_NS => matches!(local, "City" | "State" | "Country"),
        IPTC_CORE_NS => matches!(local, "Location" | "CountryCode"),
        IPTC_EXT_NS => matches!(local, "LocationShown" | "LocationCreated"),
        _ => false,
    }
}

/// The IPTC datasets of `iptc` that name no place.
fn iptc_without_places(iptc: &[u8]) -> Result<Vec<u8>, Unreadable> {
    let mut out = Vec::with_capacity(iptc.len());
    let mut rest = iptc;
    while let Some((dataset, after)) = split_dataset(rest) {
        if !matches!(dataset, [_, 2, field, ..] if IPTC_PLACES.contains(field)) {
            out.extend_from_slice(dataset);
        }
        rest = after;
    }
    // Zeros after the last dataset are padding.
    if rest.iter().all(|byte| *byte == 0) { Ok(out) } else { Err(Unreadable) }
}

/// The first dataset of an IPTC stream (marker, record, number, length, value) and what follows it.
fn split_dataset(iptc: &[u8]) -> Option<(&[u8], &[u8])> {
    let [0x1c, _, _, hi, lo, ..] = *iptc else { return None };
    let short = usize::from(u16::from_be_bytes([hi, lo]));
    let (head, len) = if short & 0x8000 == 0 {
        (5, short)
    } else {
        // An extended dataset: the low bits say how many bytes hold the length.
        let width = short & 0x7fff;
        let bytes = iptc.get(5..5 + width).filter(|b| (1..=4).contains(&b.len()))?;
        (5 + width, bytes.iter().fold(0, |n, b| (n << 8) | usize::from(*b)))
    };
    iptc.split_at_checked(head.checked_add(len)?)
}

/// Whether a text entry's key says it is a whole metadata block, which some programs store as text.
fn holds_a_whole_block(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    ["exif", "app1", "xmp", "iptc", "8bim"].iter().any(|block| key == format!("raw profile type {block}"))
}

#[cfg(test)]
#[path = "location_tests.rs"]
mod tests;
