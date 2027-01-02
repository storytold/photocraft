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
use craft::ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog, ParamResult};
use craft::ui::runtime::env::Label;
use photocraft_engine::jobs::{OpenSource, SourceFingerprint};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params::{self, ParamFamily};

/// The Open SVG dialog's key. It is no command: OK is judged for automation as `file.open` of its file
/// ([`command`]).
pub const KEY: &str = "file.open.svg";
/// The drawing's own size in px, kept in the dialog's values beside Width and Height. Automation can't set them: they
/// are no row.
const NATURAL_WIDTH: &str = "naturalWidth";
const NATURAL_HEIGHT: &str = "naturalHeight";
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

/// Does opening the file at `path` from File › Open or a drop ask for its size?
pub fn asks(path: &str) -> bool {
    cfg!(not(target_arch = "wasm32")) && std::path::Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("svg") || e.eq_ignore_ascii_case("svgz"))
}

/// Ask for the size of the SVG at `path` (its tab going to `slot`), then open it. A file already
/// open is shown instead. With background jobs on, the drawing's size is read on a worker and
/// the dialog opens when it lands ([`on_measure_event`]).
#[cfg(not(target_arch = "wasm32"))]
pub fn ask(app: &mut PhotocraftApp, path: &str, slot: Option<DropSlot>) -> Result<(), String> {
    if app.show_if_open(path) {
        return Ok(());
    }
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

/// The size the dialog starts at: the drawing's own, or the largest in its proportions that opens (#31736).
fn starting_size((w, h): (f32, f32)) -> (f64, f64) {
    let largest = photocraft_io::svg::MAX_OPEN_SIDE as f32;
    let fit = (largest / w).min(largest / h).min(1.0);
    let side = |v: f32| f64::from((v * fit).round().max(1.0));
    (side(w), side(h))
}

/// What the dialog says about a drawing too large to open at its own size, as the importer does for one it scales down
/// itself. A drawing with parts too large for the offered size still opens smaller, and the importer's warning says so.
fn size_limit_message((w, h): (f32, f32)) -> Option<String> {
    let limit = photocraft_io::svg::MAX_OPEN_SIDE;
    (w.max(h).round() > limit as f32).then(|| {
        crate::i18n::fmt(
            tl!("The drawing is {width} × {height} px, and at most {limit} px a side can be opened."),
            &[("width", &format!("{w:.0}")), ("height", &format!("{h:.0}")), ("limit", &limit.to_string())],
        )
    })
}

/// Opens the dialog for `waiting` at its [`starting_size`].
fn show(app: &mut PhotocraftApp, waiting: Waiting, changed: bool) {
    let Waiting { path, slot, natural: (w, h), source } = waiting;
    let (width, height) = starting_size((w, h));
    let mut fields = DialogFields::new();
    fields.set("width", width);
    fields.set("height", height);
    fields.set(NATURAL_WIDTH, f64::from(w));
    fields.set(NATURAL_HEIGHT, f64::from(h));
    let captured = json!({"path": path, "source": source, "slot": slot});
    let name = crate::file_open::display_name(&path);
    let max = f64::from(photocraft_io::svg::MAX_OPEN_SIDE);
    let limited = size_limit_message((w, h));
    params::open_param_unsaved(app, KEY, fields, captured, move |fields: &mut DialogFields| {
        let mut rows = Vec::new();
        if changed {
            rows.push(Param::content_line("changed", changed_message()));
        }
        if let Some(limited) = &limited {
            rows.push(Param::content_line("limited", limited.clone()));
        }
        rows.push(Param::read_only_text("file", tl!("File:"), Label::from(name.clone())));
        // Proportions are kept: Width and Height move together.
        rows.push(Param::number("width", tl!("Width (px):"), width, 1.0, 0).bounds(Some(1.0), Some(max)).whole_only().on_change(follow_width));
        rows.push(Param::number("height", tl!("Height (px):"), height, 1.0, 0).bounds(Some(1.0), Some(max)).whole_only().on_change(follow_height));
        ParamDialog::command(KEY, tl!("Open SVG"), rows).values(Bind::bound(fields))
    });
}

/// The other side of the drawing for one side of `side` px: kept in proportion, a whole pixel and
/// at least 1 px: how the dialog fills the other field in.
fn derived(side: f32, n_other: f32, n_this: f32) -> f32 {
    (side * n_other / n_this).round().max(1.0)
}

fn natural(f: &DialogFields) -> Option<(f32, f32)> {
    let get = |key: &str| f.number(key).filter(|v| v.is_finite() && *v > 0.0).map(|v| v as f32);
    get(NATURAL_WIDTH).zip(get(NATURAL_HEIGHT))
}

/// Height follows a changed Width.
fn follow_width(f: &mut DialogFields) {
    if let (Some((nw, nh)), Some(w)) = (natural(f), f.number("width").filter(|w| w.is_finite())) {
        f.set("height", f64::from(derived(w as f32, nh, nw)));
    }
}

/// Width follows a changed Height.
fn follow_height(f: &mut DialogFields) {
    if let (Some((nw, nh)), Some(h)) = (natural(f), f.number("height").filter(|h| h.is_finite())) {
        f.set("width", f64::from(derived(h as f32, nw, nh)));
    }
}

/// The scale the dialog's Width and Height ask for. They must be sizes of at least 1 px that some
/// scale opens the drawing at (each side rounded to a whole pixel, as the import does), so the
/// dialog's own defaults and the other side it fills in are always accepted. The scale is the one
/// of Width or Height when it gives both sizes, else one in the middle of the scales that do.
fn scale(f: &DialogFields) -> Result<f32, String> {
    let (nw, nh) = natural(f).ok_or("the drawing's size is unknown")?;
    let side = |k: &str| f.number(k).filter(|v| v.is_finite() && *v >= 1.0).map(|v| v.round() as f32);
    let (w, h) = side("width").zip(side("height")).ok_or_else(|| tl!("Width and Height must be at least 1 px").to_string())?;
    // The canvas side the import makes of a drawing side `n` at scale `k`.
    let opens = |k: f32| k.is_finite() && k > 0.0 && (nw * k).round().max(1.0) == w && (nh * k).round().max(1.0) == h;
    // The scales whose rounding gives each side; a side of 1 px is also the floor of smaller ones.
    let range = |s: f32, n: f32| (if s <= 1.0 { 0.0 } else { (s - 0.5) / n }, (s + 0.5) / n);
    let ((lw, hw), (lh, hh)) = (range(w, nw), range(h, nh));
    [w / nw, h / nh, (lw.max(lh) + hw.min(hh)) / 2.0]
        .into_iter()
        .find(|&k| opens(k))
        .ok_or_else(|| tl!("Width and Height must keep the drawing's proportions").to_string())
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

/// Refuses OK for sizes that open the drawing at no scale, and for a file that changed since its size was read: that
/// one is read again and asks again.
fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    let Some(opened) = opened(app) else { return Err(Label::from("no file to open")) };
    scale(&result.fields).map_err(Label::from)?;
    // Opened meanwhile: OK shows it.
    if app.show_if_open(&opened.path) {
        return Ok(());
    }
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

/// OK: opens the file at the chosen scale, if it is still the version whose size was read.
fn run(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let Some(Opened { path, source, slot }) = opened(app) else { return };
    let outcome = open(app, &path, source.as_deref(), slot, &result);
    if let Err(error) = outcome {
        app.open_failed_in_batch(&path, &error, slot);
    }
    crate::jobs_ui::end_batch(app);
}

fn open(app: &mut PhotocraftApp, path: &str, measured: Option<&str>, slot: Option<DropSlot>, result: &ParamResult) -> Result<(), String> {
    let k = scale(&result.fields)?;
    // Opened meanwhile: show it.
    if app.show_if_open(path) {
        return Ok(());
    }
    let Some(source) = version(path).ok().filter(|now| measured == Some(stamp(now).as_str())) else {
        // Changed again since the check: ask again.
        app.svg_remeasure.push((path.to_string(), slot));
        return Err(changed_message());
    };
    // The open itself refuses any other version, should the file change from here on.
    app.session.svg_open_source = Some(source);
    let r = app.open_svg_scaled(path, k, slot);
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

    fn fields(natural: (f64, f64), size: (f64, f64)) -> DialogFields {
        let mut f = DialogFields::new();
        f.set(NATURAL_WIDTH, natural.0);
        f.set(NATURAL_HEIGHT, natural.1);
        f.set("width", size.0);
        f.set("height", size.1);
        f
    }

    #[test]
    fn width_and_height_set_the_scale_and_svg_files_ask() {
        let mut f = fields((20.0, 10.0), (80.0, 40.0));
        assert_eq!(scale(&f), Ok(4.0));
        // A missing, hostile or too small side is an error, not a silent 1×.
        for bad in [f64::NAN, 0.0, -5.0] {
            f.set("width", bad);
            assert!(scale(&f).is_err(), "{bad}");
        }
        f.set("width", "x");
        assert!(scale(&f).is_err());
        f.remove("width");
        assert!(scale(&f).is_err());
        // Width and Height that don't keep the proportions are refused; whole-pixel rounding isn't.
        assert!(scale(&fields((20.0, 10.0), (80.0, 10.0))).is_err());
        assert!(scale(&fields((3.0, 7.0), (10.0, 23.0))).is_ok(), "23 is 23.33 rounded");
        // A thin drawing: the dialog lifts the side that rounds to 0 to 1 px, and opens at that.
        let thin = fields((1000.0, 10.0), (10.0, f64::from(derived(10.0, 10.0, 1000.0))));
        assert_eq!(thin.number("height"), Some(1.0));
        assert_eq!(scale(&thin), Ok(0.01));
        // The side the dialog derived is the one that is kept: Height 10 of a 3 × 7 drawing fills
        // in Width 4, and the drawing opens at 4 × 10, not 4 × 9.
        let k = scale(&fields((3.0, 7.0), (f64::from(derived(10.0, 3.0, 7.0)), 10.0))).unwrap();
        assert_eq!(((3.0 * k).round(), (7.0 * k).round()), (4.0, 10.0));
        // The defaults of a drawing with fractional sides open it as it is: 640.49 × 640.51 shows
        // 640 × 641, which scale 1 gives and neither side's own scale does.
        let k = scale(&fields((640.49, 640.51), (640.0, 641.0))).unwrap();
        assert_eq!(((640.49 * k).round(), (640.51 * k).round()), (640.0, 641.0));
        assert!(scale(&DialogFields::new()).is_err());
        assert_eq!(asks("/a/Icon.SVG"), cfg!(not(target_arch = "wasm32")));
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
