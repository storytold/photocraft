//! Opening an SVG asks for its size first (#8910): an SVG has no pixel size of its own, so a
//! small icon would otherwise open small. Width and Height start at the drawing's own size and
//! keep its proportions; OK opens the drawing scaled to them, its shapes still shapes, so it stays
//! sharp at any size.
//!
//! Only files picked in File › Open or dropped on the window ask. `file.open {"path"}` from a
//! script or agent never opens a dialog: it opens at the drawing's own size, or at `"svgScale"` ×
//! it. The drawing's size is read in a background job, like the open itself, so a large file
//! doesn't hold up the window. The dialog is a hosted parameter dialog ([`KEY`]), so `ui.inspect`,
//! `ui.dialog.set` and `ui.dialog.confirm` drive it. Its file and the size read from it are fixed
//! when it opens: automation sets only Width and Height. One dialog is open at a time; the other
//! SVGs of a pick or drop wait their turn.
//!
//! OK opens only the version of the file whose size was read: a file that changed meanwhile is
//! read again and asks again. Other files in a tab drop can open while the SVG waits. Once
//! confirmed, it joins them in drop order by the surviving neighbours ([`DropSlot`]).

use craft::ui::contract::Bind;
use craft::ui::dialog::{DialogId, dialog_id};
use craft::ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use photocraft_engine::jobs::{OpenSource, SourceFingerprint};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params::{self, ParamFamily};

/// The Open SVG dialog's key. It is no command: OK is judged for automation as `file.open` of its file
/// ([`command`]).
pub const KEY: &str = "file.open.svg";
/// Default opening resolution in pixels/inch (#30190).
pub const DEFAULT_RESOLUTION: f64 = 300.0;
/// One SVG unit is 1/72 inch, so natural size = `svg_size * resolution / 72`.
const BASE_RESOLUTION: f64 = 72.0;
/// Largest Width or Height the dialog accepts in pixels (#30190).
pub const MAX_DIALOG_SIDE: f64 = 32_000.0;
/// Resolution limits in pixels/inch (#30190).
pub const MIN_RESOLUTION: f64 = 1.0;
pub const MAX_RESOLUTION: f64 = 29_999.999;
/// The drawing's own size in px (at 72 ppi) and current physical size in inches, kept in the
/// dialog's values beside Width, Height and Resolution. Automation can't set them: they are no row.
const NATURAL_WIDTH: &str = "naturalWidth";
const NATURAL_HEIGHT: &str = "naturalHeight";
const PHYS_WIDTH: &str = "physWidth";
const PHYS_HEIGHT: &str = "physHeight";
/// The job that reads a drawing's size before the dialog opens.
pub const MEASURE_JOB: &str = "file.open.svgSize";

/// A dropped SVG's place in its set, kept through the size read and dialog until it opens.
pub type DropSlot = crate::jobs_ui::OpenOrder;

/// An SVG whose size is being read: the job, the file, the tab slot it was dropped on, and
/// whether it is read again because the file changed while the dialog was open.
pub struct Measure {
    pub job: photocraft_engine::jobs::JobId,
    pub path: String,
    pub slot: Option<DropSlot>,
    pub changed: bool,
}

/// A file's version as the dialog keeps it.
fn stamp(source: &SourceFingerprint) -> String {
    format!("{source:?}")
}

/// The version of the file at `path` now.
fn version(path: &str) -> photocraft_engine::Result<SourceFingerprint> {
    SourceFingerprint::of(&OpenSource::Path(path.to_string()))
}

fn changed_message() -> String {
    tl!("The file changed on disk. Check the size again.").to_string()
}

fn dialog_open(app: &PhotocraftApp) -> bool {
    app.framework.dialogs.stack().contains(dialog_id(KEY))
}

/// The sets with an SVG still waiting: its size being read, its dialog queued or open.
pub(crate) fn waiting_batches(app: &PhotocraftApp) -> Vec<u64> {
    let open = dialog_open(app).then(|| params::captured(app, KEY)).and_then(|captured| captured.get("slot").and_then(|v| DropSlot::deserialize(v).ok()));
    app.svg_measures.iter().filter_map(|m| m.slot).chain(app.svg_waiting.iter().filter_map(|w| w.slot)).chain(open).map(|o| o.batch).collect()
}

/// Whether `path` has an `.svg` or `.svgz` extension.
pub fn is_svg_path(path: &str) -> bool {
    std::path::Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("svg") || e.eq_ignore_ascii_case("svgz"))
}

/// Does opening the file at `path` from File › Open, startup or a drop ask for its size?
pub fn asks(path: &str) -> bool {
    cfg!(not(target_arch = "wasm32")) && is_svg_path(path)
}

/// Ask for the size and resolution of the SVG at `path` (its tab going to `slot`), then open it.
/// An SVG that is already open asks again and opens a second document (#30190). With background
/// jobs on, the drawing's size is read on a worker and the dialog opens when it lands
/// ([`on_measure_event`]).
#[cfg(not(target_arch = "wasm32"))]
pub fn ask(app: &mut PhotocraftApp, path: &str, slot: Option<DropSlot>) -> Result<(), String> {
    measure(app, path, slot, false)
}

/// Read the drawing's size, then open the dialog; `changed`: say the file changed.
#[cfg(not(target_arch = "wasm32"))]
fn measure(app: &mut PhotocraftApp, path: &str, slot: Option<DropSlot>, changed: bool) -> Result<(), String> {
    let read = |p: &str| -> photocraft_engine::Result<(f32, f32, String)> {
        // Taken before the read, so any change from here on is noticed at OK.
        let source = stamp(&version(p)?);
        let bytes = photocraft_format::read_file(std::path::Path::new(p)).map_err(|e| photocraft_engine::EngineError::Other(format!("{p}: {e}")))?;
        let (w, h) = photocraft_io::svg::drawing_size(&bytes).map_err(|e| photocraft_engine::EngineError::Other(e.to_string()))?;
        Ok((w, h, source))
    };
    if !app.background_jobs {
        return match read(path) {
            Ok((w, h, source)) => {
                open_dialog(app, path, slot, (w, h), &source, changed);
                Ok(())
            }
            // The usual open reports why the file can't be read.
            Err(_) => app.open_path_placed(path, None, slot).map(|_| ()),
        };
    }
    let p = path.to_string();
    let work = move |_: &photocraft_engine::jobs::JobCtx| read(&p);
    let apply = |_: &mut photocraft_engine::CoreSession, (w, h, source): (f32, f32, String)| Ok(json!([w, h, source]));
    let label = crate::i18n::fmt(tl!("Reading {name}"), &[("name", &crate::file_open::display_name(path))]);
    match app.session.start_job(MEASURE_JOB, json!({"path": path}), &label, false, work, apply).map_err(|e| e.to_string())? {
        photocraft_engine::jobs::Started::Done(v) => finish_measure(app, path, slot, changed, Ok(&v)),
        photocraft_engine::jobs::Started::Job(job) => app.svg_measures.push(Measure { job, path: path.to_string(), slot, changed }),
    }
    Ok(())
}

/// The web opens files from their bytes and never asks ([`asks`] is false there).
#[cfg(target_arch = "wasm32")]
pub fn ask(app: &mut PhotocraftApp, path: &str, slot: Option<DropSlot>) -> Result<(), String> {
    measure(app, path, slot, false)
}

#[cfg(target_arch = "wasm32")]
fn measure(app: &mut PhotocraftApp, path: &str, slot: Option<DropSlot>, _changed: bool) -> Result<(), String> {
    app.open_path_placed(path, None, slot).map(|_| ())
}

/// A finished [`MEASURE_JOB`]: opens the dialog, or (when the file can't be read as an SVG) the
/// usual open, which reports why. A cancelled read opens nothing. `true` when the event was one
/// of these jobs.
pub fn on_measure_event(app: &mut PhotocraftApp, e: &photocraft_engine::jobs::JobEvent) -> bool {
    use photocraft_engine::jobs::JobOutcome;
    let Some(at) = app.svg_measures.iter().position(|m| m.job == e.id) else { return false };
    let m = app.svg_measures.remove(at);
    match &e.outcome {
        JobOutcome::Done(v) => finish_measure(app, &m.path, m.slot, m.changed, Ok(v)),
        JobOutcome::Failed(_) => finish_measure(app, &m.path, m.slot, m.changed, Err(())),
        JobOutcome::Cancelled => {}
    }
    crate::jobs_ui::end_batch(app);
    true
}

fn finish_measure(app: &mut PhotocraftApp, path: &str, slot: Option<DropSlot>, changed: bool, size: Result<&Value, ()>) {
    let dim = |v: &Value, i: usize| v.get(i).and_then(Value::as_f64).filter(|x| x.is_finite() && *x > 0.0).map(|x| x as f32);
    let read = size.ok().and_then(|v| Some((dim(v, 0)?, dim(v, 1)?, v.get(2)?.as_str()?)));
    match read {
        Some((w, h, source)) => open_dialog(app, path, slot, (w, h), source, changed),
        None => {
            if let Err(e) = app.open_path_placed(path, None, slot) {
                app.open_failed_in_batch(path, &e, slot);
            }
        }
    }
}

/// An SVG whose size is known, waiting for the Open SVG dialog: only one is open at a time.
pub(crate) struct Waiting {
    path: String,
    slot: Option<DropSlot>,
    natural: (f32, f32),
    source: String,
}

fn open_dialog(app: &mut PhotocraftApp, path: &str, slot: Option<DropSlot>, natural: (f32, f32), source: &str, changed: bool) {
    let waiting = Waiting { path: path.to_string(), slot, natural, source: source.to_string() };
    // A file read again because it changed takes the place of the dialog that showed its old size.
    if changed || !dialog_open(app) {
        show(app, waiting, changed);
    } else {
        app.svg_waiting.push_back(waiting);
    }
}

/// Opens the dialog for `waiting`: Width and Height start at the drawing's size at 300 ppi, with
/// Constrain Proportions on every time (#30190).
fn show(app: &mut PhotocraftApp, waiting: Waiting, changed: bool) {
    let Waiting { path, slot, natural: (w, h), source } = waiting;
    let (nw, nh) = (f64::from(w), f64::from(h));
    let (pw, ph) = (nw / BASE_RESOLUTION, nh / BASE_RESOLUTION);
    let width = (pw * DEFAULT_RESOLUTION).round().clamp(1.0, MAX_DIALOG_SIDE);
    let height = (ph * DEFAULT_RESOLUTION).round().clamp(1.0, MAX_DIALOG_SIDE);
    let mut fields = DialogFields::new();
    fields.set("width", width);
    fields.set("height", height);
    fields.set("resolution", DEFAULT_RESOLUTION);
    fields.set("constrain", true);
    fields.set(NATURAL_WIDTH, nw);
    fields.set(NATURAL_HEIGHT, nh);
    fields.set(PHYS_WIDTH, pw);
    fields.set(PHYS_HEIGHT, ph);
    let captured = json!({"path": path, "source": source, "slot": slot});
    let name = crate::file_open::display_name(&path);
    params::open_param_unsaved(app, KEY, fields, captured, move |fields: &mut DialogFields| {
        let mut rows = Vec::new();
        if changed {
            rows.push(Param::content_line("changed", changed_message()));
        }
        rows.push(Param::read_only_text("file", tl!("File:"), Label::from(name.clone())));
        rows.push(Param::number("width", tl!("Width (px):"), width, 1.0, 0).bounds(Some(1.0), Some(MAX_DIALOG_SIDE)).whole_only().on_change(follow_width));
        rows.push(Param::number("height", tl!("Height (px):"), height, 1.0, 0).bounds(Some(1.0), Some(MAX_DIALOG_SIDE)).whole_only().on_change(follow_height));
        rows.push(
            Param::number("resolution", tl!("Resolution (pixels/inch):"), DEFAULT_RESOLUTION, 1.0, 3)
                .bounds(Some(MIN_RESOLUTION), Some(MAX_RESOLUTION))
                .on_change(follow_resolution),
        );
        rows.push(Param::new("constrain", tl!("Constrain Proportions"), ParamKind::bool(true)).on_change(follow_constrain));
        rows.push(Param::read_only_text("imageSize", tl!("Image Size:"), Label::from(image_size_text(fields))));
        ParamDialog::command(KEY, tl!("Open SVG"), rows).values(Bind::bound(fields)).opens_on_field(true)
    });
}

/// The other side of the drawing for one side of `side` px: kept in proportion, a whole pixel and
/// clamped to `1..=MAX_DIALOG_SIDE`.
fn derived(side: f64, n_other: f64, n_this: f64) -> f64 {
    (side * n_other / n_this).round().clamp(1.0, MAX_DIALOG_SIDE)
}

fn natural(f: &DialogFields) -> Option<(f64, f64)> {
    let get = |key: &str| f.number(key).filter(|v| v.is_finite() && *v > 0.0);
    get(NATURAL_WIDTH).zip(get(NATURAL_HEIGHT))
}

fn physical(f: &DialogFields) -> Option<(f64, f64)> {
    let get = |key: &str| f.number(key).filter(|v| v.is_finite() && *v > 0.0);
    get(PHYS_WIDTH).zip(get(PHYS_HEIGHT))
}

fn resolution_of(f: &DialogFields) -> f64 {
    f.number("resolution").filter(|v| v.is_finite() && *v >= MIN_RESOLUTION).unwrap_or(DEFAULT_RESOLUTION)
}

fn is_constrained(f: &DialogFields) -> bool {
    f.bool("constrain").unwrap_or(true)
}

/// Uncompressed flat RGB8 image size readout (`width * height * 3` bytes, formatted like `"305.4K"`).
pub(crate) fn image_size_bytes(f: &DialogFields) -> u64 {
    let w = f.number("width").filter(|v| v.is_finite() && *v >= 1.0).map_or(1u64, |v| v.round() as u64);
    let h = f.number("height").filter(|v| v.is_finite() && *v >= 1.0).map_or(1u64, |v| v.round() as u64);
    w.saturating_mul(h).saturating_mul(3)
}

fn image_size_text(f: &DialogFields) -> String {
    crate::chrome_ui::fmt_bytes(image_size_bytes(f))
}

/// Height follows a changed Width when Constrain Proportions is on; physical size tracks the typed size.
fn follow_width(f: &mut DialogFields) {
    let Some(w) = f.number("width").filter(|v| v.is_finite() && *v >= 1.0) else { return };
    let w = w.round().clamp(1.0, MAX_DIALOG_SIDE);
    let res = resolution_of(f);
    f.set(PHYS_WIDTH, w / res);
    if is_constrained(f)
        && let Some((nw, nh)) = natural(f)
    {
        let h = derived(w, nh, nw);
        f.set("height", h);
        f.set(PHYS_HEIGHT, h / res);
    }
}

/// Width follows a changed Height when Constrain Proportions is on; physical size tracks the typed size.
fn follow_height(f: &mut DialogFields) {
    let Some(h) = f.number("height").filter(|v| v.is_finite() && *v >= 1.0) else { return };
    let h = h.round().clamp(1.0, MAX_DIALOG_SIDE);
    let res = resolution_of(f);
    f.set(PHYS_HEIGHT, h / res);
    if is_constrained(f)
        && let Some((nw, nh)) = natural(f)
    {
        let w = derived(h, nw, nh);
        f.set("width", w);
        f.set(PHYS_WIDTH, w / res);
    }
}

/// Changing Resolution scales Width and Height from the current physical size (typed or natural).
fn follow_resolution(f: &mut DialogFields) {
    let Some(res) = f.number("resolution").filter(|v| v.is_finite() && *v > 0.0) else { return };
    let Some((pw, ph)) = physical(f) else { return };
    f.set("width", (pw * res).round().clamp(1.0, MAX_DIALOG_SIDE));
    f.set("height", (ph * res).round().clamp(1.0, MAX_DIALOG_SIDE));
}

/// Turning Constrain Proportions on again keeps Height and recomputes Width from the file's aspect ratio.
fn follow_constrain(f: &mut DialogFields) {
    if !is_constrained(f) {
        return;
    }
    let Some((nw, nh)) = natural(f) else { return };
    let Some(h) = f.number("height").filter(|v| v.is_finite() && *v >= 1.0) else { return };
    let h = h.round().clamp(1.0, MAX_DIALOG_SIDE);
    let w = derived(h, nw, nh);
    let res = resolution_of(f);
    f.set("width", w);
    f.set(PHYS_WIDTH, w / res);
    f.set(PHYS_HEIGHT, h / res);
}

/// Validates and extracts `(width, height, resolution)` from the dialog fields.
fn chosen(f: &DialogFields) -> Result<(u32, u32, f32), String> {
    let side =
        |k: &str| f.number(k).filter(|v| v.is_finite() && *v >= 1.0 && *v <= MAX_DIALOG_SIDE).map(|v| (v.round() as u32).clamp(1, MAX_DIALOG_SIDE as u32));
    let (w, h) = side("width").zip(side("height")).ok_or_else(|| tl!("Width and Height must be between 1 and 32000 px").to_string())?;
    let res = f
        .number("resolution")
        .filter(|v| v.is_finite() && *v >= MIN_RESOLUTION && *v <= MAX_RESOLUTION)
        .map(|v| v as f32)
        .ok_or_else(|| tl!("Resolution must be between 1 and 29999.999 pixels/inch").to_string())?;
    Ok((w, h, res))
}

/// The family of the Open SVG dialog: OK is held until its sizes and its file are judged.
pub(crate) const fn family() -> ParamFamily {
    ParamFamily { check: Some(check), cancel: Some(cancel), ..ParamFamily::new(owns, run) }
}

fn owns(key: &str) -> bool {
    key == KEY
}

/// What the dialog opened with: the file, the version of it whose size was read, and its place in its set.
struct Opened {
    path: String,
    source: Option<String>,
    slot: Option<DropSlot>,
}

fn opened(app: &PhotocraftApp) -> Option<Opened> {
    let captured = params::captured(app, KEY);
    Some(Opened {
        path: captured.get("path")?.as_str()?.to_string(),
        source: captured.get("source").and_then(Value::as_str).map(str::to_string),
        slot: captured.get("slot").and_then(|v| DropSlot::deserialize(v).ok()),
    })
}

/// OK on a file that is judged as `file.open` of it, as the dialog opens exactly that file.
pub(crate) fn command(app: &PhotocraftApp) -> Option<(String, Value)> {
    let opened = opened(app)?;
    Some(("file.open".to_string(), json!({"path": opened.path})))
}

/// Refuses OK for out-of-range sizes/resolution, and for a file that changed since its size was read:
/// that one is read again and asks again.
fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    let Some(opened) = opened(app) else { return Err(Label::from("no file to open")) };
    chosen(&result.fields).map_err(Label::from)?;
    let measured = opened.source.as_deref();
    if version(&opened.path).ok().is_none_or(|now| measured != Some(stamp(&now).as_str())) {
        // Changed or gone since its size was read: the sizes on show aren't this file's.
        app.svg_remeasure.push((opened.path, opened.slot));
        return Err(Label::from(changed_message()));
    }
    Ok(())
}

/// Cancel, Escape or the close box: nothing opens, and the set no longer waits for the file.
fn cancel(app: &mut PhotocraftApp, _ctx: &egui::Context, _id: DialogId) {
    crate::jobs_ui::end_batch(app);
}

/// OK: opens the file at the chosen size and resolution, if it is still the version whose size was read.
fn run(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let Some(Opened { path, source, slot }) = opened(app) else { return };
    let outcome = open(app, &path, source.as_deref(), slot, &result);
    if let Err(error) = outcome {
        app.open_failed_in_batch(&path, &error, slot);
    }
    crate::jobs_ui::end_batch(app);
}

fn open(app: &mut PhotocraftApp, path: &str, measured: Option<&str>, slot: Option<DropSlot>, result: &ParamResult) -> Result<(), String> {
    let (w, h, res) = chosen(&result.fields)?;
    let Some(source) = version(path).ok().filter(|now| measured == Some(stamp(now).as_str())) else {
        // Changed again since the check: ask again.
        app.svg_remeasure.push((path.to_string(), slot));
        return Err(changed_message());
    };
    // The open itself refuses any other version, should the file change from here on.
    app.session.svg_open_source = Some(source);
    let r = app.open_svg_sized(path, (w, h), res, slot);
    app.session.svg_open_source = None;
    r.map(|_| ())
}

/// Each frame: the files that changed since the dialog showed their size are read again. This is after the pass that
/// refused their OK, so the refusal is answered before the dialog is replaced.
pub(crate) fn remeasure(app: &mut PhotocraftApp) {
    #[cfg(not(target_arch = "wasm32"))]
    for (path, slot) in std::mem::take(&mut app.svg_remeasure) {
        if let Err(e) = measure(app, &path, slot, true) {
            app.open_failed_in_batch(&path, &e, slot);
        }
    }
    #[cfg(target_arch = "wasm32")]
    app.svg_remeasure.clear();
}

/// The next waiting SVG gets the dialog once none is open.
pub(crate) fn pump(app: &mut PhotocraftApp, _ctx: &egui::Context) {
    if !dialog_open(app)
        && let Some(waiting) = app.svg_waiting.pop_front()
    {
        show(app, waiting, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(natural: (f64, f64), size: (f64, f64), resolution: f64, constrain: bool) -> DialogFields {
        let mut f = DialogFields::new();
        f.set(NATURAL_WIDTH, natural.0);
        f.set(NATURAL_HEIGHT, natural.1);
        f.set(PHYS_WIDTH, size.0 / resolution);
        f.set(PHYS_HEIGHT, size.1 / resolution);
        f.set("width", size.0);
        f.set("height", size.1);
        f.set("resolution", resolution);
        f.set("constrain", constrain);
        f
    }

    #[test]
    fn chosen_validates_bounds_and_svg_files_ask() {
        let mut f = fields((100.0, 60.0), (417.0, 250.0), 300.0, true);
        assert_eq!(chosen(&f), Ok((417, 250, 300.0)));
        assert_eq!(image_size_text(&f), "305.4K");
        for bad in [f64::NAN, 0.0, -5.0, 32_001.0] {
            f.set("width", bad);
            assert!(chosen(&f).is_err(), "width {bad}");
        }
        f.set("width", 417.0);
        for bad in [f64::NAN, 0.0, -1.0, 30_000.0] {
            f.set("resolution", bad);
            assert!(chosen(&f).is_err(), "resolution {bad}");
        }
        f.set("resolution", MAX_RESOLUTION);
        assert!(chosen(&f).is_ok());
        assert!(chosen(&DialogFields::new()).is_err());
        assert_eq!(asks("/a/Icon.SVG"), cfg!(not(target_arch = "wasm32")));
        assert_eq!(asks("/a/icon.svgz"), cfg!(not(target_arch = "wasm32")));
        assert!(!asks("/a/icon.png"));
    }

    /// Cancelling the "Reading …" job opens nothing; only a failed read falls back to the usual
    /// open, which says why.
    #[test]
    fn a_cancelled_read_opens_nothing_and_a_failed_one_falls_back() {
        use photocraft_engine::jobs::{JobEvent, JobId, JobOutcome};
        let dir = std::env::temp_dir().join(format!("pc-svg-cancel-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("icon.svg");
        std::fs::write(&path, br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"/>"#).unwrap();
        let path = path.to_string_lossy().to_string();
        let event =
            |id: u64, outcome: JobOutcome| JobEvent { id: JobId(id), command: MEASURE_JOB.into(), label: String::new(), document: None, outcome, error: None };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        // The fallback open on the window thread, so the test sees what it did.
        app.background_jobs = false;
        app.svg_measures.push(Measure { job: JobId(1), path: path.clone(), slot: None, changed: false });
        assert!(on_measure_event(&mut app, &event(1, JobOutcome::Cancelled)));
        assert!(app.svg_measures.is_empty());
        assert!(app.session.documents().is_empty() && !dialog_open(&app) && app.ui.status.is_empty(), "a cancel opens nothing: {}", app.ui.status);
        app.svg_measures.push(Measure { job: JobId(2), path, slot: None, changed: false });
        assert!(on_measure_event(&mut app, &event(2, JobOutcome::Failed("x".into()))));
        // The test app has no importer, so the usual open reports that: it was tried.
        assert!(app.ui.status.contains("icon.svg"), "a failed read opens the file the usual way: {}", app.ui.status);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
