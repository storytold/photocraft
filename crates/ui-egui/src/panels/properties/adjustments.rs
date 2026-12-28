//! The Adjustments panel: a grid of one-click adjustment layers. Also the Properties panel menu's adjustment entries
//! (#19661): for a Vibrance layer, Auto-Select Parameter and Reset <kind>, before the dock's own rows.

use std::sync::Arc;

use craft::imaging::ui::adjust::AdjustmentsPanel;
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandSet as _, CommandState};
use craft::ui::runtime::focus::{self, FocusTarget};
use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
use photocraft_doc::{Adjustment, LayerContent, LayerId};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::{SourceStates, derived_states};

/// The Adjustments panel body: every adjustment kind, in the framework's order. A pick adds that
/// adjustment layer; the command brings Properties forward to edit it. The pick is the pass's own
/// click, so a rerun pass of the frame adds no second layer.
pub(crate) fn panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let Some(kind) = AdjustmentsPanel::new(tl!("Adjustments")).show(ui).picked else { return };
    let _ = app.run(&format!("layer.newAdjustmentLayer.{}", kind.key()), json!({}));
}

/// The Properties panel menu's own commands for an adjustment layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft::ui::contract::CommandSet)]
#[command(prefix = "properties")]
pub(crate) enum PropertiesCommand {
    /// A check item: selecting the layer gives its first field the keyboard focus.
    #[command(label = "Auto-Select Parameter")]
    AutoSelectParameter,
}

/// The engine command of the menu's Reset <kind>: the layer's values back to its kind's defaults.
pub(crate) const RESET: &str = "layer.resetAdjustment";

/// Where Auto-Select Parameter is kept across sessions (off until turned on).
const AUTO_SELECT: SaveKey = SaveKey::new("photocraft.properties.autoSelectParameter");

/// Whether Auto-Select Parameter is on.
pub(crate) fn auto_select(ctx: &egui::Context) -> bool {
    saved_value::<bool>(ctx, &AUTO_SELECT)
}

/// The Vibrance layer whose controls the Properties panel shows: the active layer, with neither of its masks targeted.
/// The menu entries are measured for Vibrance only; other kinds keep the dock's rows alone.
fn vibrance_layer(app: &PhotocraftApp) -> Option<(LayerId, &Adjustment)> {
    let state = app.session.active()?;
    let layer = state.doc.layer(state.active_layer?)?;
    if crate::mask_props_ui::targeted(app, layer) || crate::mask_props_ui::vector_targeted(app, layer) {
        return None;
    }
    match &layer.content {
        LayerContent::Adjustment(adj @ Adjustment::Vibrance { .. }) => Some((layer.id, adj)),
        _ => None,
    }
}

/// The menu's rows for a Vibrance layer: Auto-Select Parameter, a separator, Reset <kind>; none for another target.
pub(crate) fn flyout_rows(app: &PhotocraftApp) -> Vec<PanelRow> {
    if vibrance_layer(app).is_none() {
        return Vec::new();
    }
    vec![PanelRow::Command(CommandRef::from(PropertiesCommand::AutoSelectParameter)), PanelRow::Separator, PanelRow::Command(CommandRef::new(RESET))]
}

/// "Reset Vibrance": the Reset entry's title for an adjustment labelled `kind`, translated.
fn reset_title(kind: &str) -> String {
    crate::i18n::fmt(tl!("Reset {kind}"), &[("kind", tl!(kind))])
}

/// The states of the menu's entries, after the mask entries' (`mask_states`), while a Vibrance layer shows: Auto-Select
/// Parameter is checked while on; Reset is greyed while the layer holds its kind's defaults, as the engine command is.
/// Derived under the panel's `name` from what they read.
pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str, mask_states: impl FnOnce() -> Arc<SourceStates>) -> Arc<SourceStates> {
    let mask = app.session.active().and_then(|s| s.doc.layer(s.active_layer?)).is_some_and(|l| crate::mask_props_ui::targeted(app, l));
    let shown = vibrance_layer(app).map(|(id, adj)| (id.0, adj.label().to_string()));
    let resettable = shown.is_some() && app.session.is_enabled(RESET);
    let auto = auto_select(app.ctx());
    let facts = (mask, shown.clone(), resettable, auto, crate::i18n::current().code());
    derived_states(app, name, &facts, || {
        let mut states = (*mask_states()).clone();
        if let Some((_, kind)) = &shown {
            states.push((CommandRef::from(PropertiesCommand::AutoSelectParameter), CommandState::new().checked(auto)));
            states.push((CommandRef::new(RESET), CommandState::new().enabled(resettable).title(reset_title(kind))));
        }
        states
    })
}

/// Runs a fired entry of the menu; `false` for another command. Reset runs the engine command and drops a running
/// preview of the layer, as the panel's Reset button does.
pub(crate) fn run_fired(app: &mut PhotocraftApp, ctx: &egui::Context, command: &CommandRef) -> bool {
    if PropertiesCommand::from_ref(command) == Some(PropertiesCommand::AutoSelectParameter) {
        set_saved_value(ctx, &AUTO_SELECT, !auto_select(ctx));
        ctx.request_repaint();
        return true;
    }
    if command.id != RESET {
        return false;
    }
    // With no Vibrance layer shown, the command is not the menu's: it goes on to the engine dispatch.
    let Some((id, _)) = vibrance_layer(app) else { return false };
    if let Err(err) = app.run(RESET, json!({"layer": id.0})) {
        app.ui.status = err;
        app.ui.status_error = true;
    }
    app.live_adjust = None;
    true
}

/// The temp-memory slot of the active-layer change Auto-Select Parameter last answered.
fn answered_id() -> egui::Id {
    egui::Id::unique("photocraft.properties.autoSelectParameter.answered")
}

/// How many widgets the panel's layer holds so far this pass: [`auto_select_field`] looks only at the ones after it.
pub(crate) fn widget_mark(ui: &egui::Ui) -> usize {
    let layer = ui.layer_id();
    ui.ctx().viewport(|vp| vp.this_pass.widgets.get_layer(layer).count())
}

/// The temp-memory slot of whether the dock asked for the Properties panel in this frame's passes.
fn shown_id() -> egui::Id {
    egui::Id::unique("photocraft.properties.autoSelectParameter.shown")
}

/// Records whether the dock asked for the Properties panel's body in this frame.
pub(crate) fn set_shown(ctx: &egui::Context, shown: bool) {
    ctx.data_mut(|d| d.insert_temp(shown_id(), shown));
}

/// Whether the dock asked for the Properties panel's body in this frame (a frame that recorded nothing: no).
pub(crate) fn was_shown(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(shown_id())).unwrap_or(false)
}

/// Marks the session's current active-layer change as answered without moving the focus: the selection happened while
/// the panel showed no Vibrance editor (a mask, the document, another kind, or no panel at all), so a later editor
/// must not act on it.
pub(crate) fn answer_selection(app: &PhotocraftApp, ctx: &egui::Context) {
    let changes = app.session.active_layer_changes();
    ctx.data_mut(|d| d.insert_temp(answered_id(), changes));
}

/// Auto-Select Parameter: when the layer was just selected (the session's active layer changed since the last answer)
/// and the option is on, the first field the editor drew after `mark` (Vibrance's Vibrance) takes the keyboard focus.
/// Off, the selection is answered with no focus move; another kind's editor answers it too (`answer_selection`). A
/// pass that draws no enabled field, or can't move the focus (a measuring run), leaves the selection unanswered for the
/// pass that does: a later pass of the same editor may draw the field, and answering early would lose the focus move.
pub(crate) fn auto_select_field(app: &PhotocraftApp, ui: &egui::Ui, adj: &Adjustment, mark: usize) {
    let ctx = ui.ctx();
    if !matches!(adj, Adjustment::Vibrance { .. }) {
        answer_selection(app, ctx);
        return;
    }
    let changes = app.session.active_layer_changes();
    if ctx.data(|d| d.get_temp::<u64>(answered_id())) == Some(changes) {
        return;
    }
    if auto_select(ctx) {
        let layer = ui.layer_id();
        let field = ctx.viewport(|vp| vp.this_pass.widgets.get_layer(layer).skip(mark).find(|w| w.enabled && w.sense.is_focusable()).map(|w| w.id));
        let Some(field) = field else { return };
        if !focus::request(ctx, FocusTarget::Id(field)) {
            return;
        }
    }
    ctx.data_mut(|d| d.insert_temp(answered_id(), changes));
}
