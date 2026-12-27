//! Plugins › Development (#30807): shown while the developer mode preference was on at the start of the app. It opens the
//! plug-in guide and starts and stops the two recordings to a JSON file (#29389, #29391); the engine writes the file
//! ([`photocraft_engine::development_record_cmds`]), the shell reports the menu commands and the alerts to it.

use craft::host::PickRequest;
use craft::menu::Row;
use craft::ui::dialog::HostedAlert;
use photocraft_engine::Session;
use photocraft_engine::development_record_cmds::{RECORD_COMMANDS, RECORD_EVENTS, RecordKind, STOP, Steps};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::alerts;

/// The top-level menu, which shows only while it has entries.
pub(super) const MENU: &str = "Plugins";

/// The shell's part of the Development menu.
#[derive(Default)]
pub(crate) struct Development {
    /// The developer mode this run of the app started with: a change of the preference shows after a restart.
    mode: Option<bool>,
    /// Whether a pass of this frame had an automation client's input. A frame can run its passes again for the layout.
    frame_client: bool,
    /// [`Self::frame_client`] of the frame before, whose commands run in this one.
    last_frame_client: bool,
    /// The alerts whose opening a recording has, until their closing is reported.
    alerts: Vec<OpenAlert>,
}

struct OpenAlert {
    /// The recording that has its opening.
    recording: Option<u64>,
    /// Whether it is an alert with "Don't show again" (a prompt of the host) or a plain one.
    once: bool,
    title: Option<String>,
    message: String,
}

/// Whether the Development menu shows.
pub(crate) fn developer_mode(app: &PhotocraftApp) -> bool {
    app.development.mode.unwrap_or_else(|| app.session.prefs().plug_ins.enable_developer_mode)
}

/// Before a frame runs commands: whether its input is an automation client's, which a recording leaves out.
pub(crate) fn frame_starts(app: &mut PhotocraftApp) {
    app.session.development.client = app.automation_input;
    let mode = developer_mode(app);
    app.development.mode = Some(mode);
}

/// A pass ended.
pub(crate) fn pass_ends(app: &mut PhotocraftApp) {
    app.development.frame_client |= std::mem::take(&mut app.session.development.client);
}

/// Runs what the input of the frame before asked for, under that input's origin.
pub(crate) fn for_last_frame(app: &mut PhotocraftApp, run: impl FnOnce(&mut PhotocraftApp)) {
    let client = std::mem::replace(&mut app.session.development.client, app.development.last_frame_client);
    run(app);
    app.session.development.client = client;
}

/// After a frame's dialogs ran: reports the alerts that closed, and shows why a recording ended by itself.
pub(crate) fn frame_ends(app: &mut PhotocraftApp) {
    let host = &app.framework.dialogs;
    let (plain, once) = (host.get::<HostedAlert>().is_some(), alerts::prompt_tagged::<alerts::AlertOnce>(app).is_some());
    close_alerts(app, |alert| if alert.once { !once } else { !plain });
    if let Some(error) = app.session.development.take_failure() {
        let message = tl!("The recording stopped because its file could not be written: {error}");
        let message = crate::i18n::fmt(message, &[("error", &error)]);
        alerts::alert(app, message);
    }
}

fn close_alerts(app: &mut PhotocraftApp, closed: impl Fn(&OpenAlert) -> bool) {
    let (gone, open) = std::mem::take(&mut app.development.alerts).into_iter().partition(closed);
    app.development.alerts = open;
    for OpenAlert { recording, title, message, .. } in gone {
        if recording == app.session.development.serial() {
            app.session.record_alert_event(false, title.as_deref(), &message);
        }
    }
}

/// An alert opened. One of its kind is up at a time, so another one it replaced is closed.
pub(crate) fn alert_opened(app: &mut PhotocraftApp, once: bool, title: Option<&str>, message: &str) {
    close_alerts(app, |alert| alert.once == once);
    if app.session.record_alert_event(true, title, message) {
        let recording = app.session.development.serial();
        app.development.alerts.push(OpenAlert { recording, once, title: title.map(str::to_owned), message: message.to_owned() });
    }
}

impl Development {
    /// A frame's input arrives, and with it what the frame before asked for.
    pub(crate) fn input_arrives(&mut self) {
        self.last_frame_client = std::mem::take(&mut self.frame_client);
    }

    /// The session, to report what a person's input did in the frame before.
    pub(crate) fn of_person<'a>(&self, session: &'a mut Session) -> Option<&'a mut Session> {
        (!self.last_frame_client).then_some(session)
    }
}

/// Runs `run` on another command's behalf: a recording doesn't get its steps.
pub(crate) fn without_steps<R>(app: &mut PhotocraftApp, run: impl FnOnce(&mut PhotocraftApp) -> R) -> R {
    with_steps(app, Steps::Hidden, run)
}

/// Runs the step a paused action confirms in its dialog: it is the action's, whose Play is recorded.
pub(crate) fn as_played_step<R>(app: &mut PhotocraftApp, run: impl FnOnce(&mut PhotocraftApp) -> R) -> R {
    with_steps(app, Steps::Played, run)
}

fn with_steps<R>(app: &mut PhotocraftApp, steps: Steps, run: impl FnOnce(&mut PhotocraftApp) -> R) -> R {
    let outer = std::mem::replace(&mut app.session.development.steps_are, steps);
    let done = run(app);
    app.session.development.steps_are = outer;
    done
}

/// The start command of the running recording, whose entry stops it meanwhile.
fn running(app: &PhotocraftApp) -> Option<&'static str> {
    app.session.development.kind().map(|kind| match kind {
        RecordKind::Commands => RECORD_COMMANDS,
        RecordKind::Events => RECORD_EVENTS,
    })
}

/// The command a pick of `id` runs: the entry of the running recording, and its shortcut, stop it.
pub(crate) fn picked<'a>(app: &PhotocraftApp, id: &'a str) -> &'a str {
    if running(app) == Some(id) { STOP } else { id }
}

/// Whether the submenu's command `id` can run: only while the submenu shows, or to end a recording.
pub(super) fn is_enabled(app: &PhotocraftApp, id: &str) -> Option<bool> {
    match id {
        RECORD_EVENTS | RECORD_COMMANDS => Some(running(app) == Some(id) || developer_mode(app) && app.session.is_enabled(id)),
        crate::links::PLUGIN_GUIDE_COMMAND => Some(developer_mode(app)),
        _ => None,
    }
}

/// The menu's rows in this state: none without developer mode unless a recording runs, whose entry stops it.
pub(super) fn rows(app: &PhotocraftApp, rows: &mut Vec<Row>) {
    if !developer_mode(app) && running(app).is_none() {
        rows.retain(|row| row.path != [MENU, "Development"]);
    }
    if let Some(id) = running(app)
        && let Some(row) = rows.iter_mut().find(|row| row.command.id == id)
    {
        row.label = "Stop Recording".into();
        // A key of its own shows before the start command's, which stops too.
        if let Some(chord) = super::items::shortcut_of(app, STOP, None) {
            *row = row.clone().shortcut(chord);
        }
    }
}

/// Starting a recording from the menu asks for its file first; the running one's entry stops it.
pub(super) fn invoke(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    let id = [RECORD_EVENTS, RECORD_COMMANDS].into_iter().find(|command| *command == id)?;
    if params.get("path").is_some() {
        return None;
    }
    Some(if running(app) == Some(id) { app.run(STOP, json!({})) } else { ask_file(app, id) })
}

fn ask_file(app: &mut PhotocraftApp, id: &'static str) -> Result<Value, String> {
    // The picker writes wherever the person points it, which an automation client has no say in.
    if app.session.development.client || app.automation_input || app.session.authorize.is_some() {
        return Err(tl!("Only a person at the desktop can start a recording.").into());
    }
    if !app.session.is_enabled(id) {
        return Err(crate::shortcut_dispatch::disabled_reason(app, id));
    }
    let request = PickRequest::save("development-recording").file_name("Action.json").suggested_extension("json").filter("JSON", &["json"]);
    app.ask_file(request, move |app, picked| {
        let path = crate::file_dialog::path_strings(&picked).into_iter().next().ok_or_else(|| tl!("No file was chosen.").to_owned())?;
        app.run(id, json!({"path": path}))
    })
}
