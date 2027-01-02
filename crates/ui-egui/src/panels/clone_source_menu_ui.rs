//! The Clone Source panel's own panel menu (#27613): the five sources (a check on the current one), Reset Transform,
//! the four overlay settings (checks follow the panel's checkboxes), then the dock's rows. Lock Frame is left out until
//! the panel has that setting. Every entry runs the `cloneSource.*` command the panel's own control runs.
//!
//! A row fires its command with a `from` param, so that the same command fired from elsewhere (the control channel,
//! a script) is not taken for the menu's; the param is dropped before the engine sees it. `ui.menu.invoke` of a row
//! with the params of its command runs the row's command and returns the engine's answer, or the refusal of a
//! malformed call (`run_marked`).

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use craft::ui::runtime::env::Label;
use photocraft_engine::error::AutomationErrorCode;
use photocraft_engine::presets::PresetsExt;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const FROM: &str = "cloneSourcePanel";
const SELECT: &str = "cloneSource.select";
const RESET: &str = "cloneSource.resetTransform";
const OVERLAY: &str = "cloneSource.overlay";

/// The overlay settings the menu switches: the key `cloneSource.overlay` takes.
const OVERLAY_KEYS: [&str; 4] = ["show", "clipped", "autoHide", "invert"];

fn fired(id: &str, params: Value) -> CommandRef {
    let mut params = params;
    params["from"] = json!(FROM);
    CommandRef::with_params(id, params)
}

fn source(index: usize) -> CommandRef {
    fired(SELECT, json!({ "index": index }))
}

fn reset() -> CommandRef {
    fired(RESET, json!({}))
}

fn overlay(key: &str) -> CommandRef {
    fired(OVERLAY, json!({ "toggle": key }))
}

/// The menu's own rows in the reference order, then the dock adds Close and Close Tab Group.
pub(crate) fn panel_rows(_app: &PhotocraftApp) -> Vec<PanelRow> {
    let label = |text: &str, command| PanelRow::Labelled(Label::from(text.to_owned()), command);
    vec![
        label(tl!("Source 1"), source(0)),
        label(tl!("Source 2"), source(1)),
        label(tl!("Source 3"), source(2)),
        label(tl!("Source 4"), source(3)),
        label(tl!("Source 5"), source(4)),
        PanelRow::Separator,
        label(tl!("Reset Transform"), reset()),
        PanelRow::Separator,
        label(tl!("Show Overlay"), overlay("show")),
        label(tl!("Clip to Brush Tip"), overlay("clipped")),
        label(tl!("Auto Hide Overlay"), overlay("autoHide")),
        label(tl!("Invert Overlay"), overlay("invert")),
    ]
}

/// What the entries show, read from the clone sources: the current one, whether its transform is changed, the switches.
#[derive(craft::ui::contract::MemoProps)]
struct StatesFacts {
    active: usize,
    resets: bool,
    overlay: [bool; 4],
}

fn facts(app: &PhotocraftApp) -> StatesFacts {
    let clone = &app.session.presets().clone;
    let slot = clone.active();
    // The command rewrites W, H, the angle and the flips to their defaults, so any difference counts, however small
    // (`is_identity` allows 1e-9 and takes 360 degrees for none).
    let resets = slot.scale != [100.0, 100.0] || slot.rotation != 0.0 || slot.flip_h || slot.flip_v;
    let o = &clone.overlay;
    StatesFacts { active: clone.active, resets, overlay: [o.show, o.clipped, o.auto_hide, o.invert] }
}

/// Whether each entry can run and is checked now: the same with no document open.
fn states(facts: &StatesFacts) -> Vec<(CommandRef, CommandState)> {
    let mut out: Vec<_> =
        (0..photocraft_engine::presets::clone_source::SLOTS).map(|i| (source(i), CommandState::new().enabled(true).checked(facts.active == i))).collect();
    out.push((reset(), CommandState::new().enabled(facts.resets)));
    out.extend(OVERLAY_KEYS.iter().zip(facts.overlay).map(|(key, on)| (overlay(key), CommandState::new().enabled(true).checked(on))));
    out
}

/// [`states`], derived from what it reads.
pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<crate::app::framework::SourceStates> {
    let facts = facts(app);
    crate::app::framework::derived_states(app, name, &facts, || states(&facts))
}

/// Why a marked row does not run.
enum Refusal {
    /// The call is malformed: an unknown key, or a missing `index` or `toggle`.
    Malformed(String),
    /// The row is greyed now.
    Disabled(String),
}

impl Refusal {
    fn message(&self) -> &str {
        let (Self::Malformed(message) | Self::Disabled(message)) = self;
        message
    }
}

/// The engine command and params a row of this menu runs, read from the row's id and params; `None` when the params
/// do not carry this menu's `from` marker or the id is none of its rows, `Err` when a marked row is malformed or is
/// greyed now.
fn target(app: &PhotocraftApp, id: &str, params: &Value) -> Option<Result<(&'static str, Value), Refusal>> {
    if params.get("from").and_then(Value::as_str) != Some(FROM) {
        return None;
    }
    let (own, run): (&[&str], _) = match id {
        SELECT => (&["index"], SELECT),
        RESET => (&[], RESET),
        OVERLAY => (&["toggle"], OVERLAY),
        _ => return None,
    };
    if let Some(extra) = params.as_object().and_then(|o| o.keys().find(|k| *k != "from" && !own.contains(&k.as_str()))) {
        return Some(Err(Refusal::Malformed(crate::i18n::fmt(tl!("Unknown parameter `{key}` for this menu row."), &[("key", extra)]))));
    }
    Some(match id {
        SELECT => params
            .get("index")
            .filter(|index| !index.is_null())
            .map(|index| (run, json!({ "index": index })))
            .ok_or_else(|| Refusal::Malformed(tl!("The parameter `index` is missing.").to_owned())),
        // The row is greyed at the default transform; the same call refuses it there.
        RESET if !facts(app).resets => {
            Err(Refusal::Disabled(tl!("Reset Transform has nothing to change: the current source is at its default transform.").to_owned()))
        }
        RESET => Ok((run, json!({}))),
        _ => {
            let overlay = &app.session.presets().clone.overlay;
            match params.get("toggle").and_then(Value::as_str) {
                Some("show") => Ok((run, json!({ "show": !overlay.show }))),
                Some("clipped") => Ok((run, json!({ "clipped": !overlay.clipped }))),
                Some("autoHide") => Ok((run, json!({ "autoHide": !overlay.auto_hide }))),
                Some("invert") => Ok((run, json!({ "invert": !overlay.invert }))),
                _ => Err(Refusal::Malformed(tl!("The parameter `toggle` is missing or none of show, clipped, autoHide, invert.").to_owned())),
            }
        }
    })
}

/// Runs the entry `command` as the panel's control does (a failure goes to the status line), and reports whether it
/// is one of this menu's.
pub(crate) fn run_fired(app: &mut PhotocraftApp, _ctx: &egui::Context, command: &CommandRef) -> bool {
    match target(app, command.id.as_str(), &command.params) {
        None => false,
        Some(Ok((id, params))) => {
            super::preset_panels::run(app, id, params);
            true
        }
        Some(Err(refusal)) => {
            app.ui.status = refusal.message().to_owned();
            app.ui.status_error = true;
            true
        }
    }
}

/// `ui.menu.invoke` of a row with the params of its command (the `from` marker included): runs the row and returns
/// the engine's answer, or the refusal of a malformed call (`invalid_parameters`) or of a greyed row
/// (`command_disabled`), where a click shows a failure in the status line.
/// `None` for any other call, which goes on as before.
pub(crate) fn run_marked(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<photocraft_engine::Result<Value>> {
    Some(match target(app, id, params)? {
        Ok((id, params)) => app.run_typed(id, params),
        Err(Refusal::Malformed(msg)) => Err(photocraft_engine::EngineError::BadParams { cmd: id.to_owned(), msg }),
        Err(Refusal::Disabled(message)) => Err(photocraft_engine::EngineError::Automation { code: AutomationErrorCode::CommandDisabled, message }),
    })
}
