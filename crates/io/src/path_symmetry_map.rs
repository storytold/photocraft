//! Painting symmetry paths ⇄ the PSD `pths` global block.
//!
//! The reference application stores, next to the saved path resources (2000+), a `pths` block: a
//! versioned `pathsDataClass` descriptor whose `pathList` has one `pathInfoClass` object per saved
//! path, in resource order, with the path's Unicode name (`pathUnicodeName`) and, for a symmetry
//! path, a `pathSymmetryClass` object: `pathSymmetryMode` (`pathSymmetryModeBasicPath`,
//! `pathSymmetryModeRadial`, `pathSymmetryModeMandala`) and, for Radial and Mandala,
//! `pathSymmetryCount`. `pathSymmetrySelectedPath` is the zero-based list index of the active
//! symmetry path; with Symmetry Off the key is absent. Measured on files the reference
//! application saved (Vertical, Radial 5, Mandala 3, Make Symmetry Path, Symmetry Off).
//!
//! The import keeps the block in `psd_global_blocks`; the export writes it afresh from the
//! document's paths over that kept copy, so keys this reader doesn't model stay as they were.

use craft_psd::descriptor::{Descriptor, Id, UnicodeString, Value, VersionedDescriptor};
use std::sync::Arc;

use photocraft_doc::{Document, NamedPath, Path, PathSymmetry, PsdGlobalBlock};

/// The global block's key.
const PTHS: [u8; 4] = *b"pths";

const LIST: &str = "pathList";
const NAME: &str = "pathUnicodeName";
const SYMMETRY: &str = "pathSymmetryClass";
const MODE: &str = "pathSymmetryMode";
const MODE_ENUM: &str = "pathSymmetryModeEnum";
const COUNT: &str = "pathSymmetryCount";
const SELECTED: &str = "pathSymmetrySelectedPath";
const BASIC: &str = "pathSymmetryModeBasicPath";
const RADIAL: &str = "pathSymmetryModeRadial";
const MANDALA: &str = "pathSymmetryModeMandala";

fn parse(data: &[u8]) -> Option<Descriptor> {
    VersionedDescriptor::from_bytes(data).ok().map(|v| v.descriptor)
}

fn kept(blocks: &[PsdGlobalBlock]) -> Option<Descriptor> {
    blocks.iter().find(|(_, key, _)| *key == PTHS).and_then(|(_, _, data)| parse(data))
}

fn list(d: &Descriptor) -> &[Value] {
    match d.get(LIST) {
        Some(Value::List(items)) => items,
        _ => &[],
    }
}

fn object(v: &Value) -> Option<&Descriptor> {
    match v {
        Value::Descriptor(d) | Value::GlobalObject(d) => Some(d),
        _ => None,
    }
}

fn entry_name(entry: &Descriptor) -> Option<String> {
    match entry.get(NAME) {
        Some(Value::Text(t)) => Some(t.to_string_lossy()),
        _ => None,
    }
}

/// The straight symmetry a basic symmetry path draws, by its shape: one straight line is a
/// Vertical, Horizontal or (any other angle) Diagonal axis, two perpendicular lines through their
/// common middle a Dual Axis. Any other path mirrors across itself (`None`).
fn straight_preset(path: &Path) -> Option<&'static str> {
    let lines: Option<Vec<[f64; 4]>> = path
        .subpaths
        .iter()
        .map(|s| match s.knots.as_slice() {
            [a, b] if !s.closed && a.out_ctrl == a.anchor && b.in_ctrl == b.anchor && a.anchor != b.anchor => {
                Some([a.anchor.x, a.anchor.y, b.anchor.x, b.anchor.y])
            }
            _ => None,
        })
        .collect();
    let close = |a: f64, b: f64, scale: f64| (a - b).abs() <= 1e-6 * scale.max(1.0);
    match lines?.as_slice() {
        [[x0, y0, x1, y1]] => {
            let scale = (x1 - x0).abs().max((y1 - y0).abs());
            Some(if close(*x0, *x1, scale) {
                "vertical"
            } else if close(*y0, *y1, scale) {
                "horizontal"
            } else {
                "diagonal"
            })
        }
        [[ax0, ay0, ax1, ay1], [bx0, by0, bx1, by1]] => {
            let (adx, ady, bdx, bdy) = (ax1 - ax0, ay1 - ay0, bx1 - bx0, by1 - by0);
            let scale = adx.hypot(ady) * bdx.hypot(bdy);
            let perpendicular = (adx * bdx + ady * bdy).abs() <= 1e-6 * scale.max(1.0);
            let span = adx.hypot(ady).max(bdx.hypot(bdy));
            let same_middle = close((ax0 + ax1) / 2.0, (bx0 + bx1) / 2.0, span) && close((ay0 + ay1) / 2.0, (by0 + by1) / 2.0, span);
            (perpendicular && same_middle).then_some("dual")
        }
        _ => None,
    }
}

/// The document's symmetry for a `pathSymmetryClass` object on `path`.
fn symmetry_of(sym: &Descriptor, path: &Path, active: bool) -> PathSymmetry {
    let mode = match sym.get(MODE) {
        Some(Value::Enumerated { value, .. }) => Some(value.as_bytes().to_vec()),
        _ => None,
    };
    let preset = match mode.as_deref() {
        Some(m) if m == RADIAL.as_bytes() => Some("radial"),
        Some(m) if m == MANDALA.as_bytes() => Some("mandala"),
        _ => straight_preset(path),
    };
    let stored_count = match (preset, sym.get(COUNT)) {
        (Some("radial" | "mandala"), Some(Value::Integer(n))) => Some(*n),
        _ => None,
    };
    PathSymmetry { preset: preset.map(str::to_owned), stored_count, active }
}

/// The saved paths' full names as the opened file's block lists them.
pub(crate) fn opened_names(blocks: &[PsdGlobalBlock]) -> Vec<String> {
    kept(blocks).map(|d| list(&d).iter().filter_map(object).filter_map(entry_name).collect()).unwrap_or_default()
}

/// Applies the opened file's `pths` block to the saved paths: their Unicode names and which of
/// them are symmetry paths, and the active one. `ordinals[i]` is the position among the file's
/// saved path resources of `paths[i]` (a resource that did not decode has no path).
pub(crate) fn apply(blocks: &[PsdGlobalBlock], ordinals: &[usize], paths: &mut [NamedPath]) {
    let Some(d) = kept(blocks) else { return };
    let entries = list(&d);
    let selected = match d.get(SELECTED) {
        Some(Value::Integer(i)) => usize::try_from(*i).ok(),
        _ => None,
    };
    for (path, &ordinal) in paths.iter_mut().zip(ordinals) {
        let Some(entry) = entries.get(ordinal).and_then(object) else { continue };
        if let Some(name) = entry_name(entry).filter(|n| !n.is_empty()) {
            path.name = name;
        }
        if let Some(sym) = entry.get(SYMMETRY).and_then(object) {
            path.symmetry = Some(symmetry_of(sym, &path.path, selected == Some(ordinal)));
        }
    }
}

fn set(d: &mut Descriptor, key: &str, value: Value) {
    match d.items.iter_mut().find(|(k, _)| k.is(key)) {
        Some((_, v)) => *v = value,
        None => d.items.push((Id::new(key), value)),
    }
}

fn remove(d: &mut Descriptor, key: &str) {
    d.items.retain(|(k, _)| !k.is(key));
}

/// A descriptor of `class` with the one-NUL display name the reference application writes.
fn fresh(class: &str) -> Descriptor {
    Descriptor { name: UnicodeString(vec![0]), ..Descriptor::new(class) }
}

/// `path`'s entry, over `base` (the opened file's entry for it) so its other keys stay.
fn entry(named: &NamedPath, base: Option<&Descriptor>) -> Descriptor {
    let mut e = base.cloned().unwrap_or_else(|| fresh("pathInfoClass"));
    set(&mut e, NAME, Value::Text(UnicodeString::new_nul(&named.name)));
    match &named.symmetry {
        None => remove(&mut e, SYMMETRY),
        Some(sym) => {
            let mut s = e.get(SYMMETRY).and_then(object).cloned().unwrap_or_else(|| fresh(SYMMETRY));
            let count = sym.stored_count.or_else(|| i32::try_from(named.path.subpaths.len()).ok());
            let (mode, count) = match sym.preset.as_deref() {
                Some("radial") => (RADIAL, count),
                Some("mandala") => (MANDALA, count),
                _ => (BASIC, None),
            };
            set(&mut s, MODE, Value::Enumerated { type_id: Id::new(MODE_ENUM), value: Id::new(mode) });
            match count {
                Some(n) => set(&mut s, COUNT, Value::Integer(n)),
                None => remove(&mut s, COUNT),
            }
            set(&mut e, SYMMETRY, Value::Descriptor(s));
        }
    }
    e
}

#[test]
fn deleting_the_last_path_clears_its_name_and_active_symmetry() {
    use photocraft_doc::{ColorMode, SampleType, Size};
    let mut doc = Document::new("paths.psd", Size::new(32, 32), ColorMode::Rgb, SampleType::U8);
    doc.paths.push(NamedPath {
        name: "Črta".into(),
        symmetry: Some(PathSymmetry { preset: Some("radial".into()), stored_count: Some(5), active: true }),
        ..Default::default()
    });
    let mut d = kept(&with_block(&doc, vec![], true)).unwrap();
    assert_eq!(d.get(SELECTED), Some(&Value::Integer(0)));
    assert_eq!(list(&d).len(), 1);
    set(&mut d, "otherKey", Value::Integer(42));
    let block = |d| (*b"8BIM", PTHS, Arc::new(VersionedDescriptor::new(d).to_bytes()));
    let original = block(d);
    doc.metadata.psd_global_blocks.push(original.clone());
    doc.paths.clear();
    let saved = with_block(&doc, doc.metadata.psd_global_blocks.clone(), false);
    let cleared = kept(&saved).unwrap();
    assert_eq!(cleared.get(LIST), Some(&Value::List(vec![])));
    assert_eq!(cleared.get(SELECTED), None);
    assert_eq!(cleared.get("otherKey"), Some(&Value::Integer(42)));

    // A saved path that did not decode still has its resource and needs its name.
    doc.metadata.psd_resources.push((*crate::vector_map::SAVED_PATHS.start(), String::new(), Arc::new(vec![1])));
    assert_eq!(with_block(&doc, doc.metadata.psd_global_blocks.clone(), true), [original]);
    doc.metadata.psd_resources.clear();
    for other in [block(fresh("pathsDataClass").with(LIST, Value::Integer(1))), (*b"8BIM", PTHS, Arc::new(vec![0, 1]))] {
        doc.metadata.psd_global_blocks = vec![other.clone()];
        assert_eq!(with_block(&doc, doc.metadata.psd_global_blocks.clone(), true), [other]);
    }
}

/// The `pths` block for the saved paths the file gets (`paths`, in resource order), over the
/// opened file's block (`blocks`). `None` leaves the blocks as they are. Plain paths need their
/// Unicode names too, but never replace a block we could not read just to add names.
fn export(blocks: &[PsdGlobalBlock], paths: &[NamedPath], add_plain: bool) -> Option<Vec<u8>> {
    if paths.is_empty() {
        return None;
    }
    let base = kept(blocks);
    let add_names = add_plain && !blocks.iter().any(|(_, key, _)| *key == PTHS);
    if !add_names && base.is_none() && paths.iter().all(|p| p.symmetry.is_none()) {
        return None;
    }
    let mut d = base.clone().unwrap_or_else(|| fresh("pathsDataClass"));
    // Each path takes the opened entry of the same name, first come first served: a renamed path
    // starts afresh, the others keep what the file held for them.
    let mut unused: Vec<Option<&Descriptor>> = base.as_ref().map(|b| list(b).iter().map(object).collect()).unwrap_or_default();
    let entries: Vec<Value> = paths
        .iter()
        .map(|named| {
            let matched = unused.iter_mut().find(|e| e.and_then(entry_name).as_deref() == Some(named.name.as_str())).and_then(Option::take);
            Value::Descriptor(entry(named, matched))
        })
        .collect();
    set(&mut d, LIST, Value::List(entries));
    match paths.iter().position(|p| p.symmetry.as_ref().is_some_and(|s| s.active)).and_then(|i| i32::try_from(i).ok()) {
        Some(i) => set(&mut d, SELECTED, Value::Integer(i)),
        None => remove(&mut d, SELECTED),
    }
    Some(VersionedDescriptor::new(d).to_bytes())
}

/// The global blocks to write, `blocks` (the ones kept from the opened file and the generated
/// ones) with the `pths` block written afresh for `doc`'s saved paths: in the opened block's
/// place, else at the end. Clear stale entries when the last saved path is gone.
pub(crate) fn with_block(doc: &Document, mut blocks: Vec<PsdGlobalBlock>, add_plain: bool) -> Vec<PsdGlobalBlock> {
    if doc.paths.is_empty() {
        // A saved path that failed to decode is still written as a raw resource. Its entry
        // cannot be distinguished from a deleted path's, so keep the whole block then.
        if doc.metadata.psd_resources.iter().any(|(id, _, _)| crate::vector_map::SAVED_PATHS.contains(id)) {
            return blocks;
        }
        for (_, key, data) in &mut blocks {
            if *key != PTHS {
                continue;
            }
            let Some(mut d) = parse(data) else { continue };
            let entries = list(&d);
            let known = entries.iter().all(|v| object(v).is_some_and(|e| e.class_id.is("pathInfoClass")));
            if !d.class_id.is("pathsDataClass") || entries.is_empty() || !known {
                continue;
            }
            set(&mut d, LIST, Value::List(Vec::new()));
            remove(&mut d, SELECTED);
            *data = Arc::new(VersionedDescriptor::new(d).to_bytes());
        }
        return blocks;
    }
    let saved_paths = doc.paths.len().min(crate::vector_map::SAVED_PATHS.count());
    let Some(data) = export(&doc.metadata.psd_global_blocks, doc.paths.get(..saved_paths).unwrap_or_default(), add_plain) else { return blocks };
    let mut fresh = Some(data);
    let mut out = Vec::with_capacity(blocks.len() + 1);
    for (sig, key, data) in blocks {
        if key != PTHS {
            out.push((sig, key, data));
        } else if let Some(data) = fresh.take() {
            out.push((sig, key, Arc::new(data)));
        }
    }
    if let Some(data) = fresh {
        out.push((*b"8BIM", PTHS, Arc::new(data)));
    }
    out
}

#[cfg(test)]
#[path = "psd_paths_block_plain_paths_tests.rs"]
mod psd_paths_block_plain_paths_tests;

#[cfg(test)]
#[path = "psd_symmetry_stored_count_tests.rs"]
mod psd_symmetry_stored_count_tests;
