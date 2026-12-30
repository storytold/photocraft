//! The Adjustments panel: a grid of one-click adjustment layers. Also the Properties panel menu's adjustment entries
//! before the dock's own rows: Auto-Select Parameter, then Reset Vibrance for a Vibrance layer (#19661), Reset Photo
//! Filters for a Photo Filter layer (#25851) or Reset Posterize for a Posterize layer (#25890). A Selective Color layer
//! (#31876) lists its three preset entries between them, greyed until the preset commands land, then Reset Selective
//! Color.

use std::sync::Arc;

use craft::imaging::ui::adjust::{AdjustmentKind, AdjustmentsPanel};
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandSet as _, CommandState};
use craft::ui::runtime::env::Label;
use craft::ui::runtime::focus::{self, FocusTarget};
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
    /// A check item that keeps its state. For a Vibrance layer, selecting the layer gives its first field the keyboard
    /// focus (#19661); what it does for the other layers beyond keeping its state was not measured.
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
    /// Save Selective Color Preset…: shown greyed, as there is no preset command or file format yet (#26547).
    #[command(label = "Save Selective Color Preset…")]
    SaveSelectiveColorPreset,
    /// Load Selective Color Preset…: shown greyed, as there is no preset command or file format yet (#26547).
    #[command(label = "Load Selective Color Preset…")]
    LoadSelectiveColorPreset,
    /// Delete Current Preset of a Selective Color layer: shown greyed, as no saved preset can be current yet (#26547).
    #[command(label = "Delete Current Preset")]
    DeleteSelectiveColorPreset,
    /// A Selective Color layer's nine ranges back to 0, its method kept, through `layer.setAdjustment` (one "Modify
    /// Selective Color Layer" state).
    #[command(label = "Reset Selective Color")]
    ResetSelectiveColor,
}

/// The Selective Color preset entries, in the menu's order.
const SELECTIVE_PRESETS: [PropertiesCommand; 3] =
    [PropertiesCommand::SaveSelectiveColorPreset, PropertiesCommand::LoadSelectiveColorPreset, PropertiesCommand::DeleteSelectiveColorPreset];

/// The engine command both Reset entries run.
const SET_ADJUSTMENT: &str = "layer.setAdjustment";

/// The engine command of the menu's Reset Vibrance: the layer's values back to its kind's defaults.
pub(crate) const RESET: &str = "layer.resetAdjustment";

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

/// The Vibrance layer whose controls the panel shows.
fn vibrance_layer(app: &PhotocraftApp) -> Option<(LayerId, &Adjustment)> {
    shown_adjustment(app).filter(|(_, adj)| matches!(adj, Adjustment::Vibrance { .. }))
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

/// The Selective Color layer whose controls the panel shows.
fn selective_color_layer(app: &PhotocraftApp) -> Option<(LayerId, &Adjustment)> {
    shown_adjustment(app).filter(|(_, adj)| matches!(adj, Adjustment::SelectiveColor { .. }))
}

/// Whether one of a Selective Color layer's 36 values is not 0, so that Reset Selective Color has something to do.
fn selective_color_set(adj: &Adjustment) -> bool {
    matches!(adj, Adjustment::SelectiveColor { adjustments, .. } if adjustments.iter().flatten().any(|&v| v != 0.0))
}

/// Whether Levels differs from the default for the document's mode, so that Reset Posterize has something to do.
fn posterize_changed(app: &PhotocraftApp, current: &Adjustment) -> bool {
    let Some(state) = app.session.active() else { return false };
    photocraft_engine::adjust_params::default_for("posterize", state.doc.mode).is_ok_and(|default| default != *current)
}

/// The menu's rows for a Vibrance, a Photo Filter, a Posterize or a Selective Color layer: Auto-Select Parameter, a
/// separator, the kind's Reset (the dock adds Close and Close Tab Group after them); Selective Color lists its three
/// preset entries and a separator before Reset. None for another target, as other kinds are not measured here.
pub(crate) fn flyout_rows(app: &PhotocraftApp) -> Vec<PanelRow> {
    if selective_color_layer(app).is_some() {
        let mut rows = vec![PanelRow::Command(CommandRef::from(PropertiesCommand::AutoSelectParameter)), PanelRow::Separator];
        rows.extend(SELECTIVE_PRESETS.map(|command| PanelRow::Command(CommandRef::from(command))));
        rows.extend([PanelRow::Separator, PanelRow::Command(CommandRef::from(PropertiesCommand::ResetSelectiveColor))]);
        return rows;
    }
    let reset = if vibrance_layer(app).is_some() {
        CommandRef::new(RESET)
    } else if photo_filter_layer(app).is_some() {
        CommandRef::from(PropertiesCommand::ResetPhotoFilters)
    } else if posterize_layer(app).is_some() {
        CommandRef::from(PropertiesCommand::ResetPosterize)
    } else {
        return Vec::new();
    };
    vec![PanelRow::Command(CommandRef::from(PropertiesCommand::AutoSelectParameter)), PanelRow::Separator, PanelRow::Command(reset)]
}

/// The menu's entries for the shortcut list, labelled, whatever the panel shows.
pub(crate) fn shortcut_rows() -> Vec<PanelRow> {
    [
        (CommandRef::from(PropertiesCommand::AutoSelectParameter), tl!("Auto-Select Parameter").to_string()),
        (CommandRef::new(RESET), reset_title("Vibrance")),
        (CommandRef::from(PropertiesCommand::ResetPhotoFilters), tl!("Reset Photo Filters").to_string()),
        (CommandRef::from(PropertiesCommand::ResetPosterize), tl!("Reset Posterize").to_string()),
        (CommandRef::from(PropertiesCommand::ResetSelectiveColor), tl!("Reset Selective Color").to_string()),
    ]
    .into_iter()
    .map(|(command, label)| PanelRow::Labelled(craft::ui::runtime::env::Label::from(label), command))
    .collect()
}

/// The Properties menu's command states, derived together so the key includes the current mask and adjustment facts:
/// after the mask entries', while a Vibrance, a Photo Filter, a Posterize or a Selective Color layer shows, Auto-Select
/// Parameter is checked while on; Reset Vibrance is greyed while the layer holds its kind's defaults, as the engine
/// command is; Reset Photo Filters is never greyed; Reset Posterize is greyed at the default Levels; Reset Selective
/// Color is greyed while every value is 0, and the Selective Color preset entries are always greyed.
pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> Arc<SourceStates> {
    let mask = super::masks_flyout::mask_layer(app).is_some();
    let levels = super::masks_flyout::levels_layer(app);
    let vibrance = vibrance_layer(app).map(|(id, adj)| (id.0, adj.label().to_string()));
    let vibrance_resettable = vibrance.is_some() && app.session.is_enabled(RESET);
    let photo_filter = photo_filter_layer(app).is_some();
    let posterize = posterize_layer(app).map(|(_, current)| posterize_changed(app, current));
    let selective = selective_color_layer(app).map(|(_, current)| selective_color_set(current));
    let auto = auto_select(app.ctx());
    let mask_and_levels = (mask, levels.map(|facts| (facts.at_defaults, facts.auto)));
    let facts = (mask_and_levels, vibrance.clone(), vibrance_resettable, photo_filter, posterize, selective, auto, crate::i18n::current().code());
    derived_states(app, name, &facts, || {
        let mut states = super::masks_flyout::command_states(mask, levels);
        if vibrance.is_some() || photo_filter || posterize.is_some() || selective.is_some() {
            states.push((CommandRef::from(PropertiesCommand::AutoSelectParameter), CommandState::new().checked(auto).title(tl!("Auto-Select Parameter"))));
        }
        if let Some((_, kind)) = &vibrance {
            states.push((CommandRef::new(RESET), CommandState::new().enabled(vibrance_resettable).title(reset_title(kind))));
        }
        if photo_filter {
            states.push((CommandRef::from(PropertiesCommand::ResetPhotoFilters), CommandState::new().enabled(true).title(tl!("Reset Photo Filters"))));
        }
        if let Some(changed) = posterize {
            states.push((CommandRef::from(PropertiesCommand::ResetPosterize), CommandState::new().enabled(changed).title(tl!("Reset Posterize"))));
        }
        if let Some(set) = selective {
            for (command, title) in
                SELECTIVE_PRESETS.into_iter().zip([tl!("Save Selective Color Preset…"), tl!("Load Selective Color Preset…"), tl!("Delete Current Preset")])
            {
                states.push((CommandRef::from(command), CommandState::new().enabled(false).title(title)));
            }
            states.push((CommandRef::from(PropertiesCommand::ResetSelectiveColor), CommandState::new().enabled(set).title(tl!("Reset Selective Color"))));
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
/// to restore (Reset Vibrance: the layer's kind defaults) and drops a running preview of the layer, as the panel's Reset
/// button does.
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
            let target = posterize_layer(app).filter(|(_, current)| posterize_changed(app, current)).map(|(id, current)| (id, current.clone()));
            if let Some((id, current)) = target {
                // The panel's Reset as a state of its own: no `coalesce` with the layer's pending edit, and no
                // `historyName`, so the state is "Modify Posterize Layer", as measured.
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
            true
        }
        Some(PropertiesCommand::ResetSelectiveColor) => {
            let target = selective_color_layer(app).filter(|(_, current)| selective_color_set(current)).map(|(id, _)| id);
            if let Some(id) = target {
                // Every range to 0 and no `method`, so the layer keeps Relative or Absolute; no `coalesce` or
                // `historyName`, so the state is "Modify Selective Color Layer", as measured.
                let mut params = serde_json::Map::new();
                params.insert("layer".into(), json!(id.0));
                for range in photocraft_engine::adjust_cmds::RANGES {
                    params.insert(range.into(), json!([0.0, 0.0, 0.0, 0.0]));
                }
                if let Err(err) = app.run(SET_ADJUSTMENT, params.into()) {
                    app.ui.status = err;
                    app.ui.status_error = true;
                }
                app.live_adjust = None;
            }
            true
        }
        // The preset entries are greyed: a fired one (a shortcut, an agent) does nothing.
        Some(PropertiesCommand::SaveSelectiveColorPreset | PropertiesCommand::LoadSelectiveColorPreset | PropertiesCommand::DeleteSelectiveColorPreset) => true,
        None if command.id == RESET => {
            // With no Vibrance layer shown, the command is not the menu's: it goes on to the engine dispatch.
            let Some((id, _)) = vibrance_layer(app) else { return false };
            if let Err(err) = app.run(RESET, json!({"layer": id.0})) {
                app.ui.status = err;
                app.ui.status_error = true;
            }
            app.live_adjust = None;
            true
        }
        None => false,
    }
}

/// "Reset Vibrance": the Reset entry's title for an adjustment labelled `kind`, translated.
fn reset_title(kind: &str) -> String {
    crate::i18n::fmt(tl!("Reset {kind}"), &[("kind", tl!(kind))])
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
/// and the option is on, the first field the editor drew after `mark` (Vibrance's Temperature) takes the keyboard focus.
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
