//! The Properties panel's flyout for a Hue/Saturation adjustment layer: the measured rows in order, with the
//! unsupported entries greyed and only Reset acting, through `adjust_editors::layer_reset` and `layer.setAdjustment`.

use std::sync::Arc;

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use photocraft_doc::{Adjustment, LayerContent, LayerId};

use crate::PhotocraftApp;
use crate::app::framework::{SourceStates, derived_states};

pub(crate) const AUTO_SELECT_PARAMETER: &str = "propertiesPanel:hueSaturation:autoSelectParameter";
pub(crate) const AUTO_SELECT_TARGETED: &str = "propertiesPanel:hueSaturation:autoSelectTargetedAdjustmentTool";
pub(crate) const SAVE_PRESET: &str = "propertiesPanel:hueSaturation:savePreset";
pub(crate) const LOAD_PRESET: &str = "propertiesPanel:hueSaturation:loadPreset";
pub(crate) const DELETE_PRESET: &str = "propertiesPanel:hueSaturation:deletePreset";
pub(crate) const REFRESH_PROMINENT: &str = "propertiesPanel:hueSaturation:refreshProminentColors";
pub(crate) const RESET: &str = "propertiesPanel:hueSaturation:reset";

const ROWS: [Option<&str>; 9] = [
    Some(AUTO_SELECT_PARAMETER),
    Some(AUTO_SELECT_TARGETED),
    None,
    Some(SAVE_PRESET),
    Some(LOAD_PRESET),
    Some(DELETE_PRESET),
    None,
    Some(REFRESH_PROMINENT),
    Some(RESET),
];

fn hue_saturation_layer(app: &PhotocraftApp) -> Option<(LayerId, Adjustment)> {
    let state = app.session.active()?;
    let layer = state.doc.layer(state.active_layer?)?;
    if crate::mask_props_ui::targeted(app, layer) || crate::mask_props_ui::vector_targeted(app, layer) {
        return None;
    }
    let LayerContent::Adjustment(adj @ Adjustment::HueSaturation { .. }) = &layer.content else { return None };
    Some((layer.id, adj.clone()))
}

fn changed(app: &PhotocraftApp, adj: &Adjustment) -> bool {
    let Some(state) = app.session.active() else { return false };
    photocraft_engine::adjust_params::default_for("hueSaturation", state.doc.mode).is_ok_and(|default| default != *adj)
}

pub(crate) fn flyout_rows(app: &PhotocraftApp) -> Vec<PanelRow> {
    if hue_saturation_layer(app).is_none() {
        return crate::panels::properties::flyout_rows(app);
    }
    ROWS.iter().map(|row| row.map_or(PanelRow::Separator, |id| PanelRow::Command(CommandRef::new(id)))).collect()
}

pub(crate) fn flyout_states(app: &PhotocraftApp, name: &'static str) -> Arc<SourceStates> {
    let Some((id, adj)) = hue_saturation_layer(app) else {
        return crate::panels::properties::flyout_states(app, name);
    };
    let is_changed = changed(app, &adj);
    let facts = (id.0, is_changed, crate::i18n::current().code());
    derived_states(app, name, &facts, || {
        let disabled = |id: &str, label: &'static str| (CommandRef::new(id), CommandState::new().enabled(false).checked(false).title(label));
        let disabled_plain = |id: &str, label: &'static str| (CommandRef::new(id), CommandState::new().enabled(false).title(label));
        vec![
            disabled(AUTO_SELECT_PARAMETER, tl!("Auto-Select Parameter")),
            disabled(AUTO_SELECT_TARGETED, tl!("Auto-Select Targeted Adjustment Tool")),
            disabled_plain(SAVE_PRESET, tl!("Save Hue/Saturation Preset...")),
            disabled_plain(LOAD_PRESET, tl!("Load Hue/Saturation Preset...")),
            disabled_plain(DELETE_PRESET, tl!("Delete Current Preset")),
            disabled_plain(REFRESH_PROMINENT, tl!("Refresh prominent colors")),
            (CommandRef::new(RESET), CommandState::new().enabled(is_changed).title(tl!("Reset Hue/Saturation"))),
        ]
    })
}

pub(crate) fn run_flyout(app: &mut PhotocraftApp, ctx: &egui::Context, command: &CommandRef) -> bool {
    if !ROWS.contains(&Some(command.id.as_str())) {
        return crate::panels::properties::run_flyout(app, ctx, command);
    }
    let Some((id, adj)) = hue_saturation_layer(app) else { return false };
    if command.id != RESET {
        // Unsupported entries are greyed and refuse dispatch: no change, no history, no success report.
        return true;
    }
    if !changed(app, &adj) {
        return true;
    }
    let mut params = crate::adjust_editors::layer_reset(app, id, &adj);
    if let Some(object) = params.as_object_mut() {
        object.remove("coalesce");
        object.remove("historyName");
    }
    let doc = app.session.active().map(|s| s.doc.id);
    match app.run("layer.setAdjustment", params) {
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
    true
}

#[cfg(test)]
#[path = "properties_hue_saturation_flyout_tests.rs"]
mod tests;
