//! Layer-mask commands at the top of the Properties panel's dock menu, and the entries of a Posterize adjustment
//! layer (#25890).

use std::sync::Arc;

use craft::layers::ui::panel::{LayersEvent, MenuTarget};
use craft::layers::ui::tree::{LayerPart, LayerRowKey};
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use photocraft_doc::{Adjustment, ColorMode, LayerContent, LayerId};

use crate::PhotocraftApp;
use crate::app::framework::{SourceStates, derived_states};
use crate::panels::{layers_events, layers_tree};

const MASK_LOADS: [&str; 3] = ["add", "subtract", "intersect"];

fn mask_layer(app: &PhotocraftApp) -> Option<LayerId> {
    let state = app.session.active()?;
    let layer = state.doc.layer(state.active_layer?)?;
    crate::mask_props_ui::targeted(app, layer).then_some(layer.id)
}

/// Auto-Select Parameter, shared by the adjustment kinds whose menu lists it. Listed greyed and unchecked: what it does
/// is not measured, and PhotoCraft has no parameter auto-select.
pub(crate) const AUTO_SELECT_PARAMETER: &str = "propertiesPanel:autoSelectParameter";
/// Reset Posterize: `layer.setAdjustment` with the defaults, the History state "Modify Posterize Layer".
pub(crate) const POSTERIZE_RESET: &str = "propertiesPanel:posterize:reset";

/// What the Posterize rows read of the active layer.
#[derive(Clone, Copy)]
struct PosterizeFacts {
    layer: LayerId,
    /// Levels is at its default (4): nothing to reset.
    at_defaults: bool,
}

/// The active layer when it is a Posterize adjustment layer whose settings the panel shows (not its mask). The menu
/// is not measured in CMYK, Lab or Indexed documents: they keep the menu they had.
fn posterize_layer(app: &PhotocraftApp) -> Option<PosterizeFacts> {
    let state = app.session.active()?;
    if matches!(state.doc.mode, ColorMode::Cmyk | ColorMode::Lab | ColorMode::Indexed) {
        return None;
    }
    let layer = state.doc.layer(state.active_layer?)?;
    if crate::mask_props_ui::targeted(app, layer) || crate::mask_props_ui::vector_targeted(app, layer) {
        return None;
    }
    let LayerContent::Adjustment(adjustment @ Adjustment::Posterize { .. }) = &layer.content else { return None };
    let at_defaults = photocraft_engine::adjust_params::default_for("posterize", state.doc.mode).is_ok_and(|defaults| defaults == *adjustment);
    Some(PosterizeFacts { layer: layer.id, at_defaults })
}

/// The Posterize rows in the reference application's order: Auto-Select Parameter, a separator, Reset Posterize. The
/// dock adds only Close and Close Tab Group after them ([`closing_rows_only`]).
fn posterize_rows() -> Vec<PanelRow> {
    vec![PanelRow::Command(CommandRef::new(AUTO_SELECT_PARAMETER)), PanelRow::Separator, PanelRow::Command(CommandRef::new(POSTERIZE_RESET))]
}

/// Each Posterize row's command with its label and state.
fn posterize_commands(facts: PosterizeFacts) -> [(CommandRef, CommandState); 2] {
    [
        (CommandRef::new(AUTO_SELECT_PARAMETER), CommandState::new().enabled(false).checked(false).title(tl!("Auto-Select Parameter"))),
        (CommandRef::new(POSTERIZE_RESET), CommandState::new().enabled(!facts.at_defaults).title(tl!("Reset Posterize"))),
    ]
}

/// Runs a Posterize row on the layer the rows were listed for; the greyed rows do nothing.
fn run_posterize(app: &mut PhotocraftApp, id: &str) {
    let Some(facts) = posterize_layer(app) else { return };
    if id != POSTERIZE_RESET || facts.at_defaults {
        return;
    }
    let adjustment = app.session.active().and_then(|state| match &state.doc.layer(facts.layer)?.content {
        LayerContent::Adjustment(adjustment) => Some(adjustment.clone()),
        _ => None,
    });
    let Some(adjustment) = adjustment else { return };
    // The panel's Reset params as a state of its own: no `coalesce` with the layer's pending edit, and no
    // `historyName`, so the state is "Modify Posterize Layer", as measured.
    let mut params = crate::adjust_editors::layer_reset(app, facts.layer, &adjustment);
    if let Some(object) = params.as_object_mut() {
        object.remove("coalesce");
        object.remove("historyName");
    }
    let reset = app.run("layer.setAdjustment", params);
    app.live_adjust = None;
    if let Err(error) = reset {
        app.ui.status = error;
        app.ui.status_error = true;
    }
}

/// Whether the dock adds only Close and Close Tab Group after the panel's rows: while the Posterize rows are listed,
/// as the reference's menu ends. The mask rows and every other layer keep every row the dock shows.
pub(crate) fn closing_rows_only(app: &PhotocraftApp) -> bool {
    mask_layer(app).is_none() && posterize_layer(app).is_some()
}

pub(crate) fn panel_rows(app: &PhotocraftApp) -> Vec<PanelRow> {
    if mask_layer(app).is_none() {
        return if posterize_layer(app).is_some() { posterize_rows() } else { Vec::new() };
    }
    let mut rows = vec![PanelRow::Command(CommandRef::new(layers_tree::MASK_OPTIONS)), PanelRow::Separator];
    rows.extend(MASK_LOADS.map(|operation| PanelRow::Command(load_command(operation))));
    rows
}

/// Stable labels for the shortcut list, which holds the commands of every selection state, including before the first
/// mask state is published. Auto-Select Parameter does nothing, so it takes no key.
pub(crate) fn shortcut_rows() -> Vec<PanelRow> {
    let commands = labelled_commands().into_iter().chain([(CommandRef::new(POSTERIZE_RESET), tl!("Reset Posterize"))]);
    commands.map(|(command, label)| PanelRow::Labelled(craft::ui::runtime::env::Label::from(label.to_owned()), command)).collect()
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
    let targeted = mask_layer(app).is_some();
    let posterize = posterize_layer(app);
    let facts = (targeted, posterize.map(|facts| (facts.layer.0, facts.at_defaults)), crate::i18n::current().code());
    derived_states(app, name, &facts, || {
        let masks = labelled_commands().map(|(command, label)| (command, CommandState::new().enabled(targeted).title(label)));
        // The Posterize rows have states only while they are listed.
        masks.into_iter().chain(posterize.into_iter().flat_map(posterize_commands)).collect()
    })
}

pub(crate) fn run_fired(app: &mut PhotocraftApp, ctx: &egui::Context, command: &CommandRef) -> bool {
    if command.id == AUTO_SELECT_PARAMETER || command.id == POSTERIZE_RESET {
        run_posterize(app, &command.id);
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

#[cfg(test)]
#[path = "posterize_layer_properties_flyout_tests.rs"]
mod posterize_layer_properties_flyout_tests;
