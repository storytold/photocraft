//! Document slices ↔ PSD resource 1050 (see `craft_psd::slices`).
//!
//! Import keeps user and layer-based slices (auto slices are regenerated from them) and links
//! layer-based slices to the layer whose `lyid` they name. Export writes the preserved resource
//! byte-for-byte while the slices are unchanged, else a fresh version 6 resource that also lists
//! the current auto slices, as Photoshop saves them.

use std::collections::{HashMap, HashSet};

use craft_psd::slices::{SliceRecord, SlicesResource};
use photocraft_doc::slices::{self, Slice, SliceKind, SliceOrigin, Slices};
use photocraft_doc::{Document, LayerId, Rect};

/// Image resource id of the slices.
pub const SLICES: u16 = craft_psd::slices::SLICES;

fn raw(doc: &Document) -> Option<&[u8]> {
    doc.metadata.psd_resources.iter().find(|(id, _, _)| *id == SLICES).map(|(_, _, d)| d.as_slice())
}

/// The document's slices from the raw resource (None or unreadable = no slices).
pub fn slices_from_psd(raw: Option<&[u8]>, doc: &Document) -> Slices {
    let Some(res) = raw.and_then(|r| SlicesResource::from_bytes(r).ok()) else { return Slices::default() };
    let by_psd_id: HashMap<u32, LayerId> = doc.walk().into_iter().filter_map(|(_, _, l)| l.psd_id.map(|p| (p, l.id))).collect();
    let mut list: Vec<Slice> = res
        .slices
        .iter()
        .filter(|s| s.origin != 0)
        .map(|s| {
            let layer = s.layer_id.and_then(|p| by_psd_id.get(&p).copied()).filter(|_| s.origin == 1);
            Slice {
                id: s.id,
                group_id: s.group_id,
                // A layer-based slice whose layer is gone keeps its rect as a user slice.
                origin: if s.origin == 1 && layer.is_some() { SliceOrigin::Layer } else { SliceOrigin::User },
                layer,
                name: s.name.clone(),
                rect: Rect::new(s.rect[0], s.rect[1], s.rect[2], s.rect[3]),
                kind: SliceKind::from_code(s.kind),
                url: s.url.clone(),
                target: s.target.clone(),
                message: s.message.clone(),
                alt: s.alt.clone(),
                cell_text_is_html: s.cell_text_is_html,
                cell_text: s.cell_text.clone(),
                horizontal_align: s.horizontal_align,
                vertical_align: s.vertical_align,
                background: (s.color[0] != 0).then_some(s.color),
                matte: false,
                outsets: s.outsets,
            }
        })
        .collect();
    renumber_duplicate_ids(&mut list);
    Slices { group_name: res.group_name, list }
}

/// Slice ids address slices in commands, so they must be unique (see `Slice::id`); a malformed
/// resource can repeat one, leaving every later slice with that id unreachable by id. Keep the
/// first occurrence and renumber repeats above the largest stored id, wrapping to the first
/// free id when the top of the range is taken, as auto-slice numbering does on export. The raw
/// resource is still kept byte-for-byte while the slices are unedited, because `unchanged`
/// compares against this same renumbered list.
fn renumber_duplicate_ids(list: &mut [Slice]) {
    let mut used: HashSet<u32> = list.iter().map(|s| s.id).collect();
    if used.len() == list.len() {
        return;
    }
    let mut seen = HashSet::new();
    let mut next = list.iter().map(|s| s.id).max().and_then(|m| m.checked_add(1)).unwrap_or(1);
    for s in list {
        if seen.insert(s.id) {
            continue;
        }
        while used.contains(&next) {
            next = next.checked_add(1).unwrap_or(1);
        }
        s.id = next;
        used.insert(next);
        seen.insert(next);
    }
}

/// Sets `doc.slices` from its preserved resource (called after layers and ids are imported).
pub fn import(doc: &mut Document) {
    doc.slices = slices_from_psd(raw(doc), doc);
}

/// Do the document's slices still match the preserved resource?
pub fn unchanged(doc: &Document) -> bool {
    slices_from_psd(raw(doc), doc) == doc.slices
}

/// The resource to write: `None` keeps the preserved one, `Some(None)` drops it, `Some(Some)` is
/// a fresh resource. `layer_ids` maps document layers to the PSD layer ids being written.
pub fn export_resource(doc: &Document, layer_ids: &HashMap<LayerId, u32>) -> (Option<Option<Vec<u8>>>, Option<String>) {
    if unchanged(doc) {
        return (None, None);
    }
    if doc.slices.is_empty() {
        return (Some(None), None);
    }
    let mut records: Vec<SliceRecord> = doc
        .slices
        .list
        .iter()
        .map(|s| SliceRecord {
            id: s.id,
            group_id: s.group_id,
            origin: s.origin.code(),
            layer_id: s.layer.and_then(|l| layer_ids.get(&l).copied()),
            name: s.name.clone(),
            kind: s.kind.code(),
            rect: [s.rect.x0, s.rect.y0, s.rect.x1, s.rect.y1],
            url: s.url.clone(),
            target: s.target.clone(),
            message: s.message.clone(),
            alt: s.alt.clone(),
            cell_text_is_html: s.cell_text_is_html,
            cell_text: s.cell_text.clone(),
            horizontal_align: s.horizontal_align,
            vertical_align: s.vertical_align,
            color: s.background.unwrap_or([0; 4]),
            outsets: s.outsets,
        })
        .map(|mut r| {
            // A layer slice whose layer isn't written becomes a user slice.
            if r.origin == 1 && r.layer_id.is_none() {
                r.origin = 2;
            }
            r
        })
        .collect();
    let taken: Vec<Rect> = doc.slices.list.iter().map(|s| s.rect).collect();
    let mut used: HashSet<u32> = doc.slices.list.iter().map(|s| s.id).collect();
    // Keep the usual above-max numbering when possible; if stored ids include u32::MAX, use the
    // first available id instead of wrapping or colliding with a reserved one.
    let mut next_id = doc.slices.next_id().or(Some(1));
    let mut omitted_auto_slices = false;
    for r in slices::auto_slices(doc.bounds(), &taken) {
        let Some(mut id) = next_id else {
            omitted_auto_slices = true;
            break;
        };
        while used.contains(&id) {
            let Some(next) = id.checked_add(1) else {
                omitted_auto_slices = true;
                break;
            };
            id = next;
        }
        if omitted_auto_slices {
            break;
        }
        used.insert(id);
        next_id = id.checked_add(1);
        records.push(SliceRecord { id, origin: 0, kind: 1, rect: [r.x0, r.y0, r.x1, r.y1], ..Default::default() });
    }
    let group_name = if doc.slices.group_name.is_empty() { slices::base_name(doc) } else { doc.slices.group_name.clone() };
    let res = SlicesResource { version: 6, bounds: [0, 0, doc.size.height as i32, doc.size.width as i32], group_name, slices: records };
    let matte = doc.slices.list.iter().any(|s| s.matte);
    let warnings: Vec<&str> = [
        (omitted_auto_slices, "auto slices omitted because the slice id space is exhausted"),
        (matte, "slices with the background Matte saved without a background"),
    ]
    .into_iter()
    .filter_map(|(on, text)| on.then_some(text))
    .collect();
    (Some(Some(res.to_bytes())), (!warnings.is_empty()).then(|| warnings.join("; ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_doc::{ColorMode, Layer, SampleType, Size};

    #[test]
    fn slices_survive_a_psd_round_trip() {
        let mut d = Document::new("site.psd", Size::new(120, 90), ColorMode::Rgb, SampleType::U8);
        let mut l = Layer::raster("Logo", d.pixel_format());
        l.psd_id = Some(5);
        let lid = l.id;
        d.layers.push(l);
        d.slices.list.push(Slice {
            id: 1,
            name: "hero".into(),
            rect: Rect::new(10, 10, 60, 40),
            url: "https://example.org".into(),
            alt: "Hero".into(),
            ..Default::default()
        });
        d.slices.list.push(Slice {
            id: 2,
            origin: SliceOrigin::Layer,
            layer: Some(lid),
            rect: Rect::new(70, 50, 100, 80),
            kind: SliceKind::NoImage,
            outsets: [1, 1, 1, 1],
            ..Default::default()
        });
        let ids: HashMap<LayerId, u32> = [(lid, 5)].into_iter().collect();
        let (data, warning) = export_resource(&d, &ids);
        assert!(warning.is_none());
        let data = data.unwrap().unwrap();
        // Read back into a copy of the document without slices.
        let mut back = d.clone();
        back.slices = Slices::default();
        back.metadata.psd_resources.push((SLICES, String::new(), std::sync::Arc::new(data)));
        import(&mut back);
        assert_eq!(back.slices.list, d.slices.list);
        assert!(unchanged(&back));
        assert_eq!(export_resource(&back, &ids), (None, None), "unchanged → keep the raw resource");
    }

    #[test]
    fn auto_slice_ids_do_not_collide_with_maximal_stored_id() {
        let mut d = Document::new("site.psd", Size::new(120, 90), ColorMode::Rgb, SampleType::U8);
        d.slices.list.push(Slice { id: u32::MAX, rect: Rect::new(10, 10, 20, 20), ..Default::default() });
        let (resource, warning) = export_resource(&d, &HashMap::new());
        assert!(warning.is_none());
        let data = resource.flatten().expect("a changed document writes a resource");
        let decoded = SlicesResource::from_bytes(&data).expect("resource is valid");
        let ids: Vec<u32> = decoded.slices.iter().map(|s| s.id).collect();
        assert!(ids.contains(&u32::MAX));
        assert!(ids.contains(&1));
        assert_eq!(ids.iter().collect::<std::collections::HashSet<_>>().len(), ids.len());
    }

    /// A malformed resource repeating a slice id left the later slice unreachable by id
    /// (`Slices::get` finds the first match): repeats are renumbered on import, in place,
    /// while the raw resource is still kept byte-for-byte until the slices are edited.
    #[test]
    fn duplicate_slice_ids_are_renumbered_on_import() {
        let record = |id, name: &str, rect| SliceRecord { id, origin: 2, kind: 1, name: name.into(), rect, ..Default::default() };
        let resource = |slices| SlicesResource { version: 6, bounds: [0, 0, 90, 120], group_name: "site".into(), slices }.to_bytes();
        let mut d = Document::new("site.psd", Size::new(120, 90), ColorMode::Rgb, SampleType::U8);
        // The repeat of 7 wraps to the first free id because u32::MAX is taken.
        let raw = resource(vec![record(7, "first", [0, 0, 40, 30]), record(7, "second", [40, 0, 80, 30]), record(u32::MAX, "third", [80, 0, 120, 30])]);
        d.metadata.psd_resources.push((SLICES, String::new(), std::sync::Arc::new(raw)));
        import(&mut d);
        let ids: Vec<u32> = d.slices.list.iter().map(|s| s.id).collect();
        assert_eq!(ids, [7, 1, u32::MAX]);
        assert_eq!(d.slices.get(1).unwrap().name, "second", "the repeat is addressable by its new id");
        assert!(unchanged(&d), "unedited slices keep the raw resource");
        // After an edit the fresh resource (auto slices included) has no duplicate ids either.
        d.slices.list[0].name = "renamed".into();
        let (data, warning) = export_resource(&d, &HashMap::new());
        assert!(warning.is_none());
        let decoded = SlicesResource::from_bytes(&data.flatten().expect("a changed document writes a resource")).unwrap();
        let written: Vec<u32> = decoded.slices.iter().map(|s| s.id).collect();
        assert_eq!(written.iter().collect::<HashSet<_>>().len(), written.len(), "{written:?}");
        for id in ids {
            assert!(written.contains(&id));
        }
        // Without u32::MAX in the way, a repeat is renumbered above the largest stored id.
        let raw = resource(vec![record(2, "a", [0, 0, 10, 10]), record(2, "b", [10, 0, 20, 10]), record(5, "c", [20, 0, 30, 10])]);
        let ids: Vec<u32> = slices_from_psd(Some(&raw), &d).list.iter().map(|s| s.id).collect();
        assert_eq!(ids, [2, 6, 5]);
    }
}
