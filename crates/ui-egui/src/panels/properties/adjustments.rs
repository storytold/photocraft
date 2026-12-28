//! The Adjustments panel: a grid of one-click adjustment layers. Also the Properties panel menu's adjustment entries
//! before the dock's own rows: Auto-Select Parameter, then Reset Photo Filters for a Photo Filter layer (#25851), Reset
//! Posterize for a Posterize layer (#25890) or Reset Threshold for a Threshold layer (#26663).

use std::sync::Arc;

use craft::imaging::ui::adjust::{AdjustmentKind, AdjustmentsPanel};
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandSet as _, CommandState};
use craft::ui::runtime::env::Label;
use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
use craft::ui::style::GlyphRole;
use photocraft_doc::{Adjustment, ColorMode, LayerContent, LayerId};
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
    /// A check item that keeps its state. What it does for these layers beyond that was not measured.
    #[command(label = "Auto-Select Parameter")]
    AutoSelectParameter,
    /// A Photo Filter layer's colour, density and Preserve Luminosity back to the values it had when it became the
    /// panel's target, through `layer.setAdjustment` (one "Modify Photo Filter Layer" state).
    #[command(label = "Reset Photo Filters")]
    ResetPhotoFilters,
    /// A Posterize layer's Levels back to the default, through `layer.setAdjustment` (one "Modify Posterize Layer"
    /// state).
    #[command(label = "Reset Posterize")]
    ResetPosterize,
    /// A Threshold layer's level back to the default, through `layer.setAdjustment` (one "Modify Threshold Layer"
    /// state).
    #[command(label = "Reset Threshold")]
    ResetThreshold,
}

/// The engine command the Reset entries run.
const SET_ADJUSTMENT: &str = "layer.setAdjustment";

/// Where Auto-Select Parameter is kept across sessions (off until turned on).
const AUTO_SELECT: SaveKey = SaveKey::new("photocraft.properties.autoSelectParameter");

/// Whether Auto-Select Parameter is on.
pub(crate) fn auto_select(ctx: &egui::Context) -> bool {
    saved_value::<bool>(ctx, &AUTO_SELECT)
}

/// The adjustment layer whose controls the Properties panel shows: the active layer, with neither of its masks targeted.
fn shown_adjustment(app: &PhotocraftApp) -> Option<(LayerId, &Adjustment)> {
    let state = app.session.active()?;
    let layer = state.doc.layer(state.active_layer?)?;
    if crate::mask_props_ui::targeted(app, layer) || crate::mask_props_ui::vector_targeted(app, layer) {
        return None;
    }
    match &layer.content {
        LayerContent::Adjustment(adj) => Some((layer.id, adj)),
        _ => None,
    }
}

/// The Photo Filter layer whose controls the panel shows.
fn photo_filter_layer(app: &PhotocraftApp) -> Option<(LayerId, &Adjustment)> {
    shown_adjustment(app).filter(|(_, adj)| matches!(adj, Adjustment::PhotoFilter { .. }))
}

/// The Posterize layer whose controls the panel shows. The menu is not measured in CMYK, Lab or Indexed documents:
/// there it keeps the dock's rows alone.
fn posterize_layer(app: &PhotocraftApp) -> Option<(LayerId, &Adjustment)> {
    if matches!(app.session.active()?.doc.mode, ColorMode::Cmyk | ColorMode::Lab | ColorMode::Indexed) {
        return None;
    }
    shown_adjustment(app).filter(|(_, adj)| matches!(adj, Adjustment::Posterize { .. }))
}

/// The Threshold layer whose controls the panel shows. The menu is not measured in Grayscale, CMYK or Lab documents
/// (nor in Indexed ones): there it keeps the dock's rows alone.
fn threshold_layer(app: &PhotocraftApp) -> Option<(LayerId, &Adjustment)> {
    if matches!(app.session.active()?.doc.mode, ColorMode::Grayscale | ColorMode::Cmyk | ColorMode::Lab | ColorMode::Indexed) {
        return None;
    }
    shown_adjustment(app).filter(|(_, adj)| matches!(adj, Adjustment::Threshold { .. }))
}

/// Whether a Posterize or Threshold layer's settings differ from the default for the document's mode, so that its
/// Reset has something to do.
fn differs_from_default(app: &PhotocraftApp, current: &Adjustment) -> bool {
    let Some(state) = app.session.active() else { return false };
    photocraft_engine::adjust_params::default_for(photocraft_engine::commands::adjustment_kind(current), state.doc.mode)
        .is_ok_and(|default| default != *current)
}

/// The menu's rows for a Photo Filter, a Posterize or a Threshold layer: Auto-Select Parameter, a separator, the kind's Reset (the
/// dock adds Close and Close Tab Group after them); none for another target, as other kinds are not measured here.
pub(crate) fn flyout_rows(app: &PhotocraftApp) -> Vec<PanelRow> {
    let reset = if photo_filter_layer(app).is_some() {
        PropertiesCommand::ResetPhotoFilters
    } else if posterize_layer(app).is_some() {
        PropertiesCommand::ResetPosterize
    } else if threshold_layer(app).is_some() {
        PropertiesCommand::ResetThreshold
    } else {
        return Vec::new();
    };
    vec![PanelRow::Command(CommandRef::from(PropertiesCommand::AutoSelectParameter)), PanelRow::Separator, PanelRow::Command(CommandRef::from(reset))]
}

/// The menu's entries for the shortcut list, labelled, whatever the panel shows.
pub(crate) fn shortcut_rows() -> Vec<PanelRow> {
    [
        (PropertiesCommand::AutoSelectParameter, tl!("Auto-Select Parameter")),
        (PropertiesCommand::ResetPhotoFilters, tl!("Reset Photo Filters")),
        (PropertiesCommand::ResetPosterize, tl!("Reset Posterize")),
        (PropertiesCommand::ResetThreshold, tl!("Reset Threshold")),
    ]
    .into_iter()
    .map(|(command, label)| PanelRow::Labelled(craft::ui::runtime::env::Label::from(label.to_string()), CommandRef::from(command)))
    .collect()
}

/// The states of the menu's entries, after the mask entries' (`mask_states`), while a Photo Filter, a Posterize or a Threshold
/// layer shows: Auto-Select Parameter is checked while on; Reset Photo Filters is never greyed; Reset Posterize is
/// greyed at the default Levels and Reset Threshold at the default level. Derived under the panel's `name` from what they read.
pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str, mask_states: impl FnOnce() -> Arc<SourceStates>) -> Arc<SourceStates> {
    let mask = app.session.active().and_then(|s| s.doc.layer(s.active_layer?)).is_some_and(|l| crate::mask_props_ui::targeted(app, l));
    let photo_filter = photo_filter_layer(app).is_some();
    let posterize = posterize_layer(app).map(|(_, current)| differs_from_default(app, current));
    let threshold = threshold_layer(app).map(|(_, current)| differs_from_default(app, current));
    let auto = auto_select(app.ctx());
    let facts = (mask, photo_filter, posterize, threshold, auto, crate::i18n::current().code());
    derived_states(app, name, &facts, || {
        let mut states = (*mask_states()).clone();
        if photo_filter || posterize.is_some() || threshold.is_some() {
            states.push((CommandRef::from(PropertiesCommand::AutoSelectParameter), CommandState::new().checked(auto).title(tl!("Auto-Select Parameter"))));
        }
        if photo_filter {
            states.push((CommandRef::from(PropertiesCommand::ResetPhotoFilters), CommandState::new().enabled(true).title(tl!("Reset Photo Filters"))));
        }
        if let Some(changed) = posterize {
            states.push((CommandRef::from(PropertiesCommand::ResetPosterize), CommandState::new().enabled(changed).title(tl!("Reset Posterize"))));
        }
        if let Some(changed) = threshold {
            states.push((CommandRef::from(PropertiesCommand::ResetThreshold), CommandState::new().enabled(changed).title(tl!("Reset Threshold"))));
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

/// Reset Posterize and Reset Threshold: sets the shown layer's settings back to the default as one state, when they
/// differ from it, and drops a running preview of the layer.
fn reset_to_default(app: &mut PhotocraftApp, target: Option<(LayerId, Adjustment)>) {
    let Some((id, current)) = target.filter(|(_, current)| differs_from_default(app, current)) else { return };
    // The panel's Reset as a state of its own: no `coalesce` with the layer's pending edit, and no `historyName`, so
    // the state is "Modify Posterize Layer" or "Modify Threshold Layer", as measured.
    let mut params = crate::adjust_editors::layer_reset(app, id, &current);
    if let Some(object) = params.as_object_mut() {
        object.remove("coalesce");
        object.remove("historyName");
    }
    let doc = app.session.active().map(|s| s.doc.id);
    match app.run(SET_ADJUSTMENT, params) {
        Ok(_) => {
            if let Some(doc) = doc {
                crate::panels::adjustment_bottom_row::reset_done(app, doc, id);
            }
        }
        Err(err) => {
            app.ui.status = err;
            app.ui.status_error = true;
        }
    }
    app.live_adjust = None;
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
        Some(PropertiesCommand::ResetPosterize) => {
            let target = posterize_layer(app).map(|(id, current)| (id, current.clone()));
            reset_to_default(app, target);
            true
        }
        Some(PropertiesCommand::ResetThreshold) => {
            let target = threshold_layer(app).map(|(id, current)| (id, current.clone()));
            reset_to_default(app, target);
            true
        }
        None => false,
    }
}
