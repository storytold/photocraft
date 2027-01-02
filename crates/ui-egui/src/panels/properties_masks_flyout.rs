//! The Properties panel's dock menu: the layer-mask and vector-mask commands at its top, the entries of a Levels
//! adjustment layer (#25709), and when its closing rows are greyed.

use craft::layers::ui::panel::{LayersEvent, MenuTarget};
use craft::layers::ui::tree::{LayerPart, LayerRowKey};
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use photocraft_doc::{Adjustment, LayerContent, LayerId};
use photocraft_engine::presets::levels as levels_cmds;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::{SourceStates, derived_states};
use crate::artboard_tool::{SHOW_PROPERTIES, show_properties_on_creation};
use crate::panels::{layers_events, layers_tree};

const MASK_LOADS: [&str; 3] = ["add", "subtract", "intersect"];
const VECTOR_MASK_LOAD_PREFIX: &str = "propertiesPanel:loadVectorMask:";

pub(super) fn mask_layer(app: &PhotocraftApp) -> Option<LayerId> {
    let state = app.session.active()?;
    let layer = state.doc.layer(state.active_layer?)?;
    crate::mask_props_ui::targeted(app, layer).then_some(layer.id)
}

/// The menu rows of a Levels adjustment layer, in the reference application's order. Each is a panel command; the
/// ones that act run an engine command, so automation does the same headless: Save and Load Levels Preset
/// `levels.presets.save` and `levels.presets.load`, Auto Options `levels.auto`, Reset Levels `layer.setAdjustment`.
pub(crate) const LEVELS_AUTO_SELECT: &str = "propertiesPanel:levels:autoSelectParameter";
pub(crate) const LEVELS_SAVE_PRESET: &str = "propertiesPanel:levels:savePreset";
pub(crate) const LEVELS_LOAD_PRESET: &str = "propertiesPanel:levels:loadPreset";
pub(crate) const LEVELS_DELETE_PRESET: &str = "propertiesPanel:levels:deletePreset";
pub(crate) const LEVELS_AUTO_OPTIONS: &str = "propertiesPanel:levels:autoOptions";
pub(crate) const LEVELS_SHOW_CLIPPING: &str = "propertiesPanel:levels:showClipping";
pub(crate) const LEVELS_RESET: &str = "propertiesPanel:levels:reset";

/// The Levels rows in menu order; `None` is a separator.
const LEVELS_ROWS: [Option<&str>; 10] = [
    Some(LEVELS_AUTO_SELECT),
    None,
    Some(LEVELS_SAVE_PRESET),
    Some(LEVELS_LOAD_PRESET),
    Some(LEVELS_DELETE_PRESET),
    None,
    Some(LEVELS_AUTO_OPTIONS),
    Some(LEVELS_SHOW_CLIPPING),
    None,
    Some(LEVELS_RESET),
];

/// What the Levels rows read of the active layer.
#[derive(Clone, Copy)]
pub(super) struct LevelsFacts {
    layer: LayerId,
    /// Every channel is at input 0 / 1.00 / 255 and output 0 / 255: nothing to reset.
    pub(super) at_defaults: bool,
    /// `levels.auto` can measure the document and the layer (RGB document, RGB channels).
    pub(super) auto: bool,
}

/// The active layer when it is a Levels adjustment layer whose settings the panel shows (not its mask).
pub(super) fn levels_layer(app: &PhotocraftApp) -> Option<LevelsFacts> {
    let state = app.session.active()?;
    let layer = state.doc.layer(state.active_layer?)?;
    if crate::mask_props_ui::targeted(app, layer) || crate::mask_props_ui::vector_targeted(app, layer) {
        return None;
    }
    let LayerContent::Adjustment(adj @ Adjustment::Levels { .. }) = &layer.content else { return None };
    let at_defaults = photocraft_engine::adjust_params::default_for("levels", state.doc.mode).is_ok_and(|defaults| defaults == *adj);
    Some(LevelsFacts { layer: layer.id, at_defaults, auto: levels_cmds::auto_possible(state.doc.mode, adj).is_ok() })
}

/// Each Levels row's command with its label and state. Auto-Select Parameter, Delete Current Preset and Show
/// Clipping for Black/White Points are listed greyed: PhotoCraft has no parameter auto-select, no user Levels preset
/// list (so the current preset is never one the user could delete) and no clipping display for the menu to switch yet.
fn levels_commands(facts: LevelsFacts) -> [(CommandRef, CommandState); 7] {
    let row = |id: &str, label: &'static str, enabled: bool| (CommandRef::new(id), CommandState::new().enabled(enabled).title(label));
    [
        (CommandRef::new(LEVELS_AUTO_SELECT), CommandState::new().enabled(false).checked(false).title(tl!("Auto-Select Parameter"))),
        row(LEVELS_SAVE_PRESET, tl!("Save Levels Preset…"), true),
        row(LEVELS_LOAD_PRESET, tl!("Load Levels Preset…"), true),
        row(LEVELS_DELETE_PRESET, tl!("Delete Current Preset"), false),
        row(LEVELS_AUTO_OPTIONS, tl!("Auto Options…"), facts.auto),
        (CommandRef::new(LEVELS_SHOW_CLIPPING), CommandState::new().enabled(false).checked(false).title(tl!("Show Clipping for Black/White Points"))),
        row(LEVELS_RESET, tl!("Reset Levels"), !facts.at_defaults),
    ]
}

fn levels_rows() -> Vec<PanelRow> {
    LEVELS_ROWS.iter().map(|row| row.map_or(PanelRow::Separator, |id| PanelRow::Command(CommandRef::new(id)))).collect()
}

/// Runs a Levels row on the layer the rows were listed for.
fn run_levels(app: &mut PhotocraftApp, id: &str) {
    let Some(facts) = levels_layer(app) else { return };
    let result = match id {
        LEVELS_SAVE_PRESET => crate::preset_files_ui::save_levels_preset(app, facts.layer).map(drop),
        LEVELS_LOAD_PRESET => crate::preset_files_ui::load_levels_preset(app, facts.layer).map(drop),
        LEVELS_AUTO_OPTIONS if facts.auto => crate::filter_dialog::open_for_layer(app, levels_cmds::AUTO, Some(facts.layer)).map(drop),
        LEVELS_RESET if !facts.at_defaults => {
            // With no adjustment keys, the command replaces the whole adjustment with the document-mode defaults.
            let reset = app.run("layer.setAdjustment", json!({"layer": facts.layer.0, "historyName": "Reset"})).map(drop);
            app.live_adjust = None;
            reset
        }
        // The greyed rows do nothing.
        _ => Ok(()),
    };
    if let Err(error) = result
        && error != crate::file_dialog::CANCELLED
    {
        app.ui.status = error;
        app.ui.status_error = true;
    }
}

pub(super) fn vector_mask_layer(app: &PhotocraftApp) -> Option<LayerId> {
    let state = app.session.active()?;
    let layer = state.doc.layer(state.active_layer?)?;
    (!crate::mask_props_ui::targeted(app, layer) && super::vector_mask_shown(app, layer)).then_some(layer.id)
}

/// Whether the menu lists the vector-mask entries. A tab click changes it with no command or target change, so the
/// panel's version holds it (`region_versions::panel`).
pub(crate) fn lists_vector_mask(app: &PhotocraftApp) -> bool {
    vector_mask_layer(app).is_some()
}

/// Whether the menu greys Close and Close Tab Group: while a transform box is open and has been changed, as the
/// reference does (#25389). An unchanged box leaves them enabled. A drag on the box counts once it ends, so the answer
/// does not change in the middle of one; a Warp drag counts from its first move, so there the answer, and the panel's
/// version key with it, can change mid-drag (no menu can be open then). A bend held while a box mode is picked is a
/// change too. A box that is still being applied in another document greys nothing here.
pub(crate) fn close_held(app: &PhotocraftApp) -> bool {
    let here = || crate::transform_tool::transform_document(app).is_none_or(|document| app.active_doc_id() == Ok(document));
    app.ui.transform.as_ref().is_some_and(|transform| here() && (transform.change_applied() || crate::transform_tool::holds_bend(app)))
}

/// Whether the active layer is an artboard with neither its pixel nor its vector mask targeted.
fn artboard_page(app: &PhotocraftApp) -> bool {
    let Some(st) = app.session.active() else { return false };
    let Some(layer) = st.active_layer.and_then(|id| st.doc.layer(id)) else { return false };
    layer.artboard().is_some() && !crate::mask_props_ui::targeted(app, layer) && !crate::mask_props_ui::vector_targeted(app, layer)
}

pub(super) fn artboard_states(app: &PhotocraftApp) -> Option<std::sync::Arc<SourceStates>> {
    if !artboard_page(app) {
        return None;
    }
    let on = show_properties_on_creation(app);
    Some(derived_states(app, "properties.artboard", &(on, crate::i18n::current().code()), || {
        let mut states = command_states(false, false, None);
        states.push((CommandRef::new(SHOW_PROPERTIES), CommandState::new().checked(on).title(tl!("Show on Artboard Creation"))));
        states
    }))
}

pub(crate) fn panel_rows(app: &PhotocraftApp) -> Vec<PanelRow> {
    if artboard_page(app) {
        return vec![PanelRow::Command(CommandRef::new(SHOW_PROPERTIES))];
    }
    if mask_layer(app).is_some() {
        let mut rows = vec![PanelRow::Command(CommandRef::new(layers_tree::MASK_OPTIONS)), PanelRow::Separator];
        rows.extend(MASK_LOADS.map(|operation| PanelRow::Command(load_command(operation))));
        return rows;
    }
    if vector_mask_layer(app).is_some() {
        return MASK_LOADS.into_iter().map(|operation| PanelRow::Command(vector_load_command(operation))).collect();
    }
    if levels_layer(app).is_some() { levels_rows() } else { Vec::new() }
}

/// Stable labels for the shortcut list, including before the first mask state is published.
pub(crate) fn shortcut_rows() -> Vec<PanelRow> {
    labelled_commands()
        .into_iter()
        .chain(vector_labelled_commands())
        .chain([(CommandRef::new(SHOW_PROPERTIES), tl!("Show on Artboard Creation"))])
        .map(|(command, label)| PanelRow::Labelled(craft::ui::runtime::env::Label::from(label.to_owned()), command))
        .collect()
}

/// Whether `id` is one of the Levels rows.
fn is_levels_row(id: &str) -> bool {
    LEVELS_ROWS.contains(&Some(id))
}

fn load_command(operation: &str) -> CommandRef {
    CommandRef::new(format!("{}{operation}", layers_tree::LOAD_MASK))
}

fn vector_load_command(operation: &str) -> CommandRef {
    CommandRef::new(format!("{VECTOR_MASK_LOAD_PREFIX}{operation}"))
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

fn vector_labelled_commands() -> [(CommandRef, &'static str); 3] {
    let language = crate::i18n::current();
    [
        (
            vector_load_command("add"),
            mask_load_label(language, "Add Vector Mask To Selection", tl!("Add Vector Mask To Selection"), "Add Vector Mask to Selection"),
        ),
        (
            vector_load_command("subtract"),
            mask_load_label(language, "Subtract Vector Mask From Selection", tl!("Subtract Vector Mask From Selection"), "Subtract Vector Mask from Selection"),
        ),
        (
            vector_load_command("intersect"),
            mask_load_label(
                language,
                "Intersect Vector Mask With Selection",
                tl!("Intersect Vector Mask With Selection"),
                "Intersect Vector Mask with Selection",
            ),
        ),
    ]
}

pub(super) fn command_states(pixel_targeted: bool, vector_targeted: bool, levels: Option<LevelsFacts>) -> SourceStates {
    // Every command gets a state: the runtime treats one without a state as enabled, so the family that is not
    // targeted is published greyed, and its assigned shortcuts are refused.
    let state = |enabled: bool, label: &'static str| CommandState::new().enabled(enabled).title(label);
    let pixel = labelled_commands().into_iter().map(|(command, label)| (command, state(pixel_targeted, label)));
    let vector = vector_labelled_commands().into_iter().map(|(command, label)| (command, state(vector_targeted, label)));
    // The Levels rows have states only while they are listed.
    pixel.chain(vector).chain(levels.into_iter().flat_map(levels_commands)).collect()
}

pub(crate) fn run_fired(app: &mut PhotocraftApp, ctx: &egui::Context, command: &CommandRef) -> bool {
    if command.id == SHOW_PROPERTIES {
        if artboard_page(app) {
            let on = !show_properties_on_creation(app);
            app.session.prefs.edit(|prefs| {
                prefs.dialogs.insert(SHOW_PROPERTIES.into(), json!(on));
            });
        }
        return true;
    }
    if is_levels_row(&command.id) {
        run_levels(app, &command.id);
        return true;
    }
    if let Some(operation) = command.id.strip_prefix(VECTOR_MASK_LOAD_PREFIX).filter(|operation| MASK_LOADS.contains(operation)) {
        if let Some(layer) = vector_mask_layer(app) {
            let _ = app.run("select.loadSelection", serde_json::json!({"channel": "vectorMask", "layer": layer.0, "operation": operation}));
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

#[cfg(test)]
#[path = "levels_layer_flyout_tests.rs"]
mod levels_layer_flyout_tests;

#[cfg(test)]
#[path = "properties_vector_mask_flyout_tests.rs"]
mod vector_tests;
