//! Preferences › File Handling › Save Changes to File Automatically (#13563): while it is on, the
//! desktop app saves the document in front to its own `.pcraft` file every `saveToFileMinutes`
//! minutes when it has unsaved changes. The save is File › Save's own (`file.save`), so a file
//! another app changed since PhotoCraft read or wrote it is still asked about, Save in Background
//! applies, and the status bar reports it as usual.
//!
//! Only a save that writes the native file back is made: a document that has never been saved, or
//! whose file is another format, still needs File › Save (a PSD or a flat file can ask for options
//! or keep less than the document holds). A round waits while a dialog is open, a pointer button
//! is held (a stroke or drag), an action records (the save would be recorded as a step), or a job
//! or another save is running. Crash-recovery autosaves are unchanged, whatever this preference
//! says. The web build saves by downloading, so it makes no automatic saves.

use serde_json::json;
use web_time::{Duration, Instant};

use crate::PhotocraftApp;

/// The automatic saves' timer.
#[derive(Default)]
pub(crate) struct Timer {
    /// When the interval last started.
    last: Option<Instant>,
}

/// How long a round that found the app busy waits before it looks again.
const RETRY: Duration = Duration::from_secs(1);

/// Per frame: saves the document in front when the interval has passed and nothing is under way
/// → when the timer wants the next frame (none while the preference is off).
pub(crate) fn tick(app: &mut PhotocraftApp, ctx: &egui::Context, now: Instant) -> Option<Instant> {
    let fh = &app.session.prefs().file_handling;
    if !fh.save_to_file_automatically || cfg!(target_arch = "wasm32") {
        app.save_to_file.last = None;
        return None;
    }
    let interval = Duration::from_secs(u64::from(fh.save_to_file_minutes.max(1)) * 60);
    let Some(last) = app.save_to_file.last.filter(|t| *t <= now) else {
        // Turned on just now: the interval starts here.
        app.save_to_file.last = Some(now);
        return Some(now + interval);
    };
    if now < last + interval {
        return Some(last + interval);
    }
    if busy(app, ctx) {
        return Some(now + RETRY);
    }
    app.save_to_file.last = Some(now);
    save_front(app, ctx);
    Some(now + interval)
}

/// Whether something under way would be cut into by a save now.
fn busy(app: &PhotocraftApp, ctx: &egui::Context) -> bool {
    app.dialog_open()
        || app.save_options_open()
        || app.saving()
        || app.session.recording.target.is_some()
        || !app.session.jobs().is_empty()
        || ctx.input(|i| i.pointer.any_down())
}

/// Whether the document in front has unsaved changes and a `.pcraft` file to write them back to.
fn saves_quietly(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|d| {
        d.is_dirty()
            && d.path.as_deref().is_some_and(|p| {
                std::path::Path::new(p).extension().is_some_and(|e| e.eq_ignore_ascii_case("pcraft")) && photocraft_engine::file_cmds::holds_at(&d.doc, p)
            })
    })
}

/// Saves the document in front as File › Save does, when [`saves_quietly`] allows it → whether a
/// save started. A failure shows in the status bar; the next round tries again.
pub(crate) fn save_front(app: &mut PhotocraftApp, ctx: &egui::Context) -> bool {
    if !saves_quietly(app) {
        return false;
    }
    match crate::menus::invoke(app, ctx, "file.save", json!({})) {
        Ok(_) => true,
        Err(e) => {
            app.ui.status = crate::i18n::fmt(tl!("Couldn't save automatically: {error}"), &[("error", &e)]);
            app.ui.status_error = true;
            false
        }
    }
}
