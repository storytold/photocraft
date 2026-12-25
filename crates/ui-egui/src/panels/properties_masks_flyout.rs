//! Layer-mask and Grain commands at the top of the Properties panel's dock menu.

use std::sync::Arc;

use craft::layers::ui::panel::{LayersEvent, MenuTarget};
use craft::layers::ui::tree::{LayerPart, LayerRowKey};
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use photocraft_doc::{Adjustment, LayerContent, LayerId};

use crate::PhotocraftApp;
use crate::app::framework::{SourceStates, derived_states};
use crate::panels::{layers_events, layers_tree};

const MASK_LOADS: [&str; 3] = ["add", "subtract", "intersect"];

fn mask_layer(app: &PhotocraftApp) -> Option<LayerId> {
    let state = app.session.active()?;
    let layer = state.doc.layer(state.active_layer?)?;
    crate::mask_props_ui::targeted(app, layer).then_some(layer.id)
}

const RESET_GRAIN: &str = "layer.resetGrain";

fn grain_target(app: &PhotocraftApp) -> Option<LayerId> {
    let state = app.session.active()?;
    let layer = state.doc.layer(state.active_layer?)?;
    (matches!(layer.content, LayerContent::Adjustment(Adjustment::Grain { .. }))
        && !crate::mask_props_ui::targeted(app, layer)
        && !crate::mask_props_ui::vector_targeted(app, layer))
    .then_some(layer.id)
}

pub(in crate::panels) fn grain_reset_enabled(app: &PhotocraftApp) -> bool {
    grain_target(app).is_some() && app.session.is_enabled(RESET_GRAIN)
}

pub(in crate::panels) fn reset_grain(app: &mut PhotocraftApp, id: LayerId) {
    if grain_target(app) == Some(id) && app.run(RESET_GRAIN, serde_json::json!({"layer": id.0})).is_ok() {
        app.live_adjust = None;
    }
}

pub(crate) fn panel_rows(app: &PhotocraftApp) -> Vec<PanelRow> {
    if grain_target(app).is_some() {
        return vec![PanelRow::Command(CommandRef::new(RESET_GRAIN))];
    }
    if mask_layer(app).is_none() {
        return Vec::new();
    }
    let mut rows = vec![PanelRow::Command(CommandRef::new(layers_tree::MASK_OPTIONS)), PanelRow::Separator];
    rows.extend(MASK_LOADS.map(|operation| PanelRow::Command(load_command(operation))));
    rows
}

/// Stable labels for the shortcut list, including before the first mask state is published.
pub(crate) fn shortcut_rows() -> Vec<PanelRow> {
    labelled_commands().into_iter().map(|(command, label)| PanelRow::Labelled(craft::ui::runtime::env::Label::from(label.to_owned()), command)).collect()
}

fn load_command(operation: &str) -> CommandRef {
    CommandRef::new(format!("{}{operation}", layers_tree::LOAD_MASK))
}

/// `title_case_label` is the title-case key already looked up with `tl!`, so the translation
/// report collects the key. It is a translation only when `title_case` has a catalog entry.
fn mask_load_label(language: crate::i18n::Lang, title_case: &'static str, title_case_label: &'static str, sentence_case: &'static str) -> &'static str {
    if crate::i18n::has(language, title_case) {
        title_case_label
    } else if crate::i18n::has(language, sentence_case) {
        crate::i18n::tr(language, sentence_case)
    } else {
        title_case
    }
}

fn labelled_commands() -> [(CommandRef, &'static str); 4] {
    let language = crate::i18n::current();
    [
        (CommandRef::new(layers_tree::MASK_OPTIONS), tl!("Mask Options…")),
        (load_command("add"), mask_load_label(language, "Add Mask To Selection", tl!("Add Mask To Selection"), "Add Mask to Selection")),
        (
            load_command("subtract"),
            mask_load_label(language, "Subtract Mask From Selection", tl!("Subtract Mask From Selection"), "Subtract Mask from Selection"),
        ),
        (
            load_command("intersect"),
            mask_load_label(language, "Intersect Mask With Selection", tl!("Intersect Mask With Selection"), "Intersect Mask with Selection"),
        ),
    ]
}

pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> Arc<SourceStates> {
    if grain_target(app).is_some() {
        let enabled = grain_reset_enabled(app);
        return derived_states(app, name, &(RESET_GRAIN, enabled, crate::i18n::current().code()), || {
            vec![(CommandRef::new(RESET_GRAIN), CommandState::new().enabled(enabled).title(tl!("Reset Grain")))]
        });
    }
    let targeted = mask_layer(app).is_some();
    let facts = (targeted, crate::i18n::current().code());
    derived_states(app, name, &facts, || labelled_commands().map(|(command, label)| (command, CommandState::new().enabled(targeted).title(label))).into())
}

pub(crate) fn run_fired(app: &mut PhotocraftApp, ctx: &egui::Context, command: &CommandRef) -> bool {
    if command.id == RESET_GRAIN {
        if let Some(id) = grain_target(app) {
            reset_grain(app, id);
        }
        return true;
    }
    if command.id != layers_tree::MASK_OPTIONS && !command.id.strip_prefix(layers_tree::LOAD_MASK).is_some_and(|operation| MASK_LOADS.contains(&operation)) {
        return false;
    }
    if let Some(layer) = mask_layer(app) {
        let mut target = MenuTarget::new(Some(LayerRowKey::Layer(layer)));
        target.part = Some(LayerPart::LayerMask);
        layers_events::apply_layers_events(app, ctx, vec![LayersEvent::menu(target, &command.id)]);
    }
    true
}

#[cfg(test)]
#[path = "properties_masks_flyout_tests.rs"]
mod tests;
