//! Zoom tool › Zoom All Windows.
//!
//! With the option on, a click of the selected Zoom tool multiplies the zoom of every other shown
//! document view by the clicked view's new zoom over its old one, about its own view centre, as the
//! reference application does; Alt+click zooms them all out. The other views may land between the
//! stops of the zoom ladder. The clicked view steps to its own next stop, about the clicked point,
//! in the tool itself. A view that would pass its smallest or largest zoom stops there. Documents in
//! hidden tabs keep their views.
//!
//! The tool host reports the click with its direction (`ToolHostResponse::zoom_step`) only for a
//! discrete click of the selected Zoom tool: a marquee or scrubby drag, the momentary and held
//! (temporary) Zoom, the wheel and the view commands do not report one, so they zoom only their own
//! view. This module zooms the other views, and has every floating window keep its size for that click's zoom.

use craft::behavior::canvas::{CanvasView, ZoomScheme};
use craft::behavior::kurbo::Size;

use super::document_windows::view_of;
use super::scroll_all_windows::{Source, each_other_view, source_key};
use crate::PhotocraftApp;

#[cfg(test)]
#[path = "zoom_all_windows_tests.rs"]
mod zoom_all_windows_tests;

#[cfg(test)]
#[path = "zoom_all_windows_factor_tests.rs"]
mod zoom_all_windows_factor_tests;

/// Zooms every shown view except `source` by the factor the click zooms `source` itself, about its own centre. `next`
/// is the view the click gives `source`. `eased_from` is the zoom the click stepped from when a zoom eased in the
/// click's pass (the canvas's target, which holds a view command of that same pass); then the click steps from that
/// target, and the factor is measured from it, so the command's zoom stays in its own view. Without an ease the click
/// steps from the view the app still has, from before the pass. Does nothing unless the Zoom tool's Zoom All Windows
/// option is on.
pub fn follow(app: &mut PhotocraftApp, source: Source, eased_from: Option<f64>, next: CanvasView) {
    if !app.ui.tool_options.zoom_all_windows {
        return;
    }
    super::document_windows::keep_sizes_for_this_zoom(app);
    let Some(before) = source_key(app, source).and_then(|key| view_of(app, key)) else { return };
    let factor = match eased_from {
        Some(from) if from.is_finite() && from > 0.0 => next.zoom / from,
        _ => next.zoom * f64::from(app.ctx().pixels_per_point()) / f64::from(before.zoom),
    };
    let animated_zoom = app.session.prefs().general.animated_zoom;
    // A view not drawn yet has no `doc_size`, so the size comes from the document.
    let sizes: Vec<[u32; 2]> = app.session.documents().iter().map(|d| [d.doc.size.width, d.doc.size.height]).collect();
    each_other_view(app, source, |doc, v| {
        let [w, h] = doc.and_then(|d| sizes.get(d).copied()).unwrap_or(v.doc_size);
        let size = Size::new(f64::from(w), f64::from(h));
        let zoom = ZoomScheme::PHOTOSHOP.clamp(f64::from(v.zoom) * factor, size) as f32;
        if zoom.is_finite() && zoom > 0.0 && zoom != v.zoom {
            v.clear_pending();
            v.request_zoom_animation(animated_zoom);
            v.zoom = zoom;
        }
    });
}
