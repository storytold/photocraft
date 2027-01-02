//! The Content Credentials (Beta) panel (#31288): whether the active document has Content Credentials on, with a button
//! that turns them on. Its panel menu turns them off after the document tab menu's question (#31291), opens their
//! preferences page, the public verify site and PhotoCraft's issue tracker (#31293).

use std::sync::Arc;

use craft::behavior::IconId;
use craft::theme::variant::Tone;
use craft::ui::buttons::Button;
use craft::ui::contract::{Props as _, Show as _, ShowContainer as _, Sizing};
use craft::ui::layout_components::Stack;
use craft::ui::menu::PanelRow;
use craft::ui::notices::{Notice, NoticeIcon, NoticeLayout};
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::commands::{CommandRef, CommandSet as _, CommandState};
use photocraft_doc::DocId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::{SourceStates, derived_states};
use crate::dialogs::alerts;

/// The panel's id in the dock.
pub(crate) const PANEL: &str = "contentCredentials";

/// The panel's icon: a fingerprint, for where an image comes from.
pub(crate) const ICON: &str = "fingerprint";

/// The engine command behind the button and the Disable row.
const COMMAND: &str = "file.setContentCredentials";

/// The command behind the Preferences row.
const PREFERENCES: &str = "edit.preferences.historyLog";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft::ui::contract::CommandSet)]
#[command(prefix = "contentCredentials")]
enum CredentialsCommand {
    #[command(label = "Disable Content Credentials")]
    Disable,
    #[command(label = "Preferences")]
    Preferences,
    #[command(label = "Go to Verify")]
    Verify,
    #[command(label = "Provide Feedback")]
    Feedback,
}

/// What the panel shows of the active document.
struct Shown {
    doc: DocId,
    /// Its Content Credentials are on.
    on: bool,
    /// The setting can't change now: a free transform is open, a job runs on the document, or the command is held by
    /// something else that holds the menus (waiting Remove strokes, Compare with Original, a pending crop). The document
    /// tab's menu greys its entry for the first two (#27779).
    busy: bool,
}

fn shown(app: &PhotocraftApp) -> Option<Shown> {
    let st = app.session.active()?;
    let doc = st.doc.id;
    let busy = app.ui.transform.is_some() || app.session.job_on(doc).is_some() || !crate::menus::is_enabled(app, COMMAND);
    Some(Shown { doc, on: st.doc.content_credentials, busy })
}

/// What the panel's body shows of the holds on the setting: why it can't change now (nothing when it can), and whether
/// Preferences can open.
pub(super) fn holds(app: &PhotocraftApp) -> (Option<&'static str>, bool) {
    (shown(app).filter(|shown| shown.busy).map(|_| hold_reason(app)), crate::menus::is_enabled(app, PREFERENCES))
}

/// Why the setting can't change now, in words: the refusal of the hold that is on.
fn hold_reason(app: &PhotocraftApp) -> &'static str {
    if crate::canvas::compare_split::on(app) {
        tl!("This command is unavailable while you compare with the original. Press Esc to leave the comparison.")
    } else if app.ui.transform.is_some() {
        tl!("Commit or cancel the transform first")
    } else if crate::retouch_ui::wait::blocks(app, COMMAND) {
        tl!("Apply or reset the Remove strokes first")
    } else if crate::perspective_crop_ui::blocks_menu(app, COMMAND) {
        tl!("This command is unavailable while a Perspective Crop is pending.")
    } else {
        tl!("Finish or cancel the running operation first.")
    }
}

/// Whether the setting can't change now, for the tests.
#[cfg(test)]
pub(super) fn busy(app: &PhotocraftApp) -> bool {
    shown(app).is_some_and(|shown| shown.busy)
}

/// The panel menu's rows; the dock adds Tab Group before them, and Close and Close Tab Group after them.
pub(crate) fn panel_rows(_app: &PhotocraftApp) -> Vec<PanelRow> {
    let command = |command: CredentialsCommand| PanelRow::Command(command.into());
    vec![
        command(CredentialsCommand::Disable),
        command(CredentialsCommand::Preferences),
        PanelRow::Separator,
        command(CredentialsCommand::Verify),
        command(CredentialsCommand::Feedback),
    ]
}

/// The states of the panel menu's rows: Disable Content Credentials needs an active document that has them on and can
/// change them now; Preferences is as enabled as the command it opens, which waiting Remove strokes and Compare with
/// Original hold; the links are always enabled.
pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> Arc<SourceStates> {
    let can_disable = shown(app).is_some_and(|shown| shown.on && !shown.busy);
    let can_open_preferences = crate::menus::is_enabled(app, PREFERENCES);
    derived_states(app, name, &(can_disable, can_open_preferences), || {
        vec![
            (CredentialsCommand::Disable.into(), CommandState::new().enabled(can_disable)),
            (CredentialsCommand::Preferences.into(), CommandState::new().enabled(can_open_preferences)),
            (CredentialsCommand::Verify.into(), CommandState::new()),
            (CredentialsCommand::Feedback.into(), CommandState::new()),
        ]
    })
}

/// Runs a fired command of the panel menu.
pub(crate) fn run_fired(app: &mut PhotocraftApp, ctx: &egui::Context, command: &CommandRef) -> bool {
    let Some(command) = CredentialsCommand::from_ref(command) else { return false };
    match command {
        // The document tab menu's question (#27779): Yes turns them off, No and Escape change nothing.
        CredentialsCommand::Disable => {
            if let Some(shown) = shown(app).filter(|shown| shown.on && !shown.busy) {
                crate::dialogs::content_credentials_prompt::ask(app, shown.doc);
            }
        }
        CredentialsCommand::Preferences => {
            let opened = crate::menus::invoke(app, ctx, PREFERENCES, json!({}));
            alerts::report(app, opened);
        }
        CredentialsCommand::Verify => drop(crate::links::open(app, ctx, crate::links::CONTENT_CREDENTIALS_VERIFY)),
        CredentialsCommand::Feedback => drop(crate::links::open(app, ctx, crate::links::ISSUES)),
    }
    ctx.request_repaint();
    true
}

fn line(ui: &mut egui::Ui, text: &'static str) {
    let _ = Notice::new(Tone::Neutral, text).icon(NoticeIcon::None).layout(NoticeLayout::Inline).show(ui);
}

/// The panel body. It reads the active document each frame, so it follows a switch of tabs and a change of the setting
/// from anywhere else.
pub(crate) fn body(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let Some(shown) = shown(app) else {
        line(ui, tl!("Open a document to see its Content Credentials."));
        return;
    };
    // A greyed button can't take focus, so the reason is a line of text, not only a tooltip; it is said once when the hold begins.
    let reason = shown.busy.then(|| hold_reason(app));
    let held_id = egui::Id::unique("content-credentials-held");
    // (the reason last drawn, the frame it began in, what that change says): a second pass of the same frame says it again,
    // which the frame's announcements keep once.
    type Held = (Option<&'static str>, u64, Option<&'static str>);
    let now = ui.ctx().cumulative_frame_nr();
    let (before, began, said) = ui.ctx().data(|data| data.get_temp::<Held>(held_id)).unwrap_or((None, 0, None));
    let said = if before != reason {
        // A new hold, a changed reason and the end of the hold are said; the first frame of the panel says nothing.
        let said = (before.is_some() || reason.is_some()).then(|| reason.unwrap_or(tl!("Content Credentials can be changed again.")));
        ui.ctx().data_mut(|data| data.insert_temp::<Held>(held_id, (reason, now, said)));
        said
    } else if began == now {
        said
    } else {
        None
    };
    if let Some(said) = said {
        craft::ui::runtime::access::announce(ui.ctx(), said, craft::ui::runtime::access::Politeness::Polite);
    }
    let mut enable = false;
    Stack::new().sizing(Sizing::FillWidth).show(ui, |ui, _| {
        if shown.on {
            let _ = Notice::new(Tone::Neutral, tl!("Content Credentials are on for this document."))
                .icon(NoticeIcon::Custom(IconSpec::svg(IconId::new(ICON))))
                .layout(NoticeLayout::Inline)
                .show(ui);
            line(ui, tl!("Saved files don't carry them yet."));
            if let Some(reason) = reason {
                line(ui, reason);
            }
            return;
        }
        line(ui, tl!("Content Credentials are off for this document."));
        line(ui, tl!("Content Credentials record how an image was made and edited, so others can check where it came from."));
        if let Some(reason) = reason {
            line(ui, reason);
        }
        enable = Button::new(tl!("Enable Content Credentials")).enabled(!shown.busy).sizing(Sizing::FillWidth).show(ui).clicked();
    });
    if enable {
        let ctx = ui.ctx().clone();
        // The command names the active document itself; it adds no history step.
        if let Err(error) = crate::menus::invoke(app, &ctx, COMMAND, json!({"enabled": true})) {
            alerts::report_error(app, error);
        }
    }
}
