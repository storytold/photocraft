//! The Clone Source panel's own panel menu (#27613): the five sources (a check on the current one), Reset Transform,
//! the four overlay settings (checks follow the panel's checkboxes), then the dock's rows. Lock Frame is left out until
//! the panel has that setting. Every entry runs the `cloneSource.*` command the panel's own control runs.
//!
//! A row fires its command with a `from` param, so that the same command fired from elsewhere (the control channel,
//! a script) is not taken for the menu's; the param is dropped before the engine sees it.

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use craft::ui::runtime::env::Label;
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
    // `is_identity` also takes 360 degrees for none; the command still sets it to 0.
    let resets = !slot.is_identity() || slot.rotation != 0.0;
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

/// Runs the entry `command` as the panel's control does, and reports whether it is one of this menu's.
pub(crate) fn run_fired(app: &mut PhotocraftApp, _ctx: &egui::Context, command: &CommandRef) -> bool {
    if command.params.get("from").and_then(Value::as_str) != Some(FROM) {
        return false;
    }
    let (id, params) = match command.id.as_str() {
        SELECT => (SELECT, json!({ "index": command.params.get("index").cloned().unwrap_or(Value::Null) })),
        RESET => (RESET, json!({})),
        OVERLAY => {
            let overlay = &app.session.presets().clone.overlay;
            let current = match command.params.get("toggle").and_then(Value::as_str) {
                Some("show") => (overlay.show, "show"),
                Some("clipped") => (overlay.clipped, "clipped"),
                Some("autoHide") => (overlay.auto_hide, "autoHide"),
                Some("invert") => (overlay.invert, "invert"),
                _ => return false,
            };
            (OVERLAY, json!({ current.1: !current.0 }))
        }
        _ => return false,
    };
    super::preset_panels::run(app, id, params);
    true
}
