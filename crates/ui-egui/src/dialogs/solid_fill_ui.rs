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
use photocraft_engine::DocState;
use photocraft_engine::solid_fill_cmds as cmds;
use serde_json::{Value, json};

use crate::color_picker_ui::{PickTarget, PickerDomain, inks_model, inks_of, same_inks};
use crate::{PhotocraftApp, color_picker_ui};

pub(crate) struct Preview {
    /// The colour the canvas shows, while the picker shows one to preview.
    shown: Option<Shown>,
    /// The new layer of a creation picker, while one is open (#26629).
    creation: Option<Creation>,
    /// The creation picker's copy the command refused, by [`CreationKey`]: not built again until the document, its
    /// revision or the picker's open changes.
    failed: Option<CreationKey>,
}

/// Which copy a creation picker needs: its document, the document's revision, the picker and its open.
type CreationKey = (DocId, u64, DialogId, u64);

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

/// Creating a Solid Color fill is transactional: the document is unchanged until OK. While the picker is open, the
/// canvas and the Layers panel show the new layer in a copy of it ([`display_doc`], [`listed`]).
/// The picker is seeded with the foreground colour, matching the engine's default.
pub(crate) fn open_new(app: &mut PhotocraftApp) -> Option<DialogId> {
    let st = app.session.active()?;
    let document = st.doc.id;
    let domain = PickerDomain::for_document(&st.doc);
    let foreground = app.session.tools.foreground;
    let rgb = [foreground[0], foreground[1], foreground[2]];
    // A foreground picked as CMYK opens showing those inks, as its own picker does, so OK keeps
    // them even when the foreground is finer than the picker's hex (#8568).
    let kept = app.session.tools.picked_role_cmyk(0).map(inks_model);
    Some(color_picker_ui::open_for(app, "Color Picker (Solid Color)", Srgba::from_rgb_array(rgb), kept, PickTarget::NewSolidFill { document, domain }))
}

/// The Color Picker of an interactive `layer.newFillLayer.solidColor` or `layer.fillBehind` (`id`).
pub(crate) fn open_interactive(app: &mut PhotocraftApp, id: &str) -> Option<DialogId> {
    if id == cmds::FILL_BEHIND { open_fill_behind(app) } else { open_new(app) }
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
    app.run("layer.newFillLayer.solidColor", json!({"color": domain.color_value(picked.color), "cmyk": inks_of(picked)}))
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
    picked_color_with(picked, inks_of(picked), original, doc, domain)
}

/// [`picked_color`] with the inks the colour is stored as given.
fn picked_color_with(picked: &PickedColor, inks: Option<[f32; 4]>, original: Color, doc: &Document, domain: PickerDomain) -> Option<Color> {
    if !is_edit(picked, original, doc.mode, domain) {
        return None;
    }
    let color = cmds::color_param(&domain.color_value(picked.color), original, doc.mode, doc.depth).ok()?;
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

/// What the canvas shows of the preview, for its version (`region_versions::canvas`): the open picker's colour.
pub(crate) fn canvas_key(app: &PhotocraftApp) -> Option<color_picker_ui::ShownKey> {
    let (dialog, _) = color_picker_ui::find(app, |t| matches!(t, PickTarget::SolidFill { .. }))
        .or_else(|| color_picker_ui::find(app, |t| matches!(t, PickTarget::NewSolidFill { .. })))?;
    color_picker_ui::shown_key(app, dialog)
}

/// The open creation picker, its document and its domain.
fn creation_picker(app: &PhotocraftApp) -> Option<(DialogId, DocId, PickerDomain)> {
    match color_picker_ui::find(app, |t| matches!(t, PickTarget::NewSolidFill { .. }))? {
        (dialog, PickTarget::NewSolidFill { document, domain }) => Some((dialog, document, domain)),
        _ => None,
    }
}

/// What the Layers panel lists of a creation picker, for its version (`region_versions::panel`): the picker and its
/// open, while the picker is open on the active document.
pub(crate) fn listed_key(app: &PhotocraftApp) -> Option<(DialogId, u64)> {
    let (dialog, document, _) = creation_picker(app)?;
    (app.session.active()?.doc.id == document).then_some(())?;
    Some((dialog, app.framework.dialogs.open_serial(dialog)?))
}

/// Build the copy with the new layer for the open creation picker, or drop it once the picker is gone. The Layers panel
/// and the canvas call this before they read it.
pub(crate) fn prepare_creation(app: &mut PhotocraftApp) {
    let Some((dialog, document, domain)) = creation_picker(app) else {
        if let Some(p) = app.solid_fill_preview.as_mut() {
            p.creation = None;
            p.failed = None;
        }
        return;
    };
    if creation(app).is_some() {
        return;
    }
    let key = app
        .session
        .active()
        .filter(|st| st.doc.id == document)
        .and_then(|st| Some((document, st.revision, dialog, app.framework.dialogs.open_serial(dialog)?)));
    if key.is_some() && app.solid_fill_preview.as_ref().and_then(|p| p.failed) == key {
        return;
    }
    let made = build_creation(app, dialog, document, domain);
    let failed = if made.is_none() { key } else { None };
    match app.solid_fill_preview.as_mut() {
        Some(p) => {
            p.creation = made;
            p.failed = failed;
        }
        None if made.is_some() || failed.is_some() => app.solid_fill_preview = Some(Preview { shown: None, creation: made, failed }),
        None => {}
    }
}

#[cfg(test)]
thread_local! {
    /// How often this thread built a creation copy.
    pub(crate) static BUILDS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// The copy with the new layer, when it belongs to the open creation picker and the active document as it is now.
fn creation(app: &PhotocraftApp) -> Option<&Creation> {
    let (dialog, document, _) = creation_picker(app)?;
    let st = app.session.active()?;
    let open = app.framework.dialogs.open_serial(dialog)?;
    let c = app.solid_fill_preview.as_ref()?.creation.as_ref()?;
    (c.document == document && st.doc.id == document && c.revision == st.revision && c.dialog == dialog && c.open == open).then_some(c)
}

/// The document state the Layers panel lists: with a creation picker open, the copy with the new layer
/// ([`prepare_creation`] builds it); else the active document's.
pub(crate) fn listed(app: &PhotocraftApp) -> Option<&Tracked<DocState>> {
    creation(app).map(|c| &c.listed).or_else(|| app.session.active_tracked())
}

/// The new layer as OK would add it with the picker's opening colour: the real command, run on a copy of the active
/// document in a throwaway session, with the panel options it reads (the default mask on fill layers).
fn build_creation(app: &PhotocraftApp, dialog: DialogId, document: DocId, domain: PickerDomain) -> Option<Creation> {
    #[cfg(test)]
    BUILDS.with(|b| b.set(b.get() + 1));
    let st = app.session.active_tracked()?;
    if st.doc.id != document {
        return None;
    }
    let open = app.framework.dialogs.open_serial(dialog)?;
    let picker = app.framework.dialogs.get_by_id::<ColorPickerDialog>(dialog)?;
    let opening = picker.opening().or_else(|| picker.current())?;
    let mut s = photocraft_engine::Session::new();
    if let Some(options) = app.session.prefs().dialogs.get(LAYERS_PANEL_OPTIONS).cloned() {
        // Stored without `edit_prefs`, which would apply this session's default preferences to the whole process
        // (scratch disk, effect cache, multithreading, missing glyphs) over the user's.
        s.prefs.edit(|p| p.dialogs.insert(LAYERS_PANEL_OPTIONS.into(), options));
    }
    // OK drops a floating piece before the command runs: the copy starts from the document with the piece placed and
    // the selection moved with it, as `float_cmds::drop_floating` leaves them. The session keeps the piece for Cancel.
    let mut doc = photocraft_engine::float_cmds::displayed(st, (0, 0)).unwrap_or_else(|| (*st.doc).clone());
    if photocraft_engine::float_cmds::floating(st).is_some() {
        doc.selection = photocraft_engine::float_cmds::selection_after_drop(st).map(std::borrow::Cow::into_owned);
    }
    // Added without the linked-file stamps: a document that has them gets its linked files stat'ed when it is added,
    // which the picker must not wait for. The Layers panel's copy gets them back below.
    let stamps = std::mem::take(&mut doc.metadata.linked_stamps);
    s.add_document(doc, None);
    s.set_active_layer(st.active_layer);
    // The params `confirm_new` runs with the picker unchanged, with the path selected in the Paths panel as `app.run`
    // adds it.
    let params = json!({"color": domain.color_value(opening.color), "cmyk": inks_of(&opening)});
    let params = crate::vector_ui::with_active_path(app, "layer.newFillLayer.solidColor", params);
    let layer = LayerId(s.execute("layer.newFillLayer.solidColor", params).ok()?.get("layer")?.as_u64()?);
    let made = s.active()?;
    let LayerContent::Fill(Fill::Solid(start)) = made.doc.layer(layer)?.content else { return None };
    let mut listed = DocState::clone(&**st);
    *listed.doc_mut() = made.doc.clone();
    Arc::make_mut(listed.doc_mut()).metadata.linked_stamps = stamps;
    listed.set_active_layer(made.active_layer);
    *listed.selection_mut() = made.selection().to_vec();
    // A real creation adds the new layer to the isolated set while Isolate Layers is on (`isolate_new_layers`).
    if !listed.isolated_layers.is_empty() {
        listed.isolated_layers.push(layer);
    }
    Some(Creation { document, revision: st.revision, dialog, open, layer, start, listed: Tracked::new(listed) })
}

/// The inks `layer.newFillLayer.solidColor` gives a colour picked without them (`ToolState::matching_cmyk`).
fn remembered_inks(app: &PhotocraftApp, picked: &PickedColor, domain: PickerDomain) -> Option<[f32; 4]> {
    let params = json!({"color": domain.color_value(picked.color)});
    let c = photocraft_engine::commands::color_param("layer.newFillLayer.solidColor", &params, "color", app.session.tools.foreground).ok()?;
    app.session.tools.matching_cmyk([c[0], c[1], c[2]])
}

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
    // A new fill picked without inks takes the ones OK stores: a remembered CMYK pick of that colour, as
    // `layer.newFillLayer.solidColor` resolves it. An edited fill keeps its picker's inks.
    let inks = match inks_of(&current) {
        None if creating => remembered_inks(app, &current, domain),
        inks => inks,
    };
    // A new fill shows its layer in the opening colour too; an edited one shows the document itself until the colour
    // changes.
    let color = match picked_color_with(&current, inks, original, &base, domain) {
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
mod tests;

#[cfg(test)]
mod locked_tests;

#[cfg(test)]
#[path = "solid_fill_create_preview_tests.rs"]
mod create_preview_tests;

#[cfg(test)]
#[path = "solid_fill_unchanged_ok_tests.rs"]
mod solid_fill_unchanged_ok_tests;
