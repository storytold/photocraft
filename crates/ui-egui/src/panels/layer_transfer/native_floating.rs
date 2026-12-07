//! Move-tool releases between separate native floating document windows.

use craft::behavior::kurbo::Point;
use craft::ui::canvas::ToolHost;
use craft::ui::runtime::windows::WindowHost;
use photocraft_doc::DocId;

use super::{arm_move_transfer, drop, move_drag};
use crate::PhotocraftApp;
use crate::canvas::document_display::CanvasHost;
use crate::state::Tool;

/// A native viewport's last drawn document and the floating window that owns the canvas.
#[derive(Clone, Copy)]
struct NativeCanvas {
    window: u64,
    document: DocId,
}

fn native_canvas_key(viewport: egui::ViewportId) -> egui::Id {
    egui::Id::unique(("native document canvas for layer drops", viewport))
}

/// Copying an opened image to another document can leave its locked Background intact. Only
/// arm this route for a lone Background and a Move press on the image in a native window.
pub(crate) fn can_copy_background(app: &PhotocraftApp, ctx: &egui::Context, source: CanvasHost, at: Point) -> bool {
    let Some(window) = source.window.filter(|_| ctx.viewport_id() != egui::ViewportId::ROOT) else { return false };
    let Some(state) = app.session.active() else { return false };
    let [layer] = state.doc.layers.as_slice() else { return false };
    app.ui.tool == Tool::Move
        && app.session.active_index() == Some(source.idx)
        && source.is_primary(app)
        && state.doc.selection.is_none()
        && state.selected_layers() == [layer.id]
        && state.doc.is_background(layer.id)
        && state.doc.bounds().contains(at.x.floor() as i32, at.y.floor() as i32)
        && app
            .ui
            .document_windows
            .floating
            .iter()
            .any(|(group, _)| group.id != window && group.shown.or_else(|| group.documents.first().copied()).is_some_and(|doc| doc != state.doc.id))
}

/// A release is delivered to the native window that received the press. Offer it to the other
/// document's canvas before the source Move tool can commit an ordinary move.
pub(crate) fn canvas_pass(app: &mut PhotocraftApp, ctx: &egui::Context, source: CanvasHost) {
    let viewport = ctx.viewport_id();
    let Some(window) = source.window.filter(|_| viewport != egui::ViewportId::ROOT) else { return };
    let Some(document) = app.session.documents().get(source.idx).map(|state| state.doc.id) else { return };
    ctx.data_mut(|data| data.insert_temp(native_canvas_key(viewport), NativeCanvas { window, document }));
    if app.dialog_open()
        || app.session.active_index() != Some(source.idx)
        || !source.is_primary(app)
        || !ToolHost::in_gesture(ctx, source.canvas_id())
        || move_drag(app, ctx).is_none()
    {
        return;
    }
    let release = ctx.input(|input| {
        input.events.iter().find_map(|event| match event {
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, .. } => Some(*pos),
            _ => None,
        })
    });
    if let Some((dest, at)) = release.and_then(|pos| native_target(app, ctx, viewport, pos))
        && dest != source.idx
        && arm_move_transfer(app, ctx, dest)
    {
        drop(app, ctx, dest, Some(at));
        if app.session.active_index() == Some(dest) {
            app.jobs.focus = None;
        }
    }
}

/// Convert the release from its source viewport's points to the destination canvas's document coordinates.
fn native_target(app: &PhotocraftApp, ctx: &egui::Context, source: egui::ViewportId, pos: egui::Pos2) -> Option<(usize, [f64; 2])> {
    let host = WindowHost::of(ctx);
    let release_on_source_scale = || host.facts(source).map(|facts| facts.inner.min + pos.to_vec2());
    // Windows reports each viewport in its own DPI. Its system pointer is already in the
    // coordinates of the window under the cursor, including when the monitors differ.
    let desktop = if cfg!(target_os = "windows") { host.desktop_pointer().or_else(release_on_source_scale)? } else { release_on_source_scale()? };
    let viewport = host.viewport_at(desktop)?;
    if viewport == source || viewport == egui::ViewportId::ROOT {
        return None;
    }
    let canvas = ctx.data(|data| data.get_temp::<NativeCanvas>(native_canvas_key(viewport)))?;
    let (group, _) = app.ui.document_windows.floating.iter().find(|(group, _)| group.id == canvas.window)?;
    let shown = group.shown.or_else(|| group.documents.first().copied())?;
    if shown != canvas.document {
        return None;
    }
    let idx = crate::canvas::tabs::document_index(app, shown)?;
    let view = ToolHost::shown_space(ctx, CanvasHost { idx, window: Some(canvas.window) }.canvas_id())?.view;
    let local = (desktop - host.facts(viewport)?.inner.min).to_pos2();
    if !view.rect.contains(local) {
        return None;
    }
    let at = view.to_doc(local);
    Some((idx, [at.x, at.y]))
}
