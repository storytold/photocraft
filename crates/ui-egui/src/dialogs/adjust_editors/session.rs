//! The Properties panel's editor of an adjustment layer: the layer's value over the kind's editor
//! closure, its live preview, its history steps and Reset.

use std::hash::{Hash as _, Hasher as _};

use craft::behavior::EditEvent;
use craft::color_ui::ui::ColorPickerDialog;
use craft::imaging::ui::adjust::{AdjustContext, AdjustDialogCx, AdjustSession, ColorBalanceTone, LevelsClip, TonePicker};
use craft::theme::Srgba;
use craft::ui::dialog::DialogId;
use photocraft_doc::{Adjustment, ColorMode, LayerId};
use photocraft_engine::adjust_params;
use serde_json::{Value, json};

use super::values::{self, ValueCx};
use super::{
    AdjustAsk, AdjustValue, EditorSetup, answer_color, black_white_auto, black_white_presets, editor, gradient_presets, is_gray, preset_pick_label, swatches,
};
use crate::PhotocraftApp;
use crate::color_picker_ui::PickWindow;
use crate::theme::Tokens;
use crate::tone::{self, HistSource};

/// What the Properties editor keeps for the layer it shows; built anew when another layer shows.
pub(crate) struct PropertiesAdjust {
    /// The layer the record belongs to.
    pub layer: LayerId,
    /// The settings the panel found, for Color Balance's Photoshop-style Reset.
    pub session: AdjustSession<AdjustValue>,
    /// The shown entry of the Channel select (an index into `values::tone_channels`).
    pub channel: usize,
    /// The Levels clipping display.
    pub clipping: Option<LevelsClip>,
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
    fn new(layer: LayerId) -> Self {
        Self { layer, session: AdjustSession::new(), channel: 0, clipping: None, tone: None, pick: None, proposed: None }
    }
}

/// Color Balance's first Reset returns to the settings the panel found, before resetting to defaults.
fn uses_session_reset(kind: &str) -> bool {
    kind == "colorBalance"
}

/// Kinds whose Properties Reset is a history step of its own, "Reset <kind>", apart from the
/// layer's edit step (#19660, measured for Vibrance).
fn reset_is_own_step(kind: &str) -> bool {
    kind == "vibrance"
}

/// Kinds that draw a histogram behind their controls.
fn has_histogram(kind: &str) -> bool {
    matches!(kind, "levels" | "curves" | "threshold")
}

/// Consecutive field edits and Reset share one step. Color Balance keeps its existing per-layer
/// history; for other adjustments, showing a different target or leaving Properties ends the group.
fn layer_key(app: &PhotocraftApp, id: LayerId, kind: &str) -> String {
    let key = format!("properties-adjustment:layer-{}", id.0);
    if kind == "colorBalance" { key } else { format!("{key}:{}:{}", app.session.active_layer_changes(), app.properties_hidden) }
}

fn value_cx(mode: ColorMode, committed: &Value) -> ValueCx {
    ValueCx::new(mode, committed.clone())
}

/// The identity a session tracks: the document and the layer.
fn session_target(doc: u64, id: LayerId) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (doc, id.0).hash(&mut hasher);
    hasher.finish()
}

/// The Color Balance value with every tone back to 0 (Preserve Luminosity kept).
fn zeroed(mut value: AdjustValue) -> AdjustValue {
    if let AdjustValue::ColorBalance { value, .. } = &mut value {
        value.reset();
    }
    value
}

/// The Properties panel's Reset for an adjustment layer: the `layer.setAdjustment` params. A kind
/// with a session Reset ([`uses_session_reset`]) goes back to the settings the panel
/// found if it edited them since (or since the last Reset), else to the defaults (Tone choice kept
/// in the first case, Midtones shown in the second); either way it is part of the layer's edit
/// step. Other kinds go to the defaults for the document's mode.
pub fn layer_reset(app: &mut PhotocraftApp, id: LayerId, adj: &Adjustment) -> Value {
    let kind = photocraft_engine::commands::adjustment_kind(adj);
    let mode = app.session.active().map_or(ColorMode::Rgb, |s| s.doc.mode);
    let committed = adjust_params::to_params(adj);
    let mut params = if uses_session_reset(kind) {
        let vcx = value_cx(mode, &committed);
        match values::from_params(kind, &committed, &vcx) {
            Ok(found) => {
                let record = app.adjust_session.as_mut().filter(|r| r.layer == id);
                let value = match record {
                    Some(record) => {
                        let was_edited = record.session.is_edited();
                        let value = record.session.reset(|| zeroed(found));
                        if !was_edited {
                            record.tone = Some(ColorBalanceTone::Midtones);
                        }
                        value
                    }
                    None => zeroed(found),
                };
                values::to_params(&value, &vcx, true)
            }
            Err(_) => committed,
        }
    } else if matches!(adj, Adjustment::ColorLookup { .. }) {
        // A new layer's state, as the reference application's reset: no LUT, Dither on, tetrahedral (#18364). The
        // kind's params hold no LUT, so its defaults alone would keep the one loaded.
        json!({"lut": "none", "interpolation": "tetrahedral", "dither": true})
    } else {
        adjust_params::default_for(kind, mode).map_or_else(|_| json!({}), |defaults| adjust_params::to_params(&defaults))
    };
    // Hue/Saturation's defaults name only the master set, and the command keeps a hidden Colorize set it isn't given
    // (#14747): Reset forgets that one too (`null`), so Colorize afterwards starts as on a new layer.
    if matches!(adj, Adjustment::HueSaturation { .. }) {
        params["colorizeValues"] = Value::Null;
    }
    // The default point curve leaves `pencil` out, and the engine then keeps the layer's own mode: a pencil-drawn
    // layer has to go back to point curves too, as in `commit`.
    if matches!(adj, Adjustment::Curves { .. }) && params.get("pencil").is_none() {
        params["pencil"] = json!(false);
    }
    params["layer"] = json!(id.0);
    if reset_is_own_step(kind) {
        params["historyName"] = json!("Reset");
    // Exposure Reset, like choosing a preset, stays separate from previous edits.
    } else if kind != "exposure" && !matches!(adj, Adjustment::ColorLookup { .. } | Adjustment::Invert | Adjustment::Unsupported { .. }) {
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
    // A label-only edit still needs its own row. Supplying no keys would reset the layer.
    if let (AdjustValue::Exposure { manual: old, values: a }, AdjustValue::Exposure { manual, values: b }) = (committed, value)
        && old != manual
        && a == b
    {
        return Some(whole);
    }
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
        Adjustment::Invert => {
            ui.label(egui::RichText::new(tl!("Invert has no settings.")).color(t.text_faint));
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
    let Some((doc, mode)) = app.session.active().map(|s| (s.doc.id.0, s.doc.mode)) else { return };
    let committed_params = adjust_params::to_params(adj);
    let vcx = value_cx(mode, &committed_params);
    let mut committed = match values::from_params(kind, &committed_params, &vcx) {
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

    if let AdjustValue::Exposure { manual, .. } = &mut committed {
        *manual = super::exposure_presets::is_manual(app, id);
    }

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
    if uses_session_reset(kind) {
        // The panel's body is a memoized view, so a frame that replays it runs no pass of it: the session follows the
        // count of passes the panel showed something else or nothing (`PhotocraftApp::properties_hidden`), which stays
        // put while it shows this layer, replays included.
        record.session.track(session_target(doc, id), app.properties_hidden, &committed);
    }
    follow_color_pick(app, ui, id, &mut record, &committed, &vcx);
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
            values::panel_histograms(&tone::histograms(app, HistSource::BelowLayer(id), space), space, gray, None)
        } else {
            Vec::new()
        },
        gradients: if kind == "gradientMap" { gradient_presets(app) } else { Vec::new() },
        swatches: swatches(app),
        tone: record.tone,
        white_balance: (kind == "vibrance" && app.session.active().is_some_and(|st| adjust_params::white_balance_applies(&st.doc)))
            .then(|| crate::layer_picker::white_balance_armed(app) == Some(id)),
        ..Default::default()
    };
    let armed = crate::layer_picker::armed(app).filter(|(layer, _)| *layer == id).map(|(_, picker)| picker);
    let mut picker: Option<TonePicker> = armed;
    let out = {
        let run = editor(kind, setup);
        let mut cx = AdjustDialogCx::new(AdjustContext::properties(dynamic).gray(gray), &mut picker, &mut record.channel, &mut record.clipping);
        run(ui, &mut value, &mut cx)
    };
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
                app.live_adjust = Some((id, params));
            }
            EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => {
                // Choosing a named preset (any kind's, labelled by `preset_pick_label`), or an editor's
                // Auto button (the Levels panel sends it as a `Set` labelled "Auto"), is a separate
                // History action, just like accepting a colour picker.
                let preset = matches!(&event, EditEvent::Set { label, .. } if label.as_ref() == preset_pick_label());
                let auto = matches!(&event, EditEvent::Set { label, .. } if label.as_ref() == "Auto");
                // Exposure keeps each named preset and each manual gesture independently undoable.
                let key = if kind == "exposure" {
                    crate::history_keys::coalesce("properties-adjustment", &event)
                } else {
                    (!(preset || auto)).then(|| layer_key(app, id, kind))
                };
                if commit(app, id, &mut record, &committed, after, &vcx, key)
                    && let AdjustValue::Exposure { manual, .. } = after
                {
                    super::exposure_presets::remember(app, id, *manual);
                }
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
                        commit(app, id, &mut record, &committed, &auto, &vcx, None);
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

/// Runs one `layer.setAdjustment` for `value` unless it is the layer's committed value, and ends
/// the preview. `coalesce` joins the edit to the step before it.
fn commit(
    app: &mut PhotocraftApp,
    id: LayerId,
    record: &mut PropertiesAdjust,
    committed: &AdjustValue,
    value: &AdjustValue,
    vcx: &ValueCx,
    coalesce: Option<String>,
) -> bool {
    let mut accepted = true;
    if value != committed
        && let Some(mut params) = commit_params(committed, value, vcx)
    {
        let rev = app.session.active().map(|s| s.revision);
        params["layer"] = json!(id.0);
        if let Some(key) = coalesce {
            params["coalesce"] = json!(key);
        }
        record.session.edited();
        if let Err(err) = app.run("layer.setAdjustment", params) {
            app.ui.status = err;
            accepted = false;
        }
        tone::keep_after_commit(app, id, rev);
    }
    app.live_adjust = None;
    accepted
}

/// A colour well's Color Picker while it is open: its colour previews on the layer. Once it
/// closed, OK's colour is one edit and Cancel (or OK without a colour) leaves the layer as it was.
fn follow_color_pick(app: &mut PhotocraftApp, ui: &egui::Ui, id: LayerId, record: &mut PropertiesAdjust, committed: &AdjustValue, vcx: &ValueCx) {
    let Some(pick) = record.pick.take() else { return };
    match app.framework.dialogs.get_by_id::<ColorPickerDialog>(pick.dialog).map(ColorPickerDialog::current) {
        Some(current) => {
            if let Some(picked) = current {
                let mut preview = pick.before.clone();
                if answer_color(&mut preview, &pick.key, picked.color) {
                    app.live_adjust = Some((id, values::to_params(&preview, vcx, true)));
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
                    commit(app, id, record, committed, &answered, vcx, None);
                } else {
                    app.live_adjust = None;
                }
            }
            _ => app.live_adjust = None,
        },
    }
}
