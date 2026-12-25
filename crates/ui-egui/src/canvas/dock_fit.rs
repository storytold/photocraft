//! What a fit remembers of the docks over the canvas (Full Screen Mode With Menu Bar, #32065). A fit command fits into
//! the part of the canvas the docks leave bare, and the view it gave stays valid while the view stands as the fit left it:
//! the scroll clamp of a later pass (Overscroll off) reads the same bare part, so it does not slide the image back under
//! the docks. The canvas is drawn before the dock area measures the docks, so a fit made before a pass has measured them
//! is made again once it has.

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
    /// Whether a pass had measured those docks.
    known: bool,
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

/// What this pass owes the last fit of canvas `canvas`, whose docks cover `widths` now (`known`: a pass measured them).
pub(super) enum Owed {
    /// Nothing: no fit stands, or the view moved since, or the docks changed after a fit that saw them.
    Nothing,
    /// The fit stands: the pass leaves the bare part to the clamp too.
    Held,
    /// The fit was made before the docks were measured: it is asked again.
    Again(ViewRequest),
}

/// Before the canvas's pass: whether the last fit of `canvas` stands for `view`, and whether it is to be made again.
pub(super) fn before_pass(ctx: &Context, canvas: Id, view: &View, widths: (f32, f32), known: bool) -> Owed {
    let Some(fitted) = ctx.data(|d| d.get_temp::<Fits>(key()).and_then(|fits| fits.get(&canvas).copied())) else { return Owed::Nothing };
    let stands = view.zoom == fitted.zoom && view.center == fitted.center && view.rotation == fitted.rotation;
    if stands && fitted.widths == widths {
        return Owed::Held;
    }
    forget(ctx, canvas);
    if stands && known && !fitted.known { Owed::Again(fitted.request) } else { Owed::Nothing }
}

/// After the canvas's pass, which ran `ran` and left `view`: a pass that ran a fit notes the view it gave and the docks it
/// saw. The last fit of the pass is the one that stands.
pub(super) fn after_pass(ctx: &Context, canvas: Id, ran: &[ViewRequest], view: &View, widths: (f32, f32), known: bool) {
    if let Some(request) = ran.iter().rev().find(|request| fits(request.command())).copied() {
        let fitted = Fitted { zoom: view.zoom, center: view.center, rotation: view.rotation, widths, known, request };
        ctx.data_mut(|d| d.get_temp_mut_or_default::<Fits>(key()).insert(canvas, fitted));
    }
}

/// Forgets the fit of `canvas`: the docks do not lie over it, or it moved.
pub(super) fn forget(ctx: &Context, canvas: Id) {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Fits>(key()).remove(&canvas));
}
