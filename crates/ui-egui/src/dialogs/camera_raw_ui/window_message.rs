//! Messages in RAW Develop's own window (#28703): the main window's status line, where the app's other messages go, lies
//! behind it.

use std::time::Duration;

use craft::ui::runtime::access::{Politeness, announce};
use craft::ui::runtime::env::Label;

use super::{PhotocraftApp, hosted_mut};

/// How long a message stays, unless another photo is shown first.
const SHOWN_FOR: Duration = Duration::from_secs(10);

/// The app-memory slot of the time in seconds at which the message goes.
fn until() -> egui::Id {
    egui::Id::unique("camera-raw-message-until")
}

/// Shows `message` in the main window's status line and, while RAW Develop is open, in its window, where it is also
/// announced.
pub(super) fn tell(app: &mut PhotocraftApp, message: String, error: bool) {
    let ctx = app.ctx().clone();
    if let Some(hosted) = hosted_mut(app) {
        hosted.workspace_mut().status(Some(Label::from(message.clone())));
        announce(&ctx, message.clone(), if error { Politeness::Assertive } else { Politeness::Polite });
        expire(&ctx);
    }
    app.ui.status = message;
    app.ui.status_error = error;
}

/// The message the window shows from now on goes after a while.
pub(super) fn expire(ctx: &egui::Context) {
    let now = ctx.input(|input| input.time);
    ctx.data_mut(|data| data.insert_temp(until(), now + SHOWN_FOR.as_secs_f64()));
    ctx.request_repaint_after(SHOWN_FOR);
}

/// Takes the message off the window: now, or (`due`) only once its time is up. The time starts over while the preview
/// develops, as its progress shows in place of the message.
pub(super) fn clear(app: &mut PhotocraftApp, ctx: &egui::Context, due: bool) {
    let Some(time) = ctx.data(|data| data.get_temp::<f64>(until())) else { return };
    if due && app.raw.as_ref().is_some_and(|session| session.source.pending()) {
        expire(ctx);
        return;
    }
    let left = time - ctx.input(|input| input.time);
    if due && left > 0.0 {
        ctx.request_repaint_after(Duration::try_from_secs_f64(left).unwrap_or(SHOWN_FOR));
        return;
    }
    ctx.data_mut(|data| data.remove_temp::<f64>(until()));
    if let Some(hosted) = hosted_mut(app) {
        hosted.workspace_mut().status(None);
    }
}
