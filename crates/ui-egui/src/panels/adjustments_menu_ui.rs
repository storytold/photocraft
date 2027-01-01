//! The Adjustments panel's own panel menu (#27421): the adjustments in the Layer menu's four groups and order, then the
//! dock's rows. An entry shows the translated name without the "…" and no shortcut, runs the command the panel's button
//! runs (a layer at once, as the panel does), and is greyed when that command is.
//!
//! Below them, between separators, the two check entries Add Mask by Default (on by default) and Clip to Layer (off by
//! default), #27423: they decide whether the layer a click on the panel's buttons or entries makes gets the white mask
//! and whether it is clipped to the layer below. They are UI state ([`AdjustmentsPanelOptions`]), so a change records no
//! history state, and they stay enabled with no document open.

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandSet as _, CommandState};
use craft::ui::runtime::env::Label;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// The panel's two settings (#27423): whether the layer a click makes gets the white mask (with no path or selection to
/// make one) and whether it is clipped to the layer below. `ui.set {"adjustmentsPanel": {…}}` sets them and `ui.inspect`
/// reports them under `adjustmentsPanel`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AdjustmentsPanelOptions {
    /// Add Mask by Default: on, as in the reference application.
    pub add_mask_by_default: bool,
    /// Clip to Layer: off, as in the reference application.
    pub clip_to_layer: bool,
}

impl Default for AdjustmentsPanelOptions {
    fn default() -> Self {
        Self { add_mask_by_default: true, clip_to_layer: false }
    }
}

/// The menu's two check entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft::ui::contract::CommandSet)]
#[command(prefix = "adjustmentsPanel")]
pub(crate) enum AdjustmentsPanelCommand {
    #[command(label = "Add Mask by Default")]
    AddMaskByDefault,
    #[command(label = "Clip to Layer")]
    ClipToLayer,
}

/// The check entries in the menu's order.
const OPTIONS: [AdjustmentsPanelCommand; 2] = [AdjustmentsPanelCommand::AddMaskByDefault, AdjustmentsPanelCommand::ClipToLayer];

/// The parameters a click on the panel (a button or an entry of this menu) runs an adjustment command with: the
/// panel's settings. Only a setting that differs from the command's default is passed.
pub(crate) fn click_params(app: &PhotocraftApp) -> Value {
    let options = app.ui.adjustments_panel;
    let mut params = serde_json::Map::new();
    if !options.add_mask_by_default {
        params.insert("defaultMask".into(), json!(false));
    }
    if options.clip_to_layer {
        params.insert("clipToPrevious".into(), json!(true));
    }
    Value::Object(params)
}

/// The Layer menu's submenu this menu lists.
const SUBMENU: [&str; 2] = ["Layer", "New Adjustment Layer"];

/// The command a row of this menu fires: the Layer menu's command with a param that says it is the panel's. The
/// Layer menu's own entries (which open the dialog first) fire the bare id, and run through the menu, not through here.
fn fired(id: &str) -> CommandRef {
    CommandRef::with_params(id, json!({ "from": "adjustmentsPanel" }))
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
        .chain(std::iter::once(PanelRow::Separator))
        .chain(OPTIONS.into_iter().map(|option| PanelRow::Command(CommandRef::from(option))))
        .collect()
}

/// The check entries' states: their check and translated name, enabled also with no document open.
pub(crate) fn option_states(app: &PhotocraftApp) -> Vec<(CommandRef, CommandState)> {
    let options = app.ui.adjustments_panel;
    OPTIONS
        .into_iter()
        .map(|option| {
            let (checked, title) = match option {
                AdjustmentsPanelCommand::AddMaskByDefault => (options.add_mask_by_default, tl!("Add Mask by Default")),
                AdjustmentsPanelCommand::ClipToLayer => (options.clip_to_layer, tl!("Clip to Layer")),
            };
            (CommandRef::from(option), CommandState::new().enabled(true).checked(checked).title(title))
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
    add_mask_by_default: bool,
    clip_to_layer: bool,
}

/// [`command_states`], derived from [`StatesFacts`].
pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<crate::app::framework::SourceStates> {
    let options = app.ui.adjustments_panel;
    let facts = StatesFacts {
        rules: crate::menus::facts::RuleFacts::of(app),
        language: crate::i18n::current().code(),
        add_mask_by_default: options.add_mask_by_default,
        clip_to_layer: options.clip_to_layer,
    };
    crate::app::framework::derived_states(app, name, &facts, || command_states(app).into_iter().chain(option_states(app)).collect())
}

/// Runs the entry `command`, as the panel's button does, or flips a check entry, and reports whether it is one of this
/// menu's. A check entry changes only UI state: no history state.
pub(crate) fn run_fired(app: &mut PhotocraftApp, ctx: &egui::Context, command: &CommandRef) -> bool {
    if let Some(option) = AdjustmentsPanelCommand::from_ref(command) {
        let options = &mut app.ui.adjustments_panel;
        match option {
            AdjustmentsPanelCommand::AddMaskByDefault => options.add_mask_by_default = !options.add_mask_by_default,
            AdjustmentsPanelCommand::ClipToLayer => options.clip_to_layer = !options.clip_to_layer,
        }
        ctx.request_repaint();
        return true;
    }
    if *command != fired(&command.id) || !items().flatten().any(|(_, id)| id == command.id) {
        return false;
    }
    let params = click_params(app);
    if let Err(e) = app.run(&command.id, params) {
        app.ui.status = e;
        app.ui.status_error = true;
    }
    true
}
