//! A new document's first fit, made again while its canvas settles (#24491). The first pass that draws a document's
//! canvas fits it (`ViewRequest::Open`), but at startup the window can still change size or scale after that pass: a
//! maximized window with the system title bar settles a few frames later (#24493). Until the user changes the view or
//! works in the window, a canvas of another size or scale fits the document again.

use craft::ui::canvas::ViewRequest;
use egui::{Context, Event, Id, InputState, Vec2};

use super::View;

#[cfg(test)]
#[path = "open_fit_settle_tests.rs"]
mod open_fit_settle_tests;

/// The canvas an open fit was made for, and the view it gave.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fitted {
    size: Vec2,
    ppp: f32,
    zoom: f32,
    center: [f32; 2],
    rotation: f32,
}

fn key(canvas: Id) -> Id {
    canvas.with("open fit")
}

/// Before the canvas's pass: asks `view` to fit again when its canvas now has another size or scale than its open fit
/// was made for, and forgets that fit once the view moved or the user pressed a key, a button or scrolled.
pub(super) fn before_pass(ctx: &Context, canvas: Id, view: &mut View, size: Vec2, ppp: f32) {
    let Some(fitted) = ctx.data(|d| d.get_temp::<Fitted>(key(canvas))) else { return };
    let kept = view.pending.is_empty() && view.zoom == fitted.zoom && view.center == fitted.center && view.rotation == fitted.rotation;
    if !kept || ctx.input(used) {
        ctx.data_mut(|d| d.remove::<Fitted>(key(canvas)));
    } else if (size - fitted.size).abs().max_elem() >= 0.5 || ppp != fitted.ppp {
        view.pending.push(ViewRequest::Open);
    }
}

/// After the canvas's pass ran `ran`: a pass whose last request was the open fit notes the canvas and the view it gave.
pub(super) fn after_pass(ctx: &Context, canvas: Id, ran: &[ViewRequest], view: &View, size: Vec2, ppp: f32) {
    if ran.last() == Some(&ViewRequest::Open) {
        let fitted = Fitted { size, ppp, zoom: view.zoom, center: view.center, rotation: view.rotation };
        ctx.data_mut(|d| d.insert_temp(key(canvas), fitted));
    }
}

/// Whether this pass's input is the user's work: a key, a button press, a scroll or a pinch.
fn used(input: &InputState) -> bool {
    input.events.iter().any(|event| {
        matches!(
            event,
            Event::Key { pressed: true, .. } | Event::PointerButton { pressed: true, .. } | Event::Text(_) | Event::MouseWheel { .. } | Event::Zoom(_)
        )
    })
}
