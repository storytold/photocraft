//! The Solid Color Fill thumbnail opens the shared Color Picker. Preview a shallow document
//! snapshot; Cancel changes nothing and OK records exactly one history state.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use craft::color_ui::ui::{ColorPickerDialog, PickedColor};
use craft::theme::Srgba;
use craft::ui::contract::Tracked;
use craft::ui::dialog::DialogId;
use photocraft_color::Color;
use photocraft_doc::{DocId, Document, Fill, LayerContent, LayerId};
use photocraft_engine::solid_fill_cmds as cmds;
use photocraft_engine::{DocState, ToolState, float_cmds};
use serde_json::{Value, json};

use crate::color_picker_ui::{PickTarget, PickerDomain, inks_model, inks_of, same_inks};
use crate::{PhotocraftApp, color_picker_ui};

pub(crate) struct Preview {
    /// The colour the canvas shows, while the picker shows one to preview.
    shown: Option<Shown>,
    /// The new layer of a creation picker, while one is open (#26629).
    creation: Option<Creation>,
    /// The picker open and document state whose copy could not be built: not tried again until one of them changes.
    failed: Option<CreationKey>,
}

/// What a creation copy is built from: the active document and its revision, the picker's open, the scratch
/// read-error generation (`crate::scratch_reads`) and the [`Placement`].
type CreationKey = (DocId, u64, DialogId, u64, u64, Placement);

/// The active layer, which the new one goes above, and a floating piece's offset and whether it has moved, which the
/// copy drops it with. Either can change without moving the document's revision.
type Placement = (Option<LayerId>, Option<((i32, i32), bool)>);

fn placement(st: &DocState) -> Placement {
    (st.active_layer, float_cmds::floating(st).map(|f| (f.offset, f.moved)))
}

/// The canvas copy of one picked colour.
struct Shown {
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

/// A new Solid Color fill's picker adds its layer at once (#26629): a copy of the document holds the layer OK adds,
/// in the picker's opening colour. The canvas shows the copy in the picked colour and the Layers panel lists it; the
/// session's document and history stay as they are, so Cancel just drops the copy and OK still adds the layer in one
/// step.
struct Creation {
    document: DocId,
    revision: u64,
    dialog: DialogId,
    open: u64,
    /// The picker's opening colour the copy is built with: with Only Web Colors on, the picker snaps it on its first
    /// pass, and the copy is built again.
    opening: PickedColor,
    /// The path selected in the Paths panel, which the new layer takes as its vector mask.
    path: Option<String>,
    placement: Placement,
    /// The new layer, in the copy.
    layer: LayerId,
    /// Its fill in the picker's opening colour: the thumbnail keeps it until OK.
    start: Color,
    /// The document state the Layers panel lists: the copy, with the new layer active and selected.
    listed: Tracked<DocState>,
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

/// Creating a Solid Color fill is transactional: the document is unchanged until OK. While the picker is open, the
/// canvas and the Layers panel show the new layer in a copy of it ([`display_doc`], [`listed`]).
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

/// Builds the same layer parameters for the preview and for OK.
fn new_fill_params(app: &PhotocraftApp, document: DocId, domain: PickerDomain, picked: &PickedColor) -> Value {
    let mut params = json!({"color": domain.color_value(picked.color), "cmyk": inks_of(picked)});
    if let (Some(params), Some(Value::Object(layer))) = (params.as_object_mut(), app.framework.captured.get(&step_values_key(document))) {
        params.extend(layer.clone());
    }
    params
}

pub(crate) fn confirm_new(app: &mut PhotocraftApp, document: DocId, domain: PickerDomain, picked: &PickedColor) -> Result<Value, String> {
    let st = app.session.active().ok_or("no document open")?;
    if st.doc.id != document {
        return Err("the target document is no longer active".into());
    }
    // CMYK typed into the picker stays those inks in a CMYK document (#8568).
    let params = new_fill_params(app, document, domain, picked);
    app.run(NEW, params)
}

/// The colour the fill `layer` shows: the open picker's pick while one edits it.
pub(crate) fn thumbnail_color(app: &PhotocraftApp, document: DocId, layer: LayerId, original: Color) -> Color {
    let found = color_picker_ui::find(app, |t| matches!(t, PickTarget::SolidFill { document: d, layer: l, .. } if *d == document && *l == layer));
    let Some((id, PickTarget::SolidFill { domain, .. })) = found else { return original };
    let Some(st) = app.session.documents().iter().find(|st| st.doc.id == document) else { return original };
    let Some(current) = app.framework.dialogs.get_by_id::<ColorPickerDialog>(id).and_then(|d| d.current()) else { return original };
    picked_color(&current, original, &st.doc, domain, None).unwrap_or(original)
}

/// The colour the picker would commit to a fill of `original` in a `mode` document, built as the
/// engine builds it, including the original alpha and the picked inks in CMYK documents (#8568).
/// `None` while the picker still shows an existing fill as it is ([`is_edit`]): its unchanged OK keeps the fill. A new
/// fill, for which `remembered` is given, has no such case: its OK converts whatever is picked, and gives a colour
/// picked without inks the ones it was picked as before (`ToolState::matching_cmyk`), so its preview does too.
fn picked_color(picked: &PickedColor, original: Color, doc: &Document, domain: PickerDomain, remembered: Option<&ToolState>) -> Option<Color> {
    if remembered.is_none() && !is_edit(picked, original, doc.mode, domain) {
        return None;
    }
    let value = domain.color_value(picked.color);
    let color = cmds::color_param(&value, original, doc.mode, doc.depth).ok()?;
    let inks = inks_of(picked).or_else(|| {
        let rgb = cmds::color_param(&value, original, photocraft_color::ColorMode::Rgb, doc.depth).ok()?;
        remembered?.matching_cmyk([rgb.c[0], rgb.c[1], rgb.c[2]])
    });
    Some(inks.filter(|_| doc.mode == photocraft_color::ColorMode::Cmyk).map_or(color, |c| Color {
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

/// What the canvas shows of the preview, for its version (`region_versions::canvas`): the open picker's colour, and
/// for a new fill the scratch health its copy is built at ([`CreationKey`]).
pub(crate) fn canvas_key(app: &PhotocraftApp) -> Option<(color_picker_ui::ShownKey, Option<u64>)> {
    let creating = creation_picker(app).map(|(dialog, ..)| dialog);
    let dialog = color_picker_ui::find(app, |t| matches!(t, PickTarget::SolidFill { .. })).map(|(dialog, _)| dialog).or(creating)?;
    Some((color_picker_ui::shown_key(app, dialog)?, creating.map(|_| crate::scratch_reads::generation())))
}

/// The open creation picker, its document and its domain.
fn creation_picker(app: &PhotocraftApp) -> Option<(DialogId, DocId, PickerDomain)> {
    match color_picker_ui::find(app, |t| matches!(t, PickTarget::NewSolidFill { .. }))? {
        (dialog, PickTarget::NewSolidFill { document, domain }) => Some((dialog, document, domain)),
        _ => None,
    }
}

/// What the Layers panel lists of a creation picker, for its version (`region_versions::panel`): the picker, its
/// open, the scratch health its copy is built at ([`CreationKey`]) and the opening colour the new row shows, while the
/// picker is open on the active document.
pub(crate) fn listed_key(app: &PhotocraftApp) -> Option<(DialogId, u64, u64, Option<[u32; 4]>)> {
    let (dialog, document, _) = creation_picker(app)?;
    (app.session.active()?.doc.id == document).then_some(())?;
    let opening = opening_of(app, dialog).map(|opening| opening.color.to_array().map(f32::to_bits));
    Some((dialog, app.framework.dialogs.open_serial(dialog)?, crate::scratch_reads::generation(), opening))
}

/// The colour picker `dialog` opened with (its compare swatch's "current" half), which OK commits while it is unchanged.
fn opening_of(app: &PhotocraftApp, dialog: DialogId) -> Option<PickedColor> {
    let picker = app.framework.dialogs.get_by_id::<ColorPickerDialog>(dialog)?;
    picker.opening().or_else(|| picker.current())
}

/// Build the copy with the new layer for the open creation picker, or drop it once the picker is gone. The Layers panel
/// and the canvas call this before they read it.
pub(crate) fn prepare_creation(app: &mut PhotocraftApp) {
    let Some((dialog, document, domain)) = creation_picker(app) else {
        if let Some(p) = app.solid_fill_preview.as_mut() {
            (p.creation, p.failed) = (None, None);
        }
        return;
    };
    if creation(app).is_some() {
        return;
    }
    let key = app
        .session
        .active()
        .zip(app.framework.dialogs.open_serial(dialog))
        .map(|(st, open)| (st.doc.id, st.revision, dialog, open, crate::scratch_reads::generation(), placement(st)));
    // A copy that could not be built (the command refuses the document as it is now) is not built again on every
    // canvas and Layers pass: each try clones the document. Unreadable scratch pixels refuse it too, and reading
    // again moves no revision, so the key holds the read-error generation.
    if key.is_some() && app.solid_fill_preview.as_ref().is_some_and(|p| p.failed == key) {
        return;
    }
    let creation = build_creation(app, dialog, document, domain);
    let failed = if creation.is_none() { key } else { None };
    match app.solid_fill_preview.as_mut() {
        Some(p) => (p.creation, p.failed) = (creation, failed),
        None if creation.is_some() || failed.is_some() => app.solid_fill_preview = Some(Preview { shown: None, creation, failed }),
        None => {}
    }
}

/// The copy with the new layer, when it belongs to the open creation picker and the active document as it is now.
fn creation(app: &PhotocraftApp) -> Option<&Creation> {
    let (dialog, document, _) = creation_picker(app)?;
    let st = app.session.active()?;
    let open = app.framework.dialogs.open_serial(dialog)?;
    let c = app.solid_fill_preview.as_ref()?.creation.as_ref()?;
    let same_document = c.document == document && st.doc.id == document && c.revision == st.revision && c.placement == placement(st);
    let same_picker = c.dialog == dialog && c.open == open && Some(c.opening) == opening_of(app, dialog);
    (same_document && same_picker && c.path == crate::vector_ui::selected_document_path(app)).then_some(c)
}

/// The document state the Layers panel lists: with a creation picker open, the copy with the new layer
/// ([`prepare_creation`] builds it); else the active document's.
pub(crate) fn listed(app: &PhotocraftApp) -> Option<&Tracked<DocState>> {
    creation(app).map(|c| &c.listed).or_else(|| app.session.active_tracked())
}

/// The new layer as OK would add it with the picker's opening colour: the real command, run on a copy of the active
/// document in a throwaway session, with what it reads besides: the panel options (the default mask on fill layers),
/// the inks colours were picked as, and the path selected in the Paths panel. A floating selection drops before OK's
/// command runs, so the copy is the document with the piece dropped; `None` when it can't be placed or its pixels
/// can't be read, as when the command refuses the copy.
fn build_creation(app: &PhotocraftApp, dialog: DialogId, document: DocId, domain: PickerDomain) -> Option<Creation> {
    let st = app.session.active_tracked()?;
    if st.doc.id != document {
        return None;
    }
    let open = app.framework.dialogs.open_serial(dialog)?;
    let opening = opening_of(app, dialog)?;
    let mut s = photocraft_engine::Session::new();
    if let Some(options) = app.session.prefs().dialogs.get(LAYERS_PANEL_OPTIONS).cloned() {
        // `prefs.edit`, not `edit_prefs`: that applies the session's preferences to the whole process (scratch disk,
        // memory limit, compositing threads), and this session holds the defaults, not the user's.
        s.prefs.edit(|p| p.dialogs.insert(LAYERS_PANEL_OPTIONS.into(), options));
    }
    // The copy is admitted without its linked-file stamps: with them, admission looks each linked file up on disk
    // (`link_watch::note_opened`), and this runs in a canvas or Layers pass. The listed copy gets them back.
    let mut copy = match float_cmds::floating(st) {
        Some(piece) => {
            // Placing the piece reads pixels that the command's own checks on the copy can't see: an unreadable tile
            // reads as zeros. The generation catches one failing or reading again meanwhile, and the health of the
            // sources one that had already failed.
            let generation = photocraft_raster::spill::read_error_generation();
            let dropped = float_cmds::dropped(st, (0, 0))?;
            photocraft_raster::spill::check_since(generation).and_then(|()| st.doc.scratch_health()).and_then(|()| piece.parts.scratch_health()).ok()?;
            dropped
        }
        None => (*st.doc).clone(),
    };
    let stamps = std::mem::take(&mut copy.metadata.linked_stamps);
    s.add_document(copy, None);
    s.set_active_layer(st.active_layer);
    // Set after admission, which fits the swatch pair to the copy's default channel target: the command reads the pair
    // of the session's target (an alpha channel or a layer mask has its own), as OK's does.
    s.tools = app.session.tools.clone();
    // The params `confirm_new` runs with the picker unchanged, the selected path included (`PhotocraftApp::run`).
    let params = new_fill_params(app, document, domain, &opening);
    let params = crate::vector_ui::with_active_path(app, NEW, params);
    let path = crate::vector_ui::selected_document_path(app);
    let layer = LayerId(s.execute(NEW, params).ok()?.get("layer")?.as_u64()?);
    let made = s.active()?;
    let LayerContent::Fill(Fill::Solid(start)) = made.doc.layer(layer)?.content else { return None };
    let mut listed = DocState::clone(&**st);
    *listed.doc_mut() = made.doc.clone();
    listed.floating = None;
    if !stamps.is_empty() {
        Arc::make_mut(listed.doc_mut()).metadata.linked_stamps = stamps;
    }
    // While layers are isolated, a new layer joins them (the engine's `isolate_new_layers`), so its row is listed.
    if !listed.isolated_layers.is_empty() {
        listed.isolated_layers.push(layer);
    }
    listed.set_active_layer(made.active_layer);
    *listed.selection_mut() = made.selection().to_vec();
    Some(Creation { document, revision: st.revision, dialog, open, opening, path, placement: placement(st), layer, start, listed: Tracked::new(listed) })
}

/// The command a creation picker's OK runs.
const NEW: &str = "layer.newFillLayer.solidColor";

/// Where the Layers panel's options are kept in the preferences (`layer_panel_option` in the engine).
const LAYERS_PANEL_OPTIONS: &str = "ui.layersPanelOptions";

/// The document the canvas draws while a Solid Color picker is open: the edited fill in the picked colour, or for a new
/// fill the copy with the new layer in the picked colour.
pub(crate) fn display_doc(app: &mut PhotocraftApp, idx: usize) -> Option<(Arc<Document>, u64)> {
    prepare_creation(app);
    let found = color_picker_ui::find(app, |t| matches!(t, PickTarget::SolidFill { .. }));
    let (dialog, base, layer, original, domain) = match found {
        Some((dialog, PickTarget::SolidFill { document, layer, domain })) => {
            let st = app.session.documents().get(idx)?;
            if document != st.doc.id {
                return None;
            }
            let LayerContent::Fill(Fill::Solid(original)) = st.doc.layer(layer)?.content else { return None };
            (dialog, st.doc.clone(), layer, original, domain)
        }
        _ => {
            let Some((dialog, _, domain)) = creation_picker(app) else {
                app.solid_fill_preview = None;
                return None;
            };
            if app.session.active_index() != Some(idx) {
                return None;
            }
            let c = creation(app)?;
            (dialog, c.listed.doc.clone(), c.layer, c.start, domain)
        }
    };
    let st = app.session.documents().get(idx)?;
    let (document, revision) = (st.doc.id, st.revision);
    let current = app.framework.dialogs.get_by_id::<ColorPickerDialog>(dialog)?.current()?;
    let open = app.framework.dialogs.open_serial(dialog)?;
    let creating = !Arc::ptr_eq(&base, &st.doc);
    // A new fill always shows the colour OK would give it (the opening one if that can't be converted); an edited one
    // shows the document itself until the colour changes.
    let color = match picked_color(&current, original, &base, domain, creating.then_some(&app.session.tools)) {
        Some(color) => color,
        None if creating => original,
        None => return None,
    };
    if let Some(p) = app.solid_fill_preview.as_ref().and_then(|p| p.shown.as_ref())
        && p.document == document
        && p.revision == revision
        && p.dialog == dialog
        && p.open == open
        && p.layer == layer
        && p.color == color
    {
        return Some((p.shown.clone(), p.key));
    }
    let mut doc = (*base).clone();
    doc.layer_mut(layer)?.content = LayerContent::Fill(Fill::Solid(color));
    // Include the dialog identity and the open it belongs to: cancelling and reopening at the same document revision
    // must not reuse an old preview's pixels in the canvas caches.
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (document.0, revision, dialog, open, layer.0).hash(&mut hash);
    color.mode.hash(&mut hash);
    for component in color.c.into_iter().chain([color.alpha]) {
        component.to_bits().hash(&mut hash);
    }
    let key = (1 << 36) | (hash.finish() & ((1 << 36) - 1));
    let shown = Arc::new(photocraft_engine::mode_cmds::display_document(&doc).unwrap_or(doc));
    let preview = Shown { document, revision, dialog, open, layer, color, shown: shown.clone(), key };
    match app.solid_fill_preview.as_mut() {
        Some(p) => p.shown = Some(preview),
        None => app.solid_fill_preview = Some(Preview { shown: Some(preview), creation: None, failed: None }),
    }
    Some((shown, key))
}

#[cfg(test)]
#[test]
fn the_preview_and_ok_use_the_same_new_layer_settings() {
    use photocraft_doc::{BlendMode, LabelColor};

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 4, "height": 4, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Base"})).unwrap();
    let before = app.session.active().unwrap().history.entries().len();
    let settings = json!({"name": "Preview Fill", "labelColor": "red", "mode": "multiply", "opacity": 0.5, "clipped": true});
    let picker = open_new_with(&mut app, settings).unwrap();
    let (shown, _) = display_doc(&mut app, 0).unwrap();
    let preview = shown.layers.iter().find(|layer| layer.name == "Preview Fill").unwrap();
    let properties = (preview.label, preview.blend, preview.opacity, preview.clipped);
    assert_eq!(properties, (LabelColor::Red, BlendMode::Multiply, 0.5, true));
    assert_eq!(app.session.active().unwrap().history.entries().len(), before);

    crate::dialogs::testing::confirm(&mut app, picker).unwrap();
    let state = app.session.active().unwrap();
    let made = state.doc.layer(state.active_layer.unwrap()).unwrap();
    assert_eq!(made.name, preview.name);
    assert_eq!((made.label, made.blend, made.opacity, made.clipped), properties);
    assert_eq!(state.history.entries().len(), before + 1);
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod locked_tests;

#[cfg(test)]
#[path = "solid_fill_create_preview_tests.rs"]
mod create_preview_tests;

#[cfg(test)]
#[path = "solid_fill_unchanged_ok_tests.rs"]
mod solid_fill_unchanged_ok_tests;
