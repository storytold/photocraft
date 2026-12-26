//! PhotoCraft's driver over its one framework [`ScreenPick`]: every screen colour pick, from the
//! Color Picker dialog and from colour popovers, runs through these functions. The capture, the
//! capture windows, the loupe and the pixel mapping are the framework's
//! (`craft::color_ui::ui::{ScreenPick, ScreenColorPicker}`).
//!
//! Two things the framework's pick does not report are followed here ([`Watch`]): whether Alt was held as the
//! pick's button went down, for a pick that asks ([`take_picked`]), and which of the app's windows had the keyboard
//! before the capture windows took it, so it gets the keyboard back when they close.
use crate::PhotocraftApp;
use craft::color_ui::ui::{ScreenColorPicker, ScreenPickGesture, ScreenPickerWords};
use craft::theme::Srgba;
use craft::ui::runtime::env::Env;
use craft::ui::runtime::windows::{WindowAction, WindowHost};
use egui::{Context, ViewportId};
use photocraft_engine::color_cmds::ColorExt;
use std::hash::{Hash, Hasher};

/// What a pick belongs to: the active document, its active layer and the top dialog. A pick whose
/// target changes before it ends is cancelled, and a colour it left is dropped.
fn target_hash(app: &PhotocraftApp) -> u64 {
    let active = app.session.active();
    let target = (active.map(|s| s.doc.id), active.and_then(|s| s.active_layer), app.framework.dialogs.stack().top());
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    target.hash(&mut hasher);
    hasher.finish()
}

/// What the driver follows of a pick from the pass that first sees it to the pass that sees it ended.
#[derive(Default)]
pub(crate) struct Watch {
    /// The app window that had the keyboard when the pick was first seen; `None` with no pick.
    key_before: Option<ViewportId>,
    /// Each window's pass count at the last look ([`pressed_alt`]).
    looked: Vec<(ViewportId, u64)>,
    /// Alt at the last press of the primary button in a window of the app since.
    alt: Option<bool>,
    /// The `alt` of the pick that ended last.
    picked_alt: bool,
}

impl Watch {
    /// The watch of a pick first seen now: presses up to here are not its click.
    fn start(ctx: &Context) -> Watch {
        let mut watch = Watch { key_before: Some(key_window(ctx).unwrap_or(ViewportId::ROOT)), ..Watch::default() };
        pressed_alt(ctx, &mut watch.looked);
        watch
    }
}

/// The app window the operating system reports the keyboard in, the main window first; `None` when it is in none.
fn key_window(ctx: &Context) -> Option<ViewportId> {
    ctx.input(|input| input.raw.viewports.iter().filter(|(_, info)| info.focused == Some(true)).map(|(id, _)| *id).min_by_key(|id| *id != ViewportId::ROOT))
}

/// Whether Alt was held at a press of the primary button since the last look, in any window of the app; `None`
/// without a press. Only the window that took the press is read, in the pass of the press: the other windows'
/// modifiers can be old (the main window loses the keyboard to the capture windows, perhaps with the Alt of the
/// pick's own shortcut still down). A window that ran no pass since the last look still holds its last input, so it
/// is not read again. The Alt is the press event's own: the pass's modifiers are those after its last event, and Alt
/// can come up in the same pass as the press.
fn pressed_alt(ctx: &Context, looked: &mut Vec<(ViewportId, u64)>) -> Option<bool> {
    let windows: Vec<ViewportId> = ctx.input(|input| input.raw.viewports.keys().copied().collect());
    let now: Vec<(ViewportId, u64)> = windows.into_iter().map(|window| (window, ctx.cumulative_pass_nr_for(window))).collect();
    let press_alt = |event: &egui::Event| match event {
        egui::Event::PointerButton { button: egui::PointerButton::Primary, pressed: true, modifiers, .. } => Some(modifiers.alt),
        _ => None,
    };
    let alt = now.iter().filter(|at| !looked.contains(at)).find_map(|(window, _)| ctx.input_for(*window, |input| input.events.iter().find_map(press_alt)));
    *looked = now;
    alt
}

/// Follows the pick, once per pass after the capture windows ran ([`show`]).
///
/// - The Alt held as the primary button goes down goes with the pick, whatever the key does by the release.
/// - The capture windows take the keyboard, and closing them does not give it back on macOS, which leaves no key
///   window: keys go nowhere until a click. So when the pick ends with the keyboard in another window of the app
///   than before, the window that had it is focused again, pick or cancel alike. A pick with no capture windows (the
///   browser's or the desktop portal's own picker) moves no keyboard between the app's windows, and no focus is
///   asked for.
fn follow(app: &mut PhotocraftApp, ctx: &Context) {
    let busy = app.screen_pick.busy();
    let Some(key_before) = app.screen_watch.key_before else {
        if busy {
            app.screen_watch = Watch::start(ctx);
        }
        return;
    };
    if let Some(alt) = pressed_alt(ctx, &mut app.screen_watch.looked) {
        app.screen_watch.alt = Some(alt);
    }
    if busy {
        return;
    }
    let ended = std::mem::take(&mut app.screen_watch);
    app.screen_watch.picked_alt = ended.alt.unwrap_or(false);
    if key_window(ctx).is_some_and(|key| key != key_before) {
        // A window that closed meanwhile (a popover's) leaves the main window to take it.
        let back = if ended.looked.iter().any(|(window, _)| *window == key_before) { key_before } else { ViewportId::ROOT };
        WindowHost::of(ctx).act(back, WindowAction::Focus);
    }
}

/// Runs the pick for one pass, before the shortcuts: starts a requested capture (the test source
/// in `services.screen_capture`, else the platform capture) and settles a finished one. Returns
/// whether a pick is still running.
pub fn tick(app: &mut PhotocraftApp, ctx: &Context) -> bool {
    let target = target_hash(app);
    match &app.services.screen_capture {
        Some(make) => app.screen_pick.tick_with(ctx, target, &|| make()),
        None => app.screen_pick.tick(ctx, target),
    }
    busy(app)
}

/// Follows the picker button's press for `owner` (a dialog id, a popover id): a click starts a
/// capture; a held drag inside the app's windows returns the live sample under the pointer.
pub fn hold(app: &mut PhotocraftApp, ctx: &Context, owner: impl Hash, gesture: ScreenPickGesture) -> Option<Srgba> {
    app.screen_pick.hold(ctx, owner, gesture)
}

/// Asks for a pick for `owner` with no picker button (a command): the next [`tick`] starts the capture, and the
/// colour waits for [`take_picked`]. False while another pick runs or waits.
pub fn request(app: &mut PhotocraftApp, ctx: &Context, owner: impl Hash) -> bool {
    if busy(app) {
        return false;
    }
    app.screen_pick.start(owner);
    app.screen_watch = Watch::start(ctx);
    ctx.request_repaint();
    true
}

/// The colour `owner`'s pick ended with, once; another owner gets nothing.
pub fn take(app: &mut PhotocraftApp, owner: impl Hash) -> Option<Srgba> {
    app.screen_pick.take(owner)
}

/// [`take`], with whether Alt was held as the pick's button went down in a capture window. Always `false` when the
/// browser's or the desktop portal's own picker took the click: those report no keys.
pub fn take_picked(app: &mut PhotocraftApp, owner: impl Hash) -> Option<(Srgba, bool)> {
    let color = app.screen_pick.take(owner)?;
    Some((color, std::mem::take(&mut app.screen_watch.picked_alt)))
}

/// Whether a pick runs or waits for its capture; the app takes no other input meanwhile.
pub fn busy(app: &PhotocraftApp) -> bool {
    app.screen_pick.busy()
}

/// Ends a running or requested pick without a colour.
pub fn cancel(app: &mut PhotocraftApp) {
    app.screen_pick.cancel();
}

/// Shows the running pick's capture windows, once per pass after the app's UI, and puts a capture
/// failure in the status bar.
pub fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    // A frame sampled during a held drag converts from the monitor's profile to sRGB; only a running pick needs it.
    if app.screen_pick.busy() {
        app.screen_pick.set_monitor(&app.session.color().monitor());
    }
    ScreenColorPicker::new(&mut app.screen_pick, "PhotoCraft").show(ui);
    // The status is taken here rather than in `tick`: the words come from the Env, which needs a
    // `Ui`, and `show` runs after every settle of the pass (tick's and the windows').
    let words = Env::of(ui).words::<ScreenPickerWords>();
    if let Some(message) = app.screen_pick.take_status(&words) {
        app.ui.status = message.text.as_str().to_owned();
        app.ui.status_error = true;
    }
    follow(app, ui.ctx());
}

#[cfg(test)]
pub(crate) mod tests;
