//! The Adjustments panel's own panel menu (#27421): the adjustments in the Layer menu's four groups and order, then the
//! dock's rows. An entry shows the translated name without the "…" and no shortcut, runs the command the panel's button
//! runs (a layer at once, as the panel does), and is greyed when that command is.

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use craft::ui::runtime::env::Label;
use photocraft_engine::error::AutomationErrorCode;
use photocraft_engine::{EngineError, Result as EngineResult};
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// The Layer menu's submenu this menu lists.
const SUBMENU: [&str; 2] = ["Layer", "New Adjustment Layer"];

/// The param that says a fired row is the panel's.
const FROM: &str = "adjustmentsPanel";

/// The command a row of this menu fires: the Layer menu's command with a param that says it is the panel's. The
/// Layer menu's own entries (which open the dialog first) fire the bare id, and run through the menu, not through here.
fn fired(id: &str) -> CommandRef {
    CommandRef::with_params(id, json!({ "from": FROM }))
}

/// The label the catalogue gives a separator.
const SEPARATOR: &str = "---";

/// The catalogue's entries of the submenu, in its order: `(label, command id)`, `None` for a separator.
fn items() -> impl Iterator<Item = Option<(&'static str, &'static str)>> {
    crate::menu_catalog::CATALOG.iter().filter(|(path, ..)| *path == SUBMENU.as_slice()).map(|&(_, label, _, id)| (label != SEPARATOR).then_some((label, id)))
}

/// The entry's name in the frame's language, without the "…" the Layer menu's entry ends with.
fn name(id: &str, label: &str) -> String {
    crate::i18n::tr_id(crate::i18n::current(), id, label).trim_end_matches('…').to_owned()
}

/// The adjustment entries, as rows: Labelled so that the name has no "…"; the state and the run are the command's.
pub(crate) fn panel_rows(_app: &PhotocraftApp) -> Vec<PanelRow> {
    items()
        .map(|item| match item {
            Some((label, id)) => PanelRow::Labelled(Label::from(name(id, label)), fired(id)),
            None => PanelRow::Separator,
        })
        .collect()
}

/// Whether each entry can run now: as the Layer menu's entry does, so also with no document open.
pub(crate) fn command_states(app: &PhotocraftApp) -> Vec<(CommandRef, CommandState)> {
    items().flatten().map(|(_, id)| (fired(id), CommandState::new().enabled(crate::menus::is_enabled(app, id)))).collect()
}

/// What [`command_states`] reads: the rules, and the language for the names.
#[derive(craft::ui::contract::MemoProps)]
struct StatesFacts<'a> {
    rules: crate::menus::facts::RuleFacts<'a>,
    language: &'static str,
}

/// [`command_states`], derived from [`StatesFacts`].
pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<crate::app::framework::SourceStates> {
    let facts = StatesFacts { rules: crate::menus::facts::RuleFacts::of(app), language: crate::i18n::current().code() };
    crate::app::framework::derived_states(app, name, &facts, || command_states(app))
}

/// Runs the entry `command`, as the panel's button does, and reports whether it is one of this menu's.
pub(crate) fn run_fired(app: &mut PhotocraftApp, _ctx: &egui::Context, command: &CommandRef) -> bool {
    if *command != fired(&command.id) || !items().flatten().any(|(_, id)| id == command.id) {
        return false;
    }
    if let Err(e) = app.run(&command.id, json!({})) {
        app.ui.status = e;
        app.ui.status_error = true;
    }
    true
}

/// `ui.menu.invoke` of a row with the params `ui.inspect` lists for it (`{"from": ...}` alone): the marker is the panel's,
/// not the engine's, so the command runs with no params, a layer at once, as the panel's button runs it (`menus::invoke`
/// adds its usual marks around the call), and a row the menu greys is refused as it is there. `None` for any other call.
pub(crate) fn run_marked(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<EngineResult<Value>> {
    if *params != json!({ "from": FROM }) || !items().flatten().any(|(_, row)| row == id) {
        return None;
    }
    if !crate::menus::is_enabled(app, id) {
        let message = crate::shortcut_dispatch::disabled_reason(app, id);
        return Some(Err(EngineError::Automation { code: AutomationErrorCode::CommandDisabled, message }));
    }
    Some(app.run_typed(id, json!({})))
}
