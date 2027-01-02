//! In the Adjustments panel, a plain click or keyboard activation adds the layer immediately. An Alt-click opens
//! New Layer and adds the layer on OK. This module also provides the Properties panel menu's adjustment entries
//! before the dock's own rows: Auto-Select Parameter, then the adjustment's Reset command.

use std::sync::Arc;

use craft::behavior::{NavShape, Roving};
use craft::imaging::ui::adjust::{AdjustWords, AdjustmentKind};
use craft::ui::buttons::IconButton;
use craft::ui::contract::{Gap, Pad, Props as _, Show as _, ShowContainer as _, TooltipSpec, clicked};
use craft::ui::layout_components::Row;
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandSet as _, CommandState};
use craft::ui::runtime::env::Env;
use craft::ui::runtime::focus::{self, FocusTarget};
use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
use craft::ui::style::{GlyphRole, StyleCx};
use egui::response::Flags;
use photocraft_doc::{Adjustment, ColorMode, LayerContent, LayerId};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::{SourceStates, derived_states};

/// The Adjustments panel body shows every adjustment kind in the framework's order. A plain click or keyboard
/// activation adds the layer immediately and brings Properties forward. An Alt-click opens New Layer first and adds
/// the layer on OK. Each activation belongs to one pass, so a rerun of the frame adds no second layer.
///
/// A kind whose command can't run now is greyed, as in the Layer menu and the Layers panel's new-adjustment
/// menu, and says why (#26481, #27419).
pub(crate) fn panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let env = Env::of(ui);
    let words = env.words::<AdjustWords>();
    let gap = Gap::Tight;
    let spacing = gap.points(ui);
    let side = StyleCx::of_env(ui.ctx(), &env).tokens.size.control.md;
    let columns = ((ui.available_width() + spacing) / (side + spacing)).floor() as usize;
    let columns = columns.clamp(1, AdjustmentKind::ALL.len());
    let mut picked = None;
    Row::new().label(tl!("Adjustments")).pad(Pad::None).fill_width().wrap(true).gap(gap).roving(Roving::new(NavShape::wrapped_grid(columns))).show(
        ui,
        |ui, _| {
            for kind in AdjustmentKind::ALL {
                let id = command(kind);
                let name = kind.label(&words);
                let mut tooltip = TooltipSpec::new(name.clone());
                let mut button = IconButton::new(kind.icon()).id_salt(kind.key()).label(name.clone()).glyphs(GlyphRole::ToolRail);
                if !crate::menus::is_enabled(app, &id) {
                    let reason = tl!(&crate::shortcut_dispatch::disabled_reason(app, &id)).to_string();
                    let name = env.view().resolve(&name);
                    tooltip = tooltip.disabled_text(words.disabled_reason.fill(&[("name", name.as_str()), ("reason", &reason)]));
                    button = button.enabled(false).description(reason);
                }
                let shown = button.tooltip(tooltip).show(ui);
                if clicked(&shown.response) {
                    let alt_click = shown.mods.alt && !shown.response.flags.contains(Flags::FAKE_PRIMARY_CLICKED);
                    picked = Some((id, alt_click));
                }
            }
        },
    );
    let Some((id, alt_click)) = picked else { return };
    if alt_click {
        if let Err(why) = crate::new_layer_ui::open_adjustment(app, &id) {
            app.ui.status = why;
            app.ui.status_error = true;
        }
    } else {
        let _ = app.run(&id, json!({}));
    }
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
    #[command(label = "Reset Color Balance")]
    ResetColorBalance,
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
    /// A Gradient Map layer back to Smooth, Dither off, Reverse off and a fresh Foreground to Background gradient,
    /// through `layer.setAdjustment` (merged into the open "Modify Gradient Map Layer" history state).
    #[command(label = "Reset Gradient Map")]
    ResetGradientMap,
}

/// The engine command the Reset entries run.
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

/// As on the bottom row, Preserve Luminosity alone never enables Reset.
fn color_balance_layer(app: &PhotocraftApp) -> Option<(LayerId, &Adjustment, bool)> {
    let (id, current) = shown_adjustment(app)?;
    let Adjustment::ColorBalance { shadows, midtones, highlights, .. } = current else { return None };
    let changed = shadows.iter().chain(midtones).chain(highlights).any(|&v| v != 0.0);
    Some((id, current, changed))
}

/// The Gradient Map layer whose controls the panel shows.
fn gradient_map_layer(app: &PhotocraftApp) -> Option<(LayerId, &Adjustment)> {
    shown_adjustment(app).filter(|(_, adj)| matches!(adj, Adjustment::GradientMap { .. }))
}

/// Whether the Gradient Map layer has changed from its opening/reset state, so that Reset Gradient Map has something
/// to do. Follows the bottom row's change record while the panel has one; before the panel has drawn (no record yet),
/// compares against the target Reset would apply for the current swatches, mask target and mode.
fn gradient_map_changed(app: &PhotocraftApp, id: LayerId, current: &Adjustment) -> bool {
    if let Some(changed) = crate::panels::adjustment_bottom_row::changed(app, id) {
        return changed;
    }
    let Some(state) = app.session.active() else { return false };
    // The one target Reset returns to (`layer_reset`): the Foreground-to-Background gradient in RGB 8-bit with no mask
    // targeted, the mode's default elsewhere.
    let target = match crate::adjust_editors::gradient_map_swatch_reset(app) {
        Some(params) => photocraft_engine::adjust_params::from_params("gradientMap", &params, None, state.doc.mode),
        None => photocraft_engine::adjust_params::default_for("gradientMap", state.doc.mode),
    };
    !target.is_ok_and(|target| target == *current)
}

/// The dock adds Close and Close Tab Group after these rows.
pub(crate) fn flyout_rows(app: &PhotocraftApp) -> Vec<PanelRow> {
    let reset = if vibrance_layer(app).is_some() {
        CommandRef::new(RESET)
    } else if color_balance_layer(app).is_some() {
        CommandRef::from(PropertiesCommand::ResetColorBalance)
    } else if photo_filter_layer(app).is_some() {
        CommandRef::from(PropertiesCommand::ResetPhotoFilters)
    } else if posterize_layer(app).is_some() {
        CommandRef::from(PropertiesCommand::ResetPosterize)
    } else if threshold_layer(app).is_some() {
        CommandRef::from(PropertiesCommand::ResetThreshold)
    } else if gradient_map_layer(app).is_some() {
        CommandRef::from(PropertiesCommand::ResetGradientMap)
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
        (CommandRef::from(PropertiesCommand::ResetColorBalance), tl!("Reset Color Balance").to_string()),
        (CommandRef::from(PropertiesCommand::ResetPhotoFilters), tl!("Reset Photo Filters").to_string()),
        (CommandRef::from(PropertiesCommand::ResetPosterize), tl!("Reset Posterize").to_string()),
        (CommandRef::from(PropertiesCommand::ResetThreshold), tl!("Reset Threshold").to_string()),
        (CommandRef::from(PropertiesCommand::ResetGradientMap), tl!("Reset Gradient Map").to_string()),
    ]
    .into_iter()
    .map(|(command, label)| PanelRow::Labelled(craft::ui::runtime::env::Label::from(label), command))
    .collect()
}

/// The Properties menu's command states, derived together so the key includes the current mask and adjustment facts.
pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> Arc<SourceStates> {
    let mask = super::masks_flyout::mask_layer(app).is_some();
    let vector = super::masks_flyout::vector_mask_layer(app).is_some();
    let levels = super::masks_flyout::levels_layer(app);
    let vibrance = vibrance_layer(app).map(|(id, adj)| (id.0, adj.label().to_string()));
    let vibrance_resettable = vibrance.is_some() && app.session.is_enabled(RESET);
    let color_balance = color_balance_layer(app).map(|(_, _, changed)| changed);
    let photo_filter = photo_filter_layer(app).is_some();
    let posterize = posterize_layer(app).map(|(_, current)| differs_from_default(app, current));
    let threshold = threshold_layer(app).map(|(_, current)| differs_from_default(app, current));
    let gradient_map = gradient_map_layer(app).map(|(id, current)| gradient_map_changed(app, id, current));
    let auto = auto_select(app.ctx());
    let mask_and_levels = (mask, vector, levels.map(|facts| (facts.at_defaults, facts.auto)));
    // `MemoProps` covers tuples of up to 8 elements, so the last facts are nested.
    let facts = (
        mask_and_levels,
        vibrance.clone(),
        vibrance_resettable,
        color_balance,
        photo_filter,
        (posterize, threshold, gradient_map),
        auto,
        crate::i18n::current().code(),
    );
    derived_states(app, name, &facts, || {
        let mut states = super::masks_flyout::command_states(mask, vector, levels);
        if vibrance.is_some() || color_balance.is_some() || photo_filter || posterize.is_some() || threshold.is_some() {
            states.push((CommandRef::from(PropertiesCommand::AutoSelectParameter), CommandState::new().checked(auto).title(tl!("Auto-Select Parameter"))));
        } else if gradient_map.is_some() {
            states.push((
                CommandRef::from(PropertiesCommand::AutoSelectParameter),
                CommandState::new()
                    .enabled(false)
                    .checked(false)
                    .title(tl!("Auto-Select Parameter"))
                    .hint(tl!("Auto-Select Parameter is not yet available for Gradient Map layers.")),
            ));
        }
        if let Some((_, kind)) = &vibrance {
            states.push((CommandRef::new(RESET), CommandState::new().enabled(vibrance_resettable).title(reset_title(kind))));
        }
        if let Some(changed) = color_balance {
            states.push((CommandRef::from(PropertiesCommand::ResetColorBalance), CommandState::new().enabled(changed).title(tl!("Reset Color Balance"))));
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
        if let Some(changed) = gradient_map {
            states.push((CommandRef::from(PropertiesCommand::ResetGradientMap), CommandState::new().enabled(changed).title(tl!("Reset Gradient Map"))));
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

/// Why the menu's `command` cannot run now, for a caller that has no disabled row to show (automation): Auto-Select
/// Parameter while the panel shows a Gradient Map layer, whose behaviour is not yet available, and Reset Gradient Map
/// while the comparison with the original holds back the `layer.setAdjustment` it runs.
pub(crate) fn refusal(app: &PhotocraftApp, command: &CommandRef) -> Option<String> {
    match PropertiesCommand::from_ref(command)? {
        PropertiesCommand::AutoSelectParameter if gradient_map_layer(app).is_some() => {
            Some(tl!("Auto-Select Parameter is not yet available for Gradient Map layers.").to_string())
        }
        PropertiesCommand::ResetGradientMap
            if gradient_map_layer(app).is_some_and(|(id, current)| gradient_map_changed(app, id, current))
                && crate::canvas::compare_split::blocks(app, SET_ADJUSTMENT) =>
        {
            Some(crate::canvas::compare_split::refusal())
        }
        _ => None,
    }
}

/// Runs a fired entry of the menu; `false` for another command. Reset runs the engine command when there is a value
/// to restore (Reset Vibrance: the layer's kind defaults) and drops a running preview of the layer, as the panel's Reset
/// button does.
pub(crate) fn run_fired(app: &mut PhotocraftApp, ctx: &egui::Context, command: &CommandRef) -> bool {
    match PropertiesCommand::from_ref(command) {
        Some(PropertiesCommand::AutoSelectParameter) => {
            if gradient_map_layer(app).is_some() {
                app.ui.status = tl!("Auto-Select Parameter is not yet available for Gradient Map layers.").into();
                app.ui.status_error = true;
                return true;
            }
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
        Some(reset @ (PropertiesCommand::ResetColorBalance | PropertiesCommand::ResetPosterize | PropertiesCommand::ResetThreshold)) => {
            let target = if reset == PropertiesCommand::ResetColorBalance {
                color_balance_layer(app).filter(|(_, _, changed)| *changed).map(|(id, current, _)| (id, current.clone()))
            } else {
                let layer = if reset == PropertiesCommand::ResetPosterize { posterize_layer(app) } else { threshold_layer(app) };
                layer.filter(|(_, current)| differs_from_default(app, current)).map(|(id, current)| (id, current.clone()))
            };
            if let Some((id, current)) = target {
                // Keep the bottom row's values and tone change, but make this a separate Modify step.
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
        Some(PropertiesCommand::ResetGradientMap) => {
            let target = gradient_map_layer(app).filter(|(id, current)| gradient_map_changed(app, *id, current)).map(|(id, current)| (id, current.clone()));
            if let Some((id, current)) = target
                && let Err(err) = crate::panels::adjustment_bottom_row::reset_gradient_map(app, id, &current)
            {
                app.ui.status = err;
                app.ui.status_error = true;
            }
            true
        }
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
