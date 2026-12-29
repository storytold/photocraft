//! Zoom tool › Zoom All Windows.
//!
//! With the option on, a press of the Zoom tool zooms every other open document view along, as the reference
//! application does: the selected tool's, and the one Ctrl or Alt lends the selected Hand.
//! - A click, and a rectangle drag that zooms out, multiply the zoom of the other views by the pressed view's new zoom
//!   over its old one, about their own view centres, so they may land between the stops of the zoom ladder.
//! - A scrub does the same live, from the zooms before it, and a cancelled one puts them back.
//! - A zoom rectangle fills every view with its part of the document: the same share of the width and the height.
//!
//! With the option off, Shift held at a press of the selected Hand's own zoom (Ctrl or Alt) does the same.
//!
//! A view that would pass its smallest or largest zoom stops there. Documents in hidden tabs zoom too; the windows a
//! full-screen mode puts away do not.
//!
//! The tool host reports what the press did (`ToolHostResponse::zoom`). It reports nothing for a press held still, a
//! Zoom held by its own keys, the wheel and the view commands, so those zoom only their own view. This module only
//! zooms the other views, and has every floating window keep its size for these zooms.

use craft::behavior::CanvasView;
use craft::behavior::GesturePhase;
use craft::behavior::canvas::ZoomScheme;
use craft::behavior::kurbo::{Point, Size, Vec2};
use craft::ui::canvas::{CanvasSpace, ToolHost, ToolHostResponse, ViewZoom};
use egui::{Rect, vec2};

use super::document_windows::{full_screen_shows_active, host_of, keep_sizes_for_this_zoom, view_mut, view_of};
use super::scroll_all_windows::{Source, main_canvas_hidden, other_shown_views, source_key};
use crate::PhotocraftApp;
use crate::state::ViewKey;

#[cfg(test)]
#[path = "zoom_all_windows_tests.rs"]
mod zoom_all_windows_tests;

#[cfg(test)]
#[path = "zoom_all_windows_factor_tests.rs"]
mod zoom_all_windows_factor_tests;

#[cfg(test)]
#[path = "zoom_all_windows_drag_tests.rs"]
mod zoom_all_windows_drag_tests;

#[cfg(test)]
#[path = "zoom_all_windows_marquee_tests.rs"]
mod zoom_all_windows_marquee_tests;

#[cfg(test)]
#[path = "zoom_all_windows_shift_tests.rs"]
mod zoom_all_windows_shift_tests;

/// The zooms from before a scrub.
pub(crate) struct Before {
    source: f32,
    others: Vec<(ViewKey, f32)>,
}

/// The zoom a step of the Zoom tool starts from, as the tool picks it. A view command runs in the canvas before the tool,
/// so the view the app still holds from before the pass can lack a zoom the step already starts from.
#[derive(Clone, Copy, Debug)]
pub(crate) struct StepOrigin {
    pressed_at: f64,
    eased: bool,
}

impl StepOrigin {
    /// The origin of a press that began in the pass showing `space`.
    pub(crate) fn press(space: &CanvasSpace) -> Self {
        Self { pressed_at: space.target().zoom, eased: false }
    }

    /// Notes a pass of the press, its first and last included, and returns the zoom a step released in it starts from.
    /// A `click` starts from the zoom its press found, or from the canvas's target once a zoom eased during the press; a
    /// rectangle drag from the zoom shown.
    pub(crate) fn pass(&mut self, space: &CanvasSpace, click: bool) -> f64 {
        self.eased |= space.easing();
        match (click, self.eased) {
            (false, _) => space.view.zoom,
            (true, true) => space.target().zoom,
            (true, false) => self.pressed_at,
        }
    }
}

/// Zooms every other view as `response` says the press zoomed `source`, which still has its view from before this
/// pass. `before` keeps the zooms a running scrub started from, `zoomed_from` is where a step started ([`StepOrigin`]).
/// Zooms nothing unless `zoom_all`: the Zoom tool's Zoom All Windows option is on, or the press chose it with Shift.
pub(crate) fn follow(
    app: &mut PhotocraftApp,
    before: &mut Option<Before>,
    source: Source,
    response: &ToolHostResponse,
    zoomed_from: Option<f64>,
    zoom_all: bool,
) {
    end_cancelled(app, before, response);
    if response.gesture == Some(GesturePhase::Begin) {
        *before = None;
    }
    if let Some(zoom) = response.zoom.filter(|_| zoom_all) {
        keep_sizes_for_this_zoom(app);
        let device = |zoom: f64| zoom * f64::from(app.ctx().pixels_per_point());
        let (next, from) = (response.view.map(|view| device(view.zoom)), zoomed_from.map(device));
        match zoom {
            ViewZoom::Scrub => {
                // The first report comes with the zoom still unchanged.
                if before.is_none() {
                    *before = zooms(app, source);
                }
                if let (Some(before), Some(next)) = (before.as_ref(), next) {
                    scale(app, before, next, false);
                }
            }
            ViewZoom::Step { .. } => {
                if let (Some(mut before), Some(next)) = (zooms(app, source), next) {
                    before.source = from.map_or(before.source, |from| from as f32);
                    scale(app, &before, next, app.session.prefs().general.animated_zoom);
                }
            }
            ViewZoom::Rectangle { center, size, fill, .. } => frame(app, source, center, size, fill),
            _ => {}
        }
    }
    if response.gesture == Some(GesturePhase::Commit) {
        *before = None;
    }
}

/// Puts the other views back to their zooms from `before` a scrub that `response` says was cancelled.
pub(crate) fn end_cancelled(app: &mut PhotocraftApp, before: &mut Option<Before>, response: &ToolHostResponse) {
    if !(response.cancelled || response.gesture == Some(GesturePhase::Cancel)) {
        return;
    }
    let Some(before) = before.take() else { return };
    keep_sizes_for_this_zoom(app);
    for (key, zoom) in before.others {
        set_zoom(app, key, zoom, false);
    }
}

/// The views that follow a zoom of `source`: the other shown ones, and those in hidden tabs. A view in a hidden tab
/// that still waits for its first canvas pass has no zoom yet: it opens on its fit.
pub(super) fn other_views(app: &mut PhotocraftApp, source: Source) -> Vec<ViewKey> {
    let mut others = other_shown_views(app, source);
    // Home or an open-file card hides the docked views as another tab does.
    let mut tabs: Vec<ViewKey> = super::tabs::docked_view_keys(app).into_iter().map(|(_, key)| key).collect();
    if !full_screen_shows_active(app) {
        tabs.extend(app.ui.document_windows.floating.iter().flat_map(|(group, _)| group.documents.iter().copied()));
    }
    let source = source_key(app, source);
    for key in tabs {
        if source != Some(key) && !others.contains(&key) && view_of(app, key).is_some_and(|view| view.pending.is_empty()) {
            others.push(key);
        }
    }
    others
}

/// The zooms of `source` and of the views that follow it now.
fn zooms(app: &mut PhotocraftApp, source: Source) -> Option<Before> {
    let others = other_views(app, source);
    let zoom = |key| view_of(app, key).map(|view| view.zoom);
    let source = source_key(app, source).and_then(zoom)?;
    Some(Before { source, others: others.into_iter().filter_map(|key| Some((key, zoom(key)?))).collect() })
}

/// Zooms the views of `before` by the factor that takes its source to `next`, each about its own centre.
fn scale(app: &mut PhotocraftApp, before: &Before, next: f64, animated: bool) {
    let factor = next / f64::from(before.source);
    for &(key, zoom) in &before.others {
        let Some(size) = document_size(app, key) else { continue };
        set_zoom(app, key, ZoomScheme::PHOTOSHOP.clamp(f64::from(zoom) * factor, size) as f32, animated);
    }
}

/// Shows in every other view the part of its document that the zoom rectangle, `size` along the screen's axes around
/// `center` in the document of `source`, framed there: it `fill`s the view or fits in it.
fn frame(app: &mut PhotocraftApp, source: Source, center: Point, size: Size, fill: bool) {
    let Some(source_view) = source_key(app, source) else { return };
    let (Some(from), Some(pressed)) = (document_size(app, source_view), unit_view(app, source_view).map(|(view, _)| view)) else { return };
    // The sides come as lengths in the document: only their directions still go through the pressed view.
    let sides = [pressed.unmap_vec(vec2(1.0, 0.0)).normalize() * size.width, pressed.unmap_vec(vec2(0.0, 1.0)).normalize() * size.height];
    for key in other_views(app, source) {
        let (Some(document), Some((view, ppp))) = (document_size(app, key), unit_view(app, key)) else { continue };
        let (wide, high) = (document.width / from.width, document.height / from.height);
        let zoom = framing(&view, sides.map(|side| Vec2::new(side.x * wide, side.y * high)), fill) * f64::from(ppp);
        let center = [(center.x * wide) as f32, (center.y * high) as f32];
        if !(zoom.is_finite() && center[0].is_finite() && center[1].is_finite()) {
            continue;
        }
        // The centre can move at an unchanged zoom, which `set_zoom` leaves alone.
        if let Some(view) = view_mut(app, key) {
            view.clear_pending();
            view.request_zoom_jump();
            view.center = center;
            craft::ui::runtime::frame::request_repaint(app.ctx());
        }
        set_zoom(app, key, ZoomScheme::PHOTOSHOP.clamp(zoom, document) as f32, false);
    }
}

/// The view `key` at one point per document unit, turned, mirrored and stretched as it is shown, and the device pixels
/// per point of its canvas.
fn unit_view(app: &PhotocraftApp, key: ViewKey) -> Option<(CanvasView, f32)> {
    let (rect, ppp) = canvas_rect(app, key);
    let options = &app.ui.view;
    let shown = view_of(app, key)?;
    let mut view = shown.canvas_view(rect, 1.0, shown.flip_horizontal, options.display_aspect());
    view.zoom = 1.0;
    Some((view, ppp))
}

/// How far `view`, at one point per document unit, zooms to show the part of its document with these `sides` about its
/// centre: all of it, or as much as `fill`s the view. The views can be turned differently, so the part may be tilted.
fn framing(view: &CanvasView, sides: [Vec2; 2], fill: bool) -> f64 {
    let (width, height) = (f64::from(view.rect.width()), f64::from(view.rect.height()));
    let [a, b] = sides.map(|side| view.map_vec(side)).map(|side| Vec2::new(f64::from(side.x), f64::from(side.y)));
    if fill {
        // Every corner of the view lies between the part's opposite sides.
        let area = a.cross(b).abs();
        ((width * b.y).abs() + (height * b.x).abs()).max((width * a.y).abs() + (height * a.x).abs()) / area
    } else {
        (width / (a.x.abs() + b.x.abs())).min(height / (a.y.abs() + b.y.abs()))
    }
}

/// Gives the view `key` the `zoom`, at once or eased as a zoom step.
fn set_zoom(app: &mut PhotocraftApp, key: ViewKey, zoom: f32, animated: bool) {
    // A hidden view would only ease once it is shown.
    let shown = host_of(app, key).is_some_and(|host| host.window.is_some() || !main_canvas_hidden(app));
    let Some(view) = view_mut(app, key) else { return };
    if !(zoom.is_finite() && zoom > 0.0) || zoom == view.zoom {
        return;
    }
    view.clear_pending();
    if animated && shown {
        view.request_zoom_animation(true);
    } else {
        view.request_zoom_jump();
    }
    view.zoom = zoom;
    // Its canvas may already have drawn in this pass.
    craft::ui::runtime::frame::request_repaint(app.ctx());
}

/// The size of the document `key` shows.
pub(crate) fn document_size(app: &PhotocraftApp, key: ViewKey) -> Option<Size> {
    let state = app.session.documents().get(super::tabs::document_index(app, key.doc)?)?;
    Some(Size::new(f64::from(state.doc.size.width), f64::from(state.doc.size.height)))
}

/// The canvas the view `key` has, or gets once its tab is chosen: the canvas of the view its tab group shows. With its
/// device pixels per point, as a document window can be on a display with another scale.
fn canvas_rect(app: &PhotocraftApp, key: ViewKey) -> (Rect, f32) {
    let windows = &app.ui.document_windows;
    let group = windows.docked.iter().chain(windows.floating.iter().map(|(group, _)| group)).find(|group| group.documents.contains(&key));
    [Some(key), group.and_then(|group| group.shown), super::tabs::main_canvas_key(app)]
        .into_iter()
        .flatten()
        .find_map(|key| ToolHost::shown_space(app.ctx(), host_of(app, key)?.canvas_id()))
        .map_or((app.last_canvas_rect, app.ppp), |space| (space.view.rect, space.pixels_per_point))
}
