//! Layer-mask commands at the top of the Properties panel's dock menu.

use std::sync::Arc;

use craft::layers::ui::panel::{LayersEvent, MenuTarget};
use craft::layers::ui::tree::{LayerPart, LayerRowKey};
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use photocraft_doc::LayerId;

use crate::PhotocraftApp;
use crate::app::framework::{SourceStates, derived_states};
use crate::panels::{layers_events, layers_tree};

const MASK_LOADS: [&str; 3] = ["add", "subtract", "intersect"];

fn mask_layer(app: &PhotocraftApp) -> Option<LayerId> {
    let state = app.session.active()?;
    let layer = state.doc.layer(state.active_layer?)?;
    crate::mask_props_ui::targeted(app, layer).then_some(layer.id)
}

pub(crate) fn panel_rows(app: &PhotocraftApp) -> Vec<PanelRow> {
    if mask_layer(app).is_none() {
        return Vec::new();
    }
    let mut rows = vec![PanelRow::Command(CommandRef::new(layers_tree::MASK_OPTIONS)), PanelRow::Separator];
    rows.extend(MASK_LOADS.map(|operation| PanelRow::Command(load_command(operation))));
    rows
}

fn load_command(operation: &str) -> CommandRef {
    CommandRef::new(format!("{}{operation}", layers_tree::LOAD_MASK))
}

fn mask_load_label(language: crate::i18n::Lang, operation: &str) -> &'static str {
    let (english, catalog_key) = match operation {
        "add" => ("Add Mask To Selection", "Add Mask to Selection"),
        "subtract" => ("Subtract Mask From Selection", "Subtract Mask from Selection"),
        "intersect" => ("Intersect Mask With Selection", "Intersect Mask with Selection"),
        _ => return "",
    };
    let title_case_translation = crate::i18n::tr(language, english);
    if title_case_translation != english {
        title_case_translation
    } else {
        let translated = crate::i18n::tr(language, catalog_key);
        if translated == catalog_key { english } else { translated }
    }
}

pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> Arc<SourceStates> {
    let targeted = mask_layer(app).is_some();
    let facts = (targeted, crate::i18n::current().code());
    derived_states(app, name, &facts, || {
        [
            (CommandRef::new(layers_tree::MASK_OPTIONS), tl!("Mask Options…")),
            (load_command("add"), mask_load_label(crate::i18n::current(), "add")),
            (load_command("subtract"), mask_load_label(crate::i18n::current(), "subtract")),
            (load_command("intersect"), mask_load_label(crate::i18n::current(), "intersect")),
        ]
        .map(|(command, label)| (command, CommandState::new().enabled(targeted).title(label)))
        .into()
    })
}

pub(crate) fn run_fired(app: &mut PhotocraftApp, ctx: &egui::Context, command: &CommandRef) -> bool {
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
