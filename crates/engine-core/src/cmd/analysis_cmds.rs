//! Image › Analysis: measurement scale, data points, Record Measurements and the Measurement
//! Log, the Ruler tool (with protractor and Straighten Layer), the Count tool and Place Scale
//! Marker.
//!
//! The scale, count groups and ruler line are document data ([`photocraft_doc::Measurement`],
//! saved in `.pcraft`; the scale also as PSD resource 1074). The Measurement Log and the data
//! point choices are session-wide, as in Photoshop.
//!
//! Selection measurements follow Photoshop's definitions: the selection (coverage ≥ 50 %) is
//! split into 8-connected features, each recorded with a summary row first. Area is the pixel
//! count, perimeter the length of the feature's outer marching-squares contour through the
//! pixel-centre grid, without the edges of enclosed holes (exact along straight edges and around
//! corners that turn the same way as their neighbours, as a rectangle's do; √2 per one-pixel
//! diagonal step), circularity 4π·area/perimeter², gray values the composite converted to Gray with the document profile, in the document's value
//! range (0–255 at 8 bits, 0–32768 at 16 bits, 0–1 at 32 bits), integrated density area × mean.
//! The histogram has one 256-level vector per colour channel of an RGB, CMYK or Lab document, in
//! the levels its merged PSD image stores (#16501); other modes keep the gray value's one vector.
//! Lengths and areas are scaled by the measurement scale.
//!
//! Straighten Layer is offered where the reference application offers it: the ruler line is needed,
//! and the target must be a single layer that is not the Background, not a group and not locked in
//! place ([`straighten_disabled`], #12033). A hidden target layer keeps the button and is refused
//! with [`STRAIGHTEN_HIDDEN_ERROR`] before anything changes.

use std::sync::Arc;

use craft_cms::{Transform, TransformOptions};
use photocraft_color::{Color, ColorMode, PixelFormat, SampleType};
use photocraft_doc::{CountGroup, Document, Layer, LayerId, MeasurementScale, Ruler};
use photocraft_geom::Rect;
use rayon::prelude::*;
use serde_json::{Map, Value, json};

use crate::color_cmds::{ColorExt, ColorState, cms_err};
use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

// ------------------------------------------------------------------ state

/// Data point columns: (key, Photoshop column header).
pub const COLUMNS: &[(&str, &str)] = &[
    ("label", "Label"),
    ("dateTime", "Date and Time"),
    ("document", "Document"),
    ("source", "Source"),
    ("scale", "Scale"),
    ("scaleUnits", "Scale Units"),
    ("scaleFactor", "Scale Factor"),
    ("count", "Count"),
    ("area", "Area"),
    ("perimeter", "Perimeter"),
    ("circularity", "Circularity"),
    ("height", "Height"),
    ("width", "Width"),
    ("grayMin", "Gray Value (Minimum)"),
    ("grayMax", "Gray Value (Maximum)"),
    ("grayMean", "Gray Value (Mean)"),
    ("grayMedian", "Gray Value (Median)"),
    ("integratedDensity", "Integrated Density"),
    ("histogram", "Histogram"),
    ("length", "Length"),
    ("angle", "Angle"),
];

pub use crate::state::{AnalysisState, DATA_POINT_GROUPS, DataPoints, LogRow, available};

// ------------------------------------------------------------------ helpers

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

fn always(_: &Session) -> std::result::Result<(), String> {
    Ok(())
}

/// The enabled check of `image.analysis.placeScaleMarker`: a document that is not in Bitmap or Indexed Color mode
/// (#25880). The reference application greys the command in both; the other modes keep today's behaviour.
fn has_scale_marker_mode(s: &Session) -> std::result::Result<(), String> {
    has_doc(s)?;
    match s.active().map(|d| d.doc.mode) {
        Some(ColorMode::Bitmap) => Err("not available in Bitmap mode".into()),
        Some(ColorMode::Indexed) => Err("not available in Indexed Color mode".into()),
        _ => Ok(()),
    }
}

fn has_ruler(s: &Session) -> std::result::Result<(), String> {
    has_doc(s)?;
    s.active().and_then(|d| d.doc.measurement.ruler).map(|_| ()).ok_or_else(|| "no ruler line".into())
}

/// The reference's alert for Straighten Layer on a hidden target layer (#12033), measured: one
/// alert window with an OK button, and the document and its History stay as they were. The button
/// is *enabled* for a hidden layer, so this is the command's refusal and not a greyed state; the
/// options bar shows the same text through `tl!` (English is the catalog source).
pub const STRAIGHTEN_HIDDEN_ERROR: &str = "Could not straighten the layer because the target layer is hidden.";

/// The enabled check of `image.analysis.straightenLayer`: a ruler line, and a target the reference
/// straightens ([`straighten_disabled`], #12033).
fn has_straightenable_layer(s: &Session) -> std::result::Result<(), String> {
    has_ruler(s)?;
    straighten_disabled(s).map_or(Ok(()), |why| Err(why.into()))
}

/// Why Straighten Layer is greyed out for the current target, `None` when its button is live
/// (#12033). Measured with a ruler line drawn: the Background, two or more selected layers, a
/// group, a layer with Lock All and a layer with Lock Position all grey it out.
///
/// Deliberately not here: a hidden target layer keeps the button enabled and is refused by
/// [`straighten`] with [`STRAIGHTEN_HIDDEN_ERROR`], and the states the ticket marks *not measured*
/// (a layer with a mask, a shape, vector or adjustment layer, artboards, and the lock kinds other
/// than Lock All and Lock Position) keep today's behaviour. A document with no active layer keeps
/// turning the whole canvas as it does now; an active id the document no longer holds is refused.
fn straighten_disabled(s: &Session) -> Option<&'static str> {
    let st = s.active()?;
    if st.selected_layers().len() > 1 {
        return Some("several layers selected");
    }
    // The active layer is the one the Layers panel targets; with none, the command turns the
    // canvas, which the reference was not measured for.
    let id = st.active_layer?;
    // An id the document no longer holds: `Session::edit` keeps the *selected* layers valid but
    // not the active one, so an edit that drops the active layer can leave a stale id behind.
    // Turning and cropping the whole canvas for a layer that is not there is the worse answer, and
    // `select_layer` and `restore_layer_selection` both refuse such an id.
    let Some(layer) = st.doc.layer(id) else {
        return Some("no active layer");
    };
    if st.doc.is_background(id) {
        return Some("the Background");
    }
    if layer.is_group() {
        return Some("a group");
    }
    // Locks inherited from a group count, as they do for the Move tool.
    let locks = st.doc.effective_locks(id);
    if locks.all {
        return Some("the layer is locked");
    }
    if locks.position {
        return Some("the layer's position is locked");
    }
    None
}

fn has_log(s: &Session) -> std::result::Result<(), String> {
    if s.analysis.log.is_empty() { Err("the Measurement Log is empty".into()) } else { Ok(()) }
}

fn point(v: Option<&Value>) -> Option<[f64; 2]> {
    let a = v?.as_array()?;
    Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?])
}

fn xy(p: &Value) -> Option<[f64; 2]> {
    Some([p.get("x")?.as_f64()?, p.get("y")?.as_f64()?])
}

fn doc(s: &Session) -> Result<Arc<Document>> {
    Ok(s.active().ok_or(EngineError::NoDocument)?.doc.clone())
}

/// Change the document without a history step (ruler line: view-like state that is still saved
/// with the document). A clean document stays clean.
fn set_quiet(s: &mut Session, f: impl FnOnce(&mut Document)) -> Result<()> {
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    let mut d = (*st.doc).clone();
    f(&mut d);
    *st.doc_mut() = Arc::new(d);
    let clean = st.saved_revision == st.revision;
    st.revision += 1;
    st.record_unknown_damage();
    if clean {
        st.saved_revision = st.revision;
    }
    st.last_damage = Some(Rect::EMPTY);
    st.record_damage();
    Ok(())
}

/// The active document as a command found it, to put back whole when a later part of the command
/// fails: the document, its history with the symmetry its states keep, the layer and channel
/// targets, coalescing, view state a step may move, and the journal, so an action being recorded
/// does not replay an edit that was taken back.
pub struct Checkpoint {
    before: Arc<Document>,
    history: crate::symmetry_cmds::SavedHistory,
    prior: photocraft_ops::LayerTarget,
    anchor: Option<photocraft_doc::LayerId>,
    channel_view: crate::channel_cmds::ChannelView,
    coalesce: Option<String>,
    was_clean: bool,
    journal: usize,
    samplers: Vec<[f64; 2]>,
    sampler_ids: Vec<u32>,
    symmetry: Option<crate::symmetry_cmds::PaintingSymmetry>,
    last_symmetry: Option<crate::symmetry_cmds::PaintingSymmetry>,
    provisional_names: std::collections::HashSet<LayerId>,
}

impl Checkpoint {
    pub fn of(s: &Session) -> Result<Self> {
        let st = s.active().ok_or(EngineError::NoDocument)?;
        Ok(Self {
            before: st.doc.clone(),
            // The history comes back whole, with the symmetry its states keep: the inner steps can
            // evict or discard states that come back with it.
            history: crate::symmetry_cmds::SavedHistory::of(st),
            prior: st.layer_target(),
            // An inner command may select a layer that disappears when the compound rolls back.
            // Selection, channel targeting and coalescing must roll back with the document (#4975).
            anchor: st.layer_anchor,
            channel_view: st.channel_view.clone(),
            coalesce: st.coalesce.clone(),
            was_clean: st.at_saved_revision(),
            journal: s.journal.len(),
            // Color Sampler points are view state a step may move (crop, rotation): roll them back
            // too, so a failed second step can't leave them pinned to pixels the restored document
            // no longer has. So is the painting symmetry, which a rotation moves with the pixels.
            samplers: st.color_samplers.clone(),
            sampler_ids: st.sampler_ids_held(),
            symmetry: st.symmetry.clone(),
            last_symmetry: st.last_symmetry.clone(),
            // A convert or commit among the steps ends a type layer's provisional name (#12047):
            // taken back with it, or the layer would follow its text in the middle of its first edit.
            provisional_names: st.provisional_names.clone(),
        })
    }

    /// Puts the document back as [`Self::of`] found it.
    pub fn restore(self, s: &mut Session) -> Result<()> {
        s.journal.truncate(self.journal);
        let st = s.active_mut().ok_or(EngineError::NoDocument)?;
        self.history.restore(st);
        let failed = std::mem::replace(st.doc_mut(), self.before);
        st.set_active_layer(self.prior.active);
        *st.selection_mut() = self.prior.selected;
        st.layer_anchor = self.anchor;
        st.channel_view = self.channel_view;
        st.coalesce = self.coalesce;
        st.set_samplers(self.samplers, self.sampler_ids);
        st.symmetry = self.symmetry;
        st.last_symmetry = self.last_symmetry;
        st.provisional_names = self.provisional_names;
        st.revision += 1;
        st.record_unknown_damage();
        // A failed compound does not make an otherwise untouched document dirty.
        if self.was_clean {
            st.saved_revision = st.revision;
        }
        // This revision's damage; `Session::dispatch` reports the command's whole span (nothing,
        // when the inner commands had changed pixels and the restore took them back).
        st.last_damage = crate::layer_multi_cmds::step_damage(&failed, &st.doc);
        st.record_damage();
        // The app-wide tool colours/mask mode follow the restored channel target.
        s.sync_tools_mask_target();
        Ok(())
    }
}

/// Run several commands as one history step labelled `label`. On failure the document goes back
/// as it was and the journal forgets the commands `f` ran, so an action being recorded does not
/// replay an edit that was taken back.
pub fn compound<R>(s: &mut Session, label: &str, f: impl FnOnce(&mut Session) -> Result<R>) -> Result<R> {
    crate::actions_cmds::before_action_edit(s);
    let checkpoint = Checkpoint::of(s)?;
    let r = s.with_inline_jobs(f);
    let v = match r {
        Ok(v) => v,
        Err(e) => {
            checkpoint.restore(s)?;
            return Err(e);
        }
    };
    let Checkpoint { before, history, prior, symmetry, samplers, sampler_ids, .. } = checkpoint;
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    history.restore(st);
    let from = st.history.row_id(st.history.past_len());
    // As in `Session::edit`: undo targets what was selected just before the step (#1356).
    st.history.set_current_layers(prior);
    st.history.record(label, before.clone(), st.layer_target());
    let changes = crate::visibility_changes(&before, &st.doc);
    st.history.add_current_visibility(&changes);
    st.trim_history();
    st.coalesce = None;
    // The inner steps' states are gone: the one step keeps the samplers and the symmetry they left.
    st.note_dropped_samplers(&samplers, &sampler_ids);
    crate::symmetry_cmds::state_made(st, from, symmetry);
    Ok(v)
}

/// Current time as ISO 8601 UTC (`2026-10-01T12:34:56Z`); empty on the web (no clock).
pub fn now_iso() -> String {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        iso_from_unix(secs)
    }
    #[cfg(target_arch = "wasm32")]
    {
        String::new()
    }
}

/// `YYYY-MM-DDTHH:MM:SSZ` for Unix seconds `secs` (UTC, proleptic Gregorian). A time outside
/// chrono's year range still converts (the calendar repeats every 400 years, so the instant is
/// moved into range by whole cycles and only the year is carried, matching the old hand-rolled
/// code), never a silent reset to the epoch. chrono is the only calendar logic.
#[cfg(not(target_arch = "wasm32"))]
fn iso_from_unix(secs: i64) -> String {
    use chrono::Datelike;
    let (days, sod) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let (cycles, rest) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    // `rest + 719_163` (1970-01-01 is CE day 719_163) is always a valid CE day, and `sod` < 86_400.
    let date = i32::try_from(rest + 719_163).ok().and_then(chrono::NaiveDate::from_num_days_from_ce_opt);
    let time = u32::try_from(sod).ok().and_then(|s| chrono::NaiveTime::from_num_seconds_from_midnight_opt(s, 0));
    match (date, time) {
        (Some(d), Some(t)) => {
            let y = i128::from(d.year()) + i128::from(cycles) * 400;
            let y = i64::try_from(y).unwrap_or(if y < 0 { i64::MIN } else { i64::MAX });
            // `{:04}` rather than `%Y`, which writes a `+` before years past 9999.
            format!("{y:04}-{}", d.and_time(t).format("%m-%dT%H:%M:%SZ"))
        }
        _ => "1970-01-01T00:00:00Z".to_string(), // unreachable
    }
}

fn round4(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0
}

/// An area to six significant digits, and to no fewer than `round4`'s four decimals: `area × factor²`
/// drops its float noise (0.00027200000000000005 is 0.000272), a tiny calibrated area keeps its
/// digits rather than rounding to zero (#16552), and a large one loses nothing (#24854).
fn round_area(v: f64) -> f64 {
    if !v.is_finite() || v == 0.0 {
        return v;
    }
    // Decimals for six significant digits; at most 400, past the smallest subnormal's 324.
    let decimals = (5.0 - v.abs().log10().floor()).clamp(4.0, 400.0) as usize;
    format!("{v:.decimals$}").parse().unwrap_or(v)
}

// ------------------------------------------------------------------ scale

fn set_scale(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "image.analysis.setMeasurementScale";
    let cur = doc(s)?.measurement.scale.clone();
    let preset = p.get("preset").and_then(Value::as_str).unwrap_or(if p.as_object().is_none_or(|o| o.is_empty()) { "query" } else { "custom" });
    let next = match preset {
        "query" => return Ok(scale_json(&cur)),
        "default" => MeasurementScale::default(),
        "custom" => {
            let pl = p.get("pixelLength").and_then(Value::as_f64).unwrap_or(cur.pixel_length);
            let ll = p.get("logicalLength").and_then(Value::as_f64).unwrap_or(cur.logical_length);
            let units = p.get("units").or_else(|| p.get("logicalUnits")).and_then(Value::as_str).map(str::to_string).unwrap_or(cur.units.clone());
            if !(pl > 0.0 && pl.is_finite() && ll > 0.0 && ll.is_finite()) {
                return Err(bad(CMD, "pixelLength and logicalLength must be positive"));
            }
            if units.trim().is_empty() {
                return Err(bad(CMD, "units must not be empty"));
            }
            MeasurementScale { pixel_length: pl, logical_length: ll, units }
        }
        other => return Err(bad(CMD, format!("unknown preset `{other}` (default|custom)"))),
    };
    if next != cur {
        // The reference names the step after the submenu entry that made it (#17410).
        let label = if preset == "default" { "Set Default Measurement Scale" } else { "Custom Measurement Scale" };
        let n = next.clone();
        s.edit(label, move |d, _| {
            d.measurement.scale = n;
            Ok(())
        })?;
    }
    Ok(scale_json(&next))
}

fn scale_json(sc: &MeasurementScale) -> Value {
    json!({"pixelLength": sc.pixel_length, "logicalLength": sc.logical_length, "units": sc.units, "factor": sc.factor(), "text": sc.describe(), "default": sc.is_default()})
}

// ------------------------------------------------------------------ data points

fn select_data_points(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "image.analysis.selectDataPoints";
    let mut next = if p.get("reset").and_then(Value::as_bool) == Some(true) { DataPoints::default() } else { s.analysis.data_points.clone() };
    // Full lists replace their source-specific choices. Shared choices from all supplied lists are
    // combined, then explicit on/off updates apply in source order.
    let mut shared = None::<Vec<&str>>;
    let mut changes = Vec::new();
    for source in ["selection", "ruler", "count"] {
        let Some(value) = p.get(source) else { continue };
        let avail = available(source);
        let validate = |key: &str| {
            if avail.contains(&key) { Ok(()) } else { Err(bad(CMD, format!("`{key}` is not a {source} data point ({})", avail.join("|")))) }
        };
        match value {
            Value::Array(keys) => {
                let shared = shared.get_or_insert_with(Vec::new);
                next.selected.retain(|key| DataPoints::is_shared(key) || !avail.contains(&key.as_str()));
                for key in keys {
                    let key = key.as_str().ok_or_else(|| bad(CMD, format!("`{source}` entries must be strings")))?;
                    validate(key)?;
                    if DataPoints::is_shared(key) {
                        shared.push(key);
                    } else {
                        next.set(key, true);
                    }
                }
            }
            Value::Object(values) => {
                for (key, on) in values {
                    validate(key)?;
                    let on = on.as_bool().ok_or_else(|| bad(CMD, format!("`{source}.{key}` must be a bool")))?;
                    changes.push((key, on));
                }
            }
            _ => return Err(bad(CMD, format!("`{source}` must be a list of keys or an object of bools"))),
        }
    }
    if let Some(shared) = shared {
        next.selected.retain(|key| !DataPoints::is_shared(key));
        for key in shared {
            next.set(key, true);
        }
    }
    for (key, on) in changes {
        next.set(key, on);
    }
    if next.selected.is_empty() {
        return Err(bad(CMD, "select at least one data point"));
    }
    next.selected.sort_by_key(|key| COLUMNS.iter().position(|c| c.0 == key));
    let reply = json!({
        "selected": next.selected,
        "dataPoints": {"selection": next.of("selection"), "ruler": next.of("ruler"), "count": next.of("count")},
        "available": {"selection": available("selection"), "ruler": available("ruler"), "count": available("count")},
        "columns": COLUMNS.iter().map(|&(key, name)| json!({"key": key, "name": name})).collect::<Vec<_>>(),
    });
    s.analysis.data_points = next;
    Ok(reply)
}

// ------------------------------------------------------------------ selection measurements

/// Measurements of one selection feature (or the summary of all).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Feature {
    pub area: f64,
    pub perimeter: f64,
    pub bounds: Rect,
    pub gray_min: f64,
    pub gray_max: f64,
    pub gray_mean: f64,
    /// `None` in a 32-bit RGB or Grayscale document, which has no median, as in the reference application (#30397).
    pub gray_median: Option<f64>,
    /// One 256-level histogram per document colour channel ([`channel_levels`]), or the gray
    /// value's alone; empty when gray values were not measured.
    pub histograms: Vec<Vec<u64>>,
}

impl Feature {
    pub fn circularity(&self) -> f64 {
        if self.perimeter > 0.0 { (4.0 * std::f64::consts::PI * self.area / (self.perimeter * self.perimeter)).min(1.0) } else { 0.0 }
    }
}

/// Union-find root with path halving.
fn root(parent: &mut [u32], mut i: u32) -> u32 {
    while parent[i as usize] != i {
        parent[i as usize] = parent[parent[i as usize] as usize];
        i = parent[i as usize];
    }
    i
}

/// Component of a pixel whose already labelled neighbours are `nbrs` (`u32::MAX` for none): the
/// smallest of their roots, with the others joined to it, or a new component.
fn join(parent: &mut Vec<u32>, nbrs: &[u32]) -> u32 {
    let mut best = u32::MAX;
    for &n in nbrs {
        if n != u32::MAX {
            let r = root(parent, n);
            best = best.min(r);
        }
    }
    if best == u32::MAX {
        best = parent.len() as u32;
        parent.push(best);
    } else {
        for &n in nbrs {
            if n != u32::MAX {
                let r = root(parent, n);
                if r != best {
                    let (a, b) = (r.min(best), r.max(best));
                    parent[b as usize] = a;
                    best = a;
                }
            }
        }
    }
    best
}

/// Gray value range of a depth: what a "gray value" of 1.0 reads as.
fn gray_range(depth: SampleType) -> f64 {
    match depth {
        SampleType::U8 => 255.0,
        SampleType::U16 => 32768.0,
        _ => 1.0,
    }
}

/// Grayscale/32 highlights in the Measurement Log use the low byte of the rounded level
/// (#16522). Reduce it before the integer cast so even very large float samples wrap.
fn gray_histogram_bin(gray: f64, hdr_gray: bool) -> usize {
    if hdr_gray && gray > 1.0 && gray.is_finite() {
        return ((gray * 255.0).round() % 256.0) as usize;
    }
    (gray.clamp(0.0, 1.0) * 255.0).round() as usize
}

/// A 16-bit sample (`range` 32768) or an 8-bit Grayscale one rounded to its stored integer level,
/// as a 0..1 fraction; other samples come back unchanged.
fn quantise_gray(raw: f64, mode: ColorMode, range: f64) -> f64 {
    match whole_gray_level(raw, mode, range) {
        Some(level) => level / range,
        None => raw,
    }
}

/// A gray sample as a 0..1 fraction, with its term for the sum: the whole level for a rounded sample, else the fraction.
fn gray_sample(raw: f64, mode: ColorMode, range: f64) -> (f64, f64) {
    match whole_gray_level(raw, mode, range) {
        Some(level) => (level / range, level),
        None => (raw, raw),
    }
}

/// What the mean of the sum terms of `gray_sample` is multiplied by: 1 for whole levels, else the gray range.
fn gray_mean_scale(mode: ColorMode, range: f64) -> f64 {
    if whole_gray_level(0.0, mode, range).is_some() { 1.0 } else { range }
}

/// The whole stored level of a sample that `quantise_gray` rounds; `None` for samples it leaves unchanged.
fn whole_gray_level(raw: f64, mode: ColorMode, range: f64) -> Option<f64> {
    let whole_levels = range == gray_range(SampleType::U16) || (mode == ColorMode::Grayscale && range == gray_range(SampleType::U8));
    whole_levels.then(|| (raw.clamp(0.0, 1.0) * range).round())
}

/// How the median of a document's gray values is taken.
#[derive(Clone, Copy)]
enum MedianOf {
    /// A 32-bit RGB or Grayscale document has none (#30397).
    Nothing,
    /// The other 32-bit modes were not measured: the samples themselves, which lie outside 0..1 and between the steps of a
    /// 16-bit grid (#16517).
    Samples,
    /// 8 and 16 bits: the samples on this integer scale.
    Levels(f64),
}

/// The median of a document of this gray `range` and colour `mode`.
fn median_of(range: f64, mode: ColorMode) -> MedianOf {
    match range {
        1.0 if matches!(mode, ColorMode::Rgb | ColorMode::Grayscale) => MedianOf::Nothing,
        1.0 => MedianOf::Samples,
        32768.0 => MedianOf::Levels(32768.0),
        _ => MedianOf::Levels(65535.0),
    }
}

/// Split `mask` (w×h, true = selected) into 4-connected features and measure each against the
/// gray image `gray` (0–1, or HDR). Returns features in scan order of their first pixel; `origin` offsets
/// the reported bounds.
pub fn measure_features(mask: &[bool], gray: &[f32], w: usize, h: usize, origin: (i32, i32), range: f64) -> Vec<Feature> {
    measure_features_impl(mask, Some(gray), None, (w, h), origin, ColorMode::Grayscale, range)
}

/// [`measure_features`] with gray values optional and, with `levels` (one plane of 0–255 levels per
/// colour channel, as [`channel_levels`] gives), one histogram per channel instead of the gray one.
fn measure_features_impl(
    mask: &[bool],
    gray: Option<&[f32]>,
    levels: Option<&[Vec<u8>]>,
    (w, h): (usize, usize),
    origin: (i32, i32),
    mode: ColorMode,
    range: f64,
) -> Vec<Feature> {
    // Two-pass 4-connected components (selections touching only at a diagonal corner stay
    // separate features, matching Photoshop #16509).
    let mut label = vec![u32::MAX; w * h];
    let mut parent: Vec<u32> = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if !mask[i] {
                continue;
            }
            let mut nbrs = [u32::MAX; 2];
            if x > 0 {
                nbrs[0] = label[i - 1];
            }
            if y > 0 {
                nbrs[1] = label[i - w];
            }
            label[i] = join(&mut parent, &nbrs);
        }
    }
    // Unselected pixels split into 8-connected regions, the counterpart of 4-connected features;
    // region 0 is what lies past the image edge and every pixel joined to it.
    let mut region = vec![u32::MAX; w * h];
    let mut region_parent: Vec<u32> = vec![0];
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if mask[i] {
                continue;
            }
            let mut nbrs = [u32::MAX; 5];
            if x == 0 || y == 0 || x + 1 == w || y + 1 == h {
                nbrs[0] = 0;
            }
            if x > 0 {
                nbrs[1] = region[i - 1];
            }
            if y > 0 {
                nbrs[2] = region[i - w];
                if x > 0 {
                    nbrs[3] = region[i - w - 1];
                }
                if x + 1 < w {
                    nbrs[4] = region[i - w + 1];
                }
            }
            region[i] = join(&mut region_parent, &nbrs);
        }
    }
    for r in region.iter_mut().filter(|r| **r != u32::MAX) {
        *r = root(&mut region_parent, *r);
    }
    // Compact roots → feature indices in order of first appearance. A feature's surroundings are
    // the region of the pixel above its first pixel: nothing of the feature lies in that row, so
    // the pixel is not in one of the feature's holes.
    let mut index = vec![u32::MAX; parent.len()];
    let mut surroundings: Vec<u32> = Vec::new();
    for (i, l) in label.iter_mut().enumerate() {
        if *l == u32::MAX {
            continue;
        }
        let r = root(&mut parent, *l) as usize;
        if index[r] == u32::MAX {
            index[r] = surroundings.len() as u32;
            surroundings.push(if i < w { 0 } else { region[i - w] });
        }
        *l = index[r];
    }
    let n = surroundings.len();
    // Perimeter: marching squares over the pixel-centre grid (padded with unselected pixels),
    // per row band in parallel, each cell's length attributed to the feature of a pixel in it.
    // A corner cell turns the contour by 90°. Where the corners at both ends of its straight runs
    // turn the same way, as all four of a rectangle's do, it is a square pixel corner and counts
    // the two half edges around it (1). Where a neighbouring corner turns back, it is a step of a
    // slanted edge or curve and is cut diagonally (√½), so a one-pixel step adds up to √2 (#16495).
    // Each feature's outline is measured as if its holes were filled: a pixel that is not in the
    // feature's surroundings counts as selected, so the edges of holes add nothing and do not
    // change the corners of the outer outline (#16523). A feature inside a hole has the hole as
    // its surroundings and counts its own outline.
    let at = |x: isize, y: isize| -> u32 { if x < 0 || y < 0 || x >= w as isize || y >= h as isize { u32::MAX } else { label[y as usize * w + x as usize] } };
    let region_at = |x: isize, y: isize| -> u32 { if x < 0 || y < 0 || x >= w as isize || y >= h as isize { 0 } else { region[y as usize * w + x as usize] } };
    // Corners of cell (x, y) that are selected or in a hole of the feature whose surroundings are
    // region `s`: bit 0 top left, 1 top right, 2 bottom right, 3 bottom left.
    let cell = |x: isize, y: isize, s: u32| -> u8 {
        [(x, y), (x + 1, y), (x + 1, y + 1), (x, y + 1)]
            .iter()
            .enumerate()
            .fold(0, |m, (i, &(px, py))| if at(px, py) != u32::MAX || region_at(px, py) != s { m | 1 << i } else { m })
    };
    let straight = |m: u8| matches!(m, 0b0011 | 0b0110 | 0b1100 | 0b1001);
    // The first cell that is not straight on the contour leaving cell (x, y) by (dx, dy). Straight
    // cells lie inside the padded grid, so the walk ends there at the latest.
    let run_end = |mut x: isize, mut y: isize, dx: isize, dy: isize, s: u32| -> u8 {
        loop {
            x += dx;
            y += dy;
            let m = cell(x, y, s);
            if !straight(m) {
                return m;
            }
        }
    };
    // Both runs of corner cell (x, y) end in a corner of the same kind: 1 or 3 selected pixels.
    let square_corner = |x: isize, y: isize, m: u8, s: u32| -> bool {
        let crossed = |a: u8, b: u8| (m >> a & 1) != (m >> b & 1);
        [((0, 1), (0, -1)), ((1, 2), (1, 0)), ((3, 2), (0, 1)), ((0, 3), (-1, 0))]
            .iter()
            .all(|&((a, b), (dx, dy))| !crossed(a, b) || run_end(x, y, dx, dy, s).count_ones() == m.count_ones())
    };
    const HALF_DIAG: f64 = std::f64::consts::FRAC_1_SQRT_2;
    let per: Vec<f64> = (-1..h as isize)
        .into_par_iter()
        .fold(
            || vec![0.0f64; n],
            |mut acc, y| {
                for x in -1..w as isize {
                    let c = [at(x, y), at(x + 1, y), at(x + 1, y + 1), at(x, y + 1)];
                    // A cell on an outline holds a pixel of its feature: a hole pixel is never
                    // next to the surroundings, so the outline runs between them and feature pixels.
                    let Some(&f) = c.iter().find(|v| **v != u32::MAX) else {
                        continue;
                    };
                    // Two features meeting at a corner of this cell: each is measured as if the
                    // other were absent, so squares touching at a corner have the same perimeter.
                    let diagonal = |a: usize, b: usize| c[a] != u32::MAX && c[b] != u32::MAX && c[a] != c[b];
                    if diagonal(0, 2) || diagonal(1, 3) {
                        for (i, &own) in c.iter().enumerate().filter(|(_, v)| **v != u32::MAX) {
                            let (s, m) = (surroundings[own as usize], 1u8 << i);
                            acc[own as usize] += if square_corner(x, y, m, s) { 1.0 } else { HALF_DIAG };
                        }
                        continue;
                    }
                    let s = surroundings[f as usize];
                    let m = cell(x, y, s);
                    let len = match m.count_ones() {
                        1 | 3 if square_corner(x, y, m, s) => 1.0,
                        1 | 3 => HALF_DIAG,
                        2 if m == 0b0101 || m == 0b1010 => 2.0 * HALF_DIAG,
                        2 => 1.0,
                        _ => 0.0,
                    };
                    acc[f as usize] += len;
                }
                acc
            },
        )
        .reduce(
            || vec![0.0f64; n],
            |mut a, b| {
                a.iter_mut().zip(b).for_each(|(x, y)| *x += y);
                a
            },
        );
    // Area, bounds and gray values.
    let mut feats: Vec<Feature> = (0..n)
        .map(|_| Feature {
            bounds: Rect::EMPTY,
            gray_min: f64::MAX,
            gray_max: f64::MIN,
            histograms: match (levels, gray) {
                (Some(levels), _) => vec![vec![0; 256]; levels.len()],
                (None, Some(_)) => vec![vec![0; 256]],
                (None, None) => Vec::new(),
            },
            ..Default::default()
        })
        .collect();
    let mut sums = vec![0.0f64; n];
    let median_of = median_of(range, mode);
    let mut values: Vec<Vec<u16>> = vec![Vec::new(); n];
    let mut float_values: Vec<Vec<f32>> = vec![Vec::new(); n];
    let hdr_gray = mode == ColorMode::Grayscale && range == gray_range(SampleType::F32);
    let mean_scale = gray_mean_scale(mode, range);
    for y in 0..h {
        for x in 0..w {
            let l = label[y * w + x];
            if l == u32::MAX {
                continue;
            }
            let f = &mut feats[l as usize];
            f.area += 1.0;
            let (px, py) = (x as i32 + origin.0, y as i32 + origin.1);
            let r = Rect::new(px, py, px + 1, py + 1);
            f.bounds = if f.bounds.is_empty() { r } else { f.bounds.union(&r) };
            if let Some(gray) = gray {
                let raw = f64::from(gray[y * w + x]);
                // Photoshop stores 16-bit channels as integer levels in 0..=32768 (#16518).
                // Composited 8-bit grayscale can fall between levels, so it is rounded too.
                let (g, summand) = gray_sample(raw, mode, range);
                f.gray_min = f.gray_min.min(g);
                f.gray_max = f.gray_max.max(g);
                // Sum whole levels in level units, so a flat 8-bit patch totals a whole number; samples left
                // unrounded keep the normalized sum, scaled once at the end.
                sums[l as usize] += summand;
                // The histogram bins the raw sample, not the quantised level.
                if levels.is_none()
                    && let Some(hist) = f.histograms.first_mut()
                {
                    hist[gray_histogram_bin(raw, hdr_gray)] += 1;
                }
                match median_of {
                    MedianOf::Nothing => {}
                    MedianOf::Samples => float_values[l as usize].push(gray[y * w + x]),
                    MedianOf::Levels(scale) => values[l as usize].push((g.clamp(0.0, 1.0) * scale).round() as u16),
                }
            }
            for (hist, plane) in f.histograms.iter_mut().zip(levels.unwrap_or_default()) {
                if let Some(&level) = plane.get(y * w + x) {
                    hist[usize::from(level)] += 1;
                }
            }
        }
    }
    for (i, f) in feats.iter_mut().enumerate() {
        f.perimeter = per[i];
        f.gray_mean = sums[i] / f.area.max(1.0) * mean_scale;
        f.gray_min *= range;
        f.gray_max *= range;
        f.gray_median = match median_of {
            MedianOf::Nothing => None,
            MedianOf::Samples => Some(median_f32(&mut float_values[i])),
            MedianOf::Levels(scale) => Some(median(&mut values[i], scale, range)),
        };
    }
    feats
}

/// The median of the gray values `v`, given on the integer `scale`, in the units of `range`: the lower of the two middle
/// values for an even count. In 8 bits an odd count takes the value below the middle one, and a single pixel gives 0:
/// as measured, the median is the smallest gray value with at least half of the pixels, rounded down, at or below it
/// (#30395). Odd counts in 16 bits were not measured and take the middle value.
fn median(v: &mut [u16], scale: f64, range: f64) -> f64 {
    let rank = if range == 255.0 { v.len() / 2 } else { v.len().div_ceil(2) };
    let Some(index) = rank.checked_sub(1) else { return 0.0 };
    let (_, value, _) = v.select_nth_unstable(index);
    f64::from(*value) / scale * range
}

/// The median of unquantised samples: the middle one (the mean of the two middle ones for an even count), with no clamp.
fn median_f32(v: &mut [f32]) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let (len, mid) = (v.len(), v.len() / 2);
    let (lower, m, _) = v.select_nth_unstable_by(mid, f32::total_cmp);
    let m = f64::from(*m);
    if len % 2 == 0 { (m + f64::from(lower.iter().copied().max_by(f32::total_cmp).unwrap_or(0.0))) / 2.0 } else { m }
}

/// Summary over features (area-weighted mean, pooled median).
fn summary(feats: &[Feature], all_values_median: Option<f64>) -> Feature {
    let area: f64 = feats.iter().map(|f| f.area).sum();
    let mut hists = feats.first().map(|f| vec![vec![0u64; 256]; f.histograms.len()]).unwrap_or_default();
    let mut b = Rect::EMPTY;
    for f in feats {
        for (hist, channel) in hists.iter_mut().zip(&f.histograms) {
            hist.iter_mut().zip(channel).for_each(|(a, v)| *a += v);
        }
        b = if b.is_empty() { f.bounds } else { b.union(&f.bounds) };
    }
    Feature {
        area,
        perimeter: feats.iter().map(|f| f.perimeter).sum(),
        bounds: b,
        gray_min: feats.iter().map(|f| f.gray_min).fold(f64::MAX, f64::min),
        gray_max: feats.iter().map(|f| f.gray_max).fold(f64::MIN, f64::max),
        gray_mean: feats.iter().map(|f| f.gray_mean * f.area).sum::<f64>() / area.max(1.0),
        gray_median: all_values_median,
        histograms: hists,
    }
}

/// Largest area Record Measurements handles in one pass: the gray render alone is 16 bytes per
/// pixel, and the feature and region label buffers and the mask come on top (#933).
pub const MAX_MEASURE_PIXELS: u64 = 400_000_000;

/// Selection mask over `r` (`n` pixels), or every pixel when there is no selection.
///
/// For 8-bit selections Photoshop includes coverage level 127 (`127/255 ≈ 0.498`) and excludes
/// 126 (`126/255 ≈ 0.494`) (#16507); higher-bit selections use the 0.5 midpoint.
fn selection_mask(d: &Document, r: Rect, n: usize) -> Vec<bool> {
    match &d.selection {
        None => vec![true; n],
        Some(sel) => {
            let c = sel.channels().max(1);
            let v = sel.read_region(r);
            let threshold = match sel.format().sample {
                photocraft_color::SampleType::U8 => 126.5 / 255.0,
                _ => 0.5,
            };
            v.chunks_exact(c).map(|p| p[0] >= threshold).collect()
        }
    }
}

fn gray_values(d: &Document, r: Rect, n: usize, color: &ColorState) -> Result<Vec<f32>> {
    let mut gray = Vec::with_capacity(n);
    if !matches!(d.mode, ColorMode::Rgb | ColorMode::Cmyk | ColorMode::Lab) {
        photocraft_compose::render_bands(d, r, 0, |band| {
            if d.mode == ColorMode::Grayscale {
                gray.extend(band.px.iter().map(|p| if p[3] <= 0.0 { 1.0 } else { p[0] }));
            } else {
                gray.extend(band.px.iter().map(|p| if p[3] <= 0.0 { 1.0 } else { 0.30 * p[0] + 0.59 * p[1] + 0.11 * p[2] }));
            }
            Ok::<(), EngineError>(())
        })?;
        return Ok(gray);
    }

    // Integer documents use Color Settings' working Gray. The 32-bit controls in #16502
    // measure linear luminance.
    let target = if d.depth == SampleType::F32 { Arc::new(craft_cms::builtin::linear_gray().clone()) } else { color.working(ColorMode::Grayscale) };
    let options = TransformOptions { intent: color.settings.intent(), bpc: color.settings.bpc, ..TransformOptions::default() };
    let transform = craft_cms::cached(&color.document_profile(d), &target, options).map_err(cms_err)?;
    if d.mode == ColorMode::Rgb {
        photocraft_compose::render_bands(d, r, 0, |band| append_gray(&mut gray, band.px.as_flattened(), 4, &transform))?;
    } else {
        // Request the composite in its document channels so supported stacks can preserve
        // colors outside sRGB until the ICC transform.
        let format = PixelFormat::new(d.mode, SampleType::F32, true);
        let surface = photocraft_compose::composite_to_surface(d, r, format, None);
        let rows = photocraft_compose::band_rows_for(r.width(), 0);
        let mut band = Vec::new();
        let mut y = r.y0;
        while y < r.y1 {
            let end = y.saturating_add(rows).min(r.y1);
            surface.read_region_into(Rect::new(r.x0, y, r.x1, end), &mut band);
            append_gray(&mut gray, &band, format.channels(), &transform)?;
            y = end;
        }
    }
    Ok(gray)
}

/// A luminosity plane and, for the colour modes that have them, its [`channel_levels`].
type GrayImage = (Vec<f32>, Option<Vec<Vec<u8>>>);

/// The luminosity of the composite over `r`, and its [`channel_levels`].
fn gray_image(d: &Document, r: Rect, n: usize, color: &ColorState, histogram: bool) -> Result<GrayImage> {
    let gray = gray_values(d, r, n, color)?;
    let levels = if histogram && matches!(d.mode, ColorMode::Rgb | ColorMode::Cmyk | ColorMode::Lab) {
        let buf = photocraft_compose::render(d, r);
        channel_levels(d, r, &buf.px)
    } else {
        None
    };
    Ok((gray, levels))
}

/// Pixels converted per task in [`channel_levels`] (each task sets the document's CMYK profile).
const LEVEL_CHUNK: usize = 1 << 16;

/// The composite's colour channels over `r` as 0-255 levels, one plane per channel in document
/// order, read as the merged image of a saved PSD stores them: matted against the model's white
/// where translucent, CMYK inverted (255 = no ink), Lab's a and b centred on 128 (#16501).
/// `rendered` is the RGB composite of `r`; a CMYK document mixed on its inks reads its inks
/// instead. `None` for documents that are not RGB, CMYK or Lab.
fn channel_levels(d: &Document, r: Rect, rendered: &[[f32; 4]]) -> Option<Vec<Vec<u8>>> {
    let level = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    if d.mode == ColorMode::Cmyk
        && let Some(inks) = photocraft_compose::cmyk::render_cmyk(d, r)
    {
        // Inks matted against white paper (no ink), as the merged image of a PSD stores them.
        let planes = (0..4).map(|c| inks.px.iter().map(|p| level(1.0 - photocraft_io::pixels::matte(p[c], p[4], 0.0))).collect()).collect();
        return Some(planes);
    }
    channel_levels_in(d, rendered, LEVEL_CHUNK)
}

/// [`channel_levels`] of the composite `rendered`, converted `chunk` pixels per task straight into
/// the output planes, so no per-pixel intermediate outlives its task (a 6000x4000 selection would
/// otherwise hold 20 bytes per pixel on top of the planes).
fn channel_levels_in(d: &Document, rendered: &[[f32; 4]], chunk: usize) -> Option<Vec<Vec<u8>>> {
    let level = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    let channels = match d.mode {
        ColorMode::Rgb | ColorMode::Lab => 3,
        ColorMode::Cmyk => 4,
        _ => return None,
    };
    let chunk = chunk.max(1);
    let fmt = d.pixel_format();
    let space = photocraft_compose::cmyk_space(d);
    // The model's white, which the merged image of a PSD mattes translucent pixels against.
    let white = photocraft_raster::from_rgba(&fmt, [1.0, 1.0, 1.0, 1.0]);
    let invert = d.mode == ColorMode::Cmyk;
    let mut planes = vec![vec![0u8; rendered.len()]; channels];
    // Each task's slice of every plane.
    let mut slots: Vec<Vec<&mut [u8]>> = rendered.chunks(chunk).map(|_| Vec::with_capacity(channels)).collect();
    for plane in &mut planes {
        for (slot, part) in slots.iter_mut().zip(plane.chunks_mut(chunk)) {
            slot.push(part);
        }
    }
    rendered.par_chunks(chunk).zip(slots).for_each(|(part, mut out)| {
        photocraft_color::convert::with_cmyk_space(space.as_ref(), || {
            let mut v = [0.0f32; 5];
            for (i, p) in part.iter().enumerate() {
                photocraft_raster::from_rgba_into(&fmt, *p, &mut v);
                for (c, plane) in out.iter_mut().enumerate() {
                    let m = photocraft_io::pixels::matte(v[c], v[channels], white.get(c).copied().unwrap_or(1.0));
                    if let Some(b) = plane.get_mut(i) {
                        *b = level(if invert { 1.0 - m } else { m });
                    }
                }
            }
        });
    });
    Some(planes)
}

fn append_gray(gray: &mut Vec<f32>, pixels: &[f32], stride: usize, transform: &Transform) -> Result<()> {
    let start = gray.len();
    gray.resize(start + pixels.len() / stride, 0.0);
    let out = &mut gray[start..];
    transform.convert_f32(pixels, stride, out, 1, false).map_err(cms_err)?;
    // Fully transparent pixels bin as white, as in the reference application (#16546); this
    // also covers the transparent CMYK surface default whose ink channels alone would differ.
    for (value, pixel) in out.iter_mut().zip(pixels.chunks_exact(stride)) {
        if pixel[stride - 1] == 0.0 {
            *value = 1.0;
        }
    }
    Ok(())
}

fn selection_rows(d: &Document, color: &ColorState, needs_gray: bool, histogram: bool) -> Result<Option<(Feature, Vec<Feature>)>> {
    let r = match &d.selection {
        Some(sel) => sel.content_bounds().intersect(&d.bounds()),
        None => d.bounds(),
    };
    if r.is_empty() {
        return if d.selection.is_some() { Ok(None) } else { Err(EngineError::Other("the selection is empty".into())) };
    }
    // A legal 65536×65536 document is 2^32 pixels: size everything from a checked count,
    // and refuse what cannot be measured in one pass instead of overflowing (#933).
    let n = u64::from(r.width()) * u64::from(r.height());
    let Some(n) = (n <= MAX_MEASURE_PIXELS).then(|| usize::try_from(n).ok()).flatten() else {
        return Err(EngineError::Other(format!(
            "the area is too large to measure ({}×{} px; max {} megapixels): select a smaller region",
            r.width(),
            r.height(),
            MAX_MEASURE_PIXELS / 1_000_000
        )));
    };
    let (w, h) = (r.width() as usize, r.height() as usize);
    let mask = selection_mask(d, r, n);
    let (gray, levels) = if needs_gray { gray_image(d, r, n, color, histogram)? } else { (Vec::new(), None) };
    let gray = needs_gray.then_some(gray);
    let range = gray_range(d.depth);
    let feats = measure_features_impl(&mask, gray.as_deref(), levels.as_deref(), (w, h), (r.x0, r.y0), d.mode, range);
    if feats.is_empty() {
        return if d.selection.is_some() { Ok(None) } else { Err(EngineError::Other("the selection is empty".into())) };
    }
    let selected = || gray.as_deref().into_iter().flat_map(|gray| mask.iter().zip(gray).filter(|(m, _)| **m).map(|(_, g)| *g));
    let med = match median_of(range, d.mode) {
        MedianOf::Nothing => None,
        MedianOf::Samples => Some(median_f32(&mut selected().collect::<Vec<f32>>())),
        MedianOf::Levels(scale) => {
            let level = |g: f32| (quantise_gray(f64::from(g), d.mode, range).clamp(0.0, 1.0) * scale).round() as u16;
            Some(median(&mut selected().map(level).collect::<Vec<u16>>(), scale, range))
        }
    };
    Ok(Some((summary(&feats, med), feats)))
}

// ------------------------------------------------------------------ ruler

/// Unrounded pixel length and direction in radians, counter-clockwise with y up.
fn ruler_leg(start: [f64; 2], end: [f64; 2]) -> (f64, f64) {
    let (dx, dy) = (end[0] - start[0], end[1] - start[1]);
    (dx.hypot(dy), (-dy).atan2(dx))
}

fn included_angle_degrees(first: f64, second: f64) -> f64 {
    let angle = (first - second).to_degrees().abs();
    if angle > 180.0 { 360.0 - angle } else { angle }
}

/// Ruler readout: X/Y (start), W/H, angle A and lengths L1/L2, as in the options bar.
pub fn ruler_info(r: &Ruler, sc: &MeasurementScale) -> Value {
    let (dx, dy) = (r.end[0] - r.start[0], r.end[1] - r.start[1]);
    let (l1, a1) = ruler_leg(r.start, r.end);
    let f = sc.factor();
    match r.protractor {
        None => {
            let a = a1.to_degrees();
            json!({"x": r.start[0], "y": r.start[1], "w": dx, "h": dy, "angle": round4(a), "l1": round4(l1), "l2": Value::Null, "length": round4(l1 * f), "units": sc.units, "protractor": false})
        }
        Some(q) => {
            let (l2, a2) = ruler_leg(r.start, q);
            let a = included_angle_degrees(a1, a2);
            json!({"x": r.start[0], "y": r.start[1], "w": dx, "h": dy, "angle": round4(a), "l1": round4(l1), "l2": round4(l2), "length": round4(l1 * f), "units": sc.units, "protractor": true})
        }
    }
}

fn ruler_tool(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "image.analysis.rulerTool";
    let d = doc(s)?;
    if p.get("clear").and_then(Value::as_bool) == Some(true) {
        set_quiet(s, |d| d.measurement.ruler = None)?;
        return Ok(json!({"ruler": Value::Null}));
    }
    let start = point(p.get("start"));
    let end = point(p.get("end"));
    let mut r = d.measurement.ruler;
    match (start, end) {
        (Some(a), Some(b)) => {
            let prot = match p.get("protractor") {
                Some(Value::Null) | None => None,
                Some(v) => Some(point(Some(v)).ok_or_else(|| bad(CMD, "`protractor` must be [x, y] or null"))?),
            };
            r = Some(Ruler { start: a, end: b, protractor: prot });
        }
        (None, None) => {
            if let (Some(cur), Some(v)) = (r.as_mut(), p.get("protractor")) {
                cur.protractor = if v.is_null() { None } else { Some(point(Some(v)).ok_or_else(|| bad(CMD, "`protractor` must be [x, y] or null"))?) };
            }
        }
        _ => return Err(bad(CMD, "pass both `start` and `end`")),
    }
    for v in r.iter().flat_map(|r| [Some(r.start), Some(r.end), r.protractor]).flatten() {
        if !v[0].is_finite() || !v[1].is_finite() {
            return Err(bad(CMD, "coordinates must be finite"));
        }
    }
    if r != d.measurement.ruler {
        set_quiet(s, |d| d.measurement.ruler = r)?;
    }
    Ok(match r {
        Some(r) => json!({"ruler": {"start": r.start, "end": r.end, "protractor": r.protractor}, "info": ruler_info(&r, &d.measurement.scale)}),
        None => json!({"ruler": Value::Null}),
    })
}

/// Largest axis-aligned rectangle of a `w`×`h` rectangle rotated by `a` radians.
fn inscribed(w: f64, h: f64, a: f64) -> (f64, f64) {
    let (sa, ca) = (a.sin().abs(), a.cos().abs());
    let long_w = w >= h;
    let (long, short) = if long_w { (w, h) } else { (h, w) };
    if short <= 2.0 * sa * ca * long || (sa - ca).abs() < 1e-10 {
        let x = 0.5 * short;
        if long_w { (x / sa, x / ca) } else { (x / ca, x / sa) }
    } else {
        let c2 = ca * ca - sa * sa;
        ((w * ca - h * sa) / c2, (h * ca - w * sa) / c2)
    }
}

/// Clockwise rotation in degrees that turns the ruler line onto its nearest axis.
pub fn straighten_angle(r: &Ruler) -> f64 {
    let (dx, dy) = (r.end[0] - r.start[0], r.end[1] - r.start[1]);
    let a = (-dy).atan2(dx).to_degrees();
    a - 90.0 * (a / 90.0).round()
}

/// Is `sel` a plain rectangle: the pixels inside its bounds all fully selected?
fn plain_rectangle(sel: &photocraft_raster::Surface) -> bool {
    let bounds = sel.content_bounds();
    // Row by row: a sparse selection over a big area is refused at its first gap, and only one row
    // is ever read. Full coverage means exactly 1.0 (a partly selected edge pixel is not a plain
    // rectangle, however close to 1).
    !bounds.is_empty() && (bounds.y0..bounds.y1).all(|y| sel.read_region(Rect::new(bounds.x0, y, bounds.x1, y + 1)).iter().all(|v| *v >= 1.0))
}

fn straighten(s: &mut Session, p: &Value) -> Result<Value> {
    let d = doc(s)?;
    let r = d.measurement.ruler.ok_or_else(|| EngineError::Other("no ruler line".into()))?;
    // A hidden target layer keeps its button and gets this alert instead of a rotation (#12033).
    // Asked before anything is read for the edit, so the document, its History and the ruler line
    // stay exactly as they were; a layer inside a hidden group is hidden too (#571).
    if s.active().and_then(|st| st.active_layer).is_some_and(|id| d.path_of(id).is_some_and(|path| !d.shown_at(&path))) {
        return Err(EngineError::Other(STRAIGHTEN_HIDDEN_ERROR.into()));
    }
    let rot = straighten_angle(&r);
    if rot.abs() < 1e-9 {
        return Ok(json!({"angle": 0.0}));
    }
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let active_bg = st.active_layer.and_then(|id| d.layer(id)).is_some_and(|l| d.is_background(l.id));
    let crop = p.get("crop").and_then(Value::as_bool).unwrap_or(active_bg || st.active_layer.is_none());
    let (w0, h0) = (f64::from(d.size.width), f64::from(d.size.height));
    compound(s, "Straighten", |s| {
        if crop {
            // Count points stay where they were, through the turn and the crop after it (#33353).
            // Called directly rather than through `execute`, so an untrusted session's gate is
            // asked here, as dispatch would have asked it for the nested rotation.
            let rotation = json!({"angle": rot, "direction": "cw"});
            if let Some(gate) = s.authorize {
                gate("image.rotation.arbitrary", &rotation)?;
            }
            crate::mode_cmds::rotate_arbitrary_with(s, &rotation, false, false)?;
            let nd = doc(s)?;
            let (cw, ch) = inscribed(w0, h0, rot.to_radians());
            let (nw, nh) = (f64::from(nd.size.width), f64::from(nd.size.height));
            let (cw, ch) = (cw.floor().clamp(1.0, nw), ch.floor().clamp(1.0, nh));
            s.execute("image.crop", json!({"x": ((nw - cw) / 2.0).round(), "y": ((nh - ch) / 2.0).round(), "width": cw, "height": ch}))?;
        } else {
            let (cx, cy) = (w0 / 2.0, h0 / 2.0);
            let (sn, cs) = rot.to_radians().sin_cos();
            // Clockwise on screen (y down) about the canvas centre.
            let m = [cs, sn, -sn, cs, cx - (cs * cx - sn * cy), cy - (sn * cx + cs * cy)];
            // The whole layer turns even with a selection, which comes back as it was (#11993): the
            // reference saves it, deselects, transforms and loads it again, all one step here.
            // Only a plain rectangle (every pixel fully selected) is the measured case; an elliptical or
            // feathered selection keeps today's behaviour (only its pixels turn).
            let saved = doc(s)?.selection.clone().filter(plain_rectangle);
            if saved.is_some() {
                s.edit("Deselect", |doc, _| {
                    doc.selection = None;
                    Ok(())
                })?;
            }
            s.execute("edit.transform", json!({"matrix": m}))?;
            if let Some(selection) = saved {
                s.edit("Load Selection", move |doc, _| {
                    doc.selection = Some(selection);
                    Ok(())
                })?;
            }
        }
        // The ruler is cleared after straightening, as in Photoshop.
        set_quiet(s, |d| d.measurement.ruler = None)
    })?;
    let nd = doc(s)?;
    Ok(json!({"angle": round4(rot), "cropped": crop, "width": nd.size.width, "height": nd.size.height}))
}

// ------------------------------------------------------------------ count

fn group_index(d: &Document, p: &Value) -> Option<usize> {
    let i = p.get("group").and_then(Value::as_u64).map(|v| v as usize).unwrap_or(d.measurement.active_count_group);
    (i < d.measurement.count_groups.len()).then_some(i)
}

fn color_of(cmd: &str, p: &Value, key: &str) -> Result<Option<Color>> {
    if p.get(key).is_none() {
        return Ok(None);
    }
    let c = crate::commands::color_param(cmd, p, key, [1.0, 0.0, 0.0, 1.0])?;
    Ok(Some(Color::rgb(c[0], c[1], c[2])))
}

/// A new count group: the colour, Marker Size and Label Size of the last group edit (`next`,
/// remembered in the preferences, #11767), unless `color` is given.
fn new_group(d: &Document, name: Option<String>, color: Option<Color>, next: crate::prefs::CountGroupDefaults) -> CountGroup {
    let n = d.measurement.count_groups.len();
    let c = next.color.map(|v| f32::from(v) / 255.0);
    CountGroup {
        name: name.unwrap_or_else(|| format!("Count Group {}", n + 1)),
        color: color.unwrap_or(Color::rgb(c[0], c[1], c[2])),
        marker_size: next.marker_size.clamp(1, 10),
        label_size: next.label_size.clamp(8, 72),
        ..Default::default()
    }
}

/// What the next new count group starts with after an edit that left `g` as it is: its colour and sizes, without its
/// markers (#11767).
fn group_defaults(g: &CountGroup) -> crate::prefs::CountGroupDefaults {
    let rgb = g.color.to_rgb().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    crate::prefs::CountGroupDefaults { color: rgb, marker_size: g.marker_size, label_size: g.label_size }
}

/// Remembers `next` for the next new count group (#11767), writing the preferences only when it differs.
fn remember_group(s: &mut Session, next: crate::prefs::CountGroupDefaults) {
    if s.prefs().count_group != next {
        s.edit_prefs(|p| p.count_group = next);
    }
}

fn count_json(d: &Document) -> Value {
    let m = &d.measurement;
    json!({
        "total": m.count_total(),
        "activeGroup": m.active_count_group,
        "groups": m.count_groups.iter().map(|g| json!({"name": g.name, "color": g.color.to_rgb(), "markerSize": g.marker_size, "labelSize": g.label_size, "visible": g.visible, "count": g.points.len(), "points": g.points})).collect::<Vec<_>>(),
    })
}

fn count_tool(s: &mut Session, _p: &Value) -> Result<Value> {
    Ok(count_json(doc(s)?.as_ref()))
}

fn count_add(s: &mut Session, p: &Value) -> Result<Value> {
    let at = xy(p).or_else(|| point(p.get("point"))).ok_or_else(|| bad("count.add", "pass `x` and `y`"))?;
    if !at[0].is_finite() || !at[1].is_finite() {
        return Err(bad("count.add", "coordinates must be finite"));
    }
    let gi = p.get("group").and_then(Value::as_u64).map(|v| usize::try_from(v).map_err(|_| bad("count.add", "no such group"))).transpose()?;
    // The first marker creates group zero, but an explicit target must never be redirected.
    let group_count = doc(s)?.measurement.count_groups.len().max(1);
    if gi.is_some_and(|i| i >= group_count) {
        return Err(bad("count.add", "no such group"));
    }
    let next = s.prefs().count_group;
    let n = s.edit("Add Count Object", |d, _| {
        if d.measurement.count_groups.is_empty() {
            let g = new_group(d, None, None, next);
            d.measurement.count_groups.push(g);
            d.measurement.active_count_group = 0;
        }
        let i = gi.unwrap_or(d.measurement.active_count_group).min(d.measurement.count_groups.len() - 1);
        let g = &mut d.measurement.count_groups[i];
        g.points.push(at);
        Ok(g.points.len())
    })?;
    let mut r = count_json(doc(s)?.as_ref());
    r["number"] = json!(n);
    Ok(r)
}

/// Marker nearest `at` within `radius` px in group `g` (or any visible group).
fn nearest(d: &Document, at: [f64; 2], radius: f64, g: Option<usize>) -> Option<(usize, usize)> {
    let mut best: Option<(f64, usize, usize)> = None;
    for (gi, grp) in d.measurement.count_groups.iter().enumerate() {
        if g.is_some_and(|x| x != gi) || !grp.visible {
            continue;
        }
        for (pi, q) in grp.points.iter().enumerate() {
            let dd = (q[0] - at[0]).hypot(q[1] - at[1]);
            if dd <= radius && best.is_none_or(|b| dd < b.0) {
                best = Some((dd, gi, pi));
            }
        }
    }
    best.map(|b| (b.1, b.2))
}

fn locate(s: &Session, p: &Value, cmd: &str) -> Result<(usize, usize)> {
    let d = s.active().ok_or(EngineError::NoDocument)?.doc.clone();
    if let Some(i) = p.get("index").and_then(Value::as_u64) {
        let g = group_index(&d, p).ok_or_else(|| bad(cmd, "no such count group"))?;
        if (i as usize) < d.measurement.count_groups[g].points.len() {
            return Ok((g, i as usize));
        }
        return Err(bad(cmd, format!("no marker {i}")));
    }
    let at = xy(p).ok_or_else(|| bad(cmd, "pass `index` or `x`/`y`"))?;
    let radius = p.get("radius").and_then(Value::as_f64).unwrap_or(6.0);
    let g = p.get("group").and_then(Value::as_u64).map(|v| v as usize);
    nearest(&d, at, radius, g).ok_or_else(|| EngineError::Other("no count marker there".into()))
}

fn count_remove(s: &mut Session, p: &Value) -> Result<Value> {
    let (g, i) = locate(s, p, "count.remove")?;
    s.edit("Delete Count Object", |d, _| {
        d.measurement.count_groups[g].points.remove(i);
        Ok(())
    })?;
    Ok(count_json(doc(s)?.as_ref()))
}

fn count_move(s: &mut Session, p: &Value) -> Result<Value> {
    let to = point(p.get("to")).ok_or_else(|| bad("count.move", "pass `to`: [x, y]"))?;
    let (g, i) = locate(s, p, "count.move")?;
    s.edit("Drag Count Object", |d, _| {
        d.measurement.count_groups[g].points[i] = to;
        Ok(())
    })?;
    Ok(count_json(doc(s)?.as_ref()))
}

fn count_clear(s: &mut Session, p: &Value) -> Result<Value> {
    let d = doc(s)?;
    let all = p.get("group").and_then(Value::as_str) == Some("all");
    let g = if all { None } else { Some(group_index(&d, p).ok_or_else(|| bad("count.clear", "no such count group"))?) };
    s.edit("Clear Count", |d, _| {
        for (i, grp) in d.measurement.count_groups.iter_mut().enumerate() {
            if g.is_none_or(|g| g == i) {
                grp.points.clear();
            }
        }
        Ok(())
    })?;
    Ok(count_json(doc(s)?.as_ref()))
}

fn count_new_group(s: &mut Session, p: &Value) -> Result<Value> {
    let name = p.get("name").and_then(Value::as_str).map(str::to_string);
    let color = color_of("count.newGroup", p, "color")?;
    let next = s.prefs().count_group;
    s.edit("Add Count Group", |d, _| {
        let g = new_group(d, name, color, next);
        d.measurement.count_groups.push(g);
        d.measurement.active_count_group = d.measurement.count_groups.len() - 1;
        Ok(())
    })?;
    Ok(count_json(doc(s)?.as_ref()))
}

fn count_delete_group(s: &mut Session, p: &Value) -> Result<Value> {
    let d = doc(s)?;
    let g = group_index(&d, p).ok_or_else(|| bad("count.deleteGroup", "no such count group"))?;
    s.edit("Delete Count Group", |d, _| {
        d.measurement.count_groups.remove(g);
        let n = d.measurement.count_groups.len();
        // Deleting the current group makes the first one current (#11771); removing a group
        // before the current one shifts it down a slot (#5654).
        let a = d.measurement.active_count_group;
        let next = match g.cmp(&a) {
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Less => a - 1,
            std::cmp::Ordering::Greater => a,
        };
        d.measurement.active_count_group = next.min(n.saturating_sub(1));
        Ok(())
    })?;
    Ok(count_json(doc(s)?.as_ref()))
}

/// A size parameter (`markerSize`, `labelSize`) clamped to `lo..=hi`: `None` when absent or null.
/// Whole numbers sent as JSON floats (`8.0`, as UIs and recorded actions do) count; fractions,
/// negatives and non-numbers are bad params rather than silently ignored. Clamping happens in
/// `u64`/`f64`, so a huge value can't wrap through `as u32`.
fn whole_size(cmd: &str, p: &Value, key: &str, lo: u32, hi: u32) -> Result<Option<u32>> {
    let v = match p.get(key) {
        None | Some(Value::Null) => return Ok(None),
        Some(v) => v,
    };
    let n = match (v.as_u64(), v.as_f64()) {
        (Some(n), _) => n.clamp(u64::from(lo), u64::from(hi)),
        (None, Some(f)) if f.is_finite() && f >= 0.0 && f.fract() == 0.0 => f.clamp(f64::from(lo), f64::from(hi)) as u64,
        _ => return Err(bad(cmd, format!("`{key}` = {v} must be a whole number ({lo}..={hi})"))),
    };
    Ok(Some(u32::try_from(n).unwrap_or(hi)))
}

/// `count.setGroup`. In a document without a group, a colour or size makes the first one, as the first marker does,
/// unless the document keeps PSD count data that isn't loaded.
fn count_set_group(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "count.setGroup";
    let d = doc(s)?;
    let given = |key: &str| p.get(key).filter(|v| !v.is_null());
    let styled = ["color", "markerSize", "labelSize"].iter().any(|key| given(key).is_some());
    let first = d.measurement.count_groups.is_empty() && styled && given("group").is_none_or(|v| v.as_u64() == Some(0));
    // Saving writes that data back only while there is no group, so a style edit must not make one.
    if first && d.metadata.psd_resources.iter().any(|(id, _, _)| *id == photocraft_io::annotations_map::COUNT_INFO) {
        return Err(bad(
            CMD,
            "this document keeps PSD count data that isn't loaded, and a new group would replace it on save; place a marker to start new counts",
        ));
    }
    let (g, old) = if first {
        (0, new_group(&d, None, None, s.prefs().count_group))
    } else {
        let g = group_index(&d, p).ok_or_else(|| bad(CMD, "no such count group"))?;
        (g, d.measurement.count_groups[g].clone())
    };
    let mut grp = old.clone();
    if let Some(n) = p.get("name").and_then(Value::as_str) {
        grp.name = n.to_string();
    }
    if let Some(c) = color_of(CMD, p, "color")? {
        grp.color = c;
    }
    if let Some(v) = whole_size(CMD, p, "markerSize", 1, 10)? {
        grp.marker_size = v;
    }
    if let Some(v) = whole_size(CMD, p, "labelSize", 8, 72)? {
        grp.label_size = v;
    }
    if let Some(v) = p.get("visible").and_then(Value::as_bool) {
        grp.visible = v;
    }
    let activate = p.get("active").and_then(Value::as_bool) == Some(true) || p.as_object().is_some_and(|o| o.len() == 1 && o.contains_key("group"));
    let switches = !first && activate && d.measurement.active_count_group != g;
    if first || grp != old || switches {
        // One field changed: Photoshop's name for it (#11763). Several fields, or a switch of the
        // current group (not measured), keep "Count Group Options".
        // A first group made with the values it would have anyway is named after the field given.
        let as_is = first && grp == old;
        let fields = [
            (grp.name != old.name, "Set Count Group Name"),
            (grp.visible != old.visible, "Set Count Group Visibility"),
            (grp.color != old.color || as_is && given("color").is_some(), "Set Count Draw Color"),
            (grp.marker_size != old.marker_size || as_is && given("markerSize").is_some(), "Set Count Marker Size"),
            (grp.label_size != old.label_size || as_is && given("labelSize").is_some(), "Set Count Font Size"),
        ];
        let mut one = fields.iter().filter(|(c, _)| *c).map(|(_, l)| *l);
        let label = match (one.next(), one.next()) {
            (Some(l), None) if !switches => l,
            _ => "Count Group Options",
        };
        // A new colour or size is what the next new group starts with (#11767).
        let remember = (grp.color != old.color || grp.marker_size != old.marker_size || grp.label_size != old.label_size).then(|| group_defaults(&grp));
        s.edit(label, |d, _| {
            if first {
                d.measurement.count_groups.push(grp);
            } else {
                d.measurement.count_groups[g] = grp;
            }
            if first || activate {
                d.measurement.active_count_group = g;
            }
            Ok(())
        })?;
        if let Some(next) = remember {
            remember_group(s, next);
        }
    }
    Ok(count_json(doc(s)?.as_ref()))
}

// ------------------------------------------------------------------ record + log

fn base_row(s: &mut Session, d: &Document, source: &str, label: &str, now: &str) -> Map<String, Value> {
    let sc = &d.measurement.scale;
    let mut m = Map::new();
    m.insert("label".into(), json!(label));
    m.insert("dateTime".into(), json!(now));
    m.insert("document".into(), json!(d.name));
    m.insert(
        "source".into(),
        json!(match source {
            "selection" => "Selection",
            "ruler" => "Ruler Tool",
            _ => "Count Tool",
        }),
    );
    m.insert("scale".into(), json!(sc.describe()));
    m.insert("scaleUnits".into(), json!(sc.units));
    // The log uses pixels per logical unit. Even valid lengths can yield infinity or round to zero.
    let valid_lengths = sc.pixel_length.is_finite() && sc.pixel_length > 0.0 && sc.logical_length.is_finite() && sc.logical_length > 0.0;
    let scale_factor = valid_lengths.then(|| sc.pixel_length / sc.logical_length).filter(|factor| factor.is_finite() && *factor > 0.0);
    m.insert("scaleFactor".into(), json!(scale_factor));
    let _ = s;
    m
}

fn feature_values(m: &mut Map<String, Value>, f: &Feature, count: Option<usize>, factor: f64) {
    if let Some(count) = count {
        m.insert("count".into(), json!(count));
    }
    m.insert("area".into(), json!(round_area(f.area * factor * factor)));
    m.insert("perimeter".into(), json!(round4(f.perimeter * factor)));
    m.insert("circularity".into(), json!(round4(f.circularity())));
    m.insert("height".into(), json!(round4(f64::from(f.bounds.height()) * factor)));
    m.insert("width".into(), json!(round4(f64::from(f.bounds.width()) * factor)));
    m.insert("grayMin".into(), json!(round4(f.gray_min)));
    m.insert("grayMax".into(), json!(round4(f.gray_max)));
    m.insert("grayMean".into(), json!(round4(f.gray_mean)));
    // Null where there is none, so that the column stays and its cell is empty.
    m.insert("grayMedian".into(), json!(f.gray_median.map(round4)));
    m.insert("integratedDensity".into(), json!(round4(f.area * f.gray_mean)));
    m.insert("histogram".into(), json!(f.histograms));
}

/// The start of Record Measurements' error when no data point is enabled for the source it records; the source's
/// name and a full stop follow (#17407).
pub const NO_DATA_POINTS: &str = "There are no measurement data points currently enabled for the ";

/// The second line of that alert.
pub const NO_DATA_POINTS_DETAIL: &str = "Data points must be set before measurements can be recorded.";

/// The name the alert gives source `source` (`selection`, `ruler` or `count`).
pub fn data_points_source_name(source: &str) -> &'static str {
    match source {
        "ruler" => "Ruler Tool",
        "count" => "Count Tool",
        _ => "Selection",
    }
}

/// Record Measurements' error for `source` with no data point enabled: the alert's two lines.
fn no_data_points(source: &str) -> String {
    format!("{NO_DATA_POINTS}{}.\n{NO_DATA_POINTS_DETAIL}", data_points_source_name(source))
}

/// Record Measurements for the Count source with no marker stored in any group: nothing to measure, nothing logged.
pub const NO_COUNT_MARKERS: &str = "no count markers to measure";

fn record(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "image.analysis.recordMeasurements";
    let d = doc(s)?;
    let source = match p.get("source").and_then(Value::as_str).unwrap_or("auto") {
        "auto" => {
            if d.selection.is_some() {
                "selection"
            } else if d.measurement.ruler.is_some() {
                "ruler"
            } else if d.measurement.count_total() > 0 {
                "count"
            } else {
                // Automatic mode requires an active selection, ruler line or count marker (#16503);
                // explicit `source: "selection"` keeps the full-canvas fallback (#933, #1184).
                return Err(EngineError::Other("no selection, ruler line or count markers to measure".into()));
            }
        }
        x @ ("selection" | "ruler" | "count") => x,
        other => return Err(bad(CMD, format!("unknown source `{other}` (auto|selection|ruler|count)"))),
    };
    // Numbered only once the rows exist, so a failed measurement does not use up a label.
    // Each source uses its own prefix and independent sequence (#16513).
    let (word, counter) = match source {
        "ruler" => ("Ruler", s.analysis.next_ruler),
        "count" => ("Count", s.analysis.next_count),
        _ => ("Measurement", s.analysis.next_measurement),
    };
    let label = format!("{word} {}", counter + 1);
    let now = p.get("dateTime").and_then(Value::as_str).map(str::to_string).unwrap_or_else(now_iso);
    let factor = d.measurement.scale.factor();
    let mut rows: Vec<Map<String, Value>> = Vec::new();
    match source {
        "selection" => {
            let needs_gray = s
                .analysis
                .data_points
                .selected
                .iter()
                .any(|key| matches!(key.as_str(), "grayMin" | "grayMax" | "grayMean" | "grayMedian" | "integratedDensity" | "histogram"));
            let histogram = s.analysis.data_points.selected.iter().any(|key| key == "histogram");
            match selection_rows(&d, s.color(), needs_gray, histogram)? {
                Some((sum, feats)) => {
                    let mut m = base_row(s, &d, source, &label, &now);
                    feature_values(&mut m, &sum, Some(feats.len()), factor);
                    rows.push(m);
                    if feats.len() > 1 {
                        for (i, f) in feats.iter().enumerate() {
                            let mut m = base_row(s, &d, source, &format!("Feature {}", i + 1), &now);
                            // Photoshop leaves Count blank on per-feature rows of a disjoint selection (#16497).
                            feature_values(&mut m, f, None, factor);
                            rows.push(m);
                        }
                    }
                }
                None => {
                    // An active selection with no pixel above the feature cutoff still logs one
                    // Selection row with Count 0 and blank geometry/gray cells (#16508).
                    let mut m = base_row(s, &d, source, &label, &now);
                    m.insert("count".into(), json!(0));
                    rows.push(m);
                }
            }
        }
        "ruler" => {
            let r = d.measurement.ruler.ok_or_else(|| EngineError::Other("no ruler line to measure".into()))?;
            let (l1, a1) = ruler_leg(r.start, r.end);
            let mut row = |label: &str, count: Option<usize>, length: f64, angle: f64| {
                let mut m = base_row(s, &d, source, label, &now);
                if let Some(count) = count {
                    m.insert("count".into(), json!(count));
                }
                m.insert("length".into(), json!(round4(length * factor)));
                // Protractor rows report six decimal places (#16511). A single line keeps the readout's precision.
                let angle = if r.protractor.is_some() { (angle * 1_000_000.0).round() / 1_000_000.0 } else { round4(angle) };
                m.insert("angle".into(), json!(angle));
                rows.push(m);
            };
            if let Some(end) = r.protractor {
                let (l2, a2) = ruler_leg(r.start, end);
                // Sum before scaling and rounding. Each leg keeps its signed direction (#16511).
                row(&label, Some(2), l1 + l2, included_angle_degrees(a1, a2));
                row(&format!("{label} - Feature 1"), None, l1, a1.to_degrees());
                row(&format!("{label} - Feature 2"), None, l2, a2.to_degrees());
            } else {
                row(&label, Some(1), l1, a1.to_degrees());
            }
        }
        _ => {
            if d.measurement.count_total() == 0 {
                return Err(EngineError::Other(NO_COUNT_MARKERS.into()));
            }
            let mut m = base_row(s, &d, source, &label, &now);
            // Measurement Log records only markers in visible Count groups; total marker count
            // still includes hidden groups (#16512).
            let visible: usize = d.measurement.count_groups.iter().filter(|g| g.visible).map(|g| g.points.len()).sum();
            m.insert("count".into(), json!(visible));
            rows.push(m);
        }
    }
    // No data point enabled for the source: the reference application's alert, and nothing is recorded (no
    // empty row, no label number used up, #17407).
    let keep = s.analysis.data_points.of(source);
    for row in &mut rows {
        row.retain(|key, _| keep.contains(&key.as_str()));
    }
    if rows.iter().all(Map::is_empty) {
        return Err(EngineError::Other(no_data_points(source)));
    }
    // Every enabled data point of the source is a deleted column: the rows would show nothing, so nothing is recorded.
    let deleted = removed_columns(s.prefs());
    if rows.iter().all(|row| row.keys().all(|key| deleted.contains(&key.as_str()))) {
        return Err(EngineError::Other(
            "every data point of this source is a deleted column of the Measurement Log: restore one with measurementLog.restoreColumns".into(),
        ));
    }
    match source {
        "ruler" => s.analysis.next_ruler += 1,
        "count" => s.analysis.next_count += 1,
        _ => s.analysis.next_measurement += 1,
    }
    // The new rows are the appended suffix: a fragmented selection makes many rows, and
    // matching each against the whole log by id was quadratic.
    let first_new = s.analysis.log.len();
    if first_new == 0 {
        s.analysis.last_number = 0;
    }
    let rgb = d.mode == ColorMode::Rgb;
    for m in rows {
        s.analysis.next_row += 1;
        s.analysis.last_number += 1;
        s.analysis.log.push(LogRow { id: s.analysis.next_row, number: s.analysis.last_number, values: m, rgb });
    }
    let new = &s.analysis.log[first_new..];
    Ok(json!({"source": source, "rows": rows_without(new, &removed_columns(s.prefs()))}))
}

/// `rows` as the automation commands report them: a deleted column's values are left out, as they are from the panel
/// and the export.
fn rows_without(rows: &[LogRow], removed: &[&'static str]) -> Vec<Value> {
    rows.iter()
        .map(|r| {
            let mut row = json!(r);
            if let Some(values) = row.get_mut("values").and_then(Value::as_object_mut) {
                values.retain(|key, _| !removed.iter().any(|k| k == key));
            }
            row
        })
        .collect()
}

fn log_list(s: &mut Session, _p: &Value) -> Result<Value> {
    let removed = removed_columns(s.prefs());
    let columns = shown_log_columns(&s.analysis.log, &s.analysis.data_points, &removed);
    Ok(json!({"rows": rows_without(&s.analysis.log, &removed), "columns": columns}))
}

/// The log's columns in Photoshop's order: one per data point enabled in Select Data Points, so a log with one
/// selection row also has Length and Angle (their cells empty), plus any column a row has a value for (a data point
/// switched off after recording keeps its column). A log with no rows has no columns.
pub fn log_columns(rows: &[LogRow], points: &DataPoints) -> Vec<&'static str> {
    if rows.is_empty() {
        return Vec::new();
    }
    COLUMNS.iter().map(|c| c.0).filter(|k| points.contains(k) || rows.iter().any(|r| r.values.contains_key(*k))).collect()
}

/// The columns deleted from the Measurement Log (`Preferences::measurement_log`), as `COLUMNS` keys in `COLUMNS`
/// order. A key the log does not know is left out.
pub fn removed_columns(prefs: &crate::prefs::Preferences) -> Vec<&'static str> {
    let held = &prefs.measurement_log.removed_columns;
    COLUMNS.iter().map(|c| c.0).filter(|k| held.iter().any(|h| h == k)).collect()
}

/// The columns the log shows and exports: [`log_columns`] without the deleted ones. Select Data Points is not
/// changed by a delete, so a deleted column stays away for new rows too.
pub fn shown_log_columns(rows: &[LogRow], points: &DataPoints, removed: &[&str]) -> Vec<&'static str> {
    log_columns(rows, points).into_iter().filter(|k| !removed.contains(k)).collect()
}

/// The `columns` param of the column commands: known `COLUMNS` keys, each once. An optional param that is `null` is as
/// good as left out.
fn columns_param(cmd: &str, p: &Value, required: bool) -> Result<Option<Vec<&'static str>>> {
    let Some(given) = p.get("columns").filter(|v| required || !v.is_null()) else {
        return if required { Err(bad(cmd, "pass `columns`: [keys]")) } else { Ok(None) };
    };
    let Some(given) = given.as_array() else { return Err(bad(cmd, "`columns` must be an array of column keys")) };
    if required && given.is_empty() {
        return Err(bad(cmd, "`columns` is empty"));
    }
    let mut keys: Vec<&'static str> = Vec::new();
    for v in given {
        let Some(name) = v.as_str() else { return Err(bad(cmd, "`columns` must hold column keys (strings)")) };
        let Some(key) = COLUMNS.iter().map(|c| c.0).find(|k| *k == name) else {
            return Err(bad(cmd, format!("unknown column `{name}`")));
        };
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    Ok(Some(keys))
}

fn store_removed(s: &mut Session, removed: &[&'static str]) {
    // A key this build does not know (written by a newer one) stays where it is.
    s.edit_prefs(|prefs| {
        let held = &mut prefs.measurement_log.removed_columns;
        held.retain(|h| !COLUMNS.iter().any(|c| c.0 == h));
        held.extend(removed.iter().map(|k| (*k).to_string()));
    });
}

/// Deletes columns from the log: they are hidden now, for new rows, in the list and in the export, and after a restart
/// where the session has a settings store.
/// The recorded values and Select Data Points stay as they are.
fn log_remove_columns(s: &mut Session, p: &Value) -> Result<Value> {
    let keys = columns_param("measurementLog.removeColumns", p, true)?.unwrap_or_default();
    let mut removed = removed_columns(s.prefs());
    for key in &keys {
        if !removed.contains(key) {
            *s.analysis.column_removals.entry(key).or_default() += 1;
        }
    }
    removed.extend(keys);
    let removed: Vec<&'static str> = COLUMNS.iter().map(|c| c.0).filter(|k| removed.contains(k)).collect();
    store_removed(s, &removed);
    Ok(json!({"removed": removed}))
}

/// Brings deleted columns back: the given ones, or all of them.
fn log_restore_columns(s: &mut Session, p: &Value) -> Result<Value> {
    let keys = columns_param("measurementLog.restoreColumns", p, false)?;
    let removed: Vec<&'static str> = match keys {
        Some(keys) => removed_columns(s.prefs()).into_iter().filter(|k| !keys.contains(k)).collect(),
        None => Vec::new(),
    };
    store_removed(s, &removed);
    Ok(json!({"removed": removed}))
}

fn ids_param(p: &Value) -> Option<Vec<u64>> {
    p.get("rows").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_u64).collect())
}

fn log_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let before = s.analysis.log.len();
    match ids_param(p) {
        Some(ids) => s.analysis.log.retain(|r| !ids.contains(&r.id)),
        None if p.get("all").and_then(Value::as_bool) == Some(true) => s.analysis.log.clear(),
        None => return Err(bad("measurementLog.delete", "pass `rows`: [ids] or `all`: true")),
    }
    Ok(json!({"deleted": before - s.analysis.log.len(), "remaining": s.analysis.log.len()}))
}

/// A text cell of an exported log. One that a spreadsheet would read as a formula gets a leading apostrophe (OWASP CSV
/// injection); plain numbers in text keep their sign.
fn text_field(s: &str) -> String {
    // Leading spaces do not hide it: a spreadsheet that trims them still reads a formula.
    let t = s.trim_start_matches(' ');
    let formula =
        t.starts_with(['=', '@', '\t', '\r', '\n', '\u{ff1d}', '\u{ff20}']) || (t.starts_with(['+', '-', '\u{ff0b}', '\u{ff0d}']) && t.parse::<f64>().is_err());
    if formula { format!("'{s}") } else { s.to_owned() }
}

/// A cell's plain value, before the quotes of the format it is exported in.
fn plain_field(v: &Value) -> String {
    match v {
        Value::String(s) => text_field(s),
        // A histogram: each channel's levels separated by spaces, the channels by semicolons.
        Value::Array(a) if !a.is_empty() && a.iter().all(Value::is_array) => a
            .iter()
            .map(|c| c.as_array().map_or_else(String::new, |c| c.iter().map(Value::to_string).collect::<Vec<_>>().join(" ")))
            .collect::<Vec<_>>()
            .join("; "),
        Value::Array(a) => a.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(" "),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn csv_field(v: &Value) -> String {
    let s = plain_field(v);
    if s.contains([',', '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s }
}

/// The log (or the given rows) as CSV with Photoshop's column headers, the columns [`log_columns`] gives, so the ones the
/// user deleted from the panel included; `measurementLog.export` leaves those out ([`shown_log_columns`]).
pub fn log_csv(rows: &[LogRow], points: &DataPoints) -> String {
    log_csv_columns(rows, &log_columns(rows, points))
}

/// `rows` as CSV with the columns `cols`, in that order.
fn log_csv_columns(rows: &[LogRow], cols: &[&str]) -> String {
    let mut out = String::new();
    out.push_str(&cols.iter().map(|k| COLUMNS.iter().find(|c| c.0 == *k).map_or(*k, |c| c.1)).collect::<Vec<_>>().join(","));
    out.push('\n');
    for r in rows {
        let row = cols.iter().map(|k| r.values.get(*k).map(csv_field).unwrap_or_default()).collect::<Vec<_>>().join(",");
        // One empty cell alone would be a blank line, which readers skip.
        out.push_str(if row.is_empty() && !cols.is_empty() { "\"\"" } else { &row });
        out.push('\n');
    }
    out
}

/// A log exported as tab-delimited text ([`log_text`]).
pub struct LogText {
    /// The file's text ([`log_text_file`] gives its bytes).
    pub text: String,
    /// The histogram files the text names, for a folder of their own: name and content, in export order.
    pub histograms: Vec<(String, String)>,
}

/// The bytes of an exported text file: UTF-16, little endian, with a byte order mark.
pub fn log_text_file(text: &str) -> Vec<u8> {
    std::iter::once(0xfeff).chain(text.encode_utf16()).flat_map(u16::to_le_bytes).collect()
}

/// A recorded UTC time as local time with its offset; any other text as it is.
fn local_time(utc: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(utc)
        .map_or_else(|_| utc.to_owned(), |time| time.with_timezone(&chrono::Local).format("%Y-%m-%dT%H:%M:%S%:z").to_string())
}

/// The log (or the given rows) as the reference application exports it (#30804): tab-delimited, a header line, every value in
/// double quotes and nothing for an empty cell. Numbers have six decimals after `decimal`. The histogram
/// of an RGB document is a file of its own, one line of 256 counts per channel; its cell holds the file's name. Those of other
/// documents were not measured and stay in the cell, as [`log_csv`] writes them.
pub fn log_text(rows: &[LogRow], points: &DataPoints, decimal: char) -> LogText {
    log_text_columns(rows, &log_columns(rows, points), decimal)
}

/// `rows` as [`log_text`] writes them, with the columns `cols`, in that order.
fn log_text_columns(rows: &[LogRow], cols: &[&str], decimal: char) -> LogText {
    let mark = |number: &str| number.replace('.', decimal.encode_utf8(&mut [0; 4]));
    let quoted = |value: &str| if value.is_empty() { String::new() } else { format!("\"{}\"", value.replace('"', "\"\"")) };
    let mut histograms: Vec<(String, String)> = Vec::new();
    let mut text = cols.iter().map(|k| quoted(COLUMNS.iter().find(|c| c.0 == *k).map_or(*k, |c| c.1))).collect::<Vec<_>>().join("\t");
    text.push_str("\r\n");
    for row in rows {
        let cells = cols.iter().map(|key| {
            let value = match (*key, row.values.get(*key).unwrap_or(&Value::Null)) {
                ("dateTime", Value::String(time)) => text_field(&local_time(time)),
                // As [`MeasurementScale::describe`] writes it: the two lengths, then the unit's name.
                ("scale", Value::String(scale)) => {
                    match scale.split_once(" pixels = ").map(|(pixels, rest)| (pixels, rest.split_once(' ').unwrap_or((rest, "")))) {
                        Some((pixels, (length, unit))) => format!("{} pixel(s) = {} {unit}", mark(pixels), mark(length)),
                        None => text_field(scale),
                    }
                }
                ("histogram", Value::Array(channels)) if row.rgb => {
                    let line = |channel: &Value| channel.as_array().map_or_else(String::new, |c| c.iter().map(Value::to_string).collect::<Vec<_>>().join(","));
                    let name = format!("Histogram-{}.csv", histograms.len() + 1);
                    histograms.push((name.clone(), channels.iter().map(|channel| line(channel) + "\n").collect()));
                    name
                }
                ("count", value) => plain_field(value),
                (_, Value::Number(number)) => number.as_f64().map_or_else(String::new, |number| mark(&format!("{number:.6}"))),
                (_, value) => plain_field(value),
            };
            quoted(&value)
        });
        let line = cells.collect::<Vec<_>>().join("\t");
        // One empty cell alone would be a blank line, which readers skip.
        text.push_str(if line.is_empty() && !cols.is_empty() { "\"\"" } else { &line });
        text.push_str("\r\n");
    }
    LogText { text, histograms }
}

fn log_export(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "measurementLog.export";
    let text = match p.get("format") {
        None | Some(Value::Null) => false,
        Some(Value::String(format)) if format == "csv" => false,
        Some(Value::String(format)) if format == "text" => true,
        Some(other) => return Err(bad(CMD, format!("unknown format {other} (csv|text)"))),
    };
    let rows: Vec<LogRow> = match ids_param(p) {
        // In the order given, which is the order the panel shows them in; an unknown or repeated id is skipped.
        Some(ids) => {
            let by_id: std::collections::HashMap<u64, &LogRow> = s.analysis.log.iter().map(|r| (r.id, r)).collect();
            let mut seen = std::collections::HashSet::new();
            ids.iter().filter(|id| seen.insert(**id)).filter_map(|id| by_id.get(id).map(|r| (*r).clone())).collect()
        }
        None => s.analysis.log.clone(),
    };
    let columns = shown_log_columns(&rows, &s.analysis.data_points, &removed_columns(s.prefs()));
    // A file of empty lines is no export: say so instead of reporting rows written.
    if columns.is_empty() && !rows.is_empty() {
        return Err(bad(CMD, "none of the rows has a column that is not deleted: restore one with measurementLog.restoreColumns first"));
    }
    if text {
        if p.get("path").is_some_and(|path| !path.is_null()) {
            return Err(bad(CMD, "the text format is returned, not written: leave out `path`"));
        }
        let decimal = match p.get("decimal") {
            None | Some(Value::Null) => '.',
            Some(Value::String(mark)) if mark == "." => '.',
            Some(Value::String(mark)) if mark == "," => ',',
            Some(other) => return Err(bad(CMD, format!("unknown decimal {other} (\".\" or \",\")"))),
        };
        let LogText { text, histograms } = log_text_columns(&rows, &columns, decimal);
        let histograms: Vec<Value> = histograms.into_iter().map(|(name, csv)| json!({"name": name, "csv": csv})).collect();
        return Ok(json!({"text": text, "histograms": histograms, "rows": rows.len()}));
    }
    let csv = log_csv_columns(&rows, &columns);
    match p.get("path").and_then(Value::as_str) {
        Some(path) => {
            crate::file_cmds::write_file(path, csv.as_bytes())?;
            Ok(json!({"path": path, "rows": rows.len()}))
        }
        None => Ok(json!({"csv": csv, "rows": rows.len()})),
    }
}

// ------------------------------------------------------------------ scale marker

/// Keep the headless default near a fifth of the image width, expressed in scale steps.
fn nice_length(d: &Document) -> f64 {
    let target = f64::from(d.size.width) / 5.0 / d.measurement.scale.pixel_length;
    let e = 10f64.powf(target.log10().floor());
    [5.0, 2.0, 1.0].into_iter().map(|m| m * e).find(|v| *v <= target).unwrap_or(e)
}

/// The shortest image a scale bar fits: four times a 2 px bar (#932). The bar is at least 4 px tall
/// from 16 px of image height; below that the quarter-height cap wins (#16547).
const MIN_SCALE_MARKER_HEIGHT: f64 = 8.0;

/// The name of the layer group Place Scale Marker builds.
pub const SCALE_MARKER_GROUP: &str = "Measurement Scale Marker";

/// The scale marker groups of `d`, at any depth, outermost first: the groups named [`SCALE_MARKER_GROUP`].
pub fn scale_marker_groups(d: &Document) -> Vec<LayerId> {
    d.walk().into_iter().filter(|(_, _, l)| l.is_group() && l.name == SCALE_MARKER_GROUP).map(|(_, _, l)| l.id).collect()
}

/// Whether `d` holds a scale marker, so placing another asks whether to remove it (#16519).
pub fn has_scale_marker(d: &Document) -> bool {
    !scale_marker_groups(d).is_empty()
}

fn place_scale_marker(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "image.analysis.placeScaleMarker";
    let d = doc(s)?;
    // What happens to the markers already placed: kept (the default, so older requests still append) or removed in
    // the same History step as the new one is placed (#16519).
    let remove_existing = match p.get("existing") {
        None | Some(Value::Null) => false,
        Some(Value::String(v)) if v == "keep" => false,
        Some(Value::String(v)) if v == "remove" => true,
        Some(o) => return Err(bad(CMD, format!("existing `{o}` (keep|remove)"))),
    };
    let sc = d.measurement.scale.clone();
    let length = match p.get("length") {
        None | Some(Value::Null) => nice_length(&d),
        Some(value) => value.as_f64().ok_or_else(|| bad(CMD, "length must be a number"))?,
    };
    let px = length * sc.pixel_length;
    let logical = length * sc.logical_length;
    if !(length > 0.0 && px > 0.0 && px.is_finite() && logical > 0.0 && logical.is_finite()) {
        return Err(bad(CMD, "length must give positive, finite pixel and logical lengths"));
    }
    let (w, h) = (f64::from(d.size.width), f64::from(d.size.height));
    // The bar is at most a quarter of the image, so an image under `MIN_SCALE_MARKER_HEIGHT` has no
    // room for even a 2 px bar (and would invert the height clamp below, which panics) (#932).
    if h < MIN_SCALE_MARKER_HEIGHT {
        return Err(bad(CMD, format!("the image is {h} px tall; a scale marker needs at least {MIN_SCALE_MARKER_HEIGHT} px")));
    }
    let font_size = p.get("fontSize").and_then(Value::as_f64).unwrap_or(12.0).clamp(1.0, 1000.0);
    let font = p.get("font").and_then(Value::as_str).map(str::to_string);
    let show_text = p.get("displayText").and_then(Value::as_bool).unwrap_or(true);
    let text_top = match p.get("textPosition").and_then(Value::as_str).unwrap_or("bottom") {
        "top" => true,
        "bottom" => false,
        o => return Err(bad(CMD, format!("textPosition `{o}` (top|bottom)"))),
    };
    let rgb: [f32; 3] = match p.get("color").and_then(Value::as_str).unwrap_or("black") {
        "black" => [0.0, 0.0, 0.0],
        "white" => [1.0, 1.0, 1.0],
        o => return Err(bad(CMD, format!("color `{o}` (black|white)"))),
    };
    // Bottom-left with a margin; the text sits under (or over) the bar.
    // 5% of the width in from the left and of the height up from the bottom (#16547).
    let (margin_x, margin_y) = ((w * 0.05).round().max(2.0), (h * 0.05).round().max(2.0));
    // `fontSize` is in points; `type.create` renders it at resolution/72 px per point, so lay out
    // the bar and label in those pixels (at 300 ppi, 12 pt is 50 px) (#5754).
    let dpi = f64::from(d.resolution_dpi);
    let font_px = font_size * if dpi.is_finite() && dpi > 0.0 { dpi / 72.0 } else { 1.0 };
    // At least 4 px tall (as the reference draws it for a 4 pt caption), at most a quarter of the
    // image: in an image under 16 px tall the cap wins over the 4 px floor (#16547).
    let bar_h = (font_px / 4.0).round().max(4.0).min(h / 4.0);
    // The block under the bar: the reference leaves 9 px below the bar of a 4 px caption (#16547).
    let text_h = if show_text { font_px * 2.25 } else { 0.0 };
    // Keep the bar on the canvas when the text under it doesn't fit; the label is clipped instead (#932).
    let bar_y = if text_top { h - margin_y - bar_h } else { h - margin_y - bar_h - text_h }.max(0.0);
    // Keep the left margin unless it would put the entire marker outside a narrow canvas.
    // Clip the graphic to the canvas and give it at least one opaque pixel of width.
    let bar_x = if margin_x < w { margin_x } else { 0.0 };
    let visible = px.max(1.0).min(w - bar_x);
    // Avoid a spurious partial column when multiplication lands just off an integer pixel.
    let nearest = visible.round();
    let visible = if (visible - nearest).abs() <= 1e-9 { nearest } else { visible };
    let bar = Rect::new(bar_x as i32, bar_y.round() as i32, (bar_x + visible.ceil()) as i32, (bar_y + bar_h).round() as i32);
    // Round the requested measurement to 15 significant digits to suppress multiplication noise.
    let caption_length = format!("{logical:.14e}").parse::<f64>().ok().filter(|v| v.is_finite()).unwrap_or(logical);
    let label = format!("{caption_length} {}", sc.units);
    compound(s, "Place Measurement Scale Marker", |s| {
        let fmt = doc(s)?.pixel_format();
        let (bar_id, group_id, removed) = s.edit("Place Measurement Scale Marker", |doc, active| {
            // Outermost first: a marker nested in another goes with it, and is reported too.
            let removed: Vec<u64> = if remove_existing {
                let markers = scale_marker_groups(doc);
                // Layers clipped to a removed marker are released, as Delete Layer does.
                let before = crate::clip_group::Before::read(doc, &markers);
                for &id in &markers {
                    doc.remove(id);
                }
                crate::clip_group::settle(doc, &[], &before, false);
                markers.into_iter().filter(|&id| doc.layer(id).is_none()).map(|id| id.0).collect()
            } else {
                Vec::new()
            };
            let mut l = Layer::raster("Marker Graphic", fmt);
            if let Some(surf) = l.surface_mut() {
                let color = |alpha| photocraft_raster::from_rgba(&fmt, [rgb[0], rgb[1], rgb[2], alpha]);
                surf.fill_rect(bar, &color(1.0));
                if visible.fract() > 0.0 {
                    let end = Rect::new(bar.x1 - 1, bar.y0, bar.x1, bar.y1);
                    surf.fill_rect(end, &color(visible.fract() as f32));
                }
            }
            let id = l.id;
            let group = Layer::group(SCALE_MARKER_GROUP, vec![l]);
            let group_id = group.id;
            doc.layers.push(group);
            *active = Some(id);
            // The reference drops the selection when the marker is placed, in the same step (#25873).
            doc.selection = None;
            Ok((id, group_id, removed))
        })?;
        let mut text_layer = Value::Null;
        if show_text {
            // Under the bar the baseline sits in the room reserved above (`text_h`), a quarter of the
            // caption size above the bottom margin, as it did before that room grew (#16547).
            // When that room does not fit and the bar was pulled up to the top, the baseline goes no lower than
            // where the measured placement puts it in a full-size image (a quarter caption above the bottom
            // margin), and never above the old place just under the bar, so the caption stays on the canvas.
            let under = (f64::from(bar.y1) + font_px * 2.0).min((h - margin_y - font_px * 0.25).max(f64::from(bar.y1) + font_px));
            let baseline = if text_top { f64::from(bar.y0) - font_px * 0.3 } else { under };
            let mut tp = json!({"x": bar.x0, "y": baseline, "text": label, "size": font_size, "color": [rgb[0], rgb[1], rgb[2], 1.0], "name": label});
            if let Some(f) = &font {
                tp["font"] = json!(f);
            }
            text_layer = s.execute("type.create", tp)?["layer"].clone();
        }
        // The group is the active layer once the marker is placed, with or without the text (the text layer
        // `type.create` made active is inside it).
        s.select_layer(group_id)?;
        let group = Some(group_id.0);
        Ok(
            json!({"group": group, "bar": bar_id.0, "text": text_layer, "barRect": [bar.x0, bar.y0, bar.x1, bar.y1], "pixels": px, "label": label, "removed": removed}),
        )
    })
}

// ------------------------------------------------------------------ info

fn analysis_info(s: &mut Session, _p: &Value) -> Result<Value> {
    let d = doc(s)?;
    let m = &d.measurement;
    Ok(json!({
        "scale": scale_json(&m.scale),
        "ruler": m.ruler.map(|r| json!({"start": r.start, "end": r.end, "protractor": r.protractor, "info": ruler_info(&r, &m.scale)})),
        "count": count_json(&d),
        "notes": d.notes.len(),
        "logRows": s.analysis.log.len(),
    }))
}

macro_rules! spec {
    ($id:literal, $label:literal, [$($m:literal),*], $params:literal, $en:expr, $run:expr, $journal:expr) => {
        CommandSpec { id: $id, label: $label, menu: &[$($m),*], shortcut: None, params: $params, enabled: $en, run: $run, journal: $journal }
    };
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "image.analysis.setMeasurementScale",
            "Set Measurement Scale…",
            ["Image", "Analysis"],
            r##"{"preset":"default|custom"="custom","pixelLength":px,"logicalLength":number,"units":str (e.g. "mm")} (no params: read the scale)"##,
            has_doc,
            set_scale,
            true
        ),
        spec!(
            "image.analysis.selectDataPoints",
            "Select Data Points…",
            ["Image", "Analysis"],
            r##"{"selection":[keys]|{key:bool}?,"ruler":[keys]|{key:bool}?,"count":[keys]|{key:bool}?,"reset":bool=false} (keys: label,dateTime,document,source,scale,scaleUnits,scaleFactor,count,area,perimeter,circularity,height,width,grayMin,grayMax,grayMean,grayMedian,integratedDensity,histogram,length,angle)"##,
            always,
            select_data_points,
            true
        ),
        spec!(
            "image.analysis.recordMeasurements",
            "Record Measurements",
            ["Image", "Analysis"],
            r##"{"source":"auto|selection|ruler|count"="auto","dateTime":str? (defaults to current UTC time on desktop or an empty string on the web)} → appended Measurement Log rows (deleted columns' values are left out of the reply) (protractor: summary and both legs, selection: summary + one row per feature)"##,
            has_doc,
            record,
            true
        ),
        spec!(
            "image.analysis.rulerTool",
            "Ruler Tool",
            ["Image", "Analysis"],
            r##"{"start":[x,y],"end":[x,y],"protractor":[x,y]|null?,"clear":bool=false} (no params: read) → X/Y/W/H/angle/L1/L2"##,
            has_doc,
            ruler_tool,
            true
        ),
        spec!(
            "image.analysis.countTool",
            "Count Tool",
            ["Image", "Analysis"],
            r##"{} → count groups and markers (edit with count.*)"##,
            has_doc,
            count_tool,
            false
        ),
        spec!(
            "image.analysis.placeScaleMarker",
            "Place Scale Marker…",
            ["Image", "Analysis"],
            r##"{"length":multiple of the measurement scale (default: a bar near one fifth of the canvas width),"font":str?,"fontSize":pt=12,"displayText":bool=true,"textPosition":"top|bottom"="bottom","color":"black|white"="black","existing":"keep|remove"="keep"} (requested pixels = length × pixelLength; the graphic is at least 1 px wide and clips to the canvas; the caption uses length × logicalLength rounded for display; existing: what happens to the scale markers already in the document, kept or removed in the same step; → removed: their group ids)"##,
            has_scale_marker_mode,
            place_scale_marker,
            true
        ),
        spec!(
            "image.analysis.straightenLayer",
            "Straighten Layer",
            [],
            r##"{"crop":bool=(active layer is the Background)} (rotates so the ruler line is level; crop = rotate the canvas and crop to the image; off for the Background, two or more selected layers, a group, Lock All and Lock Position, and a hidden target layer answers "Could not straighten the layer because the target layer is hidden." with nothing changed (#12033))"##,
            has_straightenable_layer,
            straighten,
            true
        ),
        spec!("image.analysis.info", "Analysis Info", [], r##"{} → scale, ruler readout, count groups, note and log counts"##, has_doc, analysis_info, false),
        spec!("count.add", "Add Count", [], r##"{"x":px,"y":px,"group":index?}"##, has_doc, count_add, true),
        spec!(
            "count.remove",
            "Remove Count",
            [],
            r##"{"index":n?,"group":index?,"x":px?,"y":px?,"radius":px=6} (pass index or x and y. Radius applies to position lookup.)"##,
            has_doc,
            count_remove,
            true
        ),
        spec!(
            "count.move",
            "Move Count",
            [],
            r##"{"index":n?,"group":index?,"x":px?,"y":px?,"radius":px=6,"to":[x,y]} (pass index or x and y. Radius applies to position lookup.)"##,
            has_doc,
            count_move,
            true
        ),
        spec!("count.clear", "Clear Count", [], r##"{"group":index|"all"=active}"##, has_doc, count_clear, true),
        spec!("count.newGroup", "New Count Group", [], r##"{"name":str?,"color":"#rrggbb"|[r,g,b]?}"##, has_doc, count_new_group, true),
        spec!("count.deleteGroup", "Delete Count Group", [], r##"{"group":index=active}"##, has_doc, count_delete_group, true),
        spec!(
            "count.setGroup",
            "Count Group Options",
            [],
            r##"{"group":index=active,"name":str?,"color":"#rrggbb"|[r,g,b]?,"markerSize":1..10?,"labelSize":8..72?,"visible":bool?,"active":bool?} (in a document without a group, a color or size makes the first one, unless it keeps PSD count data that isn't loaded)"##,
            has_doc,
            count_set_group,
            true
        ),
        spec!(
            "measurementLog.list",
            "Measurement Log",
            [],
            r##"{} → rows and columns (deleted columns' values are left out of the rows)"##,
            always,
            log_list,
            false
        ),
        spec!(
            "measurementLog.delete",
            "Delete Measurements",
            [],
            r##"{"rows":[ids]?,"all":bool?} (give rows or all:true; a rows array takes precedence) → {deleted,remaining}"##,
            has_log,
            log_delete,
            true
        ),
        spec!(
            "measurementLog.removeColumns",
            "Delete Measurement Log Columns",
            [],
            r##"{"columns":[keys]} (COLUMNS keys; hidden in the log, measurementLog.list and the export until restored, kept in the preferences where the session has a settings store, for the session otherwise) → {removed}"##,
            always,
            log_remove_columns,
            true
        ),
        spec!(
            "measurementLog.restoreColumns",
            "Restore Measurement Log Columns",
            [],
            r##"{"columns":[keys]?} (omitted → every deleted column) → {removed}"##,
            always,
            log_restore_columns,
            true
        ),
        spec!(
            "measurementLog.export",
            "Export Measurements…",
            [],
            r##"{"path":str? (CSV file; omitted → returns the text),"rows":[ids]? (exported in the order given, so an agent that sorts passes its order; unknown or repeated ids are skipped; omitted → every row in record order),"format":"csv"|"text"="csv" (text: tab-delimited, with its histogram files; returned only),"decimal":"."|","="." (text)} (deleted columns are left out; refused while none of the rows has a column that is not deleted)"##,
            always,
            log_export,
            true
        ),
    ]
}

#[cfg(test)]
#[path = "analysis_straighten_enabled_tests.rs"]
mod analysis_straighten_enabled_tests;
#[cfg(test)]
#[path = "analysis_straighten_selection_tests.rs"]
mod analysis_straighten_selection_tests;
#[cfg(test)]
mod data_points_empty_set_tests;

#[cfg(test)]
mod area_rounding_tests;
#[cfg(test)]
mod data_points_one_list_tests;
#[cfg(test)]
mod float_median_tests;
#[cfg(test)]
mod median_odd_count_tests;
#[cfg(test)]
mod record_empty_source_tests;
#[cfg(test)]
mod record_no_data_points_tests;
#[cfg(test)]
mod scale_history_names_tests;
#[cfg(test)]
mod scale_marker_bar_tests;
#[cfg(test)]
mod scale_marker_existing_tests;
#[cfg(test)]
mod scale_marker_length_tests;
#[cfg(test)]
mod scale_marker_names_tests;
#[cfg(test)]
mod scale_marker_selection_tests;

#[cfg(test)]
#[path = "analysis_cmds/grayscale_density_tests.rs"]
mod grayscale_density_tests;
#[cfg(test)]
mod scale_marker_modes_tests;
#[cfg(test)]
mod tests;
