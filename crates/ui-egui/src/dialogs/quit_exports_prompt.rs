//! Quitting asks before it ends an export that is still writing its files: the process ends with
//! the window, and the files the export had not reached are never written. Quit Anyway goes on to
//! the unsaved-changes question as ever, so a job that is stuck never keeps the app open.
//!
//! Saves and prints are not asked about: the close waits for them
//! ([`crate::discard_ui::close_decision`]).

use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_engine::file_cmds::RAW_SAVE_IMAGES;

use super::alerts;
use crate::PhotocraftApp;

/// The commands whose background job writes one file after another.
const EXPORTS: &[&str] = &["file.automate.batch", "file.export.dataSetsAsFiles", RAW_SAVE_IMAGES];

/// Tag of the question.
struct QuitDuringExport;

/// Holds a quit back behind the question while an export runs; `false` lets it go on. Quit Anyway
/// counts for the one quit it repeats.
pub(crate) fn ask_before_quit(app: &mut PhotocraftApp) -> bool {
    // A window that can't draw could never show the question.
    if std::mem::take(&mut app.jobs.quit_exports) || app.window_lost {
        return false;
    }
    let Some(job) = app.session.jobs().into_iter().find(|job| EXPORTS.contains(&job.command.as_str())) else { return false };
    let message = crate::i18n::fmt(
        tl!("“{label}” is still writing files. If you quit now, the files it has not written yet will be missing."),
        &[("label", tl!(&job.label))],
    );
    let prompt = StandardPrompt::custom(message)
        .title(tl!("PhotoCraft").to_owned())
        .button(PromptChoice::Proceed, tl!("Quit Anyway").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .default_choice(PromptChoice::Cancel)
        .tag(QuitDuringExport);
    // One prompt at a time: a second quit leaves the open question, this one or Batch's own, as it is.
    if alerts::open_prompt(app, prompt).is_err() {
        alerts::report_error(app, tl!("Answer the open question first."));
    }
    true
}

/// Whether the question is up.
pub(crate) fn open(app: &PhotocraftApp) -> bool {
    alerts::prompt_tagged::<QuitDuringExport>(app).is_some()
}

/// The `PROMPTS` entry: Quit Anyway asks the window to close again. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    if answer.take_tag::<QuitDuringExport>().is_none() {
        return false;
    }
    if answer.choice == PromptChoice::Proceed {
        app.jobs.quit_exports = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
    true
}

#[cfg(test)]
#[path = "quit_exports_prompt_tests.rs"]
mod tests;
