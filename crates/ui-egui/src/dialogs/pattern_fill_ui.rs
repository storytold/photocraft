//! Photoshop's Pattern Fill dialog (#2908): Layer › New Fill Layer › Pattern… and double-clicking a
//! Pattern Fill layer's thumbnail open it. The dialog is a hosted [`PatternFillDialog`]; this module
//! keeps what the app adds to it: the target it edits, the values it opened with, the live canvas
//! preview, and the canvas drag that moves the pattern. OK runs one engine command
//! (`layer.newFillLayer.pattern` for a new layer, `layer.fill.pattern.set` for an existing one), so it
//! is one History step; Cancel changes nothing.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use craft::draw::ui::pattern::{PatternFillDialog, PatternFillOptions, PatternSwatch};
use craft::ui::dialog::{DialogId, DialogResult};
use craft::ui::patterns::presets::{PresetFns, PresetSource};
use craft::ui::runtime::memory::SaveKey;
use photocraft_doc::{DocId, Document, Fill, LayerContent, LayerId};
use photocraft_engine::pattern_fill_cmds as cmds;
use serde_json::{Value, json};

use super::layer_style::{self, pattern_field, pattern_field::PatternGear};
use crate::PhotocraftApp;
use crate::canvas::document_display::CanvasHost;

/// What the engine accepts for a phase coordinate (`pattern_fill_cmds`).
const MAX_PHASE: f64 = 1.0e7;

/// The app's Pattern Fill state: the open counter and the session of the open dialog.
#[derive(Default)]
pub(crate) struct State {
    opens: u64,
    pub(crate) session: Option<Session>,
}

/// What the dialog edits: an existing Pattern Fill layer, or a new fill inserted above a layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Edit(LayerId),
    /// `insert` is the active layer when the dialog opened (`None` with none, which the command allows).
    Create {
        insert: Option<LayerId>,
    },
}

/// The open dialog's context. The hosted dialog's id is fixed, so `serial` tells one opening from the next.
pub(crate) struct Session {
    serial: u64,
    document: DocId,
    target: Target,
    creation_params: Value,
    /// What the menu's properties form showed for a layer the new fill takes over, when the fill comes from that form.
    /// Properties left out of `creation_params` rely on it, so a change of it before OK refuses the creation.
    reuse_baseline: Option<Value>,
    opened: PatternFillOptions,
    /// The ids of the patterns the picker and the swatches offered when the dialog opened: the only ones the dialog
    /// accepts, so the ones it can move to when the pattern it holds is deleted.
    offered: Vec<String>,
    /// The ids of the library patterns deleted from this dialog's gear. The open picker still lists them, so one picked
    /// again moves the dialog off it ([`leave_missing`]).
    deleted: Vec<String>,
    preview: Option<Preview>,
    /// The new layer as the Layers and Properties panels list it while a creation dialog is open (#25825).
    listed: Option<Listed>,
    /// The [`listed_key`] whose preview failed and the pattern library it failed with ([`library_key`]), so the same
    /// values are not previewed again on every pass; a pattern added or replaced since is tried again.
    unlisted: Option<(ListedKey, u64)>,
    /// The swatches' textures. The picker paints them by id and doesn't ask the texture cache again, so the dialog
    /// owns them until it closes: a cached texture would be freed once the cache is full (#16252).
    _swatch_textures: Vec<egui::TextureHandle>,
}

impl Session {
    #[cfg(test)]
    /// The layer an edit changes; `None` for a new fill.
    pub(crate) fn layer(&self) -> Option<LayerId> {
        match self.target {
            Target::Edit(layer) => Some(layer),
            Target::Create { .. } => None,
        }
    }
}

/// The cached canvas preview of one set of values.
pub(crate) struct Preview {
    document: DocId,
    revision: u64,
    serial: u64,
    params: Value,
    /// The pattern library it was built with ([`library_key`]): a pattern replaced since previews again.
    library: u64,
    shown: Arc<Document>,
    key: u64,
}

/// The document as OK would leave it, kept for the panels while a creation dialog is open: the Layers panel lists the
/// new layer, selected, above the layer it is inserted over, and Properties shows it, as in the reference
/// application (#25825). Nothing reaches the session or its history before OK.
pub(crate) struct Listed {
    document: DocId,
    revision: u64,
    serial: u64,
    params: Value,
    /// The pattern library it was built with ([`library_key`]): a pattern replaced since lists the layer again.
    library: u64,
    /// The document with the new layer, not converted for display.
    pub(crate) doc: Arc<Document>,
    /// The new layer (or the empty pixel layer the fill would take over).
    pub(crate) layer: LayerId,
}

/// What a listing is built from: the document, its revision, the dialog's opening and the params OK would send.
type ListedKey = (DocId, u64, u64, Value);

/// Opens the dialog over `options` and records its session.
fn start(app: &mut PhotocraftApp, idx: usize, document: DocId, target: Target, options: PatternFillOptions) -> DialogId {
    app.pattern_fill.opens += 1;
    let serial = app.pattern_fill.opens;
    let ctx = app.ctx().clone();
    // The patterns the Layer Style dialog's Pattern field offers (the document's, then the library's), so the swatches
    // and the picker's rows list the same patterns (#25822).
    let shown = layer_style::picker_patterns(app);
    let offered: Vec<String> = shown.iter().map(|p| p.id.clone()).collect();
    let swatch_textures: Vec<egui::TextureHandle> = shown.iter().map(|p| crate::panels::preset_browser::pattern_texture_handle(&ctx, p)).collect();
    let swatches: Vec<PatternSwatch> = shown
        .iter()
        .zip(&swatch_textures)
        .map(|(p, texture)| PatternSwatch::new(p.id.clone(), crate::pattern_names::pattern_label(p)).with_picture(texture.id()))
        .collect();
    // The picker shows the library's folders, closed, then the loose patterns, with the gear menu of the Layer Style
    // dialog's Pattern field and edge grips that resize it.
    let rows = PresetSource::new(layer_style::pattern_presets(app, &ctx), PresetFns::new(layer_style::pattern_rows));
    let settings = pattern_field::settings_for(&ctx, gear_pick_id(), look_id());
    let dialog = PatternFillDialog::new(options.clone(), swatches)
        .patterns(rows)
        .pattern_picker(move |picker| settings(picker).resizable(SaveKey::new("photocraft.patternFill.pickerSize")))
        .canvas(CanvasHost::primary(app, idx).canvas_id());
    let id = app.framework.dialogs.open(dialog);
    app.pattern_fill.session = Some(Session {
        serial,
        document,
        target,
        creation_params: json!({}),
        reuse_baseline: None,
        opened: options,
        offered,
        deleted: Vec::new(),
        preview: None,
        listed: None,
        unlisted: None,
        _swatch_textures: swatch_textures,
    });
    id
}

/// Edit the active Pattern Fill layer (its thumbnail, Layer › Layer Content Options…).
pub(crate) fn open(app: &mut PhotocraftApp) -> Option<DialogId> {
    let idx = app.session.active_index()?;
    let st = app.session.active()?;
    let layer = st.active_layer?;
    let LayerContent::Fill(Fill::Pattern { .. }) = &st.doc.layer(layer)?.content else { return None };
    // A locked layer is refused before the dialog opens, not at OK (#18346).
    if let Some(alert) = crate::solid_fill_ui::refuse_locked(app, layer) {
        return Some(alert);
    }
    let st = app.session.active()?;
    let l = st.doc.layer(layer)?;
    let LayerContent::Fill(Fill::Pattern { scale, id, angle, link, phase, .. }) = &l.content else { return None };
    let mut options = PatternFillOptions::bitmap(id.clone());
    options.scale = f64::from(*scale) * 100.0;
    options.angle = f64::from(*angle);
    options.link = *link;
    // The dialog and `SET` take the phase from the document origin; the layer stores it from its anchor.
    let anchor = photocraft_engine::pattern_cmds::phase_anchor(&st.doc, l, *link);
    options.phase = [f64::from(phase.0) + f64::from(anchor.0), f64::from(phase.1) + f64::from(anchor.1)];
    let document = st.doc.id;
    Some(start(app, idx, document, Target::Edit(layer), options))
}

/// Layer › New Fill Layer › Pattern…: the dialog in front of creating the layer, starting from
/// the library's first pattern at 100 %, 0° and linked, as in Photoshop.
pub(crate) fn open_new(app: &mut PhotocraftApp) -> Result<DialogId, String> {
    if let Some(Err(why)) = photocraft_engine::commands::find(cmds::CREATE).map(|c| (c.enabled)(&app.session)) {
        return Err(why);
    }
    let idx = app.session.active_index().ok_or("no document open")?;
    let st = app.session.active().ok_or("no document open")?;
    let (document, insert) = (st.doc.id, st.active_layer);
    let pattern = photocraft_engine::pattern_cmds::default_new_fill_id(&app.session).ok_or("no patterns")?;
    // The command inserts above the active layer. It is frozen here so a later layer change cannot
    // silently move the insertion point.
    let id = start(app, idx, document, Target::Create { insert }, PatternFillOptions::bitmap(pattern));
    refresh_listed(app);
    Ok(id)
}

/// The menu's New Layer step feeds both the preview and the final creation command.
pub(crate) fn open_new_with_props(app: &mut PhotocraftApp, props: Value, reuse_baseline: Value) -> Result<DialogId, String> {
    let id = open_new(app)?;
    if let Some(session) = &mut app.pattern_fill.session {
        session.creation_params = props;
        session.reuse_baseline = Some(reuse_baseline);
    }
    // The panels' listing was built without the properties.
    refresh_listed(app);
    Ok(id)
}

/// The command and its params: the target plus the values. An edit sends only the keys that differ from
/// the opened ones, so an imported scale or angle outside the dialog's range does not make an unrelated
/// phase edit fail the strict `SET`; a new layer sends them all.
fn command(app: &PhotocraftApp, session: &Session, options: &PatternFillOptions) -> Option<(&'static str, Value)> {
    let (cmd, mut params) = match session.target {
        Target::Edit(layer) => (cmds::SET, json!({"layer": layer.0, "document": session.document.0})),
        Target::Create { .. } => (cmds::CREATE, session.creation_params.clone()),
    };
    let create = cmd == cmds::CREATE;
    let o = &session.opened;
    if create || options.pattern != o.pattern {
        params["pattern"] = json!(options.pattern);
    }
    if create || options.scale != o.scale {
        params["scale"] = json!(options.scale);
    }
    if create || options.angle != o.angle {
        params["angle"] = json!(options.angle);
    }
    if create || options.link != o.link {
        params["link"] = json!(options.link);
    }
    if create || options.phase != o.phase {
        params["phase"] = json!([options.phase[0], options.phase[1]]);
    }
    // A new fill layer is masked by the path selected in the Paths panel, as when it runs.
    let params = if create { crate::vector_ui::with_active_path(app, cmd, params) } else { params };
    Some((cmd, params))
}

/// An edit dialog whose values are still the layer's.
fn unchanged(session: &Session, options: &PatternFillOptions) -> bool {
    matches!(session.target, Target::Edit(_)) && *options == session.opened
}

/// The document the dialog targets is still the active one.
fn target_is_active(app: &PhotocraftApp, session: &Session) -> bool {
    app.session.active().is_some_and(|st| st.doc.id == session.document)
}

/// A new fill inserts above the active layer frozen when the dialog opened; an edit has no insertion. A fill that
/// came from the properties form also still has the reuse state that form showed: an empty layer edited meanwhile
/// would be left alone and the omitted properties would fall back to defaults.
fn insertion_unchanged(app: &PhotocraftApp, session: &Session) -> bool {
    match session.target {
        Target::Edit(_) => true,
        Target::Create { insert } => {
            app.session.active().is_some_and(|st| st.active_layer == insert)
                && session.reuse_baseline.as_ref().is_none_or(|baseline| *baseline == crate::new_layer_ui::reuse_baseline(app))
        }
    }
}

/// The dialog's target document and insertion layer are still the ones it opened on.
fn context_ok(app: &PhotocraftApp, session: &Session) -> bool {
    target_is_active(app, session) && insertion_unchanged(app, session)
}

/// What a linked canvas drag moves: the Pattern Fill layer being edited, or the layer a new fill
/// would be inserted above. A gesture keeps the target it started on, so a changed target (another
/// layer, another pattern, unlinking) ends it instead of moving something else.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DragTarget {
    document: DocId,
    kind: Target,
    pattern: String,
    layer: Option<LayerId>,
}

/// The target a canvas drag moves, when the open dialog is a linked Pattern Fill that can move one:
/// the document is active, the phase is within what the engine accepts, and (for an edit) the layer
/// still exists, is a linked Pattern Fill and is not pixel-locked, directly or through a group. A new
/// fill may be inserted above a locked layer, as the command allows, but its insertion layer must
/// still be the one the dialog opened on.
pub(crate) fn drag_target(app: &PhotocraftApp) -> Option<DragTarget> {
    let session = app.pattern_fill.session.as_ref()?;
    let options = app.framework.dialogs.get::<PatternFillDialog>()?.current();
    if !context_ok(app, session) || !options.phase.iter().all(|v| v.is_finite() && v.abs() <= MAX_PHASE) || !options.link {
        return None;
    }
    let st = app.session.active()?;
    let layer = match session.target {
        Target::Edit(id) => {
            let LayerContent::Fill(Fill::Pattern { .. }) = &st.doc.layer(id)?.content else { return None };
            let locks = st.doc.effective_locks(id);
            if locks.pixels || locks.all {
                return None;
            }
            Some(id)
        }
        Target::Create { .. } => st.active_layer,
    };
    Some(DragTarget { document: session.document, kind: session.target, pattern: options.pattern.clone(), layer })
}

/// A held pattern drag, kept by the canvas tool between press and release. The phase is `base` plus the
/// pointer's travel since `from`, so repeated moves neither accumulate nor drift and a drag back
/// restores the phase exactly.
pub(crate) struct PhaseDrag {
    target: DragTarget,
    base: [f64; 2],
    from: [f64; 2],
    shown: [f64; 2],
    last: [f64; 2],
}

fn dialog_phase(app: &PhotocraftApp) -> Option<[f64; 2]> {
    app.framework.dialogs.get::<PatternFillDialog>().map(|d| d.current().phase)
}

/// A press at document point `at` starts a drag from the phase the dialog shows; `None` when the dialog
/// has no draggable target.
pub(crate) fn press(app: &PhotocraftApp, at: [f64; 2]) -> Option<PhaseDrag> {
    if !at.iter().all(|v| v.is_finite()) {
        return None;
    }
    let target = drag_target(app)?;
    let shown = dialog_phase(app)?;
    Some(PhaseDrag { target, base: shown, from: at, shown, last: at })
}

/// The pointer is at document point `at`. Returns `false` when the gesture is over (the target changed;
/// nothing is written). A phase the dialog shows other than the one this drag wrote (Snap to Origin, an
/// automation edit) is kept and the drag continues from it. The phase comes from the dialog and the drag's
/// own state only, so a second pass in one frame writes the same value again.
pub(crate) fn drag(app: &mut PhotocraftApp, gesture: &mut PhaseDrag, at: [f64; 2]) -> bool {
    if !at.iter().all(|v| v.is_finite()) || drag_target(app).as_ref() != Some(&gesture.target) {
        return false;
    }
    let Some(current) = dialog_phase(app) else { return false };
    if current != gesture.shown {
        gesture.base = current;
        gesture.from = gesture.last;
    }
    let phase = [0, 1].map(|i| (gesture.base[i] + (at[i] - gesture.from[i])).clamp(-MAX_PHASE, MAX_PHASE));
    if phase != current
        && let Some(dialog) = app.framework.dialogs.get_mut::<PatternFillDialog>()
    {
        dialog.set_phase(phase);
    }
    gesture.shown = phase;
    gesture.last = at;
    true
}

/// The button came up at `at`: the motion since the last drag applies, then the gesture is over.
pub(crate) fn release(app: &mut PhotocraftApp, mut gesture: PhaseDrag, at: [f64; 2]) {
    drag(app, &mut gesture, at);
}

/// Where the picker's gear leaves its pick for [`take`].
fn gear_pick_id() -> egui::Id {
    egui::Id::unique("photocraft.patternFill.patternGear")
}

/// Where the picker's gear keeps the view it picked for the next opening: its own, apart from the Layer Style dialog's.
fn look_id() -> egui::Id {
    egui::Id::unique("photocraft.patternFill.patternLook")
}

/// The id of the open Pattern Fill dialog.
fn open_id(app: &PhotocraftApp) -> Option<DialogId> {
    app.framework.dialogs.open_dialogs().into_iter().find(|open| open.key.as_deref() == Some("patternFill")).map(|open| open.id)
}

/// The gear row picked in the picker, run with the Patterns panel's commands on the dialog's pattern. Delete asks
/// first, and [`deleted`] then moves the dialog off the pattern. A library changed here shows in the picker at the next
/// opening, as the dialog takes its patterns when it opens.
fn answer_gear(app: &mut PhotocraftApp, ctx: &egui::Context, picked: PatternGear) {
    let Some(dialog) = app.framework.dialogs.get::<PatternFillDialog>() else { return };
    let held = Some(dialog.current().pattern.clone()).filter(|pattern| !pattern.is_empty());
    let Some(id) = open_id(app) else { return };
    pattern_field::answer_field(app, ctx, picked, held, id, look_id());
}

/// The library's `pattern` was deleted on OK of the question the dialog `dialog` asked: when the dialog still holds it,
/// it moves to another pattern ([`leave_missing`]), so OK does not fail on it. One the dialog was given since, or one
/// the document still holds, stays.
pub(crate) fn deleted(app: &mut PhotocraftApp, ctx: &egui::Context, dialog: DialogId, pattern: &photocraft_doc::Pattern) {
    if open_id(app) != Some(dialog) {
        return;
    }
    if let Some(session) = app.pattern_fill.session.as_mut() {
        session.deleted.push(pattern.id.clone());
    }
    if app.framework.dialogs.get::<PatternFillDialog>().is_some_and(|open| open.current().pattern == pattern.id) {
        leave_missing(app, ctx, dialog, true);
    }
}

/// The first pattern the dialog offered when it opened that the Pattern field still lists, the document's and the
/// library's (`layer_style::picker_patterns`).
fn replacement(app: &PhotocraftApp) -> Option<String> {
    let offered = &app.pattern_fill.session.as_ref()?.offered;
    layer_style::picker_patterns(app).into_iter().find(|pattern| offered.contains(&pattern.id)).map(|pattern| pattern.id.clone())
}

/// When the pattern the open dialog `dialog` holds was deleted from its gear and is in neither the document nor the
/// library now, the dialog moves to [`replacement`]; with none left, `announce` tells so in the status bar. Any other
/// pattern is left as it is, a missing one of an edited layer too.
fn leave_missing(app: &mut PhotocraftApp, ctx: &egui::Context, dialog: DialogId, announce: bool) {
    let Some(held) = app.framework.dialogs.get::<PatternFillDialog>().map(|open| open.current().pattern.clone()) else { return };
    let gone = app.pattern_fill.session.as_ref().is_some_and(|session| session.deleted.contains(&held));
    if !gone || layer_style::picker_patterns(app).iter().any(|pattern| pattern.id == held) {
        return;
    }
    let Some(next) = replacement(app) else {
        if announce {
            app.ui.status = tl!("No pattern is left to fill with.").to_string();
            app.ui.status_error = true;
        }
        return;
    };
    if let Err(error) = app.framework.dialogs.set_json_field(ctx, dialog, "pattern", json!(next)) {
        app.ui.status = error;
        app.ui.status_error = true;
    }
}

/// The host's result of the Pattern Fill dialog: Cancel drops the session, OK commits it. While it is open, the
/// picker's gear row picked in this pass.
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if let Some(picked) = pattern_field::take_pick_from(ctx, gear_pick_id()) {
        answer_gear(app, ctx, picked);
    }
    let Some(result) = app.framework.dialogs.take::<PatternFillDialog>() else {
        // The open picker still lists a pattern deleted since it opened: picking it again moves the dialog off it.
        if let Some(dialog) = open_id(app) {
            leave_missing(app, ctx, dialog, false);
        }
        refresh_listed(app);
        return;
    };
    let session = app.pattern_fill.session.take();
    if let DialogResult::Ok(options) = result
        && let Some(session) = session
        && let Err(why) = commit(app, &session, &options)
    {
        app.ui.status = why;
        app.ui.status_error = true;
    }
}

/// OK: one engine command. A stale document or insertion layer never receives the edit.
fn commit(app: &mut PhotocraftApp, session: &Session, options: &PatternFillOptions) -> Result<(), String> {
    if !target_is_active(app, session) {
        return Err("the target document is no longer active".into());
    }
    if !insertion_unchanged(app, session) {
        return Err("the layer the new fill would go above changed; reopen Pattern Fill".into());
    }
    let (cmd, mut params) = command(app, session, options).ok_or("invalid Pattern Fill dialog")?;
    if cmd == cmds::SET {
        params["recordUnchanged"] = json!(true);
    }
    app.run(cmd, params).map(|_| ())
}

/// What the panels' listing of a creation dialog's new layer is built from: the target document, its revision, the
/// dialog's opening and the params OK would send. `None` for an edit, or while the document or insertion layer moved.
fn listed_key(app: &PhotocraftApp) -> Option<ListedKey> {
    let session = app.pattern_fill.session.as_ref()?;
    if !matches!(session.target, Target::Create { .. }) || !context_ok(app, session) {
        return None;
    }
    let options = app.framework.dialogs.get::<PatternFillDialog>()?.current();
    let (cmd, params) = command(app, session, options)?;
    let st = app.session.active()?;
    (cmd == cmds::CREATE).then_some((st.doc.id, st.revision, session.serial, params))
}

/// The new layer as the panels list it while the creation dialog is open: `None` with no such dialog, for an edit,
/// and while the kept listing is not of the dialog's current values (the panels then show the document as it is).
pub(crate) fn listed(app: &PhotocraftApp) -> Option<&Listed> {
    let (document, revision, serial, params) = listed_key(app)?;
    let l = app.pattern_fill.session.as_ref()?.listed.as_ref()?;
    (l.document == document && l.revision == revision && l.serial == serial && l.params == params && l.library == library_key(app)).then_some(l)
}

/// Builds the panels' listing again when the dialog's values, the document or the insertion layer changed since it
/// was built. Runs after every host pass ([`take`]) and when the dialog opens, so the panels read it as they draw.
/// Values whose preview failed are tried once, not on every pass.
fn refresh_listed(app: &mut PhotocraftApp) {
    if listed(app).is_some() {
        return;
    }
    let key = listed_key(app).map(|key| (key, library_key(app)));
    if key.is_some() && app.pattern_fill.session.as_ref().is_some_and(|s| s.unlisted == key) {
        return;
    }
    let built = key.clone().and_then(|((document, revision, serial, params), library)| {
        let st = app.session.active()?;
        // Out-of-range values typed by automation list no layer; OK reports them.
        let doc = cmds::preview(&app.session, cmds::CREATE, &params).ok()?;
        // The command inserts a layer the document did not have, or fills an empty pixel layer in place.
        let layer = doc.walk().into_iter().map(|(_, _, l)| l.id).find(|id| st.doc.layer(*id).is_none()).or(st.active_layer)?;
        Some(Listed { document, revision, serial, params, library, doc: Arc::new(doc), layer })
    });
    if let Some(session) = app.pattern_fill.session.as_mut() {
        session.unlisted = if built.is_none() { key } else { None };
        session.listed = built;
    }
}

/// The pattern library a preview reads, as far as a failed one could differ on a later pass: the patterns it holds,
/// their replaced pixels and the saved ones not read yet. The document's own patterns move its revision.
fn library_key(app: &PhotocraftApp) -> u64 {
    use std::hash::{Hash, Hasher};
    let patterns = &app.session.patterns;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for pattern in &patterns.items {
        pattern.id.hash(&mut hasher);
    }
    (patterns.pixels_rev, patterns.stored.len()).hash(&mut hasher);
    hasher.finish()
}

/// What the Layers and Properties panels show of the kept listing, for their versions (`region_versions::panel`): the
/// listing is built, replaced and dropped with no command and no input to the panels. `None` once Cancel or OK ends
/// the dialog. The document and its revision are in every panel version already. The key is of the listing the panels
/// draw ([`listed`]): while the kept one is stale the panels show the document as it is and the key is `None`, so a
/// rebuilt listing with the same values changes it and the panels draw it.
pub(crate) fn panel_key(app: &PhotocraftApp) -> Option<(u64, String, u64, u64)> {
    let l = listed(app)?;
    Some((l.serial, l.params.to_string(), l.layer.0, l.library))
}

/// What the canvas shows of the preview, for its version (`region_versions::canvas`): the command OK would run, while
/// it previews, and the pattern library it reads ([`library_key`]). The dialog's fields change with no command and no
/// input to the canvas, and an import that replaces a pattern's pixels changes neither the document nor the params.
pub(crate) fn canvas_key(app: &PhotocraftApp) -> Option<(u64, String, u64)> {
    let options = app.framework.dialogs.get::<PatternFillDialog>()?.current();
    let session = app.pattern_fill.session.as_ref()?;
    if !context_ok(app, session) || unchanged(session, options) {
        return None;
    }
    command(app, session, options).map(|(_, params)| (session.serial, params.to_string(), library_key(app)))
}

/// The canvas preview while the dialog is open: the document as OK would leave it.
pub(crate) fn display_doc(app: &mut PhotocraftApp, idx: usize) -> Option<(Arc<Document>, u64)> {
    let options = app.framework.dialogs.get::<PatternFillDialog>()?.current().clone();
    let session = app.pattern_fill.session.as_ref()?;
    let st = app.session.documents().get(idx)?;
    if !context_ok(app, session) || app.session.active_index() != Some(idx) || unchanged(session, &options) {
        return None;
    }
    let (cmd, params) = command(app, session, &options)?;
    let (document, revision, serial, library) = (st.doc.id, st.revision, session.serial, library_key(app));
    if let Some(p) = &session.preview
        && p.document == document
        && p.revision == revision
        && p.serial == serial
        && p.params == params
        && p.library == library
    {
        return Some((p.shown.clone(), p.key));
    }
    // Out-of-range values typed by automation show the committed document; OK reports them.
    let doc = cmds::preview(&app.session, cmd, &params).ok()?;
    // The serial keeps a reopened dialog at the same revision from reusing an old preview's pixels in the canvas caches.
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (document.0, revision, serial, library, params.to_string()).hash(&mut hash);
    let key = (1 << 47) | (hash.finish() & ((1 << 36) - 1));
    let shown = Arc::new(photocraft_engine::mode_cmds::display_document(&doc).unwrap_or(doc));
    app.pattern_fill.session.as_mut()?.preview = Some(Preview { document, revision, serial, params, library, shown: shown.clone(), key });
    Some((shown, key))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "pattern_fill_picker_tree_tests.rs"]
mod picker_tree_tests;

#[cfg(test)]
#[path = "pattern_fill_preview_layer_tests.rs"]
mod preview_layer_tests;

#[cfg(test)]
#[path = "pattern_fill_unchanged_ok_tests.rs"]
mod unchanged_ok_tests;
