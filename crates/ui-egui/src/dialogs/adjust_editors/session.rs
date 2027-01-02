//! The Properties panel's editor of an adjustment layer: the layer's value over the kind's editor
//! closure, its live preview, its history steps and Reset.

use craft::behavior::EditEvent;
use craft::color_ui::ui::ColorPickerDialog;
use craft::imaging::ui::adjust::{AdjustContext, AdjustDialogCx, ColorBalanceTone, LevelsClip, TonePicker};
use craft::theme::Srgba;
use craft::ui::dialog::DialogId;
use photocraft_doc::{Adjustment, ColorMode, LayerId};
use photocraft_engine::adjust_params;
use serde_json::{Value, json};

use super::values::{self, ValueCx};
use super::{
    AdjustAsk, AdjustValue, EditorSetup, answer_color, black_white_auto, black_white_presets, curve_field_levels, editor, gradient_presets, is_gray,
    preset_pick_label, swatches,
};
use crate::PhotocraftApp;
use crate::color_picker_ui::PickWindow;
use crate::theme::Tokens;
use crate::tone;

/// What the Properties editor keeps for the layer it shows; built anew when another layer shows.
pub(crate) struct PropertiesAdjust {
    /// The layer the record belongs to.
    pub layer: LayerId,
    /// The shown entry of the Channel select (an index into `values::tone_channels`).
    pub channel: usize,
    /// The Levels and Curves clipping display.
    pub clipping: Option<LevelsClip>,
    /// The pass the panel last drew the editor in: the clipping display shows only while it does.
    /// Counted in the panel's own window (`shown_in`): egui counts passes per viewport, and a
    /// floating Properties panel is a window of its own whose count is far behind the main one's.
    pub shown: u64,
    /// The viewport (OS window) the panel last drew the editor in.
    pub shown_in: egui::ViewportId,
    /// The tone Color Balance shows, as the editor last reported it; the Reset to defaults sets Midtones.
    pub tone: Option<ColorBalanceTone>,
    /// The Color Picker a colour well opened, while it is open.
    pub pick: Option<ColorPick>,
    /// The editor's last proposed value and the preview params it was sent as. While the preview is still those
    /// params, the editor is given back its own value: read back from the params, a value finer than the layer stores
    /// (a Levels gamma of 0.89 comes back as 0.8899999856948853) differs from what the editor set, and the editor
    /// takes that for a change from elsewhere and ends the drag (#21931).
    proposed: Option<(Value, AdjustValue)>,
}

/// A colour well's open Color Picker.
pub(crate) struct ColorPick {
    dialog: DialogId,
    /// The key the editor asked with (`answer_color` finds the field by it).
    key: String,
    /// The colour the picker opened with: an OK that answers it is no edit (a colour the value holds in
    /// finer steps than the picker's would otherwise be rewritten).
    opened: Option<Srgba>,
    /// The value the colour is written into.
    before: AdjustValue,
}

impl PropertiesAdjust {
    pub(crate) fn new(layer: LayerId) -> Self {
        Self { layer, channel: 0, clipping: None, shown: 0, shown_in: egui::ViewportId::ROOT, tone: None, pick: None, proposed: None }
    }

    /// Whether the panel drew the editor in its window's current pass or the one before. A window
    /// that has closed counts no passes, which reads as not drawn.
    pub(crate) fn drawn_recently(&self, ctx: &egui::Context) -> bool {
        let now = ctx.cumulative_pass_nr_for(self.shown_in);
        now >= self.shown && now - self.shown <= 1
    }
}

/// Kinds whose Properties Reset is a history step of its own, "Reset <kind>", apart from the
/// layer's edit step (#19660, measured for Vibrance).
fn reset_is_own_step(kind: &str) -> bool {
    kind == "vibrance"
}

/// Where the Properties panel keeps the height of its controls under an adjustment's editor, measured in the pass
/// before (`EditorSetup::fill_reserve`).
pub(crate) fn controls_below_id() -> egui::Id {
    egui::Id::unique("photocraft.properties.adjustment-controls-below")
}

/// Kinds that draw a histogram behind their controls.
fn has_histogram(kind: &str) -> bool {
    matches!(kind, "levels" | "curves" | "threshold")
}

/// Consecutive field edits and Reset share one step. Color Balance keeps its existing per-layer
/// history; for other adjustments, showing a different target or leaving Properties ends the group.
pub(crate) fn layer_key(app: &PhotocraftApp, id: LayerId, kind: &str) -> String {
    let key = format!("properties-adjustment:layer-{}", id.0);
    if kind == "colorBalance" { key } else { format!("{key}:{}:{}", app.session.active_layer_changes(), app.properties_hidden) }
}

fn value_cx(mode: ColorMode, committed: &Value) -> ValueCx {
    ValueCx::new(mode, committed.clone())
}

/// The Properties panel's Reset for an adjustment layer: the `layer.setAdjustment` params.
/// Color Balance resets all three tones and selects Midtones, keeping Preserve Luminosity.
/// Vibrance first returns to the settings the panel found, within the edit's history step (#28971).
/// Other kinds go to the defaults for the document's mode.
pub fn layer_reset(app: &mut PhotocraftApp, id: LayerId, adj: &Adjustment) -> Value {
    let kind = photocraft_engine::commands::adjustment_kind(adj);
    if let Some(found) = crate::adjustment_bottom_row::vibrance_found(app, id, adj) {
        let mut params = adjust_params::to_params(found);
        params["layer"] = json!(id.0);
        params["coalesce"] = json!(layer_key(app, id, kind));
        return params;
    }
    let mode = app.session.active().map_or(ColorMode::Rgb, |s| s.doc.mode);
    let mut params = if kind == "gradientMap"
        && mode == ColorMode::Rgb
        && app.session.active().is_some_and(|s| s.doc.depth == photocraft_doc::SampleType::U8)
        && !app.session.tools.mask_targeted
    {
        json!({"source": adjust_params::gradient_map_default_source(adjust_params::gradient_map_swatches(&app.session.tools)),
            "reverse": false, "dither": false})
    } else if matches!(adj, Adjustment::ColorLookup { .. }) {
        // A new layer's state, as the reference application's reset: no LUT, Dither on, tetrahedral (#18364). The
        // kind's params hold no LUT, so its defaults alone would keep the one loaded.
        json!({"lut": "none", "interpolation": "tetrahedral", "dither": true})
    } else if matches!(adj, Adjustment::Grain { .. }) {
        // Let the command reset only the editable settings, keeping the stored seed.
        json!({})
    } else {
        adjust_params::default_for(kind, mode).map_or_else(|_| json!({}), |defaults| adjust_params::to_params(&defaults))
    };
    if let Adjustment::ColorBalance { preserve_luminosity, .. } = adj {
        params["preserveLuminosity"] = json!(preserve_luminosity);
        if let Some(record) = app.adjust_session.as_mut().filter(|r| r.layer == id) {
            record.tone = Some(ColorBalanceTone::Midtones);
        }
    }
    // Hue/Saturation's defaults name only the master set, and the command keeps a hidden Colorize set it isn't given
    // (#14747): Reset forgets that one too (`null`), so Colorize afterwards starts as on a new layer.
    if matches!(adj, Adjustment::HueSaturation { .. }) {
        params["colorizeValues"] = Value::Null;
    }
    // Photo Filter's Reset leaves Preserve Luminosity as the layer has it, as the reference application does (#25850).
    if let Adjustment::PhotoFilter { preserve_luminosity, .. } = adj {
        params["preserveLuminosity"] = json!(*preserve_luminosity);
    }
    // The default point curve leaves `pencil` out, and the engine then keeps the layer's own mode: a pencil-drawn
    // layer has to go back to point curves too, as in `commit`.
    if matches!(adj, Adjustment::Curves { .. }) && params.get("pencil").is_none() {
        params["pencil"] = json!(false);
    }
    params["layer"] = json!(id.0);
    if reset_is_own_step(kind) {
        params["historyName"] = json!("Reset");
    } else if !matches!(adj, Adjustment::Invert | Adjustment::Unsupported { .. }) {
        params["coalesce"] = json!(layer_key(app, id, kind));
    }
    params
}

/// The keys of `values` that differ from the layer's `committed` settings. A Properties commit sends only
/// these: the engine merges them over the layer's current adjustment, so a curve the user did not touch (a
/// file's 17 to 19 points, or fractional coordinates) is never sent back through the command's own limits
/// and rounding, which would refuse or truncate it.
fn changed_keys(committed: &Value, values: &Value) -> Value {
    match (committed.as_object(), values.as_object()) {
        (Some(old), Some(new)) => {
            Value::Object(new.iter().filter(|(key, value)| old.get(key.as_str()) != Some(*value)).map(|(key, value)| (key.clone(), value.clone())).collect())
        }
        _ => values.clone(),
    }
}

/// The `layer.setAdjustment` settings of a Properties commit: only the keys `value` changed against the
/// layer's `committed` value (see [`changed_keys`]), or None when the change leaves no key to send.
pub(super) fn commit_params(committed: &AdjustValue, value: &AdjustValue, vcx: &ValueCx) -> Option<Value> {
    let curves = matches!(value, AdjustValue::Curves { .. });
    let whole = values::to_params(value, vcx, true);
    let mut params = changed_keys(&values::to_params(committed, vcx, true), &whole);
    // A point curve's params leave `pencil` out, and the engine then keeps the layer's own mode: say it, so Edit
    // points from the pencil turns the layer back to point curves. Asked of the whole value: the changed keys
    // leave out an unchanged pencil map too.
    if curves && whole.get("pencil").is_none() {
        params["pencil"] = json!(false);
    }
    // A change below what the params write leaves no key, and a `layer.setAdjustment` without keys resets the layer.
    if adjust_params::user_keys(&params).is_empty() {
        return None;
    }
    // The edited curve is the layer's own (a file's 17 to 19 points, an eyedropper's anchor at hundredths of a
    // level) with the points this editor adds held to 16: the command keeps it rather than refusing it.
    if curves {
        params[adjust_params::SERIALIZED_CURVES] = json!(true);
    }
    Some(params)
}

/// The Properties-panel editor of an adjustment layer: previews live (`app.live_adjust`) while a
/// control moves and commits one `layer.setAdjustment` per gesture.
///
/// Each pass applies only the edit events its own editor run reports, so a second pass in the same
/// frame repeats nothing.
pub fn layer_editor(app: &mut PhotocraftApp, ui: &mut egui::Ui, id: LayerId, adj: &Adjustment) {
    let t = Tokens::get(ui.ctx());
    match adj {
        Adjustment::ColorLookup { .. } => return crate::adjust_ui::color_lookup_editor(app, ui, id, adj),
        // Invert has no controls. Keep one centered note in its Properties body while the panel
        // retains its adjustment header and shared bottom action row.
        Adjustment::Invert => {
            ui.with_layout(egui::Layout::top_down(egui::Align::Center), |ui| {
                ui.label(egui::RichText::new(tl!("No options for Invert")).italics().color(t.text_faint));
            });
            return;
        }
        Adjustment::RawDevelop { .. } => {
            ui.label(
                egui::RichText::new(tl!(
                    "This RAW Develop layer can't be edited in the RAW Develop window yet. Its settings can be changed through automation (layer.setAdjustment)."
                ))
                .color(t.text_dim),
            );
            return;
        }
        Adjustment::Unsupported { psd_key, .. } => {
            let template = "This adjustment ({key}) is kept as imported and can't be edited yet.";
            ui.label(egui::RichText::new(crate::i18n::fmt(tl!(template), &[("key", psd_key)])).color(t.text_faint));
            return;
        }
        _ => {}
    }
    let kind = photocraft_engine::commands::adjustment_kind(adj);
    let Some((mode, depth)) = app.session.active().map(|s| (s.doc.mode, s.doc.depth)) else { return };
    let committed_params = adjust_params::to_params(adj);
    let vcx = value_cx(mode, &committed_params);
    let committed = match values::from_params(kind, &committed_params, &vcx) {
        Ok(value) => value,
        // A CMYK Channel Mixer has no framework editor yet (#8047): say so in the panel, like an unsupported adjustment
        // above, rather than in the status bar on every frame the layer is shown. The layer is kept as it is.
        Err(err) if err == values::CMYK_MIXER_UNAVAILABLE => {
            ui.label(egui::RichText::new(tl!(values::CMYK_MIXER_UNAVAILABLE)).color(t.text_faint));
            return;
        }
        Err(err) => {
            app.ui.status = err;
            return;
        }
    };

    let mut record = match app.adjust_session.take() {
        Some(record) if record.layer == id => record,
        other => {
            // A colour well's picker of the layer shown before has nothing to answer to.
            if let Some(ColorPick { dialog, .. }) = other.and_then(|r| r.pick) {
                app.framework.dialogs.cancel_by_id(ui.ctx(), dialog);
                app.live_adjust = None;
            }
            PropertiesAdjust::new(id)
        }
    };
    follow_color_pick(app, ui, id, kind, &mut record, &committed, &vcx);
    let mut value = match &app.live_adjust {
        Some((layer, params)) if *layer == id => match &record.proposed {
            // Only the kind it was proposed for: a layer whose adjustment is replaced during the drag (an automation
            // `layer.replaceAdjustment`) keeps its id and the preview, and the new kind's editor can't show the old value.
            Some((sent, proposed)) if sent == params && values::kind_name(proposed) == kind => proposed.clone(),
            _ => values::from_params(kind, params, &vcx).unwrap_or_else(|_| committed.clone()),
        },
        _ => committed.clone(),
    };

    let gray = is_gray(mode);
    let space = adjust_params::default_space(mode);
    let dynamic = app.session.prefs().interface.dynamic_color_sliders;
    let setup = EditorSetup {
        channels: values::tone_channels(space, gray, None),
        histograms: if has_histogram(kind) {
            match tone::input_histograms(app, ui.ctx(), id, space) {
                // Levels' Auto measures the histogram: it has none, and is off, until the count lands.
                (_, false) if kind == "levels" => Vec::new(),
                (counted, _) => values::panel_histograms(&counted, space, gray, None),
            }
        } else {
            Vec::new()
        },
        gradients: if kind == "gradientMap" { gradient_presets(app) } else { Vec::new() },
        swatches: swatches(app),
        tone: record.tone,
        white_balance: (kind == "vibrance" && app.session.active().is_some_and(|st| adjust_params::white_balance_applies(&st.doc)))
            .then(|| crate::layer_picker::white_balance_armed(app) == Some(id)),
        curve_field_levels: curve_field_levels(depth),
        depth,
        // The setup is built every pass: the display the editor reported last is the record's.
        reported_clipping: std::sync::Arc::new(std::sync::Mutex::new(record.clipping)),
        fill_reserve: Some(ui.ctx().data(|d| d.get_temp::<f32>(controls_below_id())).unwrap_or(0.0)),
        ..Default::default()
    };
    record.shown = ui.ctx().cumulative_pass_nr();
    record.shown_in = ui.ctx().viewport_id();
    let armed = crate::layer_picker::armed(app).filter(|(layer, _)| *layer == id).map(|(_, picker)| picker);
    let mut picker: Option<TonePicker> = armed;
    let clipping_before = record.clipping;
    let out = {
        let run = editor(kind, setup);
        let mut cx = AdjustDialogCx::new(AdjustContext::properties(dynamic).gray(gray), &mut picker, &mut record.channel, &mut record.clipping);
        run(ui, &mut value, &mut cx)
    };
    // The display is painted on the main window's canvas: a floating panel's report repaints it.
    if record.clipping != clipping_before {
        ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
    }
    if picker != armed {
        crate::layer_picker::arm(app, id, picker);
    }
    if out.tone.is_some() {
        record.tone = out.tone;
    }

    for event in out.edit {
        match &event {
            EditEvent::Update { value: proposed, .. } => {
                let params = values::to_params(proposed, &vcx, true);
                record.proposed = Some((params.clone(), proposed.clone()));
                show_live(app, id, params);
            }
            EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => {
                // A named preset or Auto can start a separate History action. Black & White and
                // Photo Filter preset picks join the layer's edits, as does Auto for Levels and
                // Black & White.
                let preset = matches!(&event, EditEvent::Set { label, .. } if label.as_ref() == preset_pick_label());
                let auto = matches!(&event, EditEvent::Set { label, .. } if label.as_ref() == "Auto");
                let separate = (preset && !matches!(kind, "photoFilter" | "blackWhite")) || (auto && !matches!(kind, "levels" | "blackWhite"));
                let key = (!separate).then(|| layer_key(app, id, kind));
                commit(app, id, &committed, after, &vcx, key);
            }
            EditEvent::Cancel { .. } => app.live_adjust = None,
            _ => {}
        }
    }
    match out.ask {
        Some(AdjustAsk::Auto) => match black_white_auto(app, Some(id), None) {
            Ok(Value::Object(weights)) => {
                let mut params = values::to_params(&value, &vcx, true);
                if let Some(target) = params.as_object_mut() {
                    target.extend(weights);
                }
                match values::from_params(kind, &params, &vcx) {
                    Ok(auto) => {
                        if auto != committed {
                            black_white_presets::mark_custom(ui, &auto);
                        }
                        let coalesce = (kind == "blackWhite").then(|| layer_key(app, id, kind));
                        commit(app, id, &committed, &auto, &vcx, coalesce);
                    }
                    Err(err) => app.ui.status = err,
                }
            }
            Ok(_) => {}
            Err(err) => app.ui.status = err,
        },
        Some(AdjustAsk::ImportGradients) => crate::preset_files_ui::import_gradients_dialog(app),
        Some(AdjustAsk::WhiteBalance(on)) => crate::layer_picker::arm_white_balance(app, id, on),
        Some(AdjustAsk::PickColor(request)) if record.pick.is_none() => {
            let (key, opened) = (request.key.clone(), request.color);
            // Properties has no parent dialog for `open_for_request`: the panel holds its picker itself.
            let dialog = crate::color_picker_ui::open_for_window(app, PickWindow::Properties, request);
            record.pick = Some(ColorPick { dialog, key, opened, before: value });
        }
        _ => {}
    }
    app.adjust_session = Some(record);
}

/// Shows `params` on the layer while they are chosen. The comparison with the original holds the edit back, so it shows
/// none either.
pub(crate) fn show_live(app: &mut PhotocraftApp, id: LayerId, params: Value) {
    app.live_adjust = (!crate::canvas::compare_split::blocks(app, "layer.setAdjustment")).then_some((id, params));
}

/// Runs one `layer.setAdjustment` for `value` unless it is the layer's committed value, and ends
/// the preview. `coalesce` joins the edit to the step before it.
fn commit(app: &mut PhotocraftApp, id: LayerId, committed: &AdjustValue, value: &AdjustValue, vcx: &ValueCx, coalesce: Option<String>) {
    if value != committed
        && let Some(mut params) = commit_params(committed, value, vcx)
    {
        let rev = app.session.active().map(|s| s.revision);
        params["layer"] = json!(id.0);
        if let Some(key) = coalesce {
            params["coalesce"] = json!(key);
        }
        if let Err(err) = app.run("layer.setAdjustment", params) {
            app.ui.status = err;
        }
        tone::keep_after_commit(app, id, rev);
    }
    app.live_adjust = None;
}

/// A colour well's Color Picker while it is open: its colour previews on the layer. Once it
/// closed, OK's colour is one edit and Cancel (or OK without a colour) leaves the layer as it was.
fn follow_color_pick(app: &mut PhotocraftApp, ui: &egui::Ui, id: LayerId, kind: &str, record: &mut PropertiesAdjust, committed: &AdjustValue, vcx: &ValueCx) {
    let Some(pick) = record.pick.take() else { return };
    match app.framework.dialogs.get_by_id::<ColorPickerDialog>(pick.dialog).map(ColorPickerDialog::current) {
        Some(current) => {
            if let Some(picked) = current {
                let mut preview = pick.before.clone();
                if answer_color(&mut preview, &pick.key, picked.color) {
                    show_live(app, id, values::to_params(&preview, vcx, true));
                }
            }
            record.pick = Some(pick);
        }
        None => match crate::color_picker_ui::answer_for_window(app, PickWindow::Properties) {
            Some((key, color)) if key == pick.key && Some(color) != pick.opened => {
                let mut answered = pick.before;
                if answer_color(&mut answered, &key, color) {
                    if answered != *committed {
                        black_white_presets::mark_custom(ui, &answered);
                    }
                    // Photo Filter colours and Black & White tints join the layer's other edits.
                    let coalesce = matches!(kind, "photoFilter" | "blackWhite").then(|| layer_key(app, id, kind));
                    commit(app, id, committed, &answered, vcx, coalesce);
                } else {
                    app.live_adjust = None;
                }
            }
            _ => app.live_adjust = None,
        },
    }
}

#[cfg(test)]
#[path = "photo_filter_layer_reset_tests.rs"]
mod photo_filter_layer_reset_tests;
