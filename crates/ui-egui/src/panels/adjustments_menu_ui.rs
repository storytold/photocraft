//! The Adjustments panel's own panel menu (#27421): the adjustments in the Layer menu's four groups and order, then the
//! dock's Close and Close Tab Group (the registry entry's `closing_rows_only`, as the Character panel's menu ends, #20414).
//! An entry shows the translated name without the "…" and no shortcut, runs the command the panel's button runs (a layer
//! at once, as the panel does), and is greyed when that command is.

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use craft::ui::runtime::env::Label;
use photocraft_engine::Result as EngineResult;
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

/// Brightness/Contrast keeps Light's place in the Layer menu until the Light layer exists; it does, so the panel's menu
/// lists only Light (#27421).
const LEFT_OUT: &str = "layer.newAdjustmentLayer.brightnessContrast";

/// The catalogue's entries of the submenu, in its order: `(label, command id)`, `None` for a separator.
fn items() -> impl Iterator<Item = Option<(&'static str, &'static str)>> {
    crate::menu_catalog::CATALOG
        .iter()
        .filter(|(path, _, _, id)| *path == SUBMENU.as_slice() && *id != LEFT_OUT)
        .map(|&(_, label, _, id)| (label != SEPARATOR).then_some((label, id)))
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
    // `run` reports a failure itself (the translated status line), as the panel's button relies on.
    let _ = app.run(&command.id, json!({}));
    true
}

/// Whether `ui.menu.invoke` of `id` with `params` is a call of a row of this menu: the params `ui.inspect` lists for it
/// (`{"from": ...}` alone).
fn marked(id: &str, params: &Value) -> bool {
    *params == json!({ "from": FROM }) && items().flatten().any(|(_, row)| row == id)
}

/// Why a marked call of a row the menu greys is refused, as it is there. `None` for any other call or a row that runs. Asked
/// before `menus::invoke` changes anything (a held Type box drag, the counters), so a refusal changes nothing.
pub(crate) fn marked_refusal(app: &PhotocraftApp, id: &str, params: &Value) -> Option<String> {
    (marked(id, params) && !crate::menus::is_enabled(app, id)).then(|| crate::shortcut_dispatch::disabled_reason(app, id))
}

/// `ui.menu.invoke` of a row with the params `ui.inspect` lists for it: the marker is the panel's, not the engine's, so
/// the command runs with no params, a layer at once, as the panel's button runs it (`menus::invoke` adds its usual marks
/// around the call). `None` for any other call.
pub(crate) fn run_marked(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<EngineResult<Value>> {
    marked(id, params).then(|| app.run_typed(id, json!({})))
}
