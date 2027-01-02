use std::collections::{HashMap, HashSet};

use photocraft_engine::link_watch::LinkWatchExt;
use photocraft_engine::prefs::SavedPrefsExt;
use web_time::Instant;

use craft::platform::autosave::{AutosaveDoc, interval_for_minutes};

use super::appearance::{canvas_style, sync_appearance, sync_display_scale, sync_tooltips};
use super::startup::{load, presets_store, recovery, sync_action_sets, sync_rulers};
use super::{PhotocraftApp, prefs};

/// The notice a failed preferences write posts; a later successful write removes it.
pub(crate) const SAVE_FAILED_TITLE: &str = "Preferences can't be saved";

/// Per-frame upkeep: theme sync, persistence, autosave and the history log. `now` is the
/// caller's monotonic clock (logic also runs on hidden ticks, where egui's input time is that of
/// the last UI pass).
///
/// Nothing here reads the frame's input, so a second call in one frame does nothing new: the
/// preferences revision is already handed over, the store and the autosave timer have nothing
/// due at the same `now`, and the autosave results were drained by the first call.
pub fn tick(app: &mut PhotocraftApp, ctx: &egui::Context, now: Instant) {
    if !app.prefs_rt.loaded {
        load(app);
    }
    recovery(app);
    sync_rulers(app);
    sync_action_sets(app);
    sync_display_scale(app, ctx);
    sync_appearance(app, ctx);
    crate::theme::set_ui_font_size(ctx, app.session.prefs().interface.ui_font_size);
    presets_store(app);
    sync_tooltips(app, ctx);
    app.sync_recent();
    #[cfg(not(target_arch = "wasm32"))]
    super::agents::sync_agent_link(app, ctx);
    crate::workspace_ui::sync_own_toolbar(app);
    let save_at = store_preferences(app, now);
    let style = canvas_style(app);
    if let Some(gpu) = app.gpu.as_ref() {
        if app.prefs_rt.gpu_style != Some(style) {
            gpu.set_style(style);
            app.prefs_rt.gpu_style = Some(style);
        }
        gpu.set_foreground_composite_caching(app.session.prefs().performance.foreground_composite_caching);
    }
    autosave(app, now);
    if let Some(at) = [save_at, app.autosave.deadline()].into_iter().flatten().min() {
        ctx.request_repaint_after(at.saturating_duration_since(now));
    }
    #[cfg(not(target_arch = "wasm32"))]
    link_updates(app, ctx);
    history_log(app);
}

/// Hands a changed preferences revision to the settings store (`now`: the store's change time;
/// `None` reads the clock).
#[cfg(not(target_arch = "wasm32"))]
fn hand_over(app: &mut PhotocraftApp, now: Option<Instant>) {
    let rev = app.session.prefs.rev();
    if rev == app.prefs_rt.saved_rev || app.services.settings.is_none() {
        return;
    }
    let saved = app.session.saved_prefs();
    if let Some((store, _)) = app.services.settings.as_mut() {
        match now {
            Some(now) => store.update_at(now, |p| *p = saved),
            None => store.update(|p| *p = saved),
        };
    }
    app.prefs_rt.saved_rev = rev;
}

/// Shows the values a save merged from another window's file. A toolbar that belongs to the other window's workspace is
/// put right as a change of this window, which the next save writes.
#[cfg(not(target_arch = "wasm32"))]
fn adopt_merged(app: &mut PhotocraftApp, merged: photocraft_engine::prefs::SavedPrefs) {
    let previous_tool_colors = app.session.prefs().tool_colors.0.clone();
    let previous_toolbar = app.session.prefs().toolbar.clone();
    app.session.set_saved_prefs(merged);
    crate::tool_memory::restore_colors_after_merge(app, &previous_tool_colors);
    app.prefs_rt.saved_rev = app.session.prefs.rev();
    crate::workspace_ui::settle_merged_toolbar(app, previous_toolbar);
    // What this drops of a deleted workspace is a change of this window too.
    crate::workspace_ui::adopt_deleted(app);
}

/// Saves the preferences through the store: hands over a change, ticks the store (its debounce and
/// retry backoff), and reports a failed write once and its recovery. Returns when to tick again.
#[cfg(not(target_arch = "wasm32"))]
fn store_preferences(app: &mut PhotocraftApp, now: Instant) -> Option<Instant> {
    hand_over(app, Some(now));
    let (store, _) = app.services.settings.as_mut()?;
    let result = store.tick(now);
    // Another instance changed the file and the store merged it: show its values here too.
    let merged = store.take_merged_change().then(|| store.get().clone());
    match result.status {
        craft::settings::SaveStatus::Failed(e) => save_failed(app, &e.to_string()),
        craft::settings::SaveStatus::Saved => saved(app),
        craft::settings::SaveStatus::Idle | craft::settings::SaveStatus::Pending => {}
    }
    if let Some(merged) = merged {
        adopt_merged(app, merged);
    }
    result.next_deadline
}

/// The web build saves through `Services::save_prefs` (browser storage) until it opens its own
/// settings store (FW-264): the whole document on every change, no retry.
#[cfg(target_arch = "wasm32")]
fn store_preferences(app: &mut PhotocraftApp, _now: Instant) -> Option<Instant> {
    let rev = app.session.prefs.rev();
    if rev == app.prefs_rt.saved_rev {
        return None;
    }
    match write_browser_preferences(app) {
        Ok(()) => {
            app.prefs_rt.saved_rev = rev;
            saved(app);
        }
        Err(e) => save_failed(app, &e),
    }
    None
}

/// A preferences write failed; the store retries it. The first failure in a row sets the status
/// line and posts the notice; the notice being shown keeps later failures quiet.
fn save_failed(app: &mut PhotocraftApp, error: &str) {
    if crate::notices::shown_titled(app, SAVE_FAILED_TITLE) {
        return;
    }
    let template = "Couldn't save preferences: {error}. Retrying…";
    app.ui.status = crate::i18n::fmt(tl!(template), &[("error", error)]);
    app.ui.status_error = true;
    let lines = vec![error.to_string(), "PhotoCraft keeps retrying; until a save succeeds, preference changes are lost when it closes.".into()];
    crate::notices::post(app, SAVE_FAILED_TITLE, lines, craft::theme::variant::Tone::Bad, None);
}

/// A preferences write succeeded: after a failure, say so and take the notice down.
fn saved(app: &mut PhotocraftApp) {
    if !crate::notices::shown_titled(app, SAVE_FAILED_TITLE) {
        return;
    }
    crate::notices::remove_titled(app, SAVE_FAILED_TITLE);
    let message = "Preferences saved";
    app.ui.status = tl!(message).into();
    app.ui.status_error = false;
}

/// Write the preferences now, for choices that need the result immediately (recovery, "don't
/// show again"). As in a frame, the toolbar a workspace keeps as its own is brought up to date first.
pub(crate) fn save_preferences(app: &mut PhotocraftApp) -> Result<(), String> {
    crate::workspace_ui::sync_own_toolbar(app);
    write_preferences(app)
}

/// Writes the preferences as they are, for the write after Reset Preferences On Quit: its default toolbar must not
/// replace the one a workspace keeps as its own. The change stays pending in the store, and is retried, when the write
/// fails.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn write_preferences(app: &mut PhotocraftApp) -> Result<(), String> {
    hand_over(app, None);
    let Some((store, _)) = app.services.settings.as_mut() else { return Ok(()) };
    store.flush().map_err(|e| e.to_string())?;
    let merged = store.take_merged_change().then(|| store.get().clone());
    if let Some(merged) = merged {
        adopt_merged(app, merged);
        // What the merge left to put right is written now too: this can be the last save before the exit.
        hand_over(app, None);
        if let Some((store, _)) = app.services.settings.as_mut() {
            store.flush().map_err(|e| e.to_string())?;
        }
    }
    saved(app);
    Ok(())
}

/// Writes the preferences as they are (the web build's storage).
#[cfg(target_arch = "wasm32")]
pub(crate) fn write_preferences(app: &mut PhotocraftApp) -> Result<(), String> {
    let rev = app.session.prefs.rev();
    write_browser_preferences(app)?;
    app.prefs_rt.saved_rev = rev;
    saved(app);
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn write_browser_preferences(app: &mut PhotocraftApp) -> Result<(), String> {
    let mut ours = app.session.prefs_value();
    let colors = ours.get("toolColors").cloned().unwrap_or_default();
    let stored = app.services.load_prefs.as_mut().and_then(|load| load()).and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    if let (Some(base), Some(theirs)) = (&app.prefs_rt.saved_colors, stored.as_ref().and_then(|v| v.get("toolColors"))) {
        ours["toolColors"] = prefs::merge_tool_colors(base, &colors, theirs);
    }
    let Some(save) = app.services.save_prefs.as_mut() else { return Ok(()) };
    save(&serde_json::to_string_pretty(&ours).map_err(|e| e.to_string())?)?;
    app.prefs_rt.saved_colors = Some(colors);
    Ok(())
}

/// Linked smart objects follow their files while the document is open, as in Photoshop: every two
/// seconds, and as soon as the window comes back to the front (after saving in another app), stamp
/// the active document's linked files on a worker thread and re-render the layers of the ones that
/// changed ([`photocraft_engine::link_watch`]).
#[cfg(not(target_arch = "wasm32"))]
fn link_updates(app: &mut PhotocraftApp, ctx: &egui::Context) {
    match app.session.poll_link_scan() {
        Some(Ok(r)) => {
            if let Some(n) = r["updated"].as_array().map(Vec::len).filter(|n| *n > 0) {
                app.ui.status = crate::i18n::trn(
                    crate::i18n::current(),
                    n as u64,
                    "Updated {n} linked smart object changed on disk",
                    "Updated {n} linked smart objects changed on disk",
                );
            }
            crate::notices::io_result_warnings(app, &r, tl!("Updated linked smart objects changed on disk"));
        }
        Some(Err(e)) => app.ui.status = e.to_string(),
        None => {}
    }
    let (last_key, focus_key) = (egui::Id::unique("linkWatch.lastScan"), egui::Id::unique("linkWatch.focused"));
    let now = ctx.input(|i| i.time);
    let focused = ctx.input(|i| i.focused);
    let was_focused: bool = ctx.data(|d| d.get_temp(focus_key)).unwrap_or(focused);
    ctx.data_mut(|d| d.insert_temp(focus_key, focused));
    let has_links = app.session.active().is_some_and(|d| app.doc_queries.has_linked_files(&app.session, d));
    if !has_links {
        return;
    }
    let last: f64 = ctx.data(|d| d.get_temp(last_key)).unwrap_or(f64::NEG_INFINITY);
    if now - last >= 2.0 || (focused && !was_focused) {
        ctx.data_mut(|d| d.insert_temp(last_key, now));
        app.session.start_link_scan();
    }
    let wait = if app.session.link_scan.is_some() { 100 } else { 2000 };
    ctx.request_repaint_after(std::time::Duration::from_millis(wait));
}

/// Background autosave of documents with unsaved changes every N minutes (File Handling). The
/// timer (`app.autosave`) decides which documents are due and which recovery copies to discard;
/// the write goes through `Services::autosave`.
///
/// A saved or closed document needs no `Autosave::forget` here: the timer's next `due` finds it
/// clean or gone and lists it in `discard` (craft-platform autosave/timer.rs:124-132).
fn autosave(app: &mut PhotocraftApp, now: Instant) {
    if app.services.autosave.is_none() {
        return;
    }
    let fh = &app.session.prefs().file_handling;
    let interval = fh.autosave.then(|| interval_for_minutes(prefs::nearest_autosave_minutes(fh.autosave_minutes))).flatten();
    app.autosave.set_interval(interval);
    // A successful queue operation is not a successful disk write. Poll each frame, including
    // frames before the next autosave interval, so failures are visible.
    if let Some(results) = app.services.autosave_results.as_mut() {
        for (id, revision, result) in results() {
            if let Some(failed) = app.autosave.finished(id, revision, result) {
                autosave_failed(app, failed);
            }
        }
    }
    // Nor is the performance report's test document, and a write would slow what it times.
    #[cfg(not(target_arch = "wasm32"))]
    if crate::perf_report::busy(app) {
        return;
    }
    // Apply Data Set's Preview is not the document: autosave waits until the preview ends, and
    // the timer keeps what is due for the next tick.
    if crate::panels::apply_data_set_ui::previewing(app) {
        return;
    }
    let docs: Vec<AutosaveDoc> = app.session.documents().iter().map(|d| AutosaveDoc { id: d.doc.id.0, revision: d.revision, dirty: d.is_dirty() }).collect();
    let due = app.autosave.due(now, docs);
    if let Some(discard) = app.services.discard_autosave.as_mut() {
        for id in &due.discard {
            discard(*id);
        }
    }
    let jobs: Vec<_> = due
        .save
        .iter()
        .filter_map(|id| app.session.documents().iter().find(|d| d.doc.id.0 == *id))
        .map(|d| (d.doc.clone(), d.revision, d.path.clone()))
        .collect();
    let reports_later = app.services.autosave_results.is_some();
    for (doc, revision, path) in jobs {
        let Some(save) = app.services.autosave.as_mut() else { return };
        let queued = save(&doc, revision, path.as_deref());
        // Synchronous or mocked services report completion on return; a failure to queue is the
        // write's failure either way.
        if (queued.is_err() || !reports_later)
            && let Some(failed) = app.autosave.finished(doc.id.0, revision, queued)
        {
            autosave_failed(app, failed);
        }
    }
}

/// The status line of a failed autosave (`Autosave::finished`'s text); the next interval retries.
fn autosave_failed(app: &mut PhotocraftApp, text: String) {
    app.ui.status = text;
    app.ui.status_error = true;
}

/// Makes the next tick autosave every dirty document that has none in flight (tests, `prefs`
/// changes).
pub fn autosave_now(app: &mut PhotocraftApp) {
    app.autosave.autosave_now();
}

/// The History Log's line end: CRLF on Windows, LF elsewhere (#25932).
const LOG_NL: &str = if cfg!(windows) { "\r\n" } else { "\n" };

/// One History Log session line: what happened, written after its time stamp (#25932).
#[derive(Clone, Debug, PartialEq)]
enum LogEvent {
    Launched,
    Quit,
    /// The opened document's file name.
    Opened(String),
    /// The saved document's full path.
    Saved(String),
    /// The closed document's file name.
    Closed(String),
    /// A Save or Save As step that wrote a copy: the document did not move to the file, so there is no saved line
    /// and the step keeps its own line, as Save a Copy does.
    Step(String, serde_json::Value),
}

impl LogEvent {
    fn text(&self) -> String {
        match self {
            LogEvent::Launched => "PhotoCraft launched".into(),
            LogEvent::Quit => "PhotoCraft quit".into(),
            LogEvent::Opened(name) => format!("File {} opened", one_line(name)),
            LogEvent::Saved(path) => format!("File {} saved", one_line(path)),
            LogEvent::Closed(name) => format!("File {} closed", one_line(name)),
            LogEvent::Step(id, _) => step_name(id).to_string(),
        }
    }

    /// The event Detailed writes under the line, at two tabs.
    fn event(&self) -> Option<&'static str> {
        match self {
            LogEvent::Opened(_) => Some("Open"),
            LogEvent::Saved(_) => Some("Save"),
            LogEvent::Closed(_) => Some("Close"),
            LogEvent::Launched | LogEvent::Quit | LogEvent::Step(..) => None,
        }
    }
}

/// What the History Log last saw of an open document: its id, and the file name its session lines use. A document
/// with no file (File > New, until it is saved) has no name and gets no closed line.
pub(super) type LogDoc = (u64, Option<String>);

/// A document event the open, save and close paths reported since the last pass, with the journal length at that
/// moment: the event's line goes after that many journal steps.
#[derive(Clone, Debug)]
pub(super) enum LogReport {
    /// The document with this id was opened from the file of this name.
    Opened(usize, u64, String),
    /// The document with this id was saved to this path.
    Saved(usize, u64, String),
    /// Keep the step itself if Save All removes it from the journal before the next pass.
    Copied(usize, Option<(String, serde_json::Value)>),
    /// The document with this id was closed.
    Closed(usize, u64),
}

/// The file name of `path`; a path with none stands for itself.
fn file_name(path: &str) -> &str {
    std::path::Path::new(path).file_name().and_then(|file| file.to_str()).unwrap_or(path)
}

/// `text` on one line: a line break, tab or other control character is written as its escape (`\n`), so a file name
/// or a parameter text never starts a line of its own in the log.
fn one_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_control() {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

/// The commands the session lines stand for: they write no step line of their own. Save a Copy has no session line
/// and keeps its step line, and so does a Save or Save As that wrote a copy ([`LogEvent::Step`]).
fn is_session_command(id: &str) -> bool {
    matches!(id, "file.new" | "file.open" | "file.openAs" | "file.close" | "file.closeAll" | "file.closeOthers" | "file.save" | "file.saveAs" | "file.exit")
}

/// The step's name: the command's label, which is the History panel's name for most steps (a command that names its
/// step after the tool that sent it, as `select.lasso` does, is logged under its label); an unknown id stands for
/// itself.
fn step_name(id: &str) -> &str {
    photocraft_engine::commands::find(id)
        .map(|c| c.label)
        .or_else(|| crate::menus::UI_COMMANDS.iter().find(|row| row.0 == id).map(|row| row.1))
        .unwrap_or(id)
        .trim_end_matches('…')
}

/// A parameter key in words: `radius` gives "Radius", `useLegacy` "Use legacy".
fn key_words(key: &str) -> String {
    let mut out = String::new();
    for (i, c) in key.chars().enumerate() {
        if i == 0 {
            out.extend(c.to_uppercase());
        } else if c.is_uppercase() {
            out.push(' ');
            out.extend(c.to_lowercase());
        } else if c == '_' {
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    out
}

/// A parameter value as text, never JSON: an integer exactly, a float without a zero fraction, text on one line
/// without quotes, a list as its items after commas, a group of named values as `Name: value` after commas. A list
/// or group inside another is set in parentheses.
fn readable(value: &serde_json::Value) -> String {
    use serde_json::Value;
    let inner = |value: &Value| match value {
        Value::Array(_) | Value::Object(_) => format!("({})", readable(value)),
        _ => readable(value),
    };
    match value {
        Value::Null => "none".into(),
        Value::Bool(on) => on.to_string(),
        Value::String(text) => one_line(text),
        // A float's display drops a zero fraction: 1.0 reads "1". Integers are written as they are: an f64 would
        // round one above 2^53.
        Value::Number(n) if n.is_f64() => n.as_f64().map_or_else(|| n.to_string(), |f| format!("{f}")),
        Value::Number(n) => n.to_string(),
        Value::Array(items) => items.iter().map(inner).collect::<Vec<_>>().join(", "),
        Value::Object(map) => map.iter().map(|(key, value)| format!("{}: {}", key_words(&one_line(key)), inner(value))).collect::<Vec<_>>().join(", "),
    }
}

/// Format the public parameters of a Detailed step. The Gaussian Blur schema does not specify the unit of its radius.
fn parameter_lines(id: &str, params: &serde_json::Value) -> Vec<String> {
    let Some(map) = params.as_object() else { return Vec::new() };
    let schema = photocraft_engine::commands::find(id).and_then(photocraft_engine::param_schema::of);
    map.iter()
        .filter(|(key, _)| !key.starts_with('_'))
        .map(|(key, value)| {
            let unit = schema
                .and_then(|schema| schema.param(key))
                .and_then(|param| param.unit())
                .or_else(|| (id == "filter.blur.gaussianBlur" && key == "radius").then_some("px"))
                .map(|unit| if unit == "px" { "pixels" } else { unit });
            let name = key_words(&one_line(key));
            match unit {
                Some(unit) => format!("{name}: {} {unit}", readable(value)),
                None => format!("{name}: {}", readable(value)),
            }
        })
        .collect()
}

/// The text one History Log pass appends at `detail`: the `steps` and the session `events` in the order they
/// happened, each event after as many steps as its number says. Session lines carry the time `stamp` and a tab; a
/// step line is a tab and the step's name; Detailed adds the name again at two tabs and each parameter at three.
fn log_text(stamp: &str, detail: prefs::LogDetail, steps: &[(String, serde_json::Value)], events: &[(usize, LogEvent)], nl: &str) -> String {
    let detailed = matches!(detail, prefs::LogDetail::Detailed);
    let mut text = String::new();
    let step_line = |text: &mut String, id: &str, params: &serde_json::Value| {
        if matches!(detail, prefs::LogDetail::SessionsOnly) {
            return;
        }
        let name = step_name(id);
        text.push_str(&format!("\t{name}{nl}"));
        if detailed {
            text.push_str(&format!("\t\t{name}{nl}"));
            for line in parameter_lines(id, params) {
                text.push_str(&format!("\t\t\t{line}{nl}"));
            }
        }
    };
    let step_lines = |text: &mut String, steps: &[(String, serde_json::Value)]| {
        for (id, params) in steps.iter().filter(|(id, _)| !is_session_command(id)) {
            step_line(text, id, params);
        }
    };
    let mut done = 0;
    for (after, event) in events {
        let upto = (*after).clamp(done, steps.len());
        step_lines(&mut text, &steps[done..upto]);
        done = upto;
        if let LogEvent::Step(id, params) = event {
            step_line(&mut text, id, params);
            continue;
        }
        text.push_str(&format!("{stamp}\t{}{nl}", event.text()));
        if let Some(name) = event.event().filter(|_| detailed) {
            text.push_str(&format!("\t\t{name}{nl}"));
        }
    }
    step_lines(&mut text, &steps[done..]);
    text
}

/// The documents opened, saved and closed since the last pass, each with the number of this pass's journal steps
/// (those from `start`) its line follows. Opens and saves are the ones [`history_log_opened`] and
/// [`history_log_saved`] were told of, in their place among the steps; the saved revision is no sign of a save,
/// since view changes move it on a clean document. A file that reached the session by another way is opened before
/// the steps. A close a command made is the one [`history_log_closes`] noted, in its place among the steps; any other
/// comes from the open documents against what the last pass saw, after the steps, so every way of closing reaches
/// the log: a document that had an opened or saved line gets its closed line under the same file name, also when it
/// was opened and closed between two passes. A save that wrote a copy gives its Save or Save As step back its line.
/// The reports and the view are consumed whether or not the log writes, so turning the log on never writes old
/// events.
fn session_events(app: &mut PhotocraftApp, start: usize, end: usize) -> Vec<(usize, LogEvent)> {
    let generation = app.session.documents_generation();
    let docs = app.session.documents();
    let previous = &app.prefs_rt.log_docs;
    // A direct path assignment does not change the document generation.
    if app.prefs_rt.log_reports.is_empty()
        && app.prefs_rt.log_close_state == Some((generation, 0))
        && docs.len() == previous.len()
        && docs.iter().zip(previous).all(|(d, (id, name))| {
            d.doc.id.0 == *id && d.path.as_deref().map(file_name).or(name.as_deref()).or(d.source_filename.as_deref()) == name.as_deref()
        })
    {
        return Vec::new();
    }
    app.prefs_rt.log_close_state = Some((generation, 0));
    let mut seen = std::mem::take(&mut app.prefs_rt.log_docs);
    let mut slots: HashMap<_, _> = seen.iter().enumerate().map(|(i, (id, _))| (*id, i)).collect();
    let steps = end.saturating_sub(start);
    let mut events = Vec::new();
    for report in std::mem::take(&mut app.prefs_rt.log_reports) {
        let place = |at: usize| at.saturating_sub(start).min(steps);
        match report {
            LogReport::Opened(at, id, name) => {
                // The id was already open: that document went and this one took its id since the last pass.
                if let Some(old) = slots.insert(id, seen.len()).and_then(|i| seen[i].1.take()) {
                    events.push((place(at), LogEvent::Closed(old)));
                }
                seen.push((id, Some(name.clone())));
                events.push((place(at), LogEvent::Opened(name)));
            }
            LogReport::Saved(at, id, path) => {
                let i = *slots.entry(id).or_insert_with(|| {
                    seen.push((id, None));
                    seen.len() - 1
                });
                seen[i].1 = Some(file_name(&path).to_owned());
                events.push((place(at), LogEvent::Saved(path)));
            }
            LogReport::Copied(at, removed) => {
                let step = removed.as_ref().or_else(|| app.session.journal.get(at));
                if let Some((id, params)) = step.filter(|(id, _)| matches!(id.as_str(), "file.save" | "file.saveAs")) {
                    events.push((place(at), LogEvent::Step(id.clone(), params.clone())));
                }
            }
            LogReport::Closed(at, id) => {
                if let Some(name) = slots.remove(&id).and_then(|i| seen[i].1.take()) {
                    events.push((place(at), LogEvent::Closed(name)));
                }
            }
        }
    }
    let mut now = Vec::with_capacity(docs.len());
    let mut found = Vec::new();
    for d in docs {
        let known = slots.get(&d.doc.id.0).copied();
        let prior_name = known.and_then(|i| seen[i].1.take());
        // The file the document is in now; else the name it was opened under (a read-only file and a template keep
        // no path); else the name a file admitted as bytes (a drop, the web build) came with.
        let name = d.path.as_deref().map(|p| file_name(p).to_owned()).or(prior_name).or_else(|| d.source_filename.clone());
        if known.is_none()
            && let Some(name) = &name
        {
            found.push((0, LogEvent::Opened(name.clone())));
        }
        now.push((d.doc.id.0, name));
    }
    app.prefs_rt.log_docs = now;
    found.extend(events);
    // Only unreported closes still have a name. The slots keep their original order.
    found.extend(seen.into_iter().filter_map(|(_, name)| name.map(|name| (steps, LogEvent::Closed(name)))));
    // Stable: events at the same place keep the order they were reported in.
    found.sort_by_key(|(at, _)| *at);
    found
}

impl super::Runtime {
    /// Save All removes its save from the recorded action. Keep the log entry and adjust the later journal positions.
    pub(crate) fn log_removed_save(&mut self, at: usize, step: (String, serde_json::Value)) {
        if self.log_len > at {
            self.log_len -= 1;
        }
        for report in &mut self.log_reports {
            let pos = match report {
                LogReport::Copied(pos, removed) => {
                    if *pos == at && removed.is_none() {
                        *removed = Some(step.clone());
                    }
                    pos
                }
                LogReport::Opened(pos, ..) | LogReport::Saved(pos, ..) | LogReport::Closed(pos, _) => pos,
            };
            if *pos > at {
                *pos -= 1;
            }
        }
    }
}

/// Tells the History Log that the document `doc` was opened from the file named `name` (its path or file name):
/// its next pass writes the opened line. For a template opened from bytes, which takes an "Untitled-N" name, the
/// open passes the file it came from.
pub(crate) fn history_log_opened(app: &mut PhotocraftApp, doc: photocraft_doc::DocId, name: &str) {
    let at = app.session.journal.len();
    app.prefs_rt.log_reports.push(LogReport::Opened(at, doc.0, file_name(name).to_owned()));
}

/// Tells the History Log that a save writes a copy: its Save or Save As step keeps its line, as Save a Copy does, and
/// there is no saved line. The step is the one journaled next: right after an inline write, or right after a
/// background save starts, so its line stays where the command ran among the steps that follow while the file is
/// written (and, as Save a Copy's, stays when that write fails later).
pub(crate) fn history_log_copied(app: &mut PhotocraftApp) {
    let at = app.session.journal.len();
    app.prefs_rt.log_reports.push(LogReport::Copied(at, None));
}

/// Notes the documents the History Log knows that are no longer open, after a command ran: each closed line goes
/// where the close happened among the steps, before the steps that follow it.
pub(crate) fn history_log_closes(app: &mut PhotocraftApp) {
    let generation = app.session.documents_generation();
    if app.prefs_rt.log_close_state == Some((generation, app.prefs_rt.log_reports.len())) {
        return;
    }
    let open: HashSet<_> = app.session.documents().iter().map(|d| d.doc.id.0).collect();
    let previous = &app.prefs_rt.log_docs;
    let mut missing: HashMap<_, _> = previous.iter().enumerate().filter(|(_, (id, _))| !open.contains(id)).map(|(i, (id, _))| (*id, i)).collect();
    for (i, report) in app.prefs_rt.log_reports.iter().enumerate() {
        match report {
            LogReport::Opened(_, id, _) | LogReport::Saved(_, id, _) if !open.contains(id) => {
                missing.entry(*id).or_insert(previous.len() + i);
            }
            LogReport::Closed(_, id) => {
                missing.remove(id);
            }
            _ => {}
        }
    }
    let mut closed: Vec<_> = missing.into_iter().collect();
    closed.sort_unstable_by_key(|(_, order)| *order);
    let at = app.session.journal.len();
    app.prefs_rt.log_reports.extend(closed.into_iter().map(|(id, _)| LogReport::Closed(at, id)));
    app.prefs_rt.log_close_state = Some((generation, app.prefs_rt.log_reports.len()));
}

/// Tells the History Log that the document `doc` was saved to the file at `path`: its next pass writes the saved
/// line, and the document's closed line names that file.
pub(crate) fn history_log_saved(app: &mut PhotocraftApp, doc: photocraft_doc::DocId, path: &str, local_file: bool) {
    // A writer with its own root supplies its own location. Only a local file uses the working directory.
    let absolute = if local_file && std::path::Path::new(path).is_relative() && text_log(app).is_some() && app.services.append_text.is_some() {
        std::path::absolute(path).ok()
    } else {
        None
    };
    let path = absolute.as_deref().and_then(std::path::Path::to_str).unwrap_or(path);
    let at = app.session.journal.len();
    app.prefs_rt.log_reports.push(LogReport::Saved(at, doc.0, path.to_string()));
}

/// The local time stamp of a session line.
fn log_stamp() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

/// The text-file History Log settings, when the log writes a text file.
fn text_log(app: &PhotocraftApp) -> Option<prefs::HistoryLog> {
    let hl = app.session.prefs().history_log.clone();
    (hl.enabled && !hl.file_path.is_empty() && hl.destination != prefs::LogDestination::Metadata).then_some(hl)
}

/// Appends `text` to the log file; a failure shows the path and the I/O error in the status line.
fn append_log(app: &mut PhotocraftApp, hl: &prefs::HistoryLog, text: &str) {
    let Some(append) = app.services.append_text.as_mut() else { return };
    if !text.is_empty()
        && let Err(e) = append(&hl.file_path, text)
    {
        // Keep the batch consumed: the append may already have written part of it.
        // Even in an LTR interface, adjacent RTL directory names can swap across a separator.
        let direction =
            hl.file_path.split(['/', '\\']).filter_map(craft_i18n::base_direction).find(|d| d.is_rtl()).unwrap_or_else(|| crate::i18n::current().dir());
        let path = craft_i18n::path(&hl.file_path, direction);
        app.ui.status = craft_i18n::fmt(tl!("{log} ({path}): {error}"), &[("log", tl!("History Log")), ("path", &path), ("error", &e)]);
        app.ui.status_error = true;
    }
}

/// Consume each new journal batch and each session event once and append them in the reference application's format
/// (#25932): time-stamped session lines (launch, open, save, close), a tab-indented line per step, and at Detailed
/// each step's parameters. Disabled, filtered and failed batches stay consumed: a failed append may have written a
/// prefix already. Report its path and I/O error without rolling back successful edits; successful or skipped writes
/// leave unrelated status messages untouched.
fn history_log(app: &mut PhotocraftApp) {
    let launched = !std::mem::replace(&mut app.prefs_rt.log_launched, true);
    let n = app.session.journal.len();
    let start = app.prefs_rt.log_len.min(n);
    app.prefs_rt.log_len = n;
    let mut events = session_events(app, start, n);
    if launched {
        events.insert(0, (0, LogEvent::Launched));
    }
    if start == n && events.is_empty() {
        return;
    }
    let Some(hl) = text_log(app) else { return };
    let text = log_text(&log_stamp(), hl.detail, &app.session.journal[start..], &events, LOG_NL);
    append_log(app, &hl, &text);
}

/// Write the pending events and the closes for the remaining files before Quit.
pub(crate) fn history_log_quit(app: &mut PhotocraftApp) {
    history_log(app);
    let Some(hl) = text_log(app) else { return };
    let mut events: Vec<_> = app.prefs_rt.log_docs.drain(..).filter_map(|(_, name)| name.map(|name| (0, LogEvent::Closed(name)))).collect();
    events.push((0, LogEvent::Quit));
    let text = log_text(&log_stamp(), hl.detail, &[], &events, LOG_NL);
    append_log(app, &hl, &text);
}

#[cfg(test)]
mod history_log_tests;

#[cfg(test)]
mod history_log_format_tests;
