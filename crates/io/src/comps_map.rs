//! Layer comps and artboards ⇄ PSD.
//!
//! * Layer comps: image resource 1065 holds a `CompList` descriptor (`list` of `Comp` objects
//!   with `Nm  `, `compID`, `capturedInfo` bit flags and an optional `comment`, plus
//!   `lastAppliedComp`). Each layer's state per comp lives in its `shmd` block under the `cmls`
//!   key: `layerSettings`, one object per comp id list with `enab` (visibility) and `Ofst`
//!   (offset from the layer's saved position). Comp id 0 is the Last Document State.
//! * Artboards: the per-layer `artb` block (older files: `artd`/`abdd`) is an `artboard`
//!   descriptor with `artboardRect`, `guideIndeces`, `artboardPresetName`, `Clr ` and
//!   `artboardBackgroundType` (1 white, 2 black, 3 transparent, 4 other).
//!
//! Both are re-emitted verbatim while they still decode to the document's state, and are
//! regenerated otherwise (comp appearance is not written to PSD; `.pcraft` keeps it).

use std::collections::HashMap;

use craft_psd::descriptor::{Descriptor, UnicodeString, Value, VersionedDescriptor};
use craft_psd::metadata::{MetadataItem, parse_shmd, write_shmd};
use photocraft_doc::comps::{capture_states, comp_matches, layer_position, stands_in_for};
use photocraft_doc::{Artboard, ArtboardBackground, CompLayerState, Document, Guides, Layer, LayerComp};
use photocraft_geom::Rect;

use crate::blocks::{color_from_desc, color_to_desc, num};

/// Image resource id of the layer comp list.
pub const LAYER_COMPS: u16 = 1065;
/// Per-layer artboard block keys, preferred first.
pub const ARTBOARD_KEYS: [&[u8; 4]; 3] = [b"artb", b"artd", b"abdd"];

fn nul_name() -> UnicodeString {
    UnicodeString(vec![0])
}

fn obj(class: &str) -> Descriptor {
    Descriptor { name: nul_name(), ..Descriptor::new(class) }
}

fn pad_even(mut v: Vec<u8>) -> Vec<u8> {
    if v.len() % 2 == 1 {
        v.push(0);
    }
    v
}

fn text(d: &Descriptor, key: &str) -> Option<String> {
    match d.get(key)? {
        Value::Text(t) => Some(t.to_string_lossy()),
        _ => None,
    }
}

fn int(d: &Descriptor, key: &str) -> Option<i64> {
    match d.get(key)? {
        Value::Integer(i) => Some(i64::from(*i)),
        Value::LargeInteger(i) => Some(*i),
        Value::Double(f) => Some(f.round() as i64),
        Value::UnitFloat { value, .. } => Some(value.round() as i64),
        _ => None,
    }
}

fn desc<'a>(d: &'a Descriptor, key: &str) -> Option<&'a Descriptor> {
    match d.get(key)? {
        Value::Descriptor(x) | Value::GlobalObject(x) => Some(x),
        _ => None,
    }
}

// ---------------------------------------------------------------- artboards

/// Decodes an `artb`/`artd`/`abdd` block.
pub fn parse_artboard(data: &[u8]) -> Option<Artboard> {
    let (vd, _) = VersionedDescriptor::parse_prefix(data).ok()?;
    let d = &vd.descriptor;
    let r = desc(d, "artboardRect")?;
    let g = |k: &str| num(r.get(k)).map(|v| v.round() as i32);
    let rect = Rect::new(g("Left")?, g("Top ")?, g("Rght")?, g("Btom")?);
    let background = match int(d, "artboardBackgroundType").unwrap_or(1) {
        2 => ArtboardBackground::Black,
        3 => ArtboardBackground::Transparent,
        4 => ArtboardBackground::Custom(desc(d, "Clr ").and_then(color_from_desc).unwrap_or(photocraft_doc::Color::WHITE)),
        _ => ArtboardBackground::White,
    };
    let preset = text(d, "artboardPresetName").unwrap_or_default();
    Some(Artboard { rect, background, preset })
}

/// Encodes an `artb` block. `guides` are indices into the document's guide list (resource 1032)
/// that belong to the board.
pub fn write_artboard(a: &Artboard, guides: &[i32]) -> Vec<u8> {
    let f = |v: i32| Value::Double(f64::from(v));
    let rect = Descriptor::new("classFloatRect").with("Top ", f(a.rect.y0)).with("Left", f(a.rect.x0)).with("Btom", f(a.rect.y1)).with("Rght", f(a.rect.x1));
    let color = match a.background {
        ArtboardBackground::Custom(c) => c,
        ArtboardBackground::Black => photocraft_doc::Color::BLACK,
        _ => photocraft_doc::Color::WHITE,
    };
    let d = Descriptor::new("artboard")
        .with("artboardRect", Value::Descriptor(rect))
        .with("guideIndeces", Value::List(guides.iter().map(|i| Value::Integer(*i)).collect()))
        .with("artboardPresetName", Value::Text(UnicodeString::new_nul(&a.preset)))
        .with("Clr ", Value::Descriptor(color_to_desc(&color)))
        .with("artboardBackgroundType", Value::Integer(a.background.psd_type()));
    pad_even(VersionedDescriptor::new(d).to_bytes())
}

/// Indices of the document guides (vertical first, then horizontal, as in resource 1032) that
/// lie inside `r`.
pub fn guides_in(guides: &Guides, r: Rect) -> Vec<i32> {
    let v = guides.vertical.iter().map(|x| *x > f64::from(r.x0) && *x < f64::from(r.x1));
    let h = guides.horizontal.iter().map(|y| *y > f64::from(r.y0) && *y < f64::from(r.y1));
    v.chain(h).enumerate().filter(|(_, inside)| *inside).map(|(i, _)| i as i32).collect()
}

/// Keeps, regenerates or removes the artboard block among a layer's raw blocks.
pub(crate) fn artboard_block(guides: &Guides, l: &Layer, raw: &mut Vec<([u8; 4], Vec<u8>)>) {
    let pos = raw.iter().position(|(k, _)| ARTBOARD_KEYS.contains(&k));
    match (l.artboard(), pos) {
        (None, Some(_)) => raw.retain(|(k, _)| !ARTBOARD_KEYS.contains(&k)),
        (None, None) => {}
        (Some(a), Some(i)) if parse_artboard(&raw[i].1).as_ref() == Some(a) => {}
        (Some(a), pos) => {
            let data = write_artboard(a, &guides_in(guides, a.rect));
            match pos {
                Some(i) => raw[i] = (*b"artb", data),
                None => raw.push((*b"artb", data)),
            }
        }
    }
}

// ---------------------------------------------------------------- layer comps

/// One `layerSettings` entry of a `cmls` descriptor.
#[derive(Debug, Clone, PartialEq)]
struct Setting {
    comps: Vec<u32>,
    visible: Option<bool>,
    /// Kept at the file's width: whether origin + offset fits an `i32` is decided per layer (#1017).
    offset: Option<(i64, i64)>,
}

fn parse_cmls(data: &[u8]) -> Option<Vec<Setting>> {
    let (vd, _) = VersionedDescriptor::parse_prefix(data).ok()?;
    let Value::List(items) = vd.descriptor.get("layerSettings")? else { return None };
    let mut out = Vec::new();
    for it in items {
        let Value::Descriptor(s) = it else { continue };
        let comps = match s.get("compList") {
            Some(Value::List(ids)) => ids.iter().filter_map(|v| if let Value::Integer(i) = v { Some(*i as u32) } else { None }).collect(),
            _ => Vec::new(),
        };
        let visible = match s.get("enab") {
            Some(Value::Boolean(b)) => Some(*b),
            _ => None,
        };
        let offset = desc(s, "Ofst").and_then(|o| Some((int(o, "Hrzn")?, int(o, "Vrtc")?)));
        out.push(Setting { comps, visible, offset });
    }
    Some(out)
}

fn is_cmls(item: &MetadataItem) -> bool {
    item.signature == *b"8BIM" && item.key == *b"cmls"
}

/// The first readable comp state across all of a layer's metadata blocks.
fn layer_cmls(l: &Layer) -> Option<Vec<Setting>> {
    l.psd_blocks
        .iter()
        .filter(|(k, _)| k == b"shmd")
        .filter_map(|(_, data)| parse_shmd(data).ok())
        .flatten()
        .filter(is_cmls)
        .find_map(|it| parse_cmls(&it.data))
}

/// Absolute comp position of a layer at `here` moved by a file offset; None when it does not fit
/// an `i32` (the offsets come from the file, so the sum must not wrap or overflow, #1017).
fn offset_position((x, y): (i32, i32), (dx, dy): (i64, i64)) -> Option<(i32, i32)> {
    let add = |a: i32, d: i64| i64::from(a).checked_add(d).and_then(|v| i32::try_from(v).ok());
    Some((add(x, dx)?, add(y, dy)?))
}

/// Comps, last applied comp and Last Document State described by `resource` (1065 data) and the
/// layers' `cmls` metadata.
pub fn comps_from_psd(resource: Option<&[u8]>, doc: &Document) -> (Vec<LayerComp>, Option<u32>, Option<LayerComp>) {
    let (comps, last_applied, last, _) = decode_comps(resource, doc);
    (comps, last_applied, last)
}

/// [`comps_from_psd`] plus import warnings for comp data that could not be represented.
pub(crate) fn decode_comps(resource: Option<&[u8]>, doc: &Document) -> (Vec<LayerComp>, Option<u32>, Option<LayerComp>, Vec<String>) {
    let mut warnings = Vec::new();
    let Some(data) = resource else { return (Vec::new(), None, None, warnings) };
    let Ok((vd, _)) = VersionedDescriptor::parse_prefix(data) else { return (Vec::new(), None, None, warnings) };
    let d = &vd.descriptor;
    let mut comps: Vec<LayerComp> = Vec::new();
    if let Some(Value::List(items)) = d.get("list") {
        for it in items {
            let Value::Descriptor(c) = it else { continue };
            let Some(id) = int(c, "compID") else { continue };
            let mut comp = LayerComp {
                id: id as u32,
                name: text(c, "Nm  ").unwrap_or_default(),
                comment: text(c, "comment").unwrap_or_default(),
                apply_visibility: false,
                apply_position: false,
                apply_appearance: false,
                states: Vec::new(),
            };
            comp.set_captured_info(int(c, "capturedInfo").unwrap_or(0) as i32);
            comps.push(comp);
        }
    }
    let last_applied = int(d, "lastAppliedComp").map(|v| v as u32).filter(|id| comps.iter().any(|c| c.id == *id));
    // Index each comp ID to its first occurrence once. Both the comp list and the
    // per-layer setting ID lists are file-controlled, so matching settings against comps
    // with iter_mut().find() per ID is O(n*m) and lets a crafted document stall import.
    // or_insert preserves first-match behavior for duplicate comp IDs.
    let mut id_to_index: HashMap<u32, usize> = HashMap::with_capacity(comps.len());
    for (i, c) in comps.iter().enumerate() {
        id_to_index.entry(c.id).or_insert(i);
    }
    let mut last = LayerComp {
        id: 0,
        name: "Last Document State".into(),
        comment: String::new(),
        apply_visibility: true,
        apply_position: true,
        apply_appearance: false,
        states: Vec::new(),
    };
    for (_, _, l) in doc.walk() {
        let Some(settings) = layer_cmls(l) else { continue };
        let here = layer_position(l);
        // Photoshop writes `enab` only where the layer's visibility changes from one comp to the
        // next: a comp's entry without it has the last `enab` before it, or visible when none
        // came before (#8093). Only comps that capture visibility take that inherited value; the
        // Last Document State entry (comp 0) and the others keep what the entry says.
        let mut inherited = true;
        // Rejected offsets are counted and reported once per layer: a warning per setting, each
        // carrying the layer's name, grew with name length × settings.
        let mut out_of_range = 0usize;
        for s in settings {
            let resolved = s.visible.unwrap_or(inherited);
            if s.comps.iter().any(|id| *id != 0) {
                inherited = resolved;
            }
            let position = match (here, s.offset) {
                (Some(h), Some(o)) => {
                    let p = offset_position(h, o);
                    if p.is_none() {
                        out_of_range += 1;
                    }
                    p
                }
                _ => None,
            };
            for id in &s.comps {
                let target = if *id == 0 { Some(&mut last) } else { id_to_index.get(id).map(|&i| &mut comps[i]) };
                let Some(c) = target else { continue };
                let visible = if *id != 0 && c.apply_visibility { Some(resolved) } else { s.visible };
                if visible.is_none() && s.offset.is_none() {
                    continue;
                }
                c.states.push(CompLayerState { layer: l.id, visible, position, appearance: None });
            }
        }
        if out_of_range > 0 {
            let name: String = l.name.chars().take(64).collect();
            warnings.push(format!("layer \"{name}\": {out_of_range} layer comp position offset(s) are out of range; those positions were not imported"));
        }
    }
    let last = (!last.states.is_empty()).then_some(last);
    (comps, last_applied, last, warnings)
}

/// The comp a PSD names as `lastAppliedComp`. A duplicated comp takes the apply marker without being
/// applied, and PSD has no field for the comp the layers came from ([`Document::layout_comp`]).
/// The file marks the marked comp where it equals that one, or where it stands in for that one as an
/// apply would take it (the layout was saved into it, and it records what that one does:
/// [`stands_in_for`]). Else it marks the comp the layers came from, so a reopened file still tells
/// an edited layout from an unedited one.
fn written_marker(doc: &Document) -> Option<u32> {
    let Some(source) = doc.layout_comp else { return doc.last_applied_comp };
    // 0: the layers are the document's own state, which no comp records.
    let source = doc.comp(source).filter(|c| c.id != 0)?;
    let marked = doc.last_applied_comp.and_then(|id| doc.comp(id));
    let equal = marked.filter(|c| c.captured_info() == source.captured_info() && c.states == source.states);
    if let Some(equal) = equal {
        return Some(equal.id);
    }
    // Unequal: the marked comp is named only where the source does not hold the layout and it took
    // the source's place.
    let now = capture_states(doc);
    let stands_in = !comp_matches(source, &now) && stands_in_for(marked, source, &now);
    Some(if stands_in { marked.unwrap_or(source) } else { source }.id)
}

/// The 1065 resource data for `doc`'s comps (None when there are none).
pub fn write_comps_resource(doc: &Document) -> Option<Vec<u8>> {
    if doc.layer_comps.is_empty() {
        return None;
    }
    let list = doc
        .layer_comps
        .iter()
        .map(|c| {
            let mut d = Descriptor::new("Comp").with("Nm  ", Value::Text(UnicodeString::new_nul(&c.name)));
            if !c.comment.is_empty() {
                d = d.with("comment", Value::Text(UnicodeString::new_nul(&c.comment)));
            }
            Value::Descriptor(d.with("compID", Value::Integer(c.id as i32)).with("capturedInfo", Value::Integer(c.captured_info())))
        })
        .collect();
    let mut d = Descriptor::new("CompList").with("list", Value::List(list));
    if let Some(id) = written_marker(doc) {
        d = d.with("lastAppliedComp", Value::Integer(id as i32));
    }
    Some(VersionedDescriptor::new(d).to_bytes())
}

fn setting_value(ids: &[u32], st: Option<&CompLayerState>, here: Option<(i32, i32)>, hide_uncaptured: bool) -> Value {
    let mut s = obj("null");
    if let Some(v) = st.map_or_else(|| hide_uncaptured.then_some(false), |state| state.visible) {
        s = s.with("enab", Value::Boolean(v));
    }
    if let Some(st) = st {
        // A position whose offset from the layer does not fit an `i32` (e.g. from a `.pcraft`
        // file) is left out rather than wrapped: the comp then records no position (#1017).
        if let (Some((x, y)), Some((hx, hy))) = (st.position, here)
            && let (Some(dx), Some(dy)) = (x.checked_sub(hx), y.checked_sub(hy))
        {
            s = s.with("Ofst", Value::Descriptor(obj("null").with("Hrzn", Value::Integer(dx)).with("Vrtc", Value::Integer(dy))));
        }
    }
    Value::Descriptor(s.with("compList", Value::List(ids.iter().map(|i| Value::Integer(*i as i32)).collect())))
}

/// The `cmls` item data for one layer (None when the document has no comps). A visibility comp
/// with no state for a document layer writes it as hidden. `in_document` is false for a layer
/// only the export has (a frame's "Frame Image" group and "Frame Stroke" border): no comp can
/// record it, and it shows and hides with the frame group above it.
pub fn write_cmls(comps: &[LayerComp], last: Option<&LayerComp>, l: &Layer, psd_id: u32, in_document: bool) -> Option<Vec<u8>> {
    if comps.is_empty() {
        return None;
    }
    let here = layer_position(l);
    let mut settings: Vec<Value> = comps.iter().map(|c| setting_value(&[c.id], c.state(l.id), here, c.apply_visibility && in_document)).collect();
    settings.push(setting_value(&[0], last.and_then(|c| c.state(l.id)), here, false));
    let origin = obj("null").with("Hrzn", Value::Double(0.0)).with("Vrtc", Value::Double(0.0));
    let d = Descriptor::new("null")
        .with("origFXRefPoint", Value::Descriptor(origin))
        .with("LyrI", Value::Integer(psd_id as i32))
        .with("layerSettings", Value::List(settings));
    Some(VersionedDescriptor::new(d).to_bytes())
}

/// Whether `doc`'s comps still equal what its preserved PSD data (resource 1065 plus the layers'
/// `cmls`) decodes to, in which case all of it is written back verbatim.
pub fn comps_unchanged(doc: &Document) -> bool {
    let raw = doc.metadata.psd_resources.iter().find(|(id, _, _)| *id == LAYER_COMPS).map(|(_, _, d)| d.as_slice());
    let (comps, last_applied, last) = comps_from_psd(raw, doc);
    comps == doc.layer_comps && last_applied == written_marker(doc) && last == doc.last_document_state
}

/// Replace the first comp item in place and remove any other copies, or remove all of them
/// on deletion. Leave unrelated items and unreadable blocks intact.
pub(crate) fn set_cmls(raw: &mut Vec<([u8; 4], Vec<u8>)>, mut cmls: Option<Vec<u8>>) {
    raw.retain_mut(|(key, data)| {
        if key != b"shmd" {
            return true;
        }
        let Ok(mut items) = parse_shmd(data) else { return true };
        let mut changed = false;
        items.retain_mut(|item| {
            if !is_cmls(item) {
                return true;
            }
            changed = true;
            let Some(bytes) = cmls.take() else { return false };
            item.data = pad_even(bytes);
            true
        });
        if !changed {
            return true;
        }
        if items.is_empty() {
            return false;
        }
        *data = write_shmd(&items);
        true
    });

    // A new state goes into the first readable metadata block, or a new one.
    let Some(bytes) = cmls else { return };
    let item = MetadataItem::new(*b"cmls", bytes);
    for (key, data) in raw.iter_mut() {
        if key == b"shmd"
            && let Ok(mut items) = parse_shmd(data)
        {
            items.insert(0, item);
            *data = write_shmd(&items);
            return;
        }
    }
    raw.push((*b"shmd", write_shmd(&[item])));
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_doc::{Color, ColorMode, LayerContent, PixelFormat, SampleType, Size};

    #[test]
    fn artboard_roundtrip() {
        let a = Artboard { rect: Rect::new(10, 20, 110, 220), background: ArtboardBackground::Custom(Color::rgb(0.2, 0.4, 0.6)), preset: "Web".into() };
        let b = write_artboard(&a, &[0, 2]);
        assert_eq!(b.len() % 2, 0);
        let back = parse_artboard(&b).unwrap();
        assert_eq!(back.rect, a.rect);
        assert_eq!(back.preset, "Web");
        let ArtboardBackground::Custom(c) = back.background else { panic!("{back:?}") };
        assert!((c.c[1] - 0.4).abs() < 1e-3);
        for bg in [ArtboardBackground::White, ArtboardBackground::Black, ArtboardBackground::Transparent] {
            let a = Artboard { background: bg, ..Artboard::new(Rect::new(0, 0, 4, 4)) };
            assert_eq!(parse_artboard(&write_artboard(&a, &[])), Some(a));
        }
        assert_eq!(parse_artboard(&[1, 2, 3]), None);
    }

    #[test]
    fn cmls_setting_roundtrip_and_shmd_merge() {
        let mut d = Document::with_background("t", Size::new(32, 32), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        let mut l = Layer::raster("A", PixelFormat::RGBA8);
        l.surface_mut().unwrap().fill_rect(Rect::new(4, 4, 8, 8), &[1.0, 0.0, 0.0, 1.0]);
        let lid = l.id;
        d.layers.push(l);
        d.layer_comps.push(LayerComp {
            id: 7,
            name: "One".into(),
            comment: "c".into(),
            apply_visibility: true,
            apply_position: true,
            apply_appearance: false,
            states: vec![CompLayerState { layer: lid, visible: Some(false), position: Some((10, 1)), appearance: None }],
        });
        d.last_applied_comp = Some(7);
        let res = write_comps_resource(&d).unwrap();
        // `list` is a length-4 string id, as Photoshop writes it, never a code.
        assert!(res.windows(8).any(|w| w == b"\0\0\0\x04list"));
        assert!(!res.windows(8).any(|w| w == b"\0\0\0\0list"));
        let cm = write_cmls(&d.layer_comps, None, d.layer(lid).unwrap(), 3, true).unwrap();
        // Attach as Photoshop would: shmd with cmls plus another item.
        let mut raw = vec![(*b"shmd", write_shmd(&[MetadataItem::new(*b"cust", vec![1, 2])]))];
        set_cmls(&mut raw, Some(cm));
        let items = parse_shmd(&raw[0].1).unwrap();
        assert_eq!(items.len(), 2);
        let layer = d.layer_mut(lid).unwrap();
        layer.psd_blocks = raw.iter().map(|(k, v)| (*k, std::sync::Arc::new(v.clone()))).collect();
        d.metadata.psd_resources.push((LAYER_COMPS, String::new(), std::sync::Arc::new(res)));
        let (comps, last_applied, last) = comps_from_psd(d.metadata.psd_resources.last().map(|r| r.2.as_slice()), &d);
        assert_eq!(comps, d.layer_comps);
        assert_eq!(last_applied, Some(7));
        assert_eq!(last, None);
        assert!(comps_unchanged(&d));
        // Moving the layer changes the decoded (relative) position: no longer unchanged.
        if let LayerContent::Raster(s) = &mut d.layer_mut(lid).unwrap().content {
            s.fill_rect(Rect::new(0, 0, 2, 2), &[0.0, 0.0, 0.0, 1.0]);
        }
        assert!(!comps_unchanged(&d));
        // Removing cmls keeps the other item; removing everything drops the block.
        set_cmls(&mut raw, None);
        assert_eq!(parse_shmd(&raw[0].1).unwrap().len(), 1);
        let mut only = vec![(*b"shmd", write_shmd(&[MetadataItem::new(*b"cmls", vec![0, 0])]))];
        set_cmls(&mut only, None);
        assert!(only.is_empty());
    }

    /// #8093: Photoshop writes `enab` only where a layer's visibility changes between comps. An
    /// entry without it has the last `enab` before it, or visible when none came before: a layer
    /// added after comp 1 and shown in it on Recapture is visible there, and comp 3, saved in the
    /// same state as comp 2, hides the layer comp 2 hides.
    #[test]
    fn a_comp_entry_without_enab_inherits_the_previous_visibility() {
        let mut d = Document::with_background("t", Size::new(32, 32), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        let comp = |id: u32, name: &str| LayerComp {
            id,
            name: name.into(),
            comment: String::new(),
            apply_visibility: true,
            apply_position: true,
            apply_appearance: false,
            states: Vec::new(),
        };
        // c4 records positions only: it never takes a visibility.
        let mut c4 = comp(4, "c4");
        c4.apply_visibility = false;
        d.layer_comps = vec![comp(1, "c1"), comp(2, "c2"), comp(3, "c3"), c4];
        let entry = |ids: &[u32], enab: Option<bool>| {
            let mut e = obj("null");
            if let Some(v) = enab {
                e = e.with("enab", Value::Boolean(v));
            }
            Value::Descriptor(e.with("compList", Value::List(ids.iter().map(|i| Value::Integer(*i as i32)).collect())))
        };
        let attach = |l: &mut Layer, settings: Vec<Value>| {
            let cmls = VersionedDescriptor::new(Descriptor::new("null").with("layerSettings", Value::List(settings))).to_bytes();
            let mut raw = vec![(*b"shmd", write_shmd(&[]))];
            set_cmls(&mut raw, Some(cmls));
            l.psd_blocks = raw.iter().map(|(k, v)| (*k, std::sync::Arc::new(v.clone()))).collect();
        };
        // Layer A: [c1 {}], [c2 {enab false}], [c3 {}], [0 {}] (repro_comp_inherit.psd).
        let mut a = Layer::raster("A", PixelFormat::RGBA8);
        attach(&mut a, vec![entry(&[1], None), entry(&[2], Some(false)), entry(&[3], None), entry(&[0], None)]);
        // Layer C: [c1 {}], [0 {enab false}] (repro_comp_new_layer.psd).
        let mut c = Layer::raster("C", PixelFormat::RGBA8);
        attach(&mut c, vec![entry(&[1], None), entry(&[0], Some(false))]);
        // Layer E: [c1 {enab false}], [c4 {Ofst}], [c3 + 0 {}]: c4 keeps no visibility, c3 inherits
        // hidden, and the Last Document State sharing c3's entry records nothing.
        let mut e = Layer::raster("E", PixelFormat::RGBA8);
        e.surface_mut().unwrap().fill_rect(Rect::new(4, 4, 8, 8), &[1.0, 0.0, 0.0, 1.0]);
        let moved = obj("null")
            .with("compList", Value::List(vec![Value::Integer(4)]))
            .with("Ofst", Value::Descriptor(obj("null").with("Hrzn", Value::Integer(2)).with("Vrtc", Value::Integer(3))));
        attach(&mut e, vec![entry(&[1], Some(false)), Value::Descriptor(moved), entry(&[3, 0], None)]);
        let (a_id, c_id, e_id) = (a.id, c.id, e.id);
        d.layers.push(a);
        d.layers.push(c);
        d.layers.push(e);
        let res = write_comps_resource(&d).unwrap();
        let (comps, _, last) = comps_from_psd(Some(&res), &d);
        let visible = |id: u32, layer| comps.iter().find(|c| c.id == id).and_then(|c| c.state(layer)).and_then(|s| s.visible);
        assert_eq!([visible(1, a_id), visible(2, a_id), visible(3, a_id)], [Some(true), Some(false), Some(false)]);
        assert_eq!(visible(1, c_id), Some(true), "no enab before it: visible");
        // The Last Document State entry keeps exactly what it records.
        let last = last.unwrap();
        assert_eq!(last.state(c_id).and_then(|s| s.visible), Some(false));
        assert_eq!(last.state(a_id), None);
        let c4 = comps.iter().find(|c| c.id == 4).and_then(|c| c.state(e_id)).unwrap();
        assert_eq!((c4.visible, c4.position), (None, Some((6, 7))), "a comp without visibility takes none");
        assert_eq!(visible(3, e_id), Some(false), "inherited from c1, past c4");
        assert_eq!(last.state(e_id), None, "the shared entry gives the Last Document State nothing");
    }

    /// A layer at origin (4, 4) whose `shmd` carries a `cmls` item with one `layerSettings`
    /// entry for comp 1: visible, offset by `ofst`.
    fn doc_with_cmls_offset(ofst: (Value, Value)) -> (Document, photocraft_doc::LayerId, Vec<u8>) {
        let mut d = Document::with_background("t", Size::new(32, 32), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        let mut l = Layer::raster("A", PixelFormat::RGBA8);
        l.surface_mut().unwrap().fill_rect(Rect::new(4, 4, 8, 8), &[1.0, 0.0, 0.0, 1.0]);
        assert_eq!(layer_position(&l), Some((4, 4)));
        let setting = obj("null")
            .with("enab", Value::Boolean(true))
            .with("compList", Value::List(vec![Value::Integer(1)]))
            .with("Ofst", Value::Descriptor(obj("null").with("Hrzn", ofst.0).with("Vrtc", ofst.1)));
        let cmls = VersionedDescriptor::new(Descriptor::new("null").with("layerSettings", Value::List(vec![Value::Descriptor(setting)]))).to_bytes();
        l.psd_blocks = vec![(*b"shmd", std::sync::Arc::new(write_shmd(&[MetadataItem::new(*b"cmls", cmls)])))];
        let lid = l.id;
        d.layers.push(l);
        let comp = Descriptor::new("Comp").with("Nm  ", Value::Text(nul_name())).with("compID", Value::Integer(1)).with("capturedInfo", Value::Integer(3));
        let res = VersionedDescriptor::new(Descriptor::new("CompList").with("list", Value::List(vec![Value::Descriptor(comp)]))).to_bytes();
        (d, lid, res)
    }

    #[test]
    fn comp_state_in_a_later_metadata_block_is_read_updated_and_removed() {
        let (mut d, lid, res) = doc_with_cmls_offset((Value::Integer(6), Value::Integer(-3)));
        let cust = (*b"shmd", write_shmd(&[MetadataItem::new(*b"cust", vec![1, 2])]));
        let original = (*b"shmd", d.layer(lid).unwrap().psd_blocks[0].1.as_ref().clone());
        let mut raw = vec![cust.clone(), original.clone()];
        let read = |doc: &mut Document, blocks: &[([u8; 4], Vec<u8>)]| {
            doc.layer_mut(lid).unwrap().psd_blocks = blocks.iter().map(|(key, data)| (*key, std::sync::Arc::new(data.clone()))).collect();
            comps_from_psd(Some(&res), doc).0
        };
        let mut comps = read(&mut d, &raw);
        let state = comps[0].state(lid).unwrap();
        assert_eq!((state.visible, state.position), (Some(true), Some((10, 1))));

        // Replacing the state must leave no stale copy behind.
        raw.push(original);
        comps[0].states[0].visible = Some(false);
        set_cmls(&mut raw, write_cmls(&comps, None, d.layer(lid).unwrap(), 3));
        assert_eq!(read(&mut d, &raw), comps);
        assert_eq!(raw.len(), 2);
        assert_eq!(raw[0], cust);
        set_cmls(&mut raw, None);
        assert_eq!(raw, [cust]);
        assert!(read(&mut d, &raw)[0].state(lid).is_none());
    }

    #[test]
    fn foreign_comp_keys_and_unreadable_metadata_are_preserved() {
        let (mut d, lid, res) = doc_with_cmls_offset((Value::Integer(0), Value::Integer(0)));
        let layer = d.layer_mut(lid).unwrap();
        let mut foreign = parse_shmd(&layer.psd_blocks[0].1).unwrap().remove(0);
        foreign.signature = *b"CSTM";
        let other = write_shmd(std::slice::from_ref(&foreign));
        layer.psd_blocks[0].1 = std::sync::Arc::new(other.clone());
        assert!(comps_from_psd(Some(&res), &d).0[0].state(lid).is_none());

        let broken = (*b"shmd", vec![1, 2]);
        let mut raw = vec![broken.clone()];
        set_cmls(&mut raw, Some(foreign.data));
        assert_eq!(raw[0], broken);
        assert_eq!(raw.len(), 2);
        raw.insert(0, (*b"shmd", other.clone()));
        set_cmls(&mut raw, None);
        assert_eq!(raw, [(*b"shmd", other), broken]);
    }

    #[test]
    fn unrepresentable_comp_offsets_are_dropped_not_wrapped() {
        // #1017: the layer origin plus a file-supplied offset left i32 range and panicked on
        // import (wrapped in release builds). The position is dropped with a warning; the
        // visibility of the same entry is kept.
        for (h, v) in [(i32::MAX, 0), (0, i32::MAX)] {
            let (d, lid, res) = doc_with_cmls_offset((Value::Integer(h), Value::Integer(v)));
            let (comps, _, _, warnings) = decode_comps(Some(&res), &d);
            let st = comps[0].state(lid).unwrap();
            assert_eq!((st.visible, st.position), (Some(true), None), "({h}, {v})");
            assert_eq!(warnings.len(), 1, "{warnings:?}");
            assert!(warnings[0].contains("layer comp position"), "{warnings:?}");
            assert_eq!(comps_from_psd(Some(&res), &d).0, comps);
        }
        // Offsets wider than i32 (64-bit integers) are dropped too, not truncated.
        let (d, lid, res) = doc_with_cmls_offset((Value::LargeInteger(i64::from(u32::MAX) + 2), Value::Integer(0)));
        let (comps, _, _, warnings) = decode_comps(Some(&res), &d);
        assert_eq!(comps[0].state(lid).unwrap().position, None);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        // Control: an ordinary offset still decodes to layer origin + offset, without warnings.
        let (d, lid, res) = doc_with_cmls_offset((Value::Integer(6), Value::Integer(-3)));
        let (comps, _, _, warnings) = decode_comps(Some(&res), &d);
        assert_eq!(comps[0].state(lid).unwrap().position, Some((10, 1)));
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn unrepresentable_comp_positions_are_written_without_offset() {
        // #1017: a stored position minus the layer origin left i32 range and panicked on export.
        // The offset is omitted (the comp then records no position for that layer).
        let mut l = Layer::raster("A", PixelFormat::RGBA8);
        l.surface_mut().unwrap().fill_rect(Rect::new(4, 4, 8, 8), &[1.0, 0.0, 0.0, 1.0]);
        let comp = |position| LayerComp {
            id: 1,
            name: "One".into(),
            comment: String::new(),
            apply_visibility: true,
            apply_position: true,
            apply_appearance: false,
            states: vec![CompLayerState { layer: l.id, visible: Some(false), position, appearance: None }],
        };
        for p in [(i32::MIN, 0), (0, i32::MIN)] {
            let cm = write_cmls(&[comp(Some(p))], None, &l, 1, true).unwrap();
            let s = parse_cmls(&cm).unwrap();
            assert_eq!(s[0], Setting { comps: vec![1], visible: Some(false), offset: None }, "{p:?}");
        }
        // Control: an ordinary position is written as its offset from the layer origin.
        let cm = write_cmls(&[comp(Some((10, 1)))], None, &l, 1, true).unwrap();
        assert_eq!(parse_cmls(&cm).unwrap()[0].offset, Some((6, -3)));
    }
}
