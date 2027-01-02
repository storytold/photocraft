//! Dragging layers to another document (#589), as in Photoshop: drag layers from the Layers panel,
//! or with the Move tool from the canvas, onto another document's tab. The tab shows its document
//! while the pointer is over it (spring-loaded), and releasing over that document's canvas copies
//! the layers there with `layer.copyToDocument` (one history step in the destination).
//!
//! Where the copies land: a Move-tool drag puts the pixel that was grabbed under the pointer, and
//! a Layers panel drag centres the layers on it. A Move-tool drag of one whole layer released on
//! the canvas of the document whose tab it passed last also centres the layer on the drop point
//! (#30970). With ⇧, or when released on the tab itself, they keep their place when both
//! documents have the same pixel size and are centred otherwise (Photoshop's ⇧-drag).
//! Dropping onto a floating window's frame centres the layers. With Window › Arrange tiling
//! several documents, releasing over another document's tile drops there.
//!
//! A Move drag with a pixel selection copies only those pixels into a new layer.

use craft::layers::ui::panel::{LayersDrag, document_hash};
use craft::ui::canvas::ToolHost;
use craft::ui::runtime::drag;
use craft::ui::runtime::windows::WindowHost;
use photocraft_doc::{DocId, LayerId};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::document_display::CanvasHost;
use crate::canvas::tools::move_tool::{LockedRelease, MoveLayerDrag};
use crate::state::ViewKey;

/// The layers being dragged and where from.
#[derive(Clone, Debug)]
struct Transfer {
    source: DocId,
    layers: Vec<u64>,
    /// The document point a Move-tool drag grabbed (`None` for a Layers panel drag).
    grab: Option<[f64; 2]>,
    /// What the ghost by the pointer says.
    label: String,
    selection_only: bool,
    /// Destination resolved on release by [`prepare`], carried to [`finish`] so layout/stacking
    /// changes during `extra_windows` cannot redirect an already-cancelled Move.
    prepared_target: Option<(ViewKey, DropTarget)>,
    /// A lone Background's drag: what a release back in its own document opens, as if it had never left (#27054).
    locked: Option<LockedRelease>,
    /// The layer is the lone Background of its document: [`drop`] copies it only while it still is (#27054).
    background: bool,
}

pub(super) fn key() -> egui::Id {
    egui::Id::unique("pc-layer-transfer")
}

/// The Move-tool transfer [`arm_move_transfer`] started, kept until the drag ends. A Layers panel
/// drag has no slot: the runtime drag is its record ([`panel_transfer`]).
fn get(ctx: &egui::Context) -> Option<Transfer> {
    ctx.data(|d| d.get_temp::<Transfer>(key()))
}

fn clear(ctx: &egui::Context) {
    ctx.data_mut(|d| {
        d.remove::<Transfer>(key());
        d.remove::<ViewKey>(via_tab_key());
    });
}

/// The view a Move-tool transfer last showed through its tab: a release on that view's canvas centres
/// the layer on the drop point, as Photoshop does, instead of keeping the grabbed point under the
/// pointer (#30970). A release on any other canvas (another view of the same document included), and a
/// drag straight onto another visible canvas that passes no tab, keep the grabbed point.
fn via_tab_key() -> egui::Id {
    egui::Id::unique("pc-layer-transfer-via-tab")
}

/// The transfer under way: the Move tool's, else the Layers panel drag the runtime holds.
fn transfer(app: &PhotocraftApp, ctx: &egui::Context) -> Option<Transfer> {
    get(ctx).or_else(|| panel_transfer(app, ctx))
}

/// The layers' name, or their count, for the ghost and the drag badge.
fn label_of(doc: &photocraft_doc::Document, layers: &[LayerId]) -> String {
    match layers {
        [one] => doc.layer(*one).map_or_else(String::new, |l| l.name.clone()),
        many => crate::i18n::trn(crate::i18n::current(), many.len() as u64, "{n} layer", "{n} layers"),
    }
}

/// The transfer of a Layers panel row drag: the layers it carries, from the document it started in
/// (`LayersDrag::document`, the hash the panel was given with `.document(doc_id)`). A drag that
/// carries effects, filters or a mask is no transfer.
fn panel_transfer(app: &PhotocraftApp, ctx: &egui::Context) -> Option<Transfer> {
    let payload = drag::active::<LayersDrag<LayerId>>(ctx)?;
    let layers: Vec<LayerId> = payload.layers().into_iter().copied().collect();
    if layers.is_empty() {
        return None;
    }
    let hash = payload.document()?;
    let source = app.session.documents().iter().find(|d| document_hash(d.doc.id) == hash)?;
    Some(Transfer {
        source: source.doc.id,
        layers: layers.iter().map(|l| l.0).collect(),
        grab: None,
        label: label_of(&source.doc, &layers),
        selection_only: false,
        prepared_target: None,
        locked: None,
        background: false,
    })
}

/// Starts a Move-tool transfer of `layers` from the active document; `grab` is the document point
/// the drag grabbed. `background`: they are the lone Background. `whole`: the drag moves whole layers although there
/// is a selection.
fn begin(app: &PhotocraftApp, ctx: &egui::Context, layers: Vec<LayerId>, grab: [f64; 2], locked: Option<LockedRelease>, background: bool, whole: bool) -> bool {
    let Some(st) = app.session.active() else { return false };
    // Several selected layers move whole; the engine's selected-pixel copy intentionally accepts
    // exactly one raster layer.
    let selection_only = !whole && layers.len() == 1 && st.doc.selection.is_some();
    let t = Transfer {
        source: st.doc.id,
        layers: layers.iter().map(|l| l.0).collect(),
        grab: Some(grab),
        label: label_of(&st.doc, &layers),
        selection_only,
        prepared_target: None,
        locked,
        background,
    };
    ctx.data_mut(|d| {
        d.insert_temp(key(), t);
        d.remove::<ViewKey>(via_tab_key());
    });
    true
}

/// The document a transfer under way started in.
pub fn source(app: &PhotocraftApp, ctx: &egui::Context) -> Option<DocId> {
    transfer(app, ctx).map(|t| t.source)
}

/// The Move tool's drag, if another document can take it.
fn layer_drag(app: &PhotocraftApp) -> Option<MoveLayerDrag> {
    app.canvas_tools.mover.layer_drag()
}

/// A Move-tool drag that can become a transfer under way, of whole layers (also one pressed outside the
/// selection, #27053), of the selected pixels, or of a lone Background: the document point it grabbed.
fn move_drag(app: &PhotocraftApp, ctx: &egui::Context) -> Option<[f64; 2]> {
    let d = layer_drag(app)?;
    let st = app.session.active()?;
    let canvas = CanvasHost::primary(app, app.session.active_index()?).canvas_id();
    // The Background is copied only from the document it was grabbed in, also when another one became active meanwhile.
    let plain = d.background.is_none_or(|(doc, _)| doc == st.doc.id)
        && app.ui.transform.is_none()
        && craft::ui::canvas_controls::reading::running(ctx, canvas).is_none()
        && ((st.doc.selection.is_none() && st.floating.is_none()) || d.moves_selection || app.move_mods.takes_selection());
    plain.then_some(d.start)
}

fn retired_releases_key() -> egui::Id {
    egui::Id::unique("pc-layer-transfer-retired-releases")
}

/// Cross-viewport pointer snapshot for layer transfers.
struct PointerStatus {
    pos: Option<egui::Pos2>,
    released: bool,
    down: bool,
    shift: bool,
    release_vp: Option<egui::ViewportId>,
}

fn release_info(i: &egui::InputState) -> Option<(Option<egui::Pos2>, bool)> {
    if !i.pointer.primary_released() {
        return None;
    }
    let from_event = i.raw.events.iter().rev().find_map(|ev| match ev {
        egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers } => Some((Some(*pos), modifiers.shift)),
        _ => None,
    });
    Some(from_event.unwrap_or_else(|| (i.pointer.interact_pos().or_else(|| i.pointer.latest_pos()), i.modifiers.shift)))
}

/// Records any floating viewport whose `primary_released()` flag is currently set alongside its pass
/// number so an un-repainted viewport's stale release cannot fire on a later drag.
fn retire_released_viewports(app: &PhotocraftApp, ctx: &egui::Context) {
    let mut retired = Vec::new();
    for (group, _) in &app.ui.document_windows.floating {
        let key = egui::Id::unique(("floating document viewport", group.id));
        let Some(vp) = ctx.data(|d| d.get_temp::<egui::ViewportId>(key)) else { continue };
        if ctx.input_for(vp, |i| i.pointer.primary_released()) {
            retired.push((vp, ctx.cumulative_pass_nr_for(vp)));
        }
    }
    if retired.is_empty() {
        ctx.data_mut(|d| d.remove::<Vec<(egui::ViewportId, u64)>>(retired_releases_key()));
    } else {
        ctx.data_mut(|d| d.insert_temp(retired_releases_key(), retired));
    }
}

/// The latest pointer position (in root window coordinates), whether primary was released this
/// frame, and whether the primary button is held, checked across the root window and all floating
/// document viewports.
fn pointer_status(app: &PhotocraftApp, ctx: &egui::Context) -> PointerStatus {
    let host = WindowHost::of(ctx);
    let main_facts = host.facts(egui::ViewportId::ROOT);
    let retired = ctx.data(|d| d.get_temp::<Vec<(egui::ViewportId, u64)>>(retired_releases_key())).unwrap_or_default();

    let (root_pos, root_release, root_down, root_shift) =
        ctx.input_for(egui::ViewportId::ROOT, |i| (i.pointer.latest_pos(), release_info(i), i.pointer.primary_down(), i.modifiers.shift));

    let mut pos = root_pos;
    let mut released = root_release.is_some();
    let mut down = root_down;
    let mut shift = root_release.map_or(root_shift, |(_, s)| s);
    let mut release_vp = root_release.map(|_| egui::ViewportId::ROOT);
    let mut release_pos = root_release.and_then(|(p, _)| p);

    for (group, window_rect) in &app.ui.document_windows.floating {
        if crate::canvas::document_windows::is_minimized(ctx, group.id) {
            continue;
        }
        let key = egui::Id::unique(("floating document viewport", group.id));
        let Some(vp) = ctx.data(|d| d.get_temp::<egui::ViewportId>(key)) else { continue };
        let (vp_pos, mut vp_release, vp_down) = ctx.input_for(vp, |i| (i.pointer.latest_pos(), release_info(i), i.pointer.primary_down()));
        if vp_release.is_some() && retired.contains(&(vp, ctx.cumulative_pass_nr_for(vp))) {
            vp_release = None;
        }
        if let Some((rel_p, rel_shift)) = vp_release {
            released = true;
            release_vp = Some(vp);
            release_pos = rel_p;
            shift = rel_shift;
        }
        if vp_down {
            down = true;
        }
        let vp_rect = host.facts(vp).map(|f| f.inner).or_else(|| ctx.input_for(vp, |i| i.viewport().inner_rect)).unwrap_or(*window_rect);
        if let Some(p) = vp_pos {
            let desktop_p = p + vp_rect.min.to_vec2();
            let root_p = main_facts.map_or(desktop_p, |main| desktop_p - main.inner.min.to_vec2());
            if vp_release.is_some() || (release_vp.is_none() && (vp_down || pos.is_none())) {
                pos = Some(root_p);
            }
        }
    }

    if let Some(rel_vp) = release_vp {
        if rel_vp == egui::ViewportId::ROOT {
            if let Some(rel_p) = release_pos {
                pos = Some(rel_p);
            }
        } else {
            let rel_rect = host.facts(rel_vp).map(|f| f.inner).or_else(|| ctx.input_for(rel_vp, |i| i.viewport().inner_rect)).or_else(|| {
                app.ui
                    .document_windows
                    .floating
                    .iter()
                    .find(|(g, _)| {
                        let key = egui::Id::unique(("floating document viewport", g.id));
                        ctx.data(|d| d.get_temp::<egui::ViewportId>(key)) == Some(rel_vp)
                    })
                    .map(|(_, r)| *r)
            });
            if let Some(rect) = rel_rect
                && let Some(p) = release_pos
            {
                let desktop_p = p + rect.min.to_vec2();
                let root_p = main_facts.map_or(desktop_p, |main| desktop_p - main.inner.min.to_vec2());
                pos = Some(root_p);
            }
        }
    }

    PointerStatus { pos, released, down, shift, release_vp }
}

/// The pointer, while layers are dragged (or a Move drag could become a transfer): tabs only
/// hit-test it then.
pub fn pointer_if_armed(app: &PhotocraftApp, ctx: &egui::Context) -> Option<egui::Pos2> {
    if transfer(app, ctx).is_none() && move_drag(app, ctx).is_none() {
        return None;
    }
    pointer_status(app, ctx).pos
}

/// The pointer is over document tab `index` while layers are dragged: a Move drag becomes a
/// transfer (the source layers stay where they were), the tab's document is shown, and a release
/// right here drops the layers into it.
fn arm_move_transfer(app: &mut PhotocraftApp, ctx: &egui::Context, index: usize) -> bool {
    if transfer(app, ctx).is_none() {
        let Some(grab) = move_drag(app, ctx) else { return false };
        let Some(drag) = layer_drag(app) else { return false };
        // Auto-Select's marquee may have cleared the selection of a lone Background: the drag still holds it (#27054).
        let Some(active) = drag.background.map(|(_, layer)| layer).or_else(|| app.session.active()?.active_layer) else { return false };
        if app.session.active_index() == Some(index) {
            return false;
        }
        // An edit since the press (a control request, say) may have added layers or changed the Background: the grabbed
        // layer is copied only while it is still the document's only layer. Checked first, so the drag stays a move.
        if drag.background.is_some() && !app.session.active().is_some_and(|st| is_lone_background(&st.doc, active)) {
            return false;
        }
        // Asked before the Move drag ends below, which forgets it.
        let whole = app.move_mods.takes_selection();
        let previous = drag.floating_before;
        // An ⌥-drag's copy of layers that can't be taken back (another edit came after it, or a background job holds
        // the history): the drag stays a move in its own document.
        if crate::move_mods::copy_is_stuck(app) {
            return false;
        }
        // An Option-drag of an existing float first drops it and floats a copy. Take that
        // compound start back before restoring the captured float, so document, history and
        // floating revision remain one consistent source state.
        if previous.as_ref().is_some_and(|before| app.session.active().is_some_and(|st| st.revision != before.revision)) {
            // The drag's own float is gone or stale: another edit (an opacity key, say) came
            // after the drag started, and a rollback would take that edit back instead. The
            // drag stays a move in its own document.
            if app.session.active().and_then(photocraft_engine::float_cmds::floating).is_none() {
                return false;
            }
            // Nothing is taken from the drag before this can fail (a background job holds the
            // history): it goes on as it was, with its ⇧ lock and offset (`move_mods`).
            if !app.session.rollback() {
                return false;
            }
        }
        // The Move drag ends without moving anything (the tool also drops its preview); an ⌥-drag's
        // copy is taken back.
        if let Some(index) = app.session.active_index() {
            let host = CanvasHost::primary(app, index);
            crate::canvas::tools::tool_changed(app, ctx, host);
        }
        crate::move_mods::abandon(app);
        // The rollback raised the revision; the restored document is the one the float was
        // over, so it floats over the new revision (else `floating()` drops it as stale).
        if let Some(st) = app.session.active_mut() {
            st.floating = previous.map(|f| photocraft_engine::float_cmds::Floating { revision: st.revision, ..f });
        }
        // The grabbed Background is selected in the source, as a layer Auto-Select picks is: the marquee deselected it,
        // or it already was deselected at the press.
        if drag.background.is_some() && app.session.active().is_some_and(|st| !st.is_layer_selected(active)) {
            let _ = app.run("layer.select", json!({"layer": active.0}));
        }
        // The grabbed Background itself, whatever the selection or active layer are after the restore.
        let layers = if drag.background.is_some() {
            vec![active]
        } else {
            let active = app.session.active().and_then(|st| st.active_layer).unwrap_or(active);
            match app.session.active() {
                Some(st) if st.is_layer_selected(active) => st.selected_layers().to_vec(),
                _ => vec![active],
            }
        };
        if !begin(app, ctx, layers, grab, drag.locked, drag.background.is_some(), whole) {
            return false;
        }
    }
    true
}

/// `layer` is the document's only layer and its Background.
fn is_lone_background(doc: &photocraft_doc::Document, layer: LayerId) -> bool {
    matches!(doc.layers.as_slice(), [only] if only.id == layer) && doc.is_background(layer)
}

pub fn over_tab(app: &mut PhotocraftApp, ctx: &egui::Context, view: ViewKey) {
    let Some(index) = crate::canvas::tabs::document_index(app, view.doc) else { return };
    if !arm_move_transfer(app, ctx, index) {
        return;
    }
    // A tab that brings its document into view is remembered for a release on that canvas (`drop`); the source's own
    // tab counts too, so that it replaces a tab passed before. The tab of a canvas already on screen (a stacked pane's
    // strip lies in the path of a drag between the panes) only forgets an earlier tab: the drag goes straight onto a
    // visible canvas. Hovering the remembered tab again keeps it, its canvas being on screen since the first frame. The
    // record is the view, not its document: another view of that document already on screen forgets it too.
    if get(ctx).is_some() {
        let remembered = ctx.data(|d| d.get_temp::<ViewKey>(via_tab_key())) == Some(view);
        let shown = crate::canvas::document_windows::host_of(app, view).is_some();
        ctx.data_mut(|d| {
            if !shown {
                d.insert_temp(via_tab_key(), view);
            } else if !remembered {
                d.remove::<ViewKey>(via_tab_key());
            }
        });
    }
    // The tab's own view: a document with two tabs (New Window for Document) shows the hovered one (#16893).
    if crate::canvas::document_windows::active_key(app) != Some(view) {
        crate::canvas::document_windows::activate_view(app, view);
    }
    app.jobs.focus = None;
    let status = pointer_status(app, ctx);
    if status.released && status.release_vp == Some(egui::ViewportId::ROOT) {
        drop(app, ctx, index, view, DropTarget::Tab, status.shift);
    }
}

/// Every frame after the document area: a release over another document's canvas drops the
/// layers there; while the button is held over another document the cursor says Copy, and a
/// Move-tool transfer's ghost follows the pointer (a Layers panel drag shows the runtime's badge).
///
/// A second pass of a frame gets no release event (egui gives a frame's input events to its
/// first pass), so a release drops once; the first pass also clears the Move-tool transfer.
pub fn finish(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(t) = transfer(app, ctx) else {
        if move_drag(app, ctx).is_none() {
            retire_released_viewports(app, ctx);
        }
        return;
    };
    let status = pointer_status(app, ctx);
    let target = status.pos.and_then(|p| target_at_with_viewport(app, p, status.release_vp));
    if !status.released {
        if !status.down {
            clear(ctx);
            retire_released_viewports(app, ctx);
        } else if let Some(p) = status.pos
            && let Some((_, dest, _)) = target
            && app.session.documents().get(dest).is_some_and(|st| st.doc.id != t.source)
        {
            if t.grab.is_some() {
                ghost(ctx, p, &t.label);
            }
            ctx.set_cursor_icon(egui::CursorIcon::Copy);
        }
        return;
    }
    if let Some((dest_view, drop_target)) = t.prepared_target {
        if let Some(dest) = crate::canvas::tabs::document_index(app, dest_view.doc) {
            drop(app, ctx, dest, dest_view, drop_target, status.shift);
        }
    } else if let Some((view, dest, at)) = target {
        drop(app, ctx, dest, view, at.map_or(DropTarget::Frame, DropTarget::Canvas), status.shift);
    }
    clear(ctx);
    retire_released_viewports(app, ctx);
}

/// Run before canvases process release: a tiled destination must take over the
/// drag before the source can commit it as an ordinary move.
pub(crate) fn prepare(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if transfer(app, ctx).is_some() {
        return;
    }
    if move_drag(app, ctx).is_none() {
        retire_released_viewports(app, ctx);
        return;
    }
    // Do not consume a source drag merely because it passes over another tile. On release this
    // runs before canvas input, so a destination can take ownership without the source committing;
    // returning to the source still releases as the original move.
    let status = pointer_status(app, ctx);
    if !status.released {
        return;
    }
    let Some(pos) = status.pos else { return };
    let Some((view, dest, at)) = target_at_with_viewport(app, pos, status.release_vp) else { return };
    if arm_move_transfer(app, ctx, dest) {
        let drop_target = at.map_or(DropTarget::Frame, DropTarget::Canvas);
        ctx.data_mut(|d| {
            if let Some(mut t) = d.get_temp::<Transfer>(key()) {
                t.prepared_target = Some((view, drop_target));
                d.insert_temp(key(), t);
            }
        });
        // The pane's or window's own view: one of a document's two views shows the one released over (#16893).
        if crate::canvas::document_windows::active_key(app) != Some(view) {
            crate::canvas::document_windows::activate_view(app, view);
        }
        app.jobs.focus = None;
    }
}

/// A drop target: the view under the pointer, its document's index and the document point there.
type Target = (ViewKey, usize, Option<[f64; 2]>);

/// Hit-test the main canvas (arranged tiles or the single canvas) at root screen point `p`: the view
/// there, which need not be its document's front view (#16893).
fn main_canvas_target_at(app: &PhotocraftApp, p: egui::Pos2) -> Option<Target> {
    if crate::jobs_ui::batch_preview_key(app).is_some() || !app.last_canvas_rect.contains(p) {
        return None;
    }
    // The document point under `p` in the view `host` showed last, rulers' inset included.
    let doc_point = |host: CanvasHost| -> Option<[f64; 2]> {
        let view = ToolHost::shown_space(app.ctx(), host.canvas_id())?.view;
        let at = view.to_doc(p);
        Some([at.x, at.y])
    };
    match crate::canvas::document_area::arranged_view_cells(app, app.last_canvas_rect) {
        Some(cells) => cells.into_iter().find(|(_, _, r)| r.contains(p)).and_then(|(host, d, _)| {
            let doc = app.session.documents().get(d)?.doc.id;
            Some((ViewKey { doc, view: host.view }, d, doc_point(host)))
        }),
        // The single canvas: the view it shows, which need not be its document's front view (that one may float).
        None => {
            let key = crate::canvas::document_area::single_canvas_key(app)?;
            let d = crate::canvas::tabs::document_index(app, key.doc)?;
            Some((key, d, doc_point(CanvasHost { view: key.view, ..CanvasHost::main(d) })))
        }
    }
}

/// Hit-test a native OS floating window `idx` at desktop point `desktop_p`: the view it shows.
fn native_floating_target_at(app: &PhotocraftApp, idx: usize, desktop_p: egui::Pos2) -> Option<Target> {
    let (group, _) = app.ui.document_windows.floating.get(idx)?;
    if crate::canvas::document_windows::is_minimized(app.ctx(), group.id) {
        return None;
    }
    let facts = crate::canvas::document_windows::viewport_facts(app.ctx(), group.id)?;
    let shown = group.shown.or_else(|| group.documents.first().copied())?;
    let d = crate::canvas::tabs::document_index(app, shown.doc)?;
    let bounds = facts.outer.unwrap_or(facts.inner);
    if !bounds.contains(desktop_p) {
        return None;
    }
    let host = CanvasHost { idx: d, window: Some(group.id), view: shown.view };
    let local_p = desktop_p - facts.inner.min.to_vec2();
    if let Some(space) = ToolHost::shown_space(app.ctx(), host.canvas_id())
        && space.view.rect.contains(local_p)
    {
        let at = space.view.to_doc(local_p);
        return Some((shown, d, Some([at.x, at.y])));
    }
    Some((shown, d, None))
}

/// The view and document under screen point `p` and the document point there. Arranged tiles and
/// floating windows use their own view transform, so selected pixels and plain layers both land at
/// the visible drop point.
#[cfg(test)]
fn target_at(app: &PhotocraftApp, p: egui::Pos2) -> Option<Target> {
    target_at_with_viewport(app, p, None)
}

/// Like [`target_at`], preferring the native floating window that directly received a pointer
/// release (`release_vp`), since the OS already determined it is frontmost under the pointer even
/// when the main window still holds keyboard focus during a drag.
fn target_at_with_viewport(app: &PhotocraftApp, p: egui::Pos2, release_vp: Option<egui::ViewportId>) -> Option<Target> {
    let desktop_p = WindowHost::of(app.ctx()).facts(egui::ViewportId::ROOT).map_or(p, |main| p + main.inner.min.to_vec2());
    // Full-screen modes put floating document windows away and show the active document in the main canvas.
    if crate::canvas::document_windows::full_screen_shows_active(app) {
        return main_canvas_target_at(app, p);
    }
    // If the OS delivered the release directly to a native floating viewport, check that window first.
    if let Some(vp) = release_vp
        && vp != egui::ViewportId::ROOT
    {
        for (idx, (group, _)) in app.ui.document_windows.floating.iter().enumerate() {
            let vp_key = egui::Id::unique(("floating document viewport", group.id));
            if app.ctx().data(|d| d.get_temp::<egui::ViewportId>(vp_key)) == Some(vp)
                && let Some(hit) = native_floating_target_at(app, idx, desktop_p)
            {
                return Some(hit);
            }
        }
    }
    let order = crate::canvas::document_windows::windows_front_to_back(app, app.ctx());
    // Embedded (non-OS-viewport) floating windows paint inside the main window, so they always sit
    // above the main canvas regardless of OS window focus stacking.
    for idx in order.iter().flatten().copied() {
        let Some((group, window_rect)) = app.ui.document_windows.floating.get(idx) else { continue };
        if crate::canvas::document_windows::is_minimized(app.ctx(), group.id) || crate::canvas::document_windows::viewport_facts(app.ctx(), group.id).is_some()
        {
            continue;
        }
        let Some(shown) = group.shown.or_else(|| group.documents.first().copied()) else { continue };
        let Some(d) = crate::canvas::tabs::document_index(app, shown.doc) else { continue };
        if window_rect.contains(p) {
            let host = CanvasHost { idx: d, window: Some(group.id), view: shown.view };
            if let Some(space) = ToolHost::shown_space(app.ctx(), host.canvas_id())
                && space.view.rect.contains(p)
            {
                let at = space.view.to_doc(p);
                return Some((shown, d, Some([at.x, at.y])));
            }
            return Some((shown, d, None));
        }
    }
    // Walk native OS floating windows and the main window (`None`) front-to-back by focus stacking,
    // so a native floating window covered by the main window does not steal drops on the main canvas.
    for entry in order {
        match entry {
            Some(idx) => {
                if let Some(hit) = native_floating_target_at(app, idx, desktop_p) {
                    return Some(hit);
                }
            }
            None => {
                if let Some(hit) = main_canvas_target_at(app, p) {
                    return Some(hit);
                }
            }
        }
    }
    None
}

/// Where a layer drag was released.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum DropTarget {
    /// Dropped on the canvas at document-space coordinate `[x, y]`.
    Canvas([f64; 2]),
    /// Dropped on the window chrome/frame of a floating document.
    Frame,
    /// Dropped on a document tab.
    Tab,
}

/// Copy the dragged layers into document `dest`, at target `target` of its view `view` (see the module docs).
pub(crate) fn drop(app: &mut PhotocraftApp, ctx: &egui::Context, dest: usize, view: ViewKey, target: DropTarget, shift: bool) {
    let Some(t) = transfer(app, ctx) else { return };
    let via_tab = ctx.data(|d| d.get_temp::<ViewKey>(via_tab_key()));
    clear(ctx);
    let docs = app.session.documents();
    let Some(src) = docs.iter().position(|d| d.doc.id == t.source) else { return };
    if dest == src
        && let Some(locked) = t.locked
    {
        if app.session.active_index() != Some(dest) {
            app.session.set_active(dest);
        }
        app.jobs.focus = None;
        match locked {
            // Converted to an ordinary layer since the press: it is no longer locked.
            LockedRelease::Alert if !app.session.active().is_some_and(|st| t.layers.iter().all(|id| st.doc.is_background(LayerId(*id)))) => {}
            LockedRelease::Offer(target) if crate::move_lock::background_target(app) == Some(target) => {
                crate::dialogs::move_background_prompt::open(app, target);
            }
            LockedRelease::Offer(_) => {}
            LockedRelease::Alert => {
                crate::move_lock::prompt(app);
            }
        }
        return;
    }
    // An edit since the transfer began may have added layers or changed the Background, as before it (`arm_move_transfer`).
    if t.background && !t.layers.iter().all(|id| is_lone_background(&docs[src].doc, LayerId(*id))) {
        return;
    }
    if dest == src
        && let DropTarget::Canvas(at) = target
    {
        if app.session.active_index() != Some(dest) {
            app.session.set_active(dest);
        }
        app.jobs.focus = None;
        if let Some(frame) = crate::frame_tool::frame_at(app, at)
            && let [source] = t.layers.as_slice()
        {
            // The Move tool's drop onto a frame replaces what it holds, as before #17321 (which
            // changed only the Layers panel drop), so it asks for that explicitly.
            let r = app.run("layer.frame.setContent", json!({"layer":frame.0,"content":source,"replace":true}));
            if let Err(e) = r {
                app.ui.status = e;
                app.ui.status_error = true;
            }
        }
        return;
    }
    let Some(to) = docs.get(dest).filter(|_| dest != src) else { return };
    let same_size = to.doc.size == docs[src].doc.size;
    let mut p = json!({"document": dest, "source": src, "layers": t.layers});
    p["selectionOnly"] = json!(t.selection_only);
    // One whole layer (not selected pixels, several layers or a group: those keep the grabbed point) released on
    // the canvas of the view whose tab it passed last is centred on the drop point (#30970).
    let one_layer = matches!(t.layers.as_slice(), [one] if docs[src].doc.layer(LayerId(*one)).is_some_and(|l| !l.is_group()));
    let centre = via_tab == Some(view) && view.doc == to.doc.id && !t.selection_only && one_layer;
    match target {
        DropTarget::Canvas(at) if !shift => match t.grab {
            Some(_) if centre => p["at"] = json!(at),
            Some(g) => p["offset"] = json!([(at[0] - g[0]).round(), (at[1] - g[1]).round()]),
            None => p["at"] = json!(at),
        },
        DropTarget::Frame => p["center"] = json!(true),
        DropTarget::Tab | DropTarget::Canvas(_) => p["center"] = json!(!same_size),
    }
    if let Err(e) = app.run("layer.copyToDocument", p) {
        app.ui.status = e;
        app.ui.status_error = true;
        return;
    }
    if app.session.active_index() != Some(dest) {
        app.session.set_active(dest);
    }
    app.jobs.focus = None;
}

/// The dragged layers' name next to the pointer, for a Move-tool transfer.
fn ghost(ctx: &egui::Context, p: egui::Pos2, label: &str) {
    let t = crate::theme::Tokens::get(ctx);
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("layer-transfer-ghost")));
    let g = painter.layout_no_wrap(label.to_string(), egui::FontId::proportional(12.0), t.text);
    let r = egui::Rect::from_min_size(p + egui::vec2(12.0, -10.0), g.size() + egui::vec2(16.0, 8.0));
    painter.rect_filled(r, t.radius_sm, t.card.gamma_multiply(0.95));
    painter.rect_stroke(r, t.radius_sm, egui::Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
    painter.galley(r.min + egui::vec2(8.0, 4.0), g, t.text);
}

#[cfg(test)]
mod tests;
