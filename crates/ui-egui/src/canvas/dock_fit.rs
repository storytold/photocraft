//! What a fit remembers of the docks over the canvas (Full Screen Mode With Menu Bar, #32065). A fit command fits into
//! the part of the canvas the docks leave bare, and the view it gave stays valid while the view stands as the fit left it:
//! the scroll clamp of a later pass (Overscroll off) reads the same bare part, so it does not slide the image back under
//! the docks, even when the docks change later. The canvas is drawn before the dock area measures the docks, so a fit made
//! in a pass whose end measured other docks than it drew with is made again.

use std::collections::HashMap;

use craft::ui::canvas::{ViewCommands, ViewRequest};
use egui::{Context, Id};

use super::View;

/// The view a fit gave and the docks it fitted around.
#[derive(Clone, Copy)]
struct Fitted {
    zoom: f32,
    center: [f32; 2],
    rotation: f32,
    /// How much of the canvas the docks covered at the left and the right edge, as the fit saw it.
    widths: (f32, f32),
    /// The dock pass the fit was made in ([`crate::panels::DockModel::over_canvas_pass`]).
    pass: u64,
    /// The fit command, as it was asked.
    request: ViewRequest,
}

/// The fits still followed, by the key of the document's canvas.
type Fits = HashMap<Id, Fitted>;

fn key() -> Id {
    Id::unique("photocraft dock fits")
}

/// Whether `command` fits or fills the view to the document, its artboard or its layers: the ones that read
/// `ViewTarget::covered` to leave the chrome's part bare.
pub(super) fn fits(command: ViewCommands) -> bool {
    matches!(command, ViewCommands::FitOnScreen | ViewCommands::FillScreen | ViewCommands::FitArtboard | ViewCommands::FitLayers)
}

/// What this pass owes the last fit of a canvas.
pub(super) enum Owed {
    /// Nothing: no fit stands, or the view moved since.
    Nothing,
    /// The fit stands, with the docks it saw (which may differ from the docks now: the view stays where the fit put it,
    /// so the clamp of this pass leaves it that part bare): the pass keeps those widths in the covered edges.
    Held((f32, f32)),
    /// The fit was made with the rects of the docks before the pass that measured them changed: it is asked again.
    Again(ViewRequest),
}

/// Before the canvas's pass: whether the last fit of `canvas` stands for `view`, and whether it is to be made again.
/// `widths`: what the docks cover now. `changed`: the dock pass whose end measured different rects than the ones it drew
/// the canvas with ([`crate::panels::DockModel::over_canvas_changed`]). A fit made in that very pass used the old rects;
/// a change in a later pass moves no fit, which stays as it was made.
pub(super) fn before_pass(ctx: &Context, canvas: Id, view: &View, widths: (f32, f32), changed: Option<u64>) -> Owed {
    let Some(fitted) = ctx.data(|d| d.get_temp::<Fits>(key()).and_then(|fits| fits.get(&canvas).copied())) else { return Owed::Nothing };
    let stands = view.zoom == fitted.zoom && view.center == fitted.center && view.rotation == fitted.rotation;
    if !stands {
        forget(ctx, canvas);
        return Owed::Nothing;
    }
    if changed == Some(fitted.pass) && fitted.widths != widths {
        forget(ctx, canvas);
        return Owed::Again(fitted.request);
    }
    Owed::Held(fitted.widths)
}

/// After the canvas's pass, which ran `ran` and left `view`, in dock pass `pass`: a pass whose last request is a fit notes
/// the view it gave and the docks it saw. A pass whose last request is another view command replaces the fit: it is
/// forgotten.
pub(super) fn after_pass(ctx: &Context, canvas: Id, ran: &[ViewRequest], view: &View, widths: (f32, f32), pass: u64) {
    match ran.last() {
        Some(request) if fits(request.command()) => {
            let fitted = Fitted { zoom: view.zoom, center: view.center, rotation: view.rotation, widths, pass, request: *request };
            ctx.data_mut(|d| d.get_temp_mut_or_default::<Fits>(key()).insert(canvas, fitted));
        }
        Some(_) => forget(ctx, canvas),
        None => {}
    }
}

/// Forgets the fit of `canvas`: the docks do not lie over it, or it moved.
pub(super) fn forget(ctx: &Context, canvas: Id) {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Fits>(key()).remove(&canvas));
}
