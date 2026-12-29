//! The Solid Color Fill thumbnail opens the shared Color Picker. Preview a shallow document
//! snapshot; Cancel changes nothing and OK records exactly one history state.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use craft::color_ui::ui::{ColorPickerDialog, PickedColor};
use craft::theme::Srgba;
use craft::ui::dialog::DialogId;
use photocraft_color::Color;
use photocraft_doc::{DocId, Document, Fill, LayerContent, LayerId};
use photocraft_engine::solid_fill_cmds as cmds;
use serde_json::{Value, json};

use crate::color_picker_ui::{PickTarget, PickerDomain, inks_model, inks_of, same_inks};
use crate::{PhotocraftApp, color_picker_ui};

pub(crate) struct Preview {
    document: DocId,
    revision: u64,
    dialog: DialogId,
    /// Which open of the picker the preview belongs to (`DialogHost::open_serial`).
    open: u64,
    layer: LayerId,
    color: Color,
    shown: Arc<Document>,
    key: u64,
}

pub(crate) fn open(app: &mut PhotocraftApp) -> Option<DialogId> {
    let st = app.session.active()?;
    let layer = st.active_layer?;
    let LayerContent::Fill(Fill::Solid(color)) = st.doc.layer(layer)?.content else { return None };
    // Refused before a colour is picked (#18346), by the rule of `cmds::SET`: Lock Image Pixels alone lets it through
    // (#27159).
    if let Err(why) = photocraft_engine::commands::check_all_unlocked(&st.doc, layer) {
        return Some(crate::dialogs::alerts::alert(app, why.to_string()));
    }
    let document = st.doc.id;
    // A CMYK fill reopens showing its own inks, not ones recomputed from its sRGB stand-in (#8568).
    let kept = (color.mode == photocraft_color::ColorMode::Cmyk).then(|| inks_model(color.c));
    let start = Srgba::from_rgb_array(color.to_rgb());
    let domain = PickerDomain::for_document(&st.doc);
    Some(color_picker_ui::open_for(app, "Color Picker (Solid Color)", start, kept, PickTarget::SolidFill { document, layer, domain }))
}

/// A Pattern Fill `layer` whose pixels are locked (Lock Image Pixels or Lock All, its own or a group's)
/// can't take a new pattern: the alert the engine would give at OK, shown before the Pattern Fill
/// dialog opens, so no pick is wasted (#18346). `None` when it is unlocked.
pub(crate) fn refuse_locked(app: &mut PhotocraftApp, layer: LayerId) -> Option<DialogId> {
    let st = app.session.active()?;
    let why = photocraft_engine::commands::check_pixels_unlocked(&st.doc, layer).err()?;
    Some(crate::dialogs::alerts::alert(app, why.to_string()))
}

/// The one parameter of an interactive `layer.newFillLayer.solidColor` that skips the New Layer step: `false` opens
/// the Color Picker at once, as the Layers panel's fill button does (#26628).
pub(crate) const NEW_LAYER_STEP: &str = "newLayerStep";

/// Whether `params` ask for the Color Picker without the New Layer step: `{"newLayerStep": false}` and nothing else.
fn skips_new_layer_step(params: &Value) -> bool {
    params.as_object().is_some_and(|fields| fields.len() == 1 && fields.get(NEW_LAYER_STEP).and_then(Value::as_bool) == Some(false))
}

/// Where the values of the New Layer step wait for the picker's OK: the app's per-open store, under the document the
/// picker opened on. One picker for a new fill is open per document, and every opening writes or clears the entry.
fn step_values_key(document: DocId) -> String {
    format!("newSolidFillLayer:{}", document.0)
}

/// Creating a Solid Color fill is transactional: the document is unchanged until OK.
/// The picker is seeded with the foreground colour, matching the engine's default.
pub(crate) fn open_new(app: &mut PhotocraftApp) -> Option<DialogId> {
    open_new_with(app, Value::Null)
}

/// [`open_new`] after the New Layer step (#26628): OK makes the fill with `layer`, the step's `name`, `labelColor`,
/// `mode`, `opacity` and `clipped`, in the same history state. `Value::Null` for a fill with the defaults.
pub(crate) fn open_new_with(app: &mut PhotocraftApp, layer: Value) -> Option<DialogId> {
    let document = app.session.active()?.doc.id;
    if layer.is_object() {
        app.framework.captured.insert(step_values_key(document), layer);
    } else {
        app.framework.captured.remove(&step_values_key(document));
    }
    let st = app.session.active()?;
    let domain = PickerDomain::for_document(&st.doc);
    let foreground = app.session.tools.foreground;
    let rgb = [foreground[0], foreground[1], foreground[2]];
    // A foreground picked as CMYK opens showing those inks, as its own picker does, so OK keeps
    // them even when the foreground is finer than the picker's hex (#8568).
    let kept = app.session.tools.picked_role_cmyk(0).map(inks_model);
    Some(color_picker_ui::open_for(app, "Color Picker (Solid Color)", Srgba::from_rgb_array(rgb), kept, PickTarget::NewSolidFill { document, domain }))
}

/// Whether `layer.newFillLayer.solidColor` or `layer.fillBehind` (`id`) is run interactively: with no parameters, or
/// for a new fill with only the one that skips the New Layer step.
pub(crate) fn is_interactive(id: &str, params: &Value) -> bool {
    params.as_object().is_none_or(|fields| fields.is_empty()) || (id != cmds::FILL_BEHIND && skips_new_layer_step(params))
}

/// The first dialog of an interactive `layer.newFillLayer.solidColor` or `layer.fillBehind` (`id`): the Color Picker,
/// or for a new fill that does not skip it the New Layer step, whose OK opens the picker (#26628).
pub(crate) fn open_interactive(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<DialogId> {
    if id == cmds::FILL_BEHIND {
        open_fill_behind(app)
    } else if skips_new_layer_step(params) {
        open_new(app)
    } else {
        crate::new_layer_ui::open_solid_color_fill(app).ok()
    }
}

/// Fill behind the active layer (the cut-out bar's bucket, #19674): the picker opens with the foreground as for a new
/// Solid Color fill, and OK adds the fill layer below that layer in one step. Cancel adds nothing.
pub(crate) fn open_fill_behind(app: &mut PhotocraftApp) -> Option<DialogId> {
    let st = app.session.active()?;
    let (document, layer) = (st.doc.id, st.active_layer?);
    let domain = PickerDomain::for_document(&st.doc);
    let foreground = app.session.tools.foreground;
    let rgb = [foreground[0], foreground[1], foreground[2]];
    let kept = app.session.tools.picked_role_cmyk(0).map(inks_model);
    Some(color_picker_ui::open_for(app, "Color Picker (Solid Color)", Srgba::from_rgb_array(rgb), kept, PickTarget::FillBehind { document, layer, domain }))
}

pub(crate) fn confirm_fill_behind(
    app: &mut PhotocraftApp,
    document: DocId,
    layer: LayerId,
    domain: PickerDomain,
    picked: &PickedColor,
) -> Result<Value, String> {
    let st = app.session.active().ok_or("no document open")?;
    if st.doc.id != document {
        return Err("the target document is no longer active".into());
    }
    let mut params = json!({"layer": layer.0, "color": domain.color_value(picked.color)});
    if let Some(inks) = inks_of(picked) {
        params["cmyk"] = json!(inks);
    }
    app.run(cmds::FILL_BEHIND, params)
}

pub(crate) fn confirm_new(app: &mut PhotocraftApp, document: DocId, domain: PickerDomain, picked: &PickedColor) -> Result<Value, String> {
    let st = app.session.active().ok_or("no document open")?;
    if st.doc.id != document {
        return Err("the target document is no longer active".into());
    }
    // CMYK typed into the picker stays those inks in a CMYK document (#8568).
    let mut params = json!({"color": domain.color_value(picked.color), "cmyk": inks_of(picked)});
    // The values of the New Layer step, when the picker came after one (#26628). They stay until the next picker
    // opens, so an OK the engine refused can be tried again with them.
    if let (Some(params), Some(Value::Object(layer))) = (params.as_object_mut(), app.framework.captured.get(&step_values_key(document))) {
        params.extend(layer.clone());
    }
    app.run("layer.newFillLayer.solidColor", params)
}

/// The colour the fill `layer` shows: the open picker's pick while one edits it.
pub(crate) fn thumbnail_color(app: &PhotocraftApp, document: DocId, layer: LayerId, original: Color) -> Color {
    let found = color_picker_ui::find(app, |t| matches!(t, PickTarget::SolidFill { document: d, layer: l, .. } if *d == document && *l == layer));
    let Some((id, PickTarget::SolidFill { domain, .. })) = found else { return original };
    let Some(st) = app.session.documents().iter().find(|st| st.doc.id == document) else { return original };
    let Some(current) = app.framework.dialogs.get_by_id::<ColorPickerDialog>(id).and_then(|d| d.current()) else { return original };
    picked_color(&current, original, &st.doc, domain).unwrap_or(original)
}

/// The colour the picker would commit to a fill of `original` in a `mode` document, built as the
/// engine builds it, including the original alpha and the picked inks in CMYK documents (#8568).
/// `None` while the picker still shows the fill as it is ([`is_edit`]).
fn picked_color(picked: &PickedColor, original: Color, doc: &Document, domain: PickerDomain) -> Option<Color> {
    if !is_edit(picked, original, doc.mode, domain) {
        return None;
    }
    let color = cmds::color_param(&domain.color_value(picked.color), original, doc.mode, doc.depth).ok()?;
    Some(inks_of(picked).filter(|_| doc.mode == photocraft_color::ColorMode::Cmyk).map_or(color, |c| Color {
        mode: photocraft_color::ColorMode::Cmyk,
        c,
        alpha: color.alpha,
    }))
}

/// Whether the picker differs from the fill it edits, inks included: different inks can share a
/// display colour (CMYK 0/0/0/100 and 50/50/50/100 both read black), so the hex alone doesn't
/// tell, and an RGB or Lab fill given inks in a CMYK document is an edit too.
fn is_edit(picked: &PickedColor, original: Color, mode: photocraft_color::ColorMode, domain: PickerDomain) -> bool {
    let cmyk = photocraft_color::ColorMode::Cmyk;
    let inks_differ = mode == cmyk && inks_of(picked).is_some_and(|k| original.mode != cmyk || !same_inks(original.c, k));
    !domain.same_rgb(picked.color, Srgba::from_rgb_array(original.to_rgb())) || inks_differ
}

/// An unchanged OK records the confirmation without quantising the fill to the picker's display hex.
pub(crate) fn confirm(app: &mut PhotocraftApp, document: DocId, layer: LayerId, domain: PickerDomain, picked: &PickedColor) -> Result<Value, String> {
    let st = app.session.active().ok_or("no document open")?;
    if st.doc.id != document {
        return Err("the target document is no longer active".into());
    }
    let Some(LayerContent::Fill(Fill::Solid(original))) = st.doc.layer(layer).map(|l| &l.content) else {
        return Err("the target Solid Color Fill layer no longer exists".into());
    };
    if !is_edit(picked, *original, st.doc.mode, domain) {
        photocraft_engine::commands::check_pixels_unlocked(&st.doc, layer).map_err(|e| e.to_string())?;
        let params = json!({"layer": layer.0, "document": document.0, "color": original});
        if app.automation_input
            && let Some(authorize) = app.services.automation_command.as_ref()
        {
            authorize(cmds::SET, &params).map_err(|e| e.to_string())?;
        }
        app.session.precheck(cmds::SET, &params).map_err(|e| e.to_string())?;
        // The picker confirms a step even though SET alone would do nothing. Record it on
        // the same document, without dispatching an edit that could drop a floating selection.
        photocraft_engine::analysis_cmds::compound(&mut app.session, "Modify Color Fill Layer", |_| Ok(())).map_err(|e| e.to_string())?;
        // Refresh the History panel even when neither the document revision nor Recent Colors changes.
        app.commands_run += 1;
        return Ok(json!({"layer": layer.0, "unchanged": true}));
    }
    let mut params = json!({"layer": layer.0, "document": document.0, "color": domain.color_value(picked.color)});
    if let Some(inks) = inks_of(picked) {
        params["cmyk"] = json!(inks);
    }
    app.run(cmds::SET, params)
}

/// What the canvas shows of the preview, for its version (`region_versions::canvas`): the open picker's colour.
pub(crate) fn canvas_key(app: &PhotocraftApp) -> Option<color_picker_ui::ShownKey> {
    let (dialog, _) = color_picker_ui::find(app, |t| matches!(t, PickTarget::SolidFill { .. }))?;
    color_picker_ui::shown_key(app, dialog)
}

pub(crate) fn display_doc(app: &mut PhotocraftApp, idx: usize) -> Option<(Arc<Document>, u64)> {
    let Some((dialog, PickTarget::SolidFill { document, layer, domain })) = color_picker_ui::find(app, |t| matches!(t, PickTarget::SolidFill { .. })) else {
        app.solid_fill_preview = None;
        return None;
    };
    let st = app.session.documents().get(idx)?;
    if document != st.doc.id {
        return None;
    }
    let LayerContent::Fill(Fill::Solid(original)) = st.doc.layer(layer)?.content else { return None };
    let current = app.framework.dialogs.get_by_id::<ColorPickerDialog>(dialog)?.current()?;
    let open = app.framework.dialogs.open_serial(dialog)?;
    let color = picked_color(&current, original, &st.doc, domain)?;
    if let Some(p) = &app.solid_fill_preview
        && p.document == st.doc.id
        && p.revision == st.revision
        && p.dialog == dialog
        && p.open == open
        && p.layer == layer
        && p.color == color
    {
        return Some((p.shown.clone(), p.key));
    }
    let mut doc = (*st.doc).clone();
    doc.layer_mut(layer)?.content = LayerContent::Fill(Fill::Solid(color));
    // Include the dialog identity and the open it belongs to: cancelling and reopening at the same document revision
    // must not reuse an old preview's pixels in the canvas caches.
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (st.doc.id.0, st.revision, dialog, open, layer.0).hash(&mut hash);
    color.mode.hash(&mut hash);
    for component in color.c.into_iter().chain([color.alpha]) {
        component.to_bits().hash(&mut hash);
    }
    let key = (1 << 36) | (hash.finish() & ((1 << 36) - 1));
    let shown = Arc::new(photocraft_engine::mode_cmds::display_document(&doc).unwrap_or(doc));
    app.solid_fill_preview = Some(Preview { document: st.doc.id, revision: st.revision, dialog, open, layer, color, shown: shown.clone(), key });
    Some((shown, key))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod locked_tests;

#[cfg(test)]
#[path = "solid_fill_unchanged_ok_tests.rs"]
mod solid_fill_unchanged_ok_tests;
