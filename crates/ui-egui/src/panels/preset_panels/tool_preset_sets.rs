//! The Tool Presets panel menu's preset sets (#17820): Reset, Load, Save and Replace Tool Presets…, the bundled sets
//! and the sets saved through Save Tool Presets…, listed by name.
//!
//! Reset, a bundled set and a saved set first ask whether to replace the list (OK), leave it (Cancel) or add the set
//! after it (Append). OK then asks whether to save the current presets first (Yes, No, Cancel), only when the list
//! changed since it was last loaded or saved (#26029); Yes opens the save dialog and goes on once the file is written.
//! Replace Tool Presets… asks the save question first and then opens the Load dialog, whose file takes the list's place;
//! Load Tool Presets… appends with no question.
//! A file that is not a tool preset file is refused in an alert and changes nothing.
//!
//! Every change runs an engine command (`tool.presets.reset`, `tool.presets.loadSet`, `tool.presets.load`,
//! `tool.presets.save`), so the control channel and MCP do the same without the questions.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use craft::host::PickRequest;
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_engine::EngineError;
use photocraft_engine::presets::PresetsExt;
use photocraft_engine::presets::tools::{SET_EXTENSION, TYPE_SET, dialog_folder, saved_set_name, sets_on_disk};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::alerts;

/// The file name Save Tool Presets… suggests.
pub(crate) const SUGGESTED_FILE: &str = "Untitled Tool Presets.pcpresets";

/// How long the menu shows one reading of the saved sets, in seconds: the dock asks for its rows in every frame that
/// shows the panel, so a file another program adds or deletes shows up this much later.
const READING_LASTS: f64 = 1.0;

/// A reading that took long (a remembered set on a network drive that is gone) lasts this many times as long as it took,
/// so the disk is not asked all the time.
const SLOW_READING_LASTS: f64 = 10.0;

/// How long a frame waits for the first reading and for the one after a save: a disk that answers has the menu complete
/// at once, and one that does not holds up the window no longer than this. The sets then follow when it answers.
#[cfg(not(test))]
const FIRST_READING_WAIT: Duration = Duration::from_millis(250);
#[cfg(test)]
const FIRST_READING_WAIT: Duration = Duration::from_secs(20);

/// [`Reading::until`] of sets that a frame has to read again, waiting for them [`FIRST_READING_WAIT`].
const AT_ONCE: f64 = f64::NEG_INFINITY;

/// The saved sets, as (name, path).
type Sets = Vec<(String, String)>;

/// What a reading finds: the sets, or why the folder could not be read.
type Found = std::io::Result<Sets>;

/// Where a reading thread puts what it found and the seconds it took.
type Answer = Arc<Mutex<Receiver<(Found, f64)>>>;

/// The saved sets as last read from disk, and what they were read for.
#[derive(Clone)]
struct Reading {
    /// When the sets are read again; [`AT_ONCE`] before the first reading and after a save.
    until: f64,
    folder: Option<PathBuf>,
    remembered: Vec<String>,
    sets: Arc<Sets>,
    /// The thread at the next reading.
    next: Option<Answer>,
}

impl Reading {
    /// Takes the next reading if it is done within `wait`; until then the last one stands.
    fn take_next(&mut self, now: f64, wait: Duration) {
        let Some(next) = &self.next else { return };
        let next = next.lock().unwrap_or_else(PoisonError::into_inner);
        // Looks before it waits: the web's answer is always there, and a wait needs a clock the web's `std` lacks.
        let answer = match next.try_recv() {
            Err(TryRecvError::Empty) if !wait.is_zero() => next.recv_timeout(wait).map_err(|error| match error {
                RecvTimeoutError::Timeout => TryRecvError::Empty,
                RecvTimeoutError::Disconnected => TryRecvError::Disconnected,
            }),
            answer => answer,
        };
        drop(next);
        match answer {
            Ok((found, took)) => {
                // A folder that can't be read leaves the last list standing, to be read again later.
                match found {
                    Ok(sets) => self.sets = Arc::new(sets),
                    Err(error) => log::debug!("the tool presets folder could not be read: {error}"),
                }
                self.until = now + READING_LASTS.max(took * SLOW_READING_LASTS);
            }
            Err(TryRecvError::Empty) => return,
            // No thread, or it ended without an answer: tried again later.
            Err(TryRecvError::Disconnected) => self.until = now + READING_LASTS,
        }
        self.next = None;
    }
}

fn reading_id() -> egui::Id {
    egui::Id::unique("photocraft-tool-preset-sets")
}

/// Runs `read` on a thread of its own, since a network drive that is gone can take long to say so, and asks for a frame
/// when it is done. The web has no threads and no disk to wait for.
fn read_in_background(ctx: &egui::Context, read: impl FnOnce() -> Found + Send + 'static) -> Answer {
    let (answer, answered) = channel();
    let ctx = ctx.clone();
    let work = move || {
        let started = web_time::Instant::now();
        let found = read();
        // Nobody listens any more once other sets were asked for.
        let _ = answer.send((found, started.elapsed().as_secs_f64()));
        ctx.request_repaint();
    };
    #[cfg(target_arch = "wasm32")]
    work();
    #[cfg(not(target_arch = "wasm32"))]
    if let Err(error) = std::thread::Builder::new().name("tool-preset-sets".into()).spawn(work) {
        log::warn!("the tool preset sets could not be read: {error}");
    }
    Arc::new(Mutex::new(answered))
}

/// The saved sets the panel menu lists, as (name, path), by name: `tool.presets.list`'s sets, read again when the last
/// reading is over. Asks for a frame at that time, so a shown panel follows the files without any input.
pub(crate) fn listed(app: &PhotocraftApp) -> Arc<Sets> {
    listed_by(app, FIRST_READING_WAIT, sets_on_disk)
}

/// [`listed`] with the sets `read` finds for a folder and the remembered paths, and `patience` for
/// [`FIRST_READING_WAIT`].
pub(crate) fn listed_by(app: &PhotocraftApp, patience: Duration, read: impl FnOnce(Option<&Path>, &[String]) -> Found + Send + 'static) -> Arc<Sets> {
    let presets = app.session.presets();
    let ctx = app.ctx();
    let now = ctx.input(|i| i.time);
    let kept = ctx.data(|data| data.get_temp::<Reading>(reading_id()));
    let mut reading = match kept {
        Some(kept) if kept.folder == presets.tool_presets_folder && kept.remembered == presets.tool_preset_sets => kept,
        // The sets read before stand until the new ones are there.
        kept => Reading {
            until: AT_ONCE,
            folder: presets.tool_presets_folder.clone(),
            remembered: presets.tool_preset_sets.clone(),
            sets: kept.map(|r| r.sets).unwrap_or_default(),
            next: None,
        },
    };
    let mut wait = Duration::ZERO;
    if reading.next.is_none() && now >= reading.until {
        let (folder, remembered) = (reading.folder.clone(), reading.remembered.clone());
        // Only the frame that starts it waits: a later one takes the answer if it is there.
        if reading.until == AT_ONCE {
            wait = patience;
        }
        reading.next = Some(read_in_background(ctx, move || read(folder.as_deref(), &remembered)));
    }
    reading.take_next(now, wait);
    if reading.next.is_none() {
        ask_for_frame(ctx, reading.until - now);
    }
    let sets = Arc::clone(&reading.sets);
    ctx.data_mut(|data| data.insert_temp(reading_id(), reading));
    sets
}

/// Has the sets read again in the next frame that shows them, also when a reading is under way: it can have missed the
/// file just written.
fn read_again(ctx: &egui::Context) {
    ctx.data_mut(|data| {
        if let Some(mut reading) = data.get_temp::<Reading>(reading_id()) {
            (reading.until, reading.next) = (AT_ONCE, None);
            data.insert_temp(reading_id(), reading);
        }
    });
}

/// Asks for a frame in `seconds`. A frame drawn earlier can drop the request, so every use of a reading asks again.
fn ask_for_frame(ctx: &egui::Context, seconds: f64) {
    if let Ok(wait) = Duration::try_from_secs_f64(seconds) {
        ctx.request_repaint_after(wait);
    }
}

/// The names of the last reading, without reading the disk; `None` when nothing was read yet.
#[cfg(test)]
pub(crate) fn last_read(ctx: &egui::Context) -> Option<Vec<String>> {
    let kept = ctx.data(|data| data.get_temp::<Reading>(reading_id()))?;
    Some(kept.sets.iter().map(|(name, _)| name.clone()).collect())
}

/// What a Replace / Append question puts into the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    /// The default presets (`tool.presets.reset`).
    Defaults,
    /// A bundled set by its `tool.presets.loadSet` id.
    Bundled(&'static str),
    /// A saved set by its path.
    Saved(String),
}

/// What comes after the save question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Then {
    /// The source in place of the list.
    Replace(Source),
    /// The Load dialog, whose file takes the list's place (Replace Tool Presets…).
    LoadInstead,
}

/// The tag of the Replace / Cancel / Append question.
pub(crate) struct ReplaceQuestion(pub(crate) Source);

/// The tag of the Yes / No / Cancel save question.
pub(crate) struct SaveQuestion(pub(crate) Then);

/// A bundled set's translated menu label.
pub(crate) fn bundled_label(set: &str) -> &'static str {
    if set == TYPE_SET { tl!("Type Size Presets") } else { tl!("Print Size Presets") }
}

/// Opens `prompt`, or says why it could not open: another question is up.
fn ask(app: &mut PhotocraftApp, prompt: StandardPrompt) {
    if alerts::open_prompt(app, prompt).is_err() {
        alerts::report_error(app, tl!("Answer the open question first, then try again."));
    }
}

/// Reset Tool Presets…, a bundled set or a saved set: asks whether to replace the list or append `source` to it.
pub(crate) fn ask_replace(app: &mut PhotocraftApp, source: Source) {
    let message = match &source {
        Source::Defaults => tl!("Replace the current tool presets with the default tool presets?").to_owned(),
        Source::Bundled(set) => crate::i18n::fmt(tl!("Replace the current tool presets with the {set} set?"), &[("set", bundled_label(set))]),
        Source::Saved(path) => crate::i18n::fmt(tl!("Replace the current tool presets with the {set} set?"), &[("set", &saved_set_name(path))]),
    };
    let prompt = StandardPrompt::custom(message)
        .title(tl!("Tool Presets").to_owned())
        .paragraph(tl!("Append adds them after the current tool presets.").to_owned())
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .button(PromptChoice::Alternate, tl!("Append").to_owned())
        .tag(ReplaceQuestion(source));
    ask(app, prompt);
}

/// Asks whether to save the current tool presets before `then` replaces them, when they changed since they were last
/// loaded or saved; otherwise `then` goes on at once.
pub(crate) fn ask_save(app: &mut PhotocraftApp, then: Then) {
    if !photocraft_engine::presets::tools::tool_presets_changed(&app.session) {
        go_on(app, then);
        return;
    }
    let prompt = StandardPrompt::custom(tl!("Save the current tool presets before they are replaced?").to_owned())
        .title(tl!("Tool Presets").to_owned())
        .button(PromptChoice::Proceed, tl!("Yes").to_owned())
        .button(PromptChoice::Alternate, tl!("No").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .tag(SaveQuestion(then));
    ask(app, prompt);
}

/// The `PROMPTS` entry of both questions; `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    if let Some(ReplaceQuestion(source)) = answer.take_tag::<ReplaceQuestion>() {
        match answer.choice {
            PromptChoice::Proceed => ask_save(app, Then::Replace(source)),
            PromptChoice::Alternate => take_in(app, &source, "append"),
            _ => {}
        }
        return true;
    }
    if let Some(SaveQuestion(then)) = answer.take_tag::<SaveQuestion>() {
        match answer.choice {
            PromptChoice::Proceed => save(app, Some(then)),
            PromptChoice::Alternate => go_on(app, then),
            _ => {}
        }
        return true;
    }
    false
}

/// What follows the save question once it is answered (and a Yes has saved).
fn go_on(app: &mut PhotocraftApp, then: Then) {
    match then {
        Then::Replace(source) => take_in(app, &source, "replace"),
        Then::LoadInstead => load(app, "replace"),
    }
}

/// Runs the command that puts `source` into the list in `mode`; a refusal shows in an alert.
fn take_in(app: &mut PhotocraftApp, source: &Source, mode: &str) {
    let result = match source {
        Source::Defaults => app.run_typed("tool.presets.reset", json!({"mode": mode})),
        Source::Bundled(set) => app.run_typed("tool.presets.loadSet", json!({"set": set, "mode": mode})),
        Source::Saved(path) => app.run_typed("tool.presets.load", json!({"path": path, "mode": mode})),
    };
    if let Err(error) = result {
        let message = match source {
            Source::Saved(path) if file_is_gone(path, &error) => {
                crate::i18n::fmt(tl!("The {set} set could not be loaded: its file was not found."), &[("set", &saved_set_name(path))])
            }
            Source::Saved(path) => refusal(&saved_set_name(path), &error),
            Source::Defaults | Source::Bundled(_) => reason(&error),
        };
        refuse(app, message);
    } else {
        // Keep the same preset row when it remains uniquely identifiable. Reconcile its
        // occurrence after sorted appends, and discard it when replacement removes it.
        crate::preset_panels::tool_presets::reconcile_selection(app);
    }
}

/// Shows `message` in an alert and in the status bar, where the refused command left its own error.
fn refuse(app: &mut PhotocraftApp, message: String) {
    alerts::report_error(app, message.replace('\n', " "));
    alerts::alert(app, message);
}

/// Whether loading the saved set at `path` failed because no file is there any more: the engine's error for opening the
/// file, which starts with the path. Another `Other` refusal (the open live-shape question, say) is not this.
fn file_is_gone(path: &str, error: &EngineError) -> bool {
    matches!(error, EngineError::Other(text) if text.starts_with(&format!("{path}: "))) && matches!(std::path::Path::new(path).try_exists(), Ok(false))
}

/// Why a command refused, without its id: the control channel's text names the command, an alert must not.
fn reason(error: &EngineError) -> String {
    match error {
        EngineError::BadParams { msg, .. } => msg.clone(),
        EngineError::Disabled(_, why) => why.clone(),
        other => other.to_string(),
    }
}

/// The alert for a file or set `name` that `tool.presets.load` refused. A file that is no tool preset file gets one
/// plain sentence; any other refusal keeps its reason, on a line of its own because `i18n::fmt` would fill a
/// placeholder inside the name.
fn refusal(name: &str, error: &EngineError) -> String {
    let reason = reason(error);
    if reason.starts_with("not a tool preset file") {
        crate::i18n::fmt(tl!("{file} is not a tool preset file."), &[("file", name)])
    } else {
        let message = crate::i18n::fmt(tl!("{file} could not be loaded."), &[("file", name)]);
        format!("{message}\n{reason}")
    }
}

/// Load Tool Presets… (`mode` "append") and the Load dialog of Replace Tool Presets… (`mode` "replace"): the chosen
/// file's tool presets; a file that is not one is refused in an alert and changes nothing.
pub(crate) fn load(app: &mut PhotocraftApp, mode: &'static str) {
    let start = match dialog_folder(&app.session) {
        Some(folder) => Some(folder.to_string_lossy().into_owned()),
        None => crate::file_dialog::last_used_dir(&app.ui.recent_files),
    };
    let picked = app.pick_file_bytes_titled(&[SET_EXTENSION], start, None, None, None, move |app, name, bytes| {
        let data = photocraft_engine::paint::tile::b64_encode(&bytes);
        match app.run_typed("tool.presets.load", json!({"data": data, "mode": mode})) {
            Ok(reply) => {
                crate::preset_panels::tool_presets::reconcile_selection(app);
                app.ui.status_error = false;
                app.ui.status = crate::i18n::fmt(tl!("Loaded tool presets from {file}"), &[("file", &crate::file_open::display_name(&name))]);
                Ok(reply)
            }
            Err(error) => {
                refuse(app, refusal(&crate::file_open::display_name(&name), &error));
                Ok(Value::Null)
            }
        }
    });
    report_pick(app, picked);
}

/// Save Tool Presets…: every tool preset into the file the save dialog names, which the menu then lists; `then` goes
/// on once the file is written (Yes in the save question).
pub(crate) fn save(app: &mut PhotocraftApp, then: Option<Then>) {
    let bytes = match app.run("tool.presets.save", json!({})) {
        Ok(reply) => reply["data"].as_str().and_then(photocraft_engine::paint::tile::b64_decode),
        Err(error) => {
            alerts::report_error(app, error);
            return;
        }
    };
    let Some(bytes) = bytes else {
        alerts::report_error(app, tl!("The tool presets could not be saved."));
        return;
    };
    let write_to = move |app: &mut PhotocraftApp, path: String| {
        let write = app.services.write.as_mut().ok_or("no writer configured")?;
        write(&path, &bytes)?;
        // A browser download is no file the app can load again: only a file on disk is listed.
        if !app.services.write_unconfirmed {
            app.run("tool.presets.save", json!({"path": path, "listOnly": true}))?;
            // The menu lists the new file at once.
            read_again(app.ctx());
        }
        app.ui.status_error = false;
        app.ui.status = crate::i18n::fmt(tl!("Saved tool presets to {file}"), &[("file", &crate::file_open::display_name(&path))]);
        if let Some(then) = then {
            go_on(app, then);
        }
        Ok(json!({"path": path}))
    };
    let picked = match dialog_folder(&app.session) {
        // Not `pick_save`, which takes the chosen folder for the open document's own.
        Some(folder) => {
            let request = PickRequest::save("toolPresets")
                .directory(folder)
                .file_name(SUGGESTED_FILE)
                .suggested_extension(SET_EXTENSION)
                .filter(tl!("Tool Presets"), &[SET_EXTENSION]);
            app.ask_file(request, move |app, picked| {
                let path = crate::file_dialog::path_strings(&picked).into_iter().next().ok_or(crate::file_dialog::UNEXPECTED)?;
                write_to(app, path)
            })
        }
        None => app.pick_save(SUGGESTED_FILE, write_to),
    };
    report_pick(app, picked);
}

/// A file dialog that could not open says why; one that opened reports through its own answer.
fn report_pick(app: &mut PhotocraftApp, picked: Result<Value, String>) {
    if let Err(error) = picked
        && error != crate::file_dialog::CANCELLED
    {
        alerts::report_error(app, error);
    }
}

#[cfg(test)]
#[path = "tool_preset_set_errors_tests.rs"]
mod tool_preset_set_errors_tests;
