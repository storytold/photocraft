//! A new document's first fit, made again while its window settles (#24491). The first pass that draws a document's
//! canvas fits it (`ViewRequest::Open`), but at startup the window can still change size or scale after that pass: a
//! maximized window with the system title bar settles a few frames later (#24493). Until the user changes the view or
//! works in the window, a window of another size or scale fits the document again in the canvas it now has. A canvas
//! that changes size in a window that keeps its size (Window › Arrange, a panel docked beside it) keeps its zoom, except
//! in the frame the fit ran in: a pass egui runs again (the docked toolbar taking another column count for the new
//! window size) shows the canvas the fit was meant for.

use std::collections::HashMap;

use craft::ui::canvas::ViewRequest;
use egui::{Context, Event, Id, InputState, Vec2};

use super::View;

#[cfg(test)]
#[path = "open_fit_settle_tests.rs"]
mod open_fit_settle_tests;

/// The window and canvas an open fit was made in, the frame it ran in, and the view it gave.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fitted {
    window: Vec2,
    canvas: Vec2,
    frame: u64,
    ppp: f32,
    zoom: f32,
    center: [f32; 2],
    rotation: f32,
}

/// The open fits still followed, by the key of their document's canvas: one map, so input anywhere in the window drops them all.
type Fits = HashMap<Id, Fitted>;

fn key() -> Id {
    Id::unique("photocraft open fits")
}

fn get(ctx: &Context, canvas: Id) -> Option<Fitted> {
    ctx.data(|d| d.get_temp::<Fits>(key()).and_then(|fits| fits.get(&canvas).copied()))
}

/// Every pass, before any canvas: input anywhere in the window (a panel, a menu, a dialog) ends every open fit, also
/// those of canvases this pass replays without running them.
pub(crate) fn each_pass(ctx: &Context) {
    if user_input(ctx) {
        ctx.data_mut(|d| d.remove::<Fits>(key()));
    }
}

/// Before the canvas's pass over a canvas of `size` points: asks `view` to fit again when its window now has another
/// size or scale than its open fit was made in, or its canvas another size in the frame the fit ran in, and forgets
/// that fit once the view moved or the user pressed a key, a button or scrolled.
pub(super) fn before_pass(ctx: &Context, canvas: Id, view: &mut View, size: Vec2, ppp: f32) {
    let Some(fitted) = get(ctx, canvas) else { return };
    let kept = view.pending.is_empty() && view.zoom == fitted.zoom && view.center == fitted.center && view.rotation == fitted.rotation;
    if !kept || user_input(ctx) {
        ctx.data_mut(|d| d.get_temp_mut_or_default::<Fits>(key()).remove(&canvas));
    } else if moved(window(ctx), fitted.window) || ppp != fitted.ppp || (fitted.frame == ctx.cumulative_frame_nr() && moved(size, fitted.canvas)) {
        view.pending.push(ViewRequest::Open);
    }
}

/// After the canvas's pass over a canvas of `size` points ran `ran`: a pass whose last request was the open fit notes
/// the window, the canvas and the view it gave, unless the user already worked in the window in that pass.
pub(super) fn after_pass(ctx: &Context, canvas: Id, ran: &[ViewRequest], view: &View, size: Vec2, ppp: f32) {
    if ran.last() == Some(&ViewRequest::Open) && !user_input(ctx) {
        let fitted =
            Fitted { window: window(ctx), canvas: size, frame: ctx.cumulative_frame_nr(), ppp, zoom: view.zoom, center: view.center, rotation: view.rotation };
        ctx.data_mut(|d| d.get_temp_mut_or_default::<Fits>(key()).insert(canvas, fitted));
    }
}

/// Whether a size moved by half a point or more.
fn moved(now: Vec2, was: Vec2) -> bool {
    (now - was).abs().max_elem() >= 0.5
}

/// The size of the window the canvas shows in, in points.
fn window(ctx: &Context) -> Vec2 {
    ctx.viewport_rect().size()
}

/// Whether this pass's input is the user's work, a key the runtime routed before egui read its input (a bare Tab) included.
fn user_input(ctx: &Context) -> bool {
    let keyed = craft::ui::runtime::keys::keyed(ctx);
    ctx.input(|input| used(keyed, input))
}

/// Whether this pass's raw input is the user's work: a key, a clipboard key, a button press, a scroll or a pinch. Reads the pass's raw
/// events, which keep a key a shortcut consumed before the canvas ran (Enter closing the gradient picker).
fn used(keyed: bool, input: &InputState) -> bool {
    keyed
        || input.raw.events.iter().any(|event| {
            matches!(
                event,
                Event::Key { pressed: true, .. }
                    | Event::PointerButton { pressed: true, .. }
                    | Event::Text(_)
                    | Event::MouseWheel { .. }
                    | Event::Zoom(_)
                    | Event::Copy
                    | Event::Cut
                    | Event::Paste(_)
                    | Event::PasteImage(_)
            )
        })
}
