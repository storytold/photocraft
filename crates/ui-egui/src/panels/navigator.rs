//! The Navigator panel: the framework's `NavigatorPanel` bound to the active document's main canvas view,
//! with the document's picture in its preview box.

use craft::behavior::GesturePhase;
use craft::behavior::kurbo::Size;
use craft::theme::variant::Tone;
use craft::ui::canvas::{AppPaint, NavigatorPreview, easing_view};
use craft::ui::contract::{Bind, Show as _};
use craft::ui::notices::{Notice, NoticeLayout};
use craft::ui::patterns::canvas::NavigatorPanel;
use craft::ui::primitives::ContentPainterCx;
use egui::{Pos2, Rect, pos2};

use super::PhotocraftApp;
use crate::canvas::document_display;

pub(super) fn navigator(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let Some(idx) = app.session.active_index() else {
        let _ = Notice::new(Tone::Neutral, tl!("No document")).layout(NoticeLayout::Centred).show(ui);
        return;
    };
    // The canvas as its last pass showed it, the eased camera of an Animated Zoom included.
    let Some(displayed) = document_display::active_view(app) else { return };
    let mut view = displayed;
    let size = app.session.documents()[idx].doc.size;
    let document = Size::new(f64::from(size.width), f64::from(size.height));
    let navigation = document_display::navigation(app);
    let animated_zoom = app.session.prefs().general.animated_zoom;
    let out = {
        let paint = AppPaint::new(|painter: &ContentPainterCx<'_>, rect: Rect| picture(app, &ctx, idx, painter, rect));
        NavigatorPanel::new(tl!("Navigator"), Bind::bound(&mut view), document).navigation(navigation).preview(NavigatorPreview::Paint(paint)).show(ui)
    };
    // A landed edit takes precedence over freezing a gesture that opened without a value.
    if let Some(edit) = out.view.iter().rfind(|edit| edit.landed().is_some()) {
        let ppp = app.canvas_ppp();
        let target = app.ui.views.get_mut(idx);
        if let Some(target) = target {
            let zoom = (view.zoom * f64::from(ppp)) as f32;
            if (zoom - target.zoom).abs() > target.zoom.abs() * 1e-5 {
                // The held slider reads the displayed zoom each pass. Feeding an eased intermediate
                // value back instead of its last proposal would cancel the gesture.
                if edit.id().is_some() {
                    target.request_zoom_jump();
                } else {
                    target.request_zoom_animation(animated_zoom);
                }
            }
            target.set_from(&view, ppp);
            target.clear_pending();
        }
    } else if out.view.iter().any(|edit| edit.phase() == Some(GesturePhase::Begin))
        && easing_view(&ctx, document_display::CanvasHost::primary(app, idx).canvas_id()).is_some()
    {
        // The preview drag keeps the camera from its press. Stop the ease at that camera so the
        // first movement only pans it. A Begin with no proposal supplies no new slider value.
        let ppp = app.canvas_ppp();
        if let Some(target) = app.ui.views.get_mut(idx) {
            target.set_from(&displayed, ppp);
            target.request_zoom_jump();
        }
    }
    crate::chrome_ui::zoom_alert(app, out.invalid_zoom);
}

/// The document's picture in the preview box `rect`: the GPU canvas's own texture at this size while the
/// canvas is on the GPU (#4518), the checkerboard while that texture is not ready, else the CPU thumbnail.
fn picture(app: &mut PhotocraftApp, ctx: &egui::Context, idx: usize, painter: &ContentPainterCx<'_>, rect: Rect) {
    if let Some(params) = crate::canvas::navigator_gpu_view(app, idx, rect, ctx) {
        crate::gpu_canvas::GpuCanvas::paint(&painter.painter, rect, params);
        return;
    }
    painter.checker(rect);
    if crate::canvas::navigator_waits_for_gpu(app, idx, ctx) {
        return;
    }
    if let Some(texture) = crate::canvas::navigator_texture(app, ctx, idx) {
        painter.picture(texture, rect, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), 0.0);
    }
}

#[cfg(test)]
mod tests;
