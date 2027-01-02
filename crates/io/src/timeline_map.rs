//! Document timeline ⇄ PSD image resource 1075.
//!
//! Resource 1075 is a versioned descriptor: `frameRate` (a double), and the times `frameStep`,
//! `time` (the playhead), `duration`, `workInTime` and `workOutTime`, each an object of
//! `numerator` / `denominator` seconds (600 ticks per second in the files observed). It also
//! carries `Vrsn`, `LCnt`, `globalTrackList` and `hasMotion`. Files without a video timeline carry
//! the resource too, with `hasMotion` false and the default settings, so the resource makes a
//! timeline only when `hasMotion` is set or a layer carries timeline data (`shmd` › `tmln`).
//!
//! Layer time ranges (`tmln` › `timeScope`), keyframed layer tracks (`tmln` › `trackList`) and
//! video footage references (`PxSc`) have no place in the document yet: they stay in the layer's
//! preserved blocks and each one is reported as an import warning.
//!
//! Export writes the preserved resource byte for byte while it still reads as the document's
//! timeline, and otherwise updates it (keeping its other fields) or writes a fresh one. When the
//! timeline the file opened with was deleted, the resource is kept with `hasMotion` cleared and
//! the layers lose their `tmln` items, so the file does not reopen with it. Data that made no
//! timeline on import (layer data without settings, unusable settings) is written back unchanged.

use craft_psd::animation::parse_descriptor;
use craft_psd::descriptor::{Descriptor, Id, UnicodeString, Value, VersionedDescriptor};
use craft_psd::metadata::{MetadataItem, parse_shmd, write_shmd};
use photocraft_doc::{Document, Layer, Timeline};

use crate::blocks::num;

/// Image resource id of the document timeline.
pub const TIMELINE: u16 = 1075;
/// Layer `shmd` item that holds a layer's timeline data.
const LAYER_TIMELINE: [u8; 4] = *b"tmln";
/// Time base the reference application writes: ticks per second.
const TICKS: i64 = 600;
/// Longest timeline imported, in frames (a longer one is not imported); the engine's `timeline.*`
/// commands have the same cap.
const MAX_DURATION: usize = 1_000_000;
/// Highest frame rate imported: the engine's `timeline.create` and `timeline.setProps` cap
/// (`MAX_TIMELINE_FPS`, the Timeline Frame Rate dialog's `1..=5000`), so every rate the app stores reads back.
const MAX_FPS: f64 = 5000.0;

fn raw(doc: &Document) -> Option<&[u8]> {
    doc.metadata.psd_resources.iter().rfind(|(id, _, _)| *id == TIMELINE).map(|(_, _, d)| d.as_slice())
}

fn int(v: &Value) -> Option<i64> {
    match v {
        Value::Integer(i) => Some(i64::from(*i)),
        Value::LargeInteger(i) => Some(*i),
        _ => None,
    }
}

/// A `numerator` / `denominator` time in seconds; None unless it is a non-negative finite time.
fn seconds(d: &Descriptor, key: &str) -> Option<f64> {
    let (Value::Descriptor(t) | Value::GlobalObject(t)) = d.get(key)? else { return None };
    let n = int(t.get("numerator")?)?;
    let den = int(t.get("denominator")?)?;
    (den > 0 && n >= 0).then(|| n as f64 / den as f64)
}

/// Seconds to a whole frame count at `fps`, capped at [`MAX_DURATION`].
fn frames(secs: f64, fps: f32) -> usize {
    let f = (secs * f64::from(fps)).round();
    if f.is_finite() && f > 0.0 { if f >= MAX_DURATION as f64 { MAX_DURATION } else { f as usize } } else { 0 }
}

fn has_motion(d: &Descriptor) -> bool {
    matches!(d.get("hasMotion"), Some(Value::Boolean(true)))
}

/// The timeline the resource's settings describe, ignoring `hasMotion`; Err names what is wrong.
fn settings(d: &Descriptor) -> Result<Timeline, String> {
    settings_noted(d).map(|(t, _)| t)
}

/// [`settings`], and a note for each playhead or work-area time that was missing, negative or out
/// of range and so was defaulted or moved.
fn settings_noted(d: &Descriptor) -> Result<(Timeline, Vec<String>), String> {
    let fps = num(d.get("frameRate")).ok_or("it has no frame rate")?;
    if !(fps.is_finite() && fps > 0.0 && fps <= MAX_FPS) {
        return Err(format!("its frame rate {fps} is not above 0 and at most {MAX_FPS}"));
    }
    let fps = fps as f32;
    let duration = seconds(d, "duration").map(|s| (s * f64::from(fps)).round()).filter(|f| f.is_finite() && *f > 0.0).ok_or("it has no usable duration")?;
    // A longer timeline is not capped: a capped one would be saved back shorter after any edit.
    if duration > MAX_DURATION as f64 {
        return Err(format!("its duration of {duration} frames is above the {MAX_DURATION} frames supported"));
    }
    let duration = duration as usize;
    let mut notes = Vec::new();
    let mut at = |key: &str, what: &str, default: usize| match seconds(d, key) {
        Some(s) => frames(s, fps),
        None => {
            notes.push(format!("the {what} ({key}) is missing, negative or not a time; it is set to frame {default}"));
            default
        }
    };
    let mut t = Timeline::new(duration, fps);
    t.current = at("time", "playhead", 0);
    t.work_start = at("workInTime", "work area start", 0);
    t.work_end = at("workOutTime", "work area end", duration);
    let read = (t.current, t.work_start, t.work_end);
    t.clamp();
    if read != (t.current, t.work_start, t.work_end) {
        notes.push(format!(
            "the playhead {} and work area {}..{} are outside the {duration} frames or empty; they are moved to {} and {}..{}",
            read.0, read.1, read.2, t.current, t.work_start, t.work_end
        ));
    }
    Ok((t, notes))
}

/// Every `tmln` item of a layer's preserved `shmd` blocks, in order (a layer may carry more than
/// one block, and a block more than one item).
fn layer_timelines(l: &Layer) -> impl Iterator<Item = Vec<u8>> + '_ {
    l.psd_blocks.iter().filter(|(k, _)| k == b"shmd").filter_map(|(_, shmd)| parse_shmd(shmd).ok()).flatten().filter(is_layer_timeline).map(|it| it.data)
}

/// A layer timeline item: key `tmln` with the `8BIM` signature. An item of another signature that
/// happens to use the key is someone else's data and stays as it is.
fn is_layer_timeline(it: &MetadataItem) -> bool {
    it.key == LAYER_TIMELINE && it.signature == *b"8BIM"
}

/// Whether a layer has a `shmd` block that does not parse (so [`layer_timelines`] skips it) and
/// whose bytes mention a `tmln` item: timeline data that cannot be read.
fn unparsable_timeline_block(l: &Layer) -> bool {
    l.psd_blocks.iter().filter(|(k, _)| k == b"shmd").any(|(_, shmd)| parse_shmd(shmd).is_err() && shmd.windows(4).any(|w| w == LAYER_TIMELINE))
}

fn any_layer_timeline(doc: &Document) -> bool {
    doc.walk().into_iter().any(|(_, _, l)| layer_timelines(l).next().is_some())
}

/// The name of a `trackList` entry, from its `trackID`.
fn track_name(t: &Descriptor) -> String {
    match t.get("trackID") {
        Some(Value::Enumerated { value, .. }) => String::from_utf8_lossy(value.as_bytes()).into_owned(),
        Some(Value::Text(s)) => s.to_string_lossy(),
        Some(v) => int(v).map_or_else(|| "unnamed track".to_owned(), |i| format!("track {i}")),
        None => "unnamed track".to_owned(),
    }
}

/// Import warnings for the layer timeline data the document cannot hold yet.
fn layer_warnings(doc: &Document) -> Vec<String> {
    let mut warnings = Vec::new();
    let mut time_ranges = 0usize;
    for (_, _, l) in doc.walk() {
        if l.psd_blocks.iter().any(|(k, _)| k == b"PxSc") {
            warnings.push(format!("layer \"{}\": its video footage was not imported; the layer shows the frame saved in the file", l.name));
        }
        // A `shmd` block that does not parse is skipped by `layer_timelines`; it may hold a `tmln` item.
        let (mut unreadable, mut time_range) = (unparsable_timeline_block(l), false);
        let mut keyed: Vec<String> = Vec::new();
        for data in layer_timelines(l) {
            let Ok(vd) = parse_descriptor(&data) else {
                unreadable = true;
                continue;
            };
            time_range |= vd.descriptor.get("timeScope").is_some();
            let tracks = match vd.descriptor.get("trackList") {
                None => continue,
                Some(Value::List(tracks)) => tracks,
                Some(_) => {
                    unreadable = true;
                    continue;
                }
            };
            for t in tracks {
                let (Value::Descriptor(t) | Value::GlobalObject(t)) = t else { continue };
                let has_keys = match t.get("keyList") {
                    None => false,
                    Some(Value::List(keys)) => !keys.is_empty(),
                    Some(_) => {
                        unreadable = true;
                        false
                    }
                };
                let name = track_name(t);
                if has_keys && !keyed.contains(&name) {
                    keyed.push(name);
                }
            }
        }
        if unreadable {
            warnings.push(format!("layer \"{}\": its timeline data could not be read and was not imported", l.name));
        }
        if time_range {
            time_ranges += 1;
        }
        if !keyed.is_empty() {
            warnings.push(format!("layer \"{}\": its keyframed timeline tracks were not imported: {}", l.name, keyed.join(", ")));
        }
    }
    if time_ranges > 0 {
        warnings.push(format!("timeline: the time ranges of {time_ranges} layer(s) were not imported; every layer spans the whole timeline"));
    }
    warnings
}

/// Sets `doc.timeline` from its preserved resource 1075 and the layers' timeline data (called
/// after the layers are imported). Returns import warnings.
pub(crate) fn import(doc: &mut Document) -> Vec<String> {
    let layered = any_layer_timeline(doc);
    let mut warnings = Vec::new();
    match raw(doc).map(parse_descriptor) {
        None if layered => warnings.push("timeline: layers carry timeline data, but the file has no timeline settings; no timeline was created".to_owned()),
        None => {}
        Some(Err(e)) => warnings.push(format!("timeline: the timeline settings could not be read and were not imported: {e}")),
        Some(Ok(vd)) if has_motion(&vd.descriptor) || layered => match settings_noted(&vd.descriptor) {
            Ok((t, notes)) => {
                doc.timeline = Some(t);
                warnings.extend(notes.into_iter().map(|n| format!("timeline: {n}")));
            }
            Err(why) => warnings.push(format!("timeline: the timeline settings were not imported: {why}")),
        },
        Some(Ok(_)) => {}
    }
    // Also without a timeline: a layer's video footage is not imported either way.
    warnings.extend(layer_warnings(doc));
    warnings
}

/// Frame `index` at `fps` as `numerator` / `denominator` seconds that read back as `index` at the
/// frame rate written beside it: in 600ths of a second when a frame is a whole number of them,
/// else exactly in thousandths of the frame rate (29.97 fps) when that reads back, else in the
/// coarsest of 600ths, 6000ths, ... whose rounded numerator does. Rounding the denominator
/// instead loses frames: 10000 frames at 1.2345 fps in 1235ths of 1000 s read back as 9996.
fn time_ratio(index: usize, fps: f32) -> (i64, i64) {
    let rate = f64::from(fps);
    let count = i64::try_from(index).unwrap_or(i64::MAX);
    // Uncapped: `frames` clamps to MAX_DURATION, but `settings` rejects a duration above it.
    let reads_back = |(n, d): (i64, i64)| d > 0 && n >= 0 && (n as f64 / d as f64 * rate).round() == index as f64;
    let ticks = TICKS as f64 / rate;
    let whole_ticks = (ticks >= 1.0 && (ticks - ticks.round()).abs() < 1e-6).then(|| (count.saturating_mul(ticks.round() as i64), TICKS));
    let thousandths = (count.saturating_mul(1000), (rate * 1000.0).round() as i64);
    let rounded = [1, 10, 100, 1000].map(|k| {
        let d = TICKS * k;
        ((index as f64 * d as f64 / rate).round() as i64, d)
    });
    whole_ticks.into_iter().chain([thousandths]).chain(rounded).find(|&r| reads_back(r)).unwrap_or(rounded[3])
}

/// A time of frame `index` at `fps`, as the `numerator` / `denominator` object the resource holds.
fn time_value(index: usize, fps: f32) -> Value {
    let (n, d) = time_ratio(index, fps);
    let put = |v: i64| i32::try_from(v).map_or(Value::LargeInteger(v), Value::Integer);
    Value::Descriptor(Descriptor { name: UnicodeString(vec![0]), ..Descriptor::new("null") }.with("numerator", put(n)).with("denominator", put(d)))
}

/// Replaces `key`'s value, or appends it.
fn set(d: &mut Descriptor, key: &str, value: Value) {
    match d.items.iter_mut().find(|(k, _)| k.is(key)) {
        Some(item) => item.1 = value,
        None => d.items.push((Id::new(key), value)),
    }
}

fn fresh() -> Descriptor {
    Descriptor { name: UnicodeString(vec![0]), ..Descriptor::new("null") }
        .with("Vrsn", Value::Integer(1))
        .with("frameStep", time_value(1, 30.0))
        .with("frameRate", Value::Double(30.0))
        .with("time", time_value(0, 30.0))
        .with("duration", time_value(1, 30.0))
        .with("workInTime", time_value(0, 30.0))
        .with("workOutTime", time_value(1, 30.0))
        .with("LCnt", Value::Integer(1))
        .with("globalTrackList", Value::List(Vec::new()))
        .with("hasMotion", Value::Boolean(false))
}

fn to_bytes(d: Descriptor) -> Vec<u8> {
    let mut v = VersionedDescriptor::new(d).to_bytes();
    if v.len() % 2 == 1 {
        v.push(0);
    }
    v
}

/// The timeline the preserved resource and the layers' timeline data open as: what [`import`]
/// sets, without its warnings.
fn file_timeline(doc: &Document) -> Option<Timeline> {
    let d = parse_descriptor(raw(doc)?).ok()?.descriptor;
    if has_motion(&d) || any_layer_timeline(doc) { settings(&d).ok() } else { None }
}

/// Whether the file opened with a timeline that was deleted since. Only then do the layers lose
/// their `tmln` items on export, and the resource is kept with `hasMotion` cleared; data that made
/// no timeline on import (no or unusable settings) is kept as it is. (An existing timeline that
/// differs from the file's rewrites the resource too, see [`export_resource`].)
pub(crate) fn deleted(doc: &Document) -> bool {
    doc.timeline.is_none() && file_timeline(doc).is_some()
}

/// The resource to write: `None` keeps the preserved one, `Some(Some)` is new resource data. It
/// is never `Some(None)`: a deleted timeline is written as the resource with `hasMotion` cleared.
pub(crate) fn export_resource(doc: &Document) -> Option<Option<Vec<u8>>> {
    let Some(t) = &doc.timeline else {
        // Deleted: the preserved resource with `hasMotion` cleared. It is clear already when only
        // the layers' data made the timeline; they lose that data in `strip_layer_timeline`.
        if !deleted(doc) {
            return None;
        }
        let mut d = parse_descriptor(raw(doc)?).ok()?.descriptor;
        if !has_motion(&d) {
            return None;
        }
        set(&mut d, "hasMotion", Value::Boolean(false));
        return Some(Some(to_bytes(d)));
    };
    if file_timeline(doc).as_ref() == Some(t) {
        return None;
    }
    let mut d = raw(doc).and_then(|r| parse_descriptor(r).ok()).map_or_else(fresh, |vd| vd.descriptor);
    set(&mut d, "frameStep", time_value(1, t.fps));
    set(&mut d, "frameRate", Value::Double(f64::from(t.fps)));
    set(&mut d, "time", time_value(t.current, t.fps));
    set(&mut d, "duration", time_value(t.duration, t.fps));
    set(&mut d, "workInTime", time_value(t.work_start, t.fps));
    set(&mut d, "workOutTime", time_value(t.work_end, t.fps));
    set(&mut d, "hasMotion", Value::Boolean(true));
    Some(Some(to_bytes(d)))
}

/// Removes the `tmln` item from every raw `shmd` block of a layer (a block too, once it is empty):
/// layer timeline data without a document timeline would bring the timeline back on reopening.
pub(crate) fn strip_layer_timeline(raw: &mut Vec<([u8; 4], Vec<u8>)>) {
    raw.retain_mut(|(key, data)| {
        if key != b"shmd" {
            return true;
        }
        let Ok(mut items) = parse_shmd(data) else { return true };
        let before = items.len();
        items.retain(|it| !is_layer_timeline(it));
        if items.len() == before {
            return true;
        }
        if items.is_empty() {
            return false;
        }
        *data = write_shmd(&items);
        true
    });
}
