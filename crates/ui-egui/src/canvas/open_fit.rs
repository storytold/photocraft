//! A new document's first fit, made again while its window settles (#24491). The first pass that draws a document's
//! canvas fits it (`ViewRequest::Open`), but at startup the window can still change size or scale after that pass: a
//! maximized window with the system title bar settles a few frames later (#24493). Until the user changes the view or
//! works in the window, a window of another size or scale fits the document again in the canvas it now has. A canvas
//! that changes size in a window that keeps its size (Window › Arrange, a panel docked beside it) keeps its zoom.

use craft::ui::canvas::ViewRequest;
use egui::{Context, Event, Id, InputState, Vec2};

use super::View;

#[cfg(test)]
#[path = "open_fit_settle_tests.rs"]
mod open_fit_settle_tests;

/// The window an open fit was made in, and the view it gave.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fitted {
    window: Vec2,
    ppp: f32,
    zoom: f32,
    center: [f32; 2],
    rotation: f32,
}

fn key(canvas: Id) -> Id {
    canvas.with("open fit")
}

/// Before the canvas's pass: asks `view` to fit again when its window now has another size or scale than its open fit
/// was made in, and forgets that fit once the view moved or the user pressed a key, a button or scrolled.
pub(super) fn before_pass(ctx: &Context, canvas: Id, view: &mut View, ppp: f32) {
    let Some(fitted) = ctx.data(|d| d.get_temp::<Fitted>(key(canvas))) else { return };
    let kept = view.pending.is_empty() && view.zoom == fitted.zoom && view.center == fitted.center && view.rotation == fitted.rotation;
    if !kept || ctx.input(used) {
        ctx.data_mut(|d| d.remove::<Fitted>(key(canvas)));
    } else if (window(ctx) - fitted.window).abs().max_elem() >= 0.5 || ppp != fitted.ppp {
        view.pending.push(ViewRequest::Open);
    }
}

/// After the canvas's pass ran `ran`: a pass whose last request was the open fit notes the window and the view it gave,
/// unless the user already worked in the window in that pass.
pub(super) fn after_pass(ctx: &Context, canvas: Id, ran: &[ViewRequest], view: &View, ppp: f32) {
    if ran.last() == Some(&ViewRequest::Open) && !ctx.input(used) {
        let fitted = Fitted { window: window(ctx), ppp, zoom: view.zoom, center: view.center, rotation: view.rotation };
        ctx.data_mut(|d| d.insert_temp(key(canvas), fitted));
    }
}

/// The size of the window the canvas shows in, in points.
fn window(ctx: &Context) -> Vec2 {
    ctx.viewport_rect().size()
}

/// Whether this pass's input is the user's work: a key, a button press, a scroll or a pinch. Reads the pass's raw
/// events, which keep a key a shortcut consumed before the canvas ran (Enter closing the gradient picker).
fn used(input: &InputState) -> bool {
    input.raw.events.iter().any(|event| {
        matches!(
            event,
            Event::Key { pressed: true, .. } | Event::PointerButton { pressed: true, .. } | Event::Text(_) | Event::MouseWheel { .. } | Event::Zoom(_)
        )
    })
}
