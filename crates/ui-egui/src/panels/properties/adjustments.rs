//! The Adjustments panel: a grid of one-click adjustment layers. Also the Properties panel menu's adjustment entries
//! (#25851): for a Photo Filter layer, Auto-Select Parameter and Reset Photo Filters, before the dock's own rows.

use std::sync::Arc;

use craft::imaging::ui::adjust::{AdjustmentKind, AdjustmentsPanel};
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandSet as _, CommandState};
use craft::ui::runtime::env::Label;
use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
use craft::ui::style::GlyphRole;
use photocraft_doc::{Adjustment, LayerContent, LayerId};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::{SourceStates, derived_states};

/// The Adjustments panel body: every adjustment kind, in the framework's order. A pick adds that
/// adjustment layer; the command brings Properties forward to edit it. The pick is the pass's own
/// click, so a rerun pass of the frame adds no second layer.
///
/// A kind whose command can't run now is greyed, as in the Layer menu and the Layers panel's new-adjustment
/// menu, and says why (#26481, #27419).
pub(crate) fn panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let disabled: Vec<(AdjustmentKind, Option<Label>)> = AdjustmentKind::ALL
        .into_iter()
        .filter_map(|kind| {
            let id = command(kind);
            (!crate::menus::is_enabled(app, &id)).then(|| (kind, Some(tl!(&crate::shortcut_dispatch::disabled_reason(app, &id)).to_string().into())))
        })
        .collect();
    let shown = AdjustmentsPanel::new(tl!("Adjustments")).glyphs(GlyphRole::ToolRail).disabled(&disabled).show(ui);
    let Some(kind) = shown.picked else { return };
    let _ = app.run(&command(kind), json!({}));
}

/// The command that adds an adjustment layer of `kind`.
fn command(kind: AdjustmentKind) -> String {
    format!("layer.newAdjustmentLayer.{}", kind.key())
}

/// The Properties panel menu's own commands for an adjustment layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft::ui::contract::CommandSet)]
#[command(prefix = "properties")]
pub(crate) enum PropertiesCommand {
    /// A check item that keeps its state. What it does for a Photo Filter layer beyond that was not measured.
    #[command(label = "Auto-Select Parameter")]
    AutoSelectParameter,
    /// A Photo Filter layer's colour, density and Preserve Luminosity back to the values it had when it became the
    /// panel's target, through `layer.setAdjustment` (one "Modify Photo Filter Layer" state).
    #[command(label = "Reset Photo Filters")]
    ResetPhotoFilters,
}

/// The engine command Reset Photo Filters runs.
const SET_ADJUSTMENT: &str = "layer.setAdjustment";

/// Where Auto-Select Parameter is kept across sessions (off until turned on).
const AUTO_SELECT: SaveKey = SaveKey::new("photocraft.properties.autoSelectParameter");

/// Whether Auto-Select Parameter is on.
pub(crate) fn auto_select(ctx: &egui::Context) -> bool {
    saved_value::<bool>(ctx, &AUTO_SELECT)
}

/// The Photo Filter layer whose controls the Properties panel shows: the active layer, with neither of its masks
/// targeted. The entries are measured for Photo Filter here; other kinds keep the dock's rows alone.
fn photo_filter_layer(app: &PhotocraftApp) -> Option<(LayerId, &Adjustment)> {
    let state = app.session.active()?;
    let layer = state.doc.layer(state.active_layer?)?;
    if crate::mask_props_ui::targeted(app, layer) || crate::mask_props_ui::vector_targeted(app, layer) {
        return None;
    }
    match &layer.content {
        LayerContent::Adjustment(adj @ Adjustment::PhotoFilter { .. }) => Some((layer.id, adj)),
        _ => None,
    }
}

/// The menu's rows for a Photo Filter layer: Auto-Select Parameter, a separator, Reset Photo Filters (the dock adds
/// Close and Close Tab Group after them); none for another target.
pub(crate) fn flyout_rows(app: &PhotocraftApp) -> Vec<PanelRow> {
    if photo_filter_layer(app).is_none() {
        return Vec::new();
    }
    vec![
        PanelRow::Command(CommandRef::from(PropertiesCommand::AutoSelectParameter)),
        PanelRow::Separator,
        PanelRow::Command(CommandRef::from(PropertiesCommand::ResetPhotoFilters)),
    ]
}

/// The menu's entries for the shortcut list, labelled, whatever the panel shows.
pub(crate) fn shortcut_rows() -> Vec<PanelRow> {
    [(PropertiesCommand::AutoSelectParameter, tl!("Auto-Select Parameter")), (PropertiesCommand::ResetPhotoFilters, tl!("Reset Photo Filters"))]
        .into_iter()
        .map(|(command, label)| PanelRow::Labelled(craft::ui::runtime::env::Label::from(label.to_string()), CommandRef::from(command)))
        .collect()
}

/// The states of the menu's entries, after the mask entries' (`mask_states`), while a Photo Filter layer shows:
/// Auto-Select Parameter is checked while on; Reset Photo Filters is never greyed. Derived under the panel's `name`
/// from what they read.
pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str, mask_states: impl FnOnce() -> Arc<SourceStates>) -> Arc<SourceStates> {
    let mask = app.session.active().and_then(|s| s.doc.layer(s.active_layer?)).is_some_and(|l| crate::mask_props_ui::targeted(app, l));
    let shown = photo_filter_layer(app).is_some();
    let auto = auto_select(app.ctx());
    let facts = (mask, shown, auto, crate::i18n::current().code());
    derived_states(app, name, &facts, || {
        let mut states = (*mask_states()).clone();
        if shown {
            states.push((CommandRef::from(PropertiesCommand::AutoSelectParameter), CommandState::new().checked(auto).title(tl!("Auto-Select Parameter"))));
            states.push((CommandRef::from(PropertiesCommand::ResetPhotoFilters), CommandState::new().enabled(true).title(tl!("Reset Photo Filters"))));
        }
        states
    })
}

/// The parameters Reset Photo Filters runs for `id`: each of colour, density and Preserve Luminosity that differs
/// from the layer's settings when the panel started showing it. Only those, as an edit that carries Preserve
/// Luminosity becomes the choice new Photo Filter layers start with. `None` when nothing differs or the panel has not
/// shown the layer yet: Reset then records no history state.
fn reset_values(app: &PhotocraftApp, id: LayerId, current: &Adjustment) -> Option<serde_json::Value> {
    let doc = app.session.active()?.doc.id;
    let found = crate::panels::adjustment_bottom_row::found(app, doc, id)?;
    let (
        Adjustment::PhotoFilter { color, density, preserve_luminosity },
        Adjustment::PhotoFilter { color: color_now, density: density_now, preserve_luminosity: preserve_now },
    ) = (found, current)
    else {
        return None;
    };
    let mut params = serde_json::Map::new();
    if color != color_now {
        params.insert("color".into(), json!(color.map(f64::from)));
    }
    if density != density_now {
        params.insert("density".into(), json!(f64::from(*density) * 100.0));
    }
    if preserve_luminosity != preserve_now {
        params.insert("preserveLuminosity".into(), json!(preserve_luminosity));
    }
    if params.is_empty() {
        return None;
    }
    params.insert("layer".into(), json!(id.0));
    Some(params.into())
}

/// Runs a fired entry of the menu; `false` for another command. Reset runs the engine command when there is a value
/// to restore and drops a running preview of the layer, as the panel's Reset button does.
pub(crate) fn run_fired(app: &mut PhotocraftApp, ctx: &egui::Context, command: &CommandRef) -> bool {
    match PropertiesCommand::from_ref(command) {
        Some(PropertiesCommand::AutoSelectParameter) => {
            set_saved_value(ctx, &AUTO_SELECT, !auto_select(ctx));
            ctx.request_repaint();
            true
        }
        Some(PropertiesCommand::ResetPhotoFilters) => {
            let params = photo_filter_layer(app).and_then(|(id, current)| reset_values(app, id, current));
            if let Some(params) = params {
                if let Err(err) = app.run(SET_ADJUSTMENT, params) {
                    app.ui.status = err;
                    app.ui.status_error = true;
                }
                app.live_adjust = None;
            }
            true
        }
        None => false,
    }
}
