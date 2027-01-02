//! The document windows of Window › New Window for Document and Float in Window: one framework
//! `DocumentWindow` for each floating group of `app.ui.document_windows`, with the document's canvas
//! as its body.

use craft::behavior::canvas::zoom::wrapped_canvas;
use craft::behavior::kurbo::Size;
use craft::host::target::WindowState;
use craft::ui::canvas::{ToolHost, ViewCommands, ViewRequest};
use craft::ui::contract::overlay::{Anchor, Opener, offer_context_menu};
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, SizeLimits, Trigger};
use craft::ui::menu::Menu;
use craft::ui::runtime::env::{Env, Overrides, with_env};
use craft::ui::runtime::windows::{WindowAction, WindowHit, WindowHost, WindowLevel};
use craft::ui::shell::{DocumentWindow, ScreenMode, ShellWords, Title, TitleBar};
use craft::ui::tabs::{DocumentTab, DocumentTabLook, DocumentTabs, DocumentTabsEvent};
use craft::window::policy::Frame;
use egui::{Rect, Vec2, vec2};
use photocraft_doc::DocId;

use super::canvas_view;
use super::document_display::CanvasHost;
use super::tabs::DocTab;
use crate::PhotocraftApp;
use crate::state::{View, ViewKey};

/// The smallest size that leaves room for the document window's controls.
const MIN_SIZE: Vec2 = vec2(240.0, 160.0);

/// The document's size at 100% in screen points, scaled uniformly to fit the available window area or to make room
/// for the controls. Extreme aspect ratios may need extra room on their shorter side to meet the window minimum.
pub(crate) fn initial_size(size: photocraft_geom::Size, available: Vec2, pixels_per_point: f32) -> Vec2 {
    let image = vec2(size.width.max(1) as f32, size.height.max(1) as f32) / pixels_per_point;
    let available = available.max(MIN_SIZE);
    let minimum_scale = (MIN_SIZE.x / image.x).max(MIN_SIZE.y / image.y);
    let maximum_scale = (available.x / image.x).min(available.y / image.y);
    (image * 1.0_f32.max(minimum_scale).min(maximum_scale)).ceil().clamp(MIN_SIZE, available)
}

#[derive(Clone, Copy)]
struct RaiseRequest {
    view: ViewKey,
    restore_minimized: bool,
}

fn raise_request_key() -> egui::Id {
    egui::Id::unique("raise floating document window")
}

/// Bring the floating window of the active document's front view forward on the next root pass.
pub(crate) fn request_raise(app: &PhotocraftApp, ctx: &egui::Context, restore_minimized: bool) {
    if let Some(view) = active_key(app) {
        ctx.data_mut(|data| data.insert_temp(raise_request_key(), RaiseRequest { view, restore_minimized }));
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }
}

/// Keeps its view active while the OS opens a run of floating windows: the two that a Standard-mode return reopens,
/// or those of Float All in Windows ([`keep_active_while_opening`]).
#[derive(Clone, Copy)]
struct ScreenModeReturn {
    view: ViewKey,
    eligible: bool,
    /// The open documents and floating windows it was made for; another layout ends it.
    layout: (usize, usize),
    opening_frame: Option<u64>,
    requested_frame: Option<u64>,
}

fn return_key() -> egui::Id {
    egui::Id::unique("screen mode floating document return")
}

/// The open documents and the floating windows there are now.
fn window_layout(app: &PhotocraftApp) -> (usize, usize) {
    (app.session.documents().len(), app.ui.document_windows.floating.len())
}

/// Keeps the active view active and brings its window in front while the windows Float All in Windows floats open.
/// The OS may show a window, and hand it the keyboard, only after the window's first pass, when the app has seen it
/// without the keyboard already: that focus gain looks like the user's (#28371).
pub(crate) fn keep_active_while_opening(app: &PhotocraftApp) {
    if let Some(view) = active_key(app) {
        let pending = ScreenModeReturn { view, eligible: true, layout: window_layout(app), opening_frame: None, requested_frame: None };
        app.ctx().data_mut(|data| data.insert_temp(return_key(), pending));
        app.ctx().request_repaint_of(egui::ViewportId::ROOT);
    }
}

/// Each phase waits for one native host update, not a timer or an unbounded focus retry loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReturnFocus {
    Request,
    Wait,
    Release,
}

impl ScreenModeReturn {
    fn retarget(&mut self, view: ViewKey) {
        if self.view != view {
            self.view = view;
            self.opening_frame = None;
            self.requested_frame = None;
        }
    }

    fn focus_step(&mut self, frame: u64, ready: bool, target_exists: bool, target_focused: bool, other_focused: bool) -> ReturnFocus {
        let opened = *self.opening_frame.get_or_insert(frame);
        if let Some(requested) = self.requested_frame {
            // One completed root frame gives the host its opportunity to deliver the queued focus/attention request.
            // A denied request must release focus-follow as well (native Wayland can only ask for attention).
            if (ready && target_focused && !other_focused) || frame > requested { ReturnFocus::Release } else { ReturnFocus::Wait }
        } else if ready && target_exists {
            self.requested_frame = Some(frame);
            ReturnFocus::Request
        } else if frame > opened {
            // Both window bodies have had a host update to publish facts; missing facts cannot hold focus forever.
            ReturnFocus::Release
        } else {
            ReturnFocus::Wait
        }
    }
}

/// The native facts collected while both returning document windows draw.
#[derive(Default)]
struct ReturnWindowFacts {
    target_viewport: Option<egui::ViewportId>,
    target_focused: bool,
    other_focused: bool,
    windows_ready: bool,
    focused_view: Option<ViewKey>,
    /// The floating window that holds the keyboard, whose view a release follows once this pass's closes ran.
    focused_window: Option<u64>,
    ambiguous_focus: bool,
}

/// Finalize the bounded return after window bodies and minimized-document selection have run.
fn finish_screen_mode_return(
    app: &mut PhotocraftApp,
    ctx: &egui::Context,
    returning: Option<ScreenModeReturn>,
    return_key: egui::Id,
    facts: ReturnWindowFacts,
) {
    let ReturnWindowFacts { target_viewport, target_focused, other_focused, windows_ready, focused_view: _, focused_window, ambiguous_focus } = facts;
    if let Some(mut returning) = returning {
        let host = WindowHost::of(ctx);
        let still_floating = app.ui.document_windows.floating.iter().any(|(group, _)| group.documents.contains(&returning.view));
        let active = active_key(app);
        let mut release = !still_floating || !host.viewports_available() || active.is_none();
        let mut follow_focused = false;
        if !release {
            if let Some(active) = active.filter(|active| *active != returning.view) {
                // An explicit activation inside a window body also wins; collect the new target's facts next pass.
                returning.retarget(active);
                ctx.data_mut(|data| data.insert_temp(return_key, returning));
                ctx.request_repaint();
            } else {
                let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
                match returning.focus_step(frame, windows_ready, target_viewport.is_some(), target_focused, other_focused) {
                    ReturnFocus::Release => {
                        release = true;
                        follow_focused = true;
                    }
                    ReturnFocus::Request => {
                        // Ask once, after both bodies, so a window opened later cannot steal the requested focus.
                        let queued = target_viewport.is_some_and(|viewport| host.act(viewport, WindowAction::Focus));
                        if queued {
                            ctx.data_mut(|data| data.insert_temp(return_key, returning));
                            ctx.request_repaint();
                        } else {
                            release = true;
                            follow_focused = true;
                        }
                    }
                    ReturnFocus::Wait => {
                        ctx.data_mut(|data| data.insert_temp(return_key, returning));
                        ctx.request_repaint();
                    }
                }
            }
        }
        if release {
            ctx.data_mut(|data| data.remove::<ScreenModeReturn>(return_key));
            // A denied focus request may leave another window focused without a new focus-gained edge.
            // Reconcile once on release, then future native focus gains use the ordinary path again.
            // The view the focused window shows now: a second view closed in this pass leaves its window showing
            // another tab (#16893).
            if follow_focused
                && !ambiguous_focus
                && let Some(view) = focused_window.and_then(|window| window_shows(app, window))
                && active_key(app) != Some(view)
            {
                activate_view(app, view);
                ctx.request_repaint();
            }
        }
    }
}

/// Whether a zoom edit in a window asks the window to wrap the image (Preferences › General › Zoom
/// Resizes Windows): the preference is on, the zoom differs from `seen`, the zoom the window last
/// drew (compared bitwise, so a NaN never asks again and again), and neither view is waiting for a
/// Fit or Fill Screen: those size the window to their own result whatever the preference says
/// ([`size_window_to`]), and where the window is unknown they size the image to the window.
pub(crate) fn wants_wrap(preference: bool, seen: f32, before: &View, after: &View) -> bool {
    preference && after.zoom.is_finite() && after.zoom.to_bits() != seen.to_bits() && !sizes_to_window(before) && !sizes_to_window(after)
}

/// Whether `view` is waiting for Fit or Fill Screen, which size the image to the window and not the
/// window to the image. This counts the first fit a new view is placed with (`ViewRequest::Place`) too: a new window
/// records its zoom on its first pass and is not wrapped, since Float in Window sized it (#16892).
pub(crate) fn sizes_to_window(view: &View) -> bool {
    view.asks(craft::ui::canvas::ViewCommands::FitOnScreen) || view.asks(craft::ui::canvas::ViewCommands::FillScreen)
}

/// Whether the window records `zoom` as the one it drew: the pass that drew the document once the
/// camera is the view's, or a pass whose Fit or Fill it consumed. That request is gone by the pass an
/// animated Fit or Fill lands, so recording it now keeps the window's size then (#18194).
pub(crate) fn records_zoom(settled: bool, start: &View, after: &View) -> bool {
    settled || sizes_to_window(start) || sizes_to_window(after)
}

/// Whether a pass of a floating window can wrap it: there are no OS windows (nothing to size), or the
/// OS has reported the window's geometry. A window the OS reopens, as every floating one is when Standard
/// Screen Mode returns from a full-screen mode, reports it only a pass or two later; until then its zoom
/// change stays pending, so the zoom set in full screen still fits the window (#18198).
pub(crate) fn reported(viewports_available: bool, has_geometry: bool) -> bool {
    !viewports_available || has_geometry
}

/// Whether a floating window's zoom moved while a full-screen mode hid it: `already`, or a hidden pass whose `zoom`
/// differs from `seen`, the zoom the window last drew. The zoom may come back to `seen` before Standard Screen Mode
/// returns (200 % and back to 100 %), so the window's last drawn zoom alone cannot tell (#18198).
pub(crate) fn zoomed_while_hidden(already: bool, seen: f32, zoom: f32) -> bool {
    already || zoom.to_bits() != seen.to_bits()
}

/// The zoom a floating window's wrap compares with: `seen`, unless `refit`, the active window coming back from a
/// full-screen mode in which its zoom moved. That window fits the zoom it has now whatever zoom it last drew, so the
/// baseline is NaN, which no zoom equals (#18198).
pub(crate) fn wrap_baseline(seen: f32, refit: bool) -> f32 {
    if refit { f32::NAN } else { seen }
}

/// Whether a floating window coming back from a full-screen mode fits its zoom: it is the active window (`focused`)
/// and `noted`, the view (or document) whose zoom moved in it while hidden, is the one it shows. A tab chosen in full
/// screen whose own zoom did not move keeps the window's size (#18198).
pub(crate) fn refits<K: PartialEq>(focused: bool, noted: Option<K>, shown: K) -> bool {
    focused && noted == Some(shown)
}

/// Whether the floating window whose note is at `key` refits on this pass ([`refits`]); a note that does not refit
/// it goes.
fn take_refit(ctx: &egui::Context, key: egui::Id, focused: bool, shown: ViewKey) -> bool {
    let noted = ctx.data(|d| d.get_temp::<ViewKey>(key));
    let refit = refits(focused, noted, shown);
    if noted.is_some() && !refit {
        ctx.data_mut(|d| d.remove::<ViewKey>(key));
    }
    refit
}

/// The zoom a floating window last drew, with the view it drew it for.
fn zoom_key(window: u64) -> egui::Id {
    egui::Id::unique(("floating document zoom", window))
}

#[cfg(test)]
fn wrap_decision_key(window: u64) -> egui::Id {
    egui::Id::unique(("floating document zoom wrap decision", window))
}

/// Resize Windows to Fit as a floating window applied it to the last zoom that landed, inverted or not.
#[cfg(test)]
pub(crate) fn wrap_decision(ctx: &egui::Context, window: u64) -> Option<bool> {
    ctx.data(|d| d.get_temp::<bool>(wrap_decision_key(window)))
}

/// Marks a floating window that keeps its size for one zoom: the zoom, or `None` until the window has drawn it once.
fn keep_size_key(window: u64) -> egui::Id {
    egui::Id::unique(("floating document zoom keeps the window", window))
}

/// Whether the floating window `window` keeps its size for `zoom`, the zoom it is asked to show. The mark is for the
/// first zoom that comes after it: another one, as by a key while the first still eases, ends it.
fn keeps_size_for(ctx: &egui::Context, window: u64, zoom: f32) -> bool {
    ctx.data_mut(|data| {
        let key = keep_size_key(window);
        let Some(marked) = data.get_temp::<Option<f32>>(key) else { return false };
        let keeps = marked.is_none_or(|marked| marked.to_bits() == zoom.to_bits());
        if keeps {
            data.insert_temp(key, Some(zoom));
        } else {
            data.remove::<Option<f32>>(key);
        }
        keeps
    })
}

/// A zoom that Zoom All Windows shares with the other views resizes no floating window, the pressed one included,
/// although Resize Windows to Fit is on (#27192). Each window forgets it once that zoom has landed
/// ([`keeps_size_for`]); windows a full-screen mode hides draw no zoom and would keep it for a later one, so they take
/// none.
pub(super) fn keep_sizes_for_this_zoom(app: &PhotocraftApp) {
    if full_screen_shows_active(app) {
        return;
    }
    app.ctx().data_mut(|data| {
        for (window, _) in &app.ui.document_windows.floating {
            data.insert_temp(keep_size_key(window.id), None::<f32>);
        }
    });
}

/// The id of the floating window `window`, which its OS window is named after: given, so the window keeps its OS
/// window whatever its title says and wherever it stands in the list.
pub(crate) fn window_id(window: u64) -> egui::Id {
    egui::Id::unique(("floating document window", window))
}

/// The floating window whose OS window is `viewport`, for tests on a stand-in window system, which sees only viewports.
#[cfg(test)]
pub(crate) fn window_of_viewport(viewport: egui::ViewportId) -> Option<u64> {
    (0..10_000).find(|window| egui::ViewportId::from_hash_of(window_id(*window)) == viewport)
}

/// The view whose zoom moved in a floating window while a full-screen mode hid it ([`zoomed_while_hidden`]).
fn refit_key(window: u64) -> egui::Id {
    egui::Id::unique(("floating document zoomed in full screen", window))
}

/// Notes, while a full-screen mode hides the floating windows, each one whose zoom moved since it last drew
/// ([`zoomed_while_hidden`]): back in Standard Screen Mode the active one fits its zoom (#18198).
fn note_hidden_zooms(app: &PhotocraftApp, ctx: &egui::Context) {
    for (group, _) in &app.ui.document_windows.floating {
        let Some(shown) = group.shown.or_else(|| group.documents.first().copied()) else { continue };
        let Some(zoom) = view_of(app, shown).map(|view| view.zoom) else { continue };
        // A zoom made meanwhile ends the mark of a click's zoom, also when it comes back to it.
        keeps_size_for(ctx, group.id, zoom);
        let Some((seen_key, seen)) = ctx.data(|d| d.get_temp::<(ViewKey, f32)>(zoom_key(group.id))) else { continue };
        let already = ctx.data(|d| d.get_temp::<ViewKey>(refit_key(group.id))) == Some(shown);
        if seen_key == shown && zoomed_while_hidden(already, seen, zoom) {
            ctx.data_mut(|d| d.insert_temp(refit_key(group.id), shown));
        }
    }
}

/// Whether the camera the canvas drew this pass is the zoom its view asks for: an animated zoom draws
/// the eases in between, and a floating window fits the zoom the canvas comes to rest at (#18194).
pub(crate) fn settled(drawn_zoom: f64, pixels_per_point: f32, view_zoom: f32) -> bool {
    let ppp = if pixels_per_point.is_finite() && pixels_per_point > 0.0 { pixels_per_point } else { 1.0 };
    let asked = f64::from(view_zoom);
    view_zoom.is_finite() && (drawn_zoom * f64::from(ppp) - asked).abs() <= asked.abs() * 1e-6
}

/// The zoom a floating window's wrap compares with: the zoom it last drew, when it drew `seen_doc`
/// (a view, or a document) then too, else the zoom it starts this pass with. A window whose shown
/// view was removed shows its group's next one, and that view's zoom is no change of this one's (#18194).
pub(crate) fn baseline<K: PartialEq>(seen_doc: K, shown_doc: K, seen_zoom: f32, start_zoom: f32) -> f32 {
    if seen_doc == shown_doc { seen_zoom } else { start_zoom }
}

/// The Fit Screen or Fill Screen the user asked of `view` (a menu row, the options bar, an action step), if one waits and
/// nothing later undoes it. The canvas runs the queued requests in order, so the last one decides: Fit Screen then Fill
/// Screen is Fill Screen, and either followed by Actual Pixels is neither. A view a new window places fitted
/// (`ViewRequest::Place`) is not asked: that window is sized by Float in Window (#16892).
fn asked_fit_or_fill(view: &View) -> Option<ViewCommands> {
    view.pending.last().and_then(|request| match request {
        ViewRequest::Command(command @ (ViewCommands::FitOnScreen | ViewCommands::FillScreen)) => Some(*command),
        _ => None,
    })
}

/// The bounds used for both the zoom calculation and the native resize that follows it.
struct FitFillWindow {
    inner_size: Vec2,
    outer: Rect,
    frame: Vec2,
    area: Rect,
    monitor_area: Rect,
    monitor_cap: Vec2,
    max_inner: Vec2,
}

impl FitFillWindow {
    /// Uses the main document area on the same monitor. A window on a different monitor, or without a measured
    /// document area, keeps the monitor's work area. All bounds returned here are in the window's egui points.
    fn new(ctx: &egui::Context, main_area: Option<Rect>) -> Option<Self> {
        let host = WindowHost::of(ctx);
        let viewport = ctx.viewport_id();
        let facts = host.facts(viewport).filter(|facts| facts.state == WindowState::Normal)?;
        let outer = facts.outer?;
        let inner_size = facts.inner.size();
        let frame = outer.size() - inner_size;
        let zoom = ctx.zoom_factor();
        let scale = facts.scale?;
        // The host finds the monitor under the window's top-left corner. A window dragged past an edge of the screen has
        // that corner on none: then the monitor showing most of it, or the nearest one (#27195).
        let monitor = host.monitor_of(viewport).or_else(|| {
            let pixels = Rect::from_min_max(outer.min * (scale * zoom), outer.max * (scale * zoom));
            craft::behavior::placement::monitor_of(&host.monitors(), pixels).cloned()
        })?;
        let monitor_area = monitor.work_points_at(scale * zoom);
        let monitor_cap = craft::behavior::placement::capped(monitor_area.size() * zoom, &monitor, frame * zoom, MIN_SIZE * zoom) / zoom;
        let area = main_area
            .filter(|_| host.monitor_of(egui::ViewportId::ROOT).is_some_and(|root| root.key == monitor.key))
            .and_then(|area| {
                let main = host.facts(egui::ViewportId::ROOT)?;
                (main.scale == Some(scale)).then(|| area.translate(main.inner.min.to_vec2()).intersect(monitor_area))
            })
            .filter(|area| (area.size() - frame).min_elem() >= 1.0)
            .unwrap_or(monitor_area);
        let max_inner = (area.size() - frame).min(monitor_cap).max(Vec2::splat(1.0 / zoom));
        Some(Self { inner_size, outer, frame, area, monitor_area, monitor_cap, max_inner })
    }

    fn free_canvas(&self, canvas: Rect) -> Vec2 {
        (self.max_inner - (self.inner_size - canvas.size())).max(Vec2::splat(1.0))
    }

    /// Asks the OS for the window at `min` with the outer size `size`. The place the app has to keep for it from now
    /// on (its outer corner and inner size): the framework puts a window back at the place the app gives, so a place
    /// kept from before would undo the resize on the next pass (#27195). `None` when the OS took no request.
    fn place(&self, ctx: &egui::Context, min: egui::Pos2, size: Vec2) -> Option<Rect> {
        WindowHost::of(ctx).set_outer(ctx.viewport_id(), Rect::from_min_size(min, size)).then(|| Rect::from_min_size(min, size - self.frame))
    }

    /// Keeps the top-left corner while the new size fits and moves it only as far as needed otherwise. The window's
    /// new place ([`FitFillWindow::place`]).
    fn resize(&self, ctx: &egui::Context, canvas: Rect, wanted: Vec2) -> Option<Rect> {
        let asked = self.inner_size - canvas.size() + wanted;
        let size = asked.max(MIN_SIZE).min(self.max_inner) + self.frame;
        let min = self.outer.min.min(self.area.max - size).max(self.area.min);
        self.place(ctx, min, size)
    }

    /// Sizes the window after a zoom so its `canvas` becomes `wanted`, at most as large as the monitor allows. The
    /// top-left corner stays while the new size fits in the free area, and moves only as far as needed otherwise
    /// (#27195). The window's new place ([`FitFillWindow::place`]), and whether it takes all of `wanted`, so the whole
    /// image shows.
    fn wrap(&self, ctx: &egui::Context, canvas: Rect, wanted: Vec2) -> (Option<Rect>, bool) {
        let asked = self.inner_size - canvas.size() + wanted;
        let size = asked.max(MIN_SIZE).min(self.monitor_cap) + self.frame;
        let min = if (size - self.outer.size()).abs().max_elem() < 0.5 {
            // Nothing to resize: the window stays where the user put it.
            self.outer.min
        } else {
            // A window larger than the free area starts at its corner and leaves it only to stay on the monitor.
            let in_area = self.outer.min.min(self.area.max - size).max(self.area.min);
            in_area.min(self.monitor_area.max - size).max(self.monitor_area.min)
        };
        (self.place(ctx, min, size), asked.x <= self.monitor_cap.x && asked.y <= self.monitor_cap.y)
    }
}

/// The view a Fit Screen or Fill Screen (`command`) gives a floating window that may grow to `free`, the canvas size at
/// the largest the available area allows: `drawn` is the view the window's canvas showed this pass at `canvas`, `start` the
/// view it started the pass with. Fit Screen fits the image to the free area; Fill Screen covers it. The window then
/// wraps to this view ([`wrapped_canvas`]), so Fit Screen sizes it to the fitted image and Fill Screen to the free area.
fn fit_fill_view(
    command: craft::ui::canvas::ViewCommands,
    drawn: &craft::behavior::CanvasView,
    start: &View,
    canvas: Rect,
    free: Vec2,
    target: &craft::ui::canvas::ViewTarget,
    ppp: f32,
) -> craft::behavior::CanvasView {
    let mut view = *drawn;
    view.rect = Rect::from_min_size(drawn.rect.min, drawn.rect.size() + free - canvas.size());
    view.zoom = craft::behavior::CanvasView::points_per_unit(f64::from(start.zoom), ppp);
    view.center = craft::behavior::kurbo::Point::new(f64::from(start.center[0]), f64::from(start.center[1]));
    command.apply(&mut view, target, None, ppp, &craft::behavior::canvas::ZoomScheme::PHOTOSHOP);
    view
}

/// A Ctrl+Alt++ / Ctrl+Alt+- press: the zoom the window had drawn and the frame of the press. It
/// inverts Resize Windows to Fit until the pass that lands its zoom (#18196).
#[derive(Clone, Copy, Debug)]
pub(crate) struct InvertedZoom {
    pub(crate) from: f32,
    pub(crate) frame: u64,
}

impl InvertedZoom {
    /// Whether a pass at `frame` whose canvas rests at `zoom` ends the press: it landed a new zoom,
    /// or it comes after the frame the key was dispatched in and still shows the old zoom, as a key
    /// at the zoom limit leaves it. The pass of the press itself may not have run the key yet.
    pub(crate) fn ends(self, frame: u64, zoom: f32) -> bool {
        zoom.to_bits() != self.from.to_bits() || frame > self.frame.saturating_add(1)
    }
}

/// Whether this pass's Ctrl+Alt++ / Ctrl+Alt+- should invert Resize Windows to Fit for that zoom
/// (#18196). Only those zoom keys: Alt+wheel and Ctrl+Alt+wheel stay on the preference as-is.
pub(crate) fn invert_resize_for_ctrl_alt_zoom(input: &egui::InputState) -> bool {
    input.events.iter().any(|event| match event {
        egui::Event::Key { key, pressed: true, modifiers, .. } if modifiers.command && modifiers.alt => {
            matches!(*key, egui::Key::Equals | egui::Key::Plus | egui::Key::Minus)
        }
        _ => false,
    })
}

/// Closes the floating window `id`: its views return to the docked tabs, each keeping its own view state.
fn close_window(app: &mut PhotocraftApp, id: u64) {
    app.canvas_tools.selection.retain_lasso_canvas(|_, window| window != Some(id));
    app.canvas_tools.outline_fill.retain_canvas(|_, window| window != Some(id));
    app.ui.document_windows.close_window(id);
    let key = egui::Id::unique(("floating document viewport", id));
    app.ctx().data_mut(|d| d.remove_temp::<egui::ViewportId>(key));
}

/// Closes the floating document window `id` for `ui.window.close` (#28877): any view whose document has another view
/// is closed (as on the window's close button), and any remaining sole view of a document returns to the docked tabs
/// so no document is discarded. Returns `false` when no floating window has `id`.
pub(crate) fn close_floating_window(app: &mut PhotocraftApp, id: u64) -> bool {
    let Some(views) = app.ui.document_windows.floating.iter().find(|(group, _)| group.id == id).map(|(group, _)| group.documents.clone()) else {
        return false;
    };
    app.pending_float_placement.retain(|window| *window != id);
    for key in views {
        close_view(app, key);
    }
    if app.ui.document_windows.floating.iter().any(|(group, _)| group.id == id) {
        close_window(app, id);
    } else {
        app.canvas_tools.selection.retain_lasso_canvas(|_, window| window != Some(id));
        app.canvas_tools.outline_fill.retain_canvas(|_, window| window != Some(id));
        let key = egui::Id::unique(("floating document viewport", id));
        app.ctx().data_mut(|d| d.remove_temp::<egui::ViewportId>(key));
    }
    app.ctx().request_repaint();
    true
}

/// The key of document `idx`'s front view: the view `app.ui.views[idx]` holds, which the Navigator, the status bar,
/// the View menu and the tools work on. `None` with no document `idx`.
pub(crate) fn front_key(app: &PhotocraftApp, idx: usize) -> Option<ViewKey> {
    app.session.documents().get(idx).map(|st| app.ui.extra_views.front(st.doc.id))
}

/// The key of the active document's front view: the view the tools, the Navigator and the View menu work on.
pub(crate) fn active_key(app: &PhotocraftApp) -> Option<ViewKey> {
    app.session.active().map(|st| app.ui.extra_views.front(st.doc.id))
}

/// The view of `key`: its document's front view in `app.ui.views`, any other in `app.ui.extra_views`. `None` when
/// its document is closed or the view is gone.
pub(crate) fn view_of(app: &PhotocraftApp, key: ViewKey) -> Option<View> {
    let idx = super::tabs::document_index(app, key.doc)?;
    if app.ui.extra_views.front(key.doc) == key { app.ui.views.get(idx).cloned() } else { app.ui.extra_views.get(key).cloned() }
}

/// The view of `key` to edit in place, wherever it is kept ([`view_of`]).
pub(crate) fn view_mut(app: &mut PhotocraftApp, key: ViewKey) -> Option<&mut View> {
    if app.ui.extra_views.front(key.doc) == key {
        let idx = super::tabs::document_index(app, key.doc)?;
        app.ui.views.get_mut(idx)
    } else {
        app.ui.extra_views.get_mut(key)
    }
}

/// Stores `view` as the view of `key`, wherever that view is kept ([`view_of`]).
pub(crate) fn store_view(app: &mut PhotocraftApp, key: ViewKey, view: View) {
    if let Some(slot) = view_mut(app, key) {
        *slot = view;
    }
}

/// Makes `key` its document's front view: its view moves into `app.ui.views` and the one there waits in
/// `app.ui.extra_views` under its own key. Nothing changes for the front view or a view no longer kept.
pub(crate) fn make_front(app: &mut PhotocraftApp, key: ViewKey) {
    let front = app.ui.extra_views.front(key.doc);
    if front == key {
        return;
    }
    let Some(idx) = super::tabs::document_index(app, key.doc) else { return };
    if app.ui.views.get(idx).is_none() {
        return;
    }
    let Some(incoming) = app.ui.extra_views.remove(key) else { return };
    let Some(slot) = app.ui.views.get_mut(idx) else { return };
    let outgoing = std::mem::replace(slot, incoming);
    app.ui.extra_views.insert(front, outgoing);
    app.ui.extra_views.set_front(key);
}

/// Activates the view `key`: its document becomes the active one and the view its front view. A file opened next in
/// the same pass, with no frame in between, starts with this document's Snap To targets and Pattern Preview (#19610,
/// #32397).
pub(crate) fn activate_view(app: &mut PhotocraftApp, key: ViewKey) {
    let Some(idx) = super::tabs::document_index(app, key.doc) else { return };
    make_front(app, key);
    app.session.set_active(idx);
    crate::view_cmds::sync_snap_to(app);
}

/// Activates the view `key` from its tab: as [`activate_view`], and a docked view past the normal scroll range comes
/// back to its edge ([`crate::view_cmds::limit_activated_tab`]).
pub(crate) fn activate_tab(app: &mut PhotocraftApp, key: ViewKey) {
    let before = crate::view_cmds::BeforeActivation::capture(app);
    activate_view(app, key);
    crate::view_cmds::limit_activated_tab(app, &before);
}

/// The canvas that shows the view `key` now: the floating window that shows it, its pane while the document area is
/// arranged, or the main window's single canvas. `None` for a view in a hidden tab, a window put away by a full-screen
/// mode, or a closed document.
pub(crate) fn host_of(app: &PhotocraftApp, key: ViewKey) -> Option<CanvasHost> {
    let idx = super::tabs::document_index(app, key.doc)?;
    let windows = &app.ui.document_windows;
    if !full_screen_shows_active(app)
        && let Some((group, _)) = windows.floating.iter().find(|(g, _)| g.shown.or_else(|| g.documents.first().copied()) == Some(key))
    {
        return Some(CanvasHost { idx, window: Some(group.id), view: key.view });
    }
    let main = CanvasHost { idx, window: None, view: key.view };
    match super::document_area::pane_views(app, app.last_canvas_rect) {
        Some(panes) => panes.iter().any(|(shown, _, _)| *shown == key).then_some(main),
        None => (super::tabs::main_canvas_key(app) == Some(key)).then_some(main),
    }
}

/// The views of document `doc` that a tab, pane or window shows, docked groups first.
pub(crate) fn views_of(app: &PhotocraftApp, doc: DocId) -> Vec<ViewKey> {
    let windows = &app.ui.document_windows;
    windows
        .docked
        .iter()
        .chain(windows.floating.iter().map(|(group, _)| group))
        .flat_map(|group| group.documents.iter())
        .filter(|k| k.doc == doc)
        .copied()
        .collect()
}

/// Closes the view `key` when its document has another one: the tab, pane or window goes, the document stays open,
/// and when `key` was in front another view of the document takes its place. `false` (nothing changes) for a
/// document's last view: closing that closes the document, which the caller does through the guarded close.
pub(crate) fn close_view(app: &mut PhotocraftApp, key: ViewKey) -> bool {
    let views = views_of(app, key.doc);
    if !views.contains(&key) {
        return false;
    }
    let Some(other) = views.iter().copied().find(|k| *k != key) else { return false };
    // A gesture on the view ends while its canvas is still there, so what it moved elsewhere goes back.
    if let Some(host) = host_of(app, key) {
        let ctx = app.ctx().clone();
        super::tools::cancel_canvas_gesture(app, &ctx, host);
    }
    if app.ui.extra_views.front(key.doc) == key {
        make_front(app, other);
    }
    let windows = &mut app.ui.document_windows;
    for group in windows.docked.iter_mut().chain(windows.floating.iter_mut().map(|(group, _)| group)) {
        let Some(at) = group.documents.iter().position(|k| *k == key) else { continue };
        group.documents.remove(at);
        if group.shown == Some(key) {
            group.shown = next_shown(&group.documents, at);
        }
    }
    app.ui.split_at.close_empty_panes(windows);
    windows.floating.retain(|(group, _)| !group.documents.is_empty());
    app.ui.extra_views.remove(key);
    true
}

/// The view a group shows after the view at `at` left its `documents`: the one that took its place, else the one before.
fn next_shown(documents: &[ViewKey], at: usize) -> Option<ViewKey> {
    documents.get(at).or_else(|| at.checked_sub(1).and_then(|before| documents.get(before))).copied()
}

/// Whether the floating window `window` holds the keyboard. The command may come from the main window's menu, which
/// holds the keyboard then. A window drawn inside the main one has no focus of its own.
fn window_holds_keyboard(app: &PhotocraftApp, window: u64) -> bool {
    let host = WindowHost::of(app.ctx());
    host.viewport_of(window_id(window)).and_then(|viewport| host.facts(viewport)).is_none_or(|facts| facts.focused)
}

/// Whether [`close_active_view`] would make another document active: the active view is one of two of its document, in
/// a floating window that holds the keyboard and then shows a view of a different document.
pub(crate) fn close_hands_over_to_another_document(app: &PhotocraftApp) -> bool {
    let Some(key) = active_key(app) else { return false };
    if views_of(app, key.doc).len() < 2 {
        return false;
    }
    let Some((group, _)) = app.ui.document_windows.floating.iter().find(|(group, _)| group.documents.contains(&key)) else { return false };
    let mut documents = group.documents.clone();
    let Some(at) = documents.iter().position(|k| *k == key) else { return false };
    documents.remove(at);
    let shown = if group.shown == Some(key) { next_shown(&documents, at) } else { group.shown };
    shown.or_else(|| documents.first().copied()).is_some_and(|shown| shown.doc != key.doc) && window_holds_keyboard(app, group.id)
}

/// File > Close and its shortcut on the active view: closes it when its document has another view ([`close_view`]), and
/// a floating window of tabs that stays then activates the view it shows, as after its tab's close button. `false`
/// (nothing changes) when the document has no other view.
pub(crate) fn close_active_view(app: &mut PhotocraftApp) -> bool {
    let Some(key) = active_key(app) else { return false };
    let window = app.ui.document_windows.floating.iter().find(|(group, _)| group.documents.contains(&key)).map(|(group, _)| group.id);
    if !close_view(app, key) {
        return false;
    }
    if let Some(window) = window {
        let focused = window_holds_keyboard(app, window);
        activate_shown(app, window, focused, None, None);
    }
    true
}

/// Whether a pending Perspective Crop quad keeps the active view open against [`close_active_view`]: its document has
/// another view, and the tab's close button would keep it too.
pub(crate) fn perspective_crop_keeps_active_view(app: &PhotocraftApp) -> bool {
    active_key(app).is_some_and(|key| views_of(app, key.doc).len() > 1 && super::tabs::perspective_crop_keeps(app, key))
}

/// Puts `app.ui.document_windows` in step with the open documents: a document no group holds joins the docked
/// group (the first one, or a new one), and a closed document leaves every group, the windows it empties going with
/// it and the other panes taking the room of the panes it empties. The framework keeps groups of document ids and has
/// no add of its own, so a new document floats in a throwaway window and closing that window docks it.
pub(crate) fn sync_documents(app: &mut PhotocraftApp, ids: &[DocId]) {
    app.ui.extra_views.retain_documents(ids);
    let windows = &mut app.ui.document_windows;
    for group in windows.docked.iter_mut().chain(windows.floating.iter_mut().map(|(group, _)| group)) {
        group.documents.retain(|key| ids.contains(&key.doc));
        if group.shown.is_some_and(|shown| !group.documents.contains(&shown)) {
            group.shown = group.documents.first().copied();
        }
    }
    app.ui.split_at.close_empty_panes(windows);
    let emptied: Vec<u64> = windows.floating.iter().filter(|(group, _)| group.documents.is_empty()).map(|(group, _)| group.id).collect();
    for id in emptied {
        close_window(app, id);
    }
    // A new document's first view; a document showing any view already (its first one may have closed) keeps those.
    for id in ids {
        if views_of(app, *id).is_empty() {
            app.ui.document_windows.add_document(&ViewKey::first(*id));
        }
    }
    // Arrange can move a document to another canvas without closing it.
    let windows = &app.ui.document_windows;
    let full_screen = full_screen_shows_active(app);
    let shown = |doc: DocId, window: Option<u64>| {
        ids.contains(&doc)
            && match window {
                Some(id) => windows.floating.iter().any(|(group, _)| group.id == id && group.documents.iter().any(|key| key.doc == doc)),
                None => full_screen || windows.docked.iter().any(|group| group.documents.iter().any(|key| key.doc == doc)),
            }
    };
    app.canvas_tools.selection.retain_lasso_canvas(shown);
    app.canvas_tools.outline_fill.retain_canvas(shown);
}

/// Whether the main window's document area shows the active document in place of the floating windows: in Full
/// Screen Mode With Menu Bar and Full Screen Mode while every open document floats (#16846). The windows are not
/// shown then, and they keep their places and sizes, so Standard Screen Mode floats them again where they were. A mix
/// of docked and floating documents keeps the windows.
pub(crate) fn full_screen_shows_active(app: &PhotocraftApp) -> bool {
    app.ui.view.screen_mode != ScreenMode::Standard
        && !app.ui.document_windows.floating.is_empty()
        && app.session.active().is_some()
        && super::tabs::docked_document_indices(app).is_empty()
}

/// With Open Documents as Tabs on, the documents in `new` that just opened join the window of `previous`, the
/// document that was active before them, as tabs, the active one in front: as a tab next to the active document,
/// wherever its window is (#19797). `previous`'s front view decides: when it is docked they join its pane of Window ›
/// Arrange's layouts (#28419), and when it floats they join its window, a window showing another view of a document
/// (New Window for Document) too. A new document a command already floated keeps its window.
pub(crate) fn join_active_window(app: &mut PhotocraftApp, previous: DocId, new: &[DocId]) {
    let previous = app.ui.extra_views.front(previous);
    let windows = &app.ui.document_windows;
    if let Some(at) = windows.docked.iter().position(|group| group.documents.contains(&previous)) {
        // [`sync_documents`] put them in the first pane, which held documents already: it keeps those and the one it shows.
        let active = active_key(app);
        if let Some((first, others)) = app.ui.document_windows.docked.split_first_mut()
            && let Some(pane) = at.checked_sub(1).and_then(|other| others.get_mut(other))
        {
            let joining: Vec<ViewKey> = first.documents.iter().filter(|key| new.contains(&key.doc)).copied().collect();
            first.documents.retain(|key| !joining.contains(key));
            pane.shown = active.filter(|key| joining.contains(key)).or(pane.shown);
            pane.documents.extend(joining);
        }
        return;
    }
    let Some(at) = windows.floating.iter().position(|(group, _)| group.documents.contains(&previous)) else {
        return;
    };
    // The first view of each new document that sits in the docked tabs.
    let joining: Vec<ViewKey> =
        new.iter().map(|id| ViewKey::first(*id)).filter(|key| windows.docked.iter().any(|group| group.documents.contains(key))).collect();
    if joining.is_empty() {
        return;
    }
    let active = active_key(app);
    let windows = &mut app.ui.document_windows;
    for group in &mut windows.docked {
        group.documents.retain(|id| !joining.contains(id));
        if group.shown.is_some_and(|shown| joining.contains(&shown)) {
            group.shown = group.documents.first().copied();
        }
    }
    app.ui.split_at.close_empty_panes(windows);
    let Some((group, _)) = windows.floating.get_mut(at) else { return };
    group.shown = active.filter(|id| joining.contains(id)).or_else(|| joining.last().copied());
    group.documents.extend(joining);
}

/// Records the last active document while its windows are hidden, and reads the pending Standard-mode return.
fn screen_mode_return(app: &PhotocraftApp, ctx: &egui::Context, hidden: bool) -> Option<ScreenModeReturn> {
    let return_key = return_key();
    if hidden {
        // The measurement covers two ordinary floating windows. Keep other layouts and minimized windows on
        // their existing focus path, and refresh the target when Ctrl+Tab changes it while full screen.
        let minimized = ctx.input(|i| i.raw.viewports.iter().any(|(id, info)| *id != egui::ViewportId::ROOT && info.minimized == Some(true)));
        // Once an unmeasured layout was observed, keep that choice while its OS windows are hidden.
        let eligible =
            window_layout(app) == (2, 2) && !minimized && ctx.data(|data| data.get_temp::<ScreenModeReturn>(return_key).is_none_or(|pending| pending.eligible));
        let returning = active_key(app).map(|view| ScreenModeReturn { view, eligible, layout: window_layout(app), opening_frame: None, requested_frame: None });
        ctx.data_mut(|data| match returning {
            Some(returning) => {
                data.insert_temp(return_key, returning);
            }
            None => {
                data.remove::<ScreenModeReturn>(return_key);
            }
        });
        return None;
    }
    ctx.data_mut(|data| {
        if app.ui.view.screen_mode == ScreenMode::Standard {
            let returning = data
                .get_temp::<ScreenModeReturn>(return_key)
                // A layout changed during reopening returns to its existing native focus path.
                .filter(|pending| pending.eligible && window_layout(app) == pending.layout)
                .and_then(|mut pending| {
                    // Ctrl+Tab, menu and control activations own the next focus request just as a pointer choice does.
                    pending.retarget(active_key(app)?);
                    Some(pending)
                });
            if returning.is_none() {
                data.remove::<ScreenModeReturn>(return_key);
            }
            returning
        } else {
            data.remove::<ScreenModeReturn>(return_key);
            None
        }
    })
}

/// Marks `window`, showing `view`, when a tool `sampled` in it and it is drawn inside the main window: it has no focus
/// of its own to gain there, so its sample is noted here (#20144). A window of its own viewport is marked only as it
/// gains the focus, and not when the app opened it (#16891).
fn mark_embedded_sample(ctx: &egui::Context, window: u64, view: ViewKey, viewport: egui::ViewportId, sampled: bool) {
    if sampled && viewport == egui::ViewportId::ROOT {
        mark_sample(ctx, window, view, viewport);
    }
}

/// Marks `window`, showing `view`, as the one sampled last.
fn mark_sample(ctx: &egui::Context, window: u64, view: ViewKey, viewport: egui::ViewportId) {
    let mark = DeferredActivation { window, view, viewport };
    if viewport == egui::ViewportId::ROOT {
        // Held back to the end of the pass ([`settle_embedded_mark`]): a key in this pass came before the sample, so it
        // still belongs to the window marked before, which may be drawn after this one.
        ctx.data_mut(|d| d.insert_temp(embedded_sample_key(), mark));
    } else {
        ctx.data_mut(|d| d.insert_temp(deferred_activation_key(), mark));
    }
}

/// Drops the mark of a sample in a window drawn inside the main window ([`DeferredActivation`]) once it no longer
/// holds: the window came to the front, it shows another view than the sampled one, or a press landed outside it
/// (`pressed_window` is the window pressed in this pass). No focus change tells any of it there, as it does for an OS
/// window (#20144). A sample of this pass replaces the mark first.
fn settle_embedded_mark(app: &PhotocraftApp, ctx: &egui::Context, pressed_window: Option<u64>) {
    let sampled = ctx.data_mut(|d| {
        let sampled = d.get_temp::<DeferredActivation>(embedded_sample_key());
        d.remove::<DeferredActivation>(embedded_sample_key());
        sampled
    });
    if let Some(sampled) = sampled {
        ctx.data_mut(|d| d.insert_temp(deferred_activation_key(), sampled));
    }
    let mark = ctx.data(|d| d.get_temp::<DeferredActivation>(deferred_activation_key()));
    let Some(mark) = mark.filter(|mark| mark.viewport == egui::ViewportId::ROOT) else { return };
    let pressed = craft::ui::runtime::pointer::press_state(ctx).press.is_some();
    let shown = window_shows(app, mark.window);
    // The window shows another view than the sampled one when that view closed or was replaced: the mark is not the
    // keyboard's claim on the view that took its place.
    let replaced = shown != Some(mark.view);
    let front = shown.is_none_or(|shown| active_key(app) == Some(shown));
    if front || replaced || (pressed && pressed_window != Some(mark.window)) {
        ctx.data_mut(|d| d.remove::<DeferredActivation>(deferred_activation_key()));
    }
}

/// The window of tabs `id` shows the active document's front view when it holds it, whichever way it became active
/// (#19797).
fn show_active_tab(app: &mut PhotocraftApp, id: u64) {
    if let Some(active) = active_key(app)
        && let Some((group, _)) = app.ui.document_windows.floating.iter_mut().find(|(g, _)| g.id == id)
        && group.documents.len() > 1
        && group.documents.contains(&active)
    {
        group.shown = Some(active);
    }
}

/// The floating document windows, each in its own OS window (or on the fallback layer where there is
/// none). `ui` is the frame's root `Ui`: `DocumentWindow` is a container shown in a parent. None shows while the
/// document area shows the active document full screen ([`full_screen_shows_active`]).
pub fn extra_windows(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let raise = ui.ctx().data_mut(|data| {
        let key = raise_request_key();
        let request = data.get_temp::<RaiseRequest>(key)?;
        data.remove::<RaiseRequest>(key);
        Some(request)
    });
    let hidden = full_screen_shows_active(app);
    let mut returning = screen_mode_return(app, ui.ctx(), hidden);
    if hidden {
        settle_embedded_mark(app, ui.ctx(), None);
        note_hidden_zooms(app, ui.ctx());
        return;
    }
    let raise = raise.and_then(|request| {
        if active_key(app) != Some(request.view) {
            return None;
        }
        let windows = &mut app.ui.document_windows;
        if windows.docked.iter().any(|group| group.documents.contains(&request.view)) {
            return None;
        }
        let (group, _) = windows.floating.iter_mut().find(|(group, _)| group.documents.contains(&request.view))?;
        group.shown = Some(request.view);
        Some((group.id, request.restore_minimized))
    });
    let return_key = return_key();
    let mut return_facts = ReturnWindowFacts { windows_ready: true, ..Default::default() };
    let windows: Vec<(u64, Rect)> = app.ui.document_windows.floating.iter().map(|(g, rect)| (g.id, *rect)).collect();
    let mut closed = Vec::new();
    // The windows whose close button closed their document's last view, whether each held the keyboard, and the
    // document.
    let mut closed_documents: Vec<(u64, bool, DocId)> = Vec::new();
    let mut docked = Vec::new();
    let dock_target = dock_target(app);
    // Whether a window held over the main window's tabs would dock if it were let go now.
    let mut would_dock = false;
    // Which view each window shows and which container shows it this pass, so the window of the active view can be
    // found afterwards, and whether a window asked for the keyboard as the app was opening it (#16891).
    let mut shown_by_window: Vec<(ViewKey, egui::Id)> = Vec::with_capacity(windows.len());
    let mut the_app_took_the_keyboard = false;
    // The floating window a press landed in this pass, if any ([`settle_embedded_mark`]).
    let mut pressed_window = None;
    let mut minimized_active = None;
    let mut tab_rows = Vec::new();
    // The entry chosen in a window's title bar menu this pass, and the view that window shows.
    let mut title_menu_pick = None;
    // The floating window whose focus gain activated a view this pass, if any ([`close_views`]).
    let mut activated_by = None;
    let main_focused = WindowHost::of(ui.ctx()).facts(egui::ViewportId::ROOT).is_some_and(|facts| facts.focused && facts.state != WindowState::Minimized);
    if main_focused {
        raise_in_stacking(ui.ctx(), None);
    }
    // A pass that will be discarded laid the document area out where it will not show (the toolbar changed its
    // columns to fit the window, #13426), so a window still waiting for its first place opens in the pass that does.
    let placing_later = ui.ctx().will_discard();
    for (id, rect) in windows {
        if placing_later && app.pending_float_placement.contains(&id) {
            continue;
        }
        show_active_tab(app, id);
        let tab_row = window_tabs(app, id);
        // Grouped tabs retain their existing monitor cap.
        let free_area = app.document_arrange_area;
        let fit_fill_area = if tab_row.is_none() { free_area } else { None };
        let shown = app.ui.document_windows.floating.iter().find(|(g, _)| g.id == id).and_then(|(g, _)| g.shown.or_else(|| g.documents.first().copied()));
        let Some((key, doc)) = shown.and_then(|key| Some((key, crate::canvas::tabs::document_index(app, key.doc)?))) else { continue };
        // The window draws the view it shows: its document's front view, which the Navigator, the status bar's zoom
        // and the View commands edit (#11276), or another view of the document (New Window for Document), kept beside
        // it. It is read here, inside the loop: a Scroll All Windows pan in a window drawn earlier in it may have
        // moved it since the list was taken.
        let Some(start) = view_of(app, key) else { continue };
        // The zoom this window last drew, which a View › Zoom In, Zoom Out or 100 % changed while the
        // main window ran and the floating one had not drawn yet (#18194). Remembered with the
        // view it was drawn for: one the window begins to show starts a fresh baseline.
        let zoom_key = zoom_key(id);
        let seen = ui
            .ctx()
            .data(|d| d.get_temp::<(ViewKey, f32)>(zoom_key))
            .map_or(start.zoom, |(seen_key, seen_zoom)| baseline(seen_key, key, seen_zoom, start.zoom));
        let invert_key = egui::Id::unique(("floating document zoom inverts", id));
        let frame = ui.ctx().cumulative_frame_nr();
        let size = app.session.documents()[doc].doc.size;
        let doc_size = Size::new(f64::from(size.width), f64::from(size.height));
        // The active document's front view is the one the tools work on.
        let focused = active_key(app) == Some(key);
        // Back from a full-screen mode in which this window's zoom moved, the active window fits its zoom and the
        // others keep their size (#18198). The note is the view's: a tab the window shows instead, unzoomed,
        // keeps the window's size.
        let refit_key = refit_key(id);
        let refit = take_refit(ui.ctx(), refit_key, focused, key);
        let bar_title = {
            let text = crate::canvas::tabs::tab_title_at(app, doc, start.zoom * 100.0);
            if app.session.documents()[doc].is_dirty() { Title::unsaved(text) } else { Title::new(text) }
        };
        let mut view = start.clone();
        let mut fit_or_fill = asked_fit_or_fill(&start);
        let mut title_drag = None;
        let mut bar_rect = None;
        let mut clicked = false;
        let mut sampling_press = false;
        let mut layer = ui.layer_id();
        let mut sampling_viewport = egui::ViewportId::ROOT;
        let mut row_height = 0.0;
        let mut zoom_landed = false;
        let mut shows_whole_image = false;
        let mut resized_to = None;
        // A palette stays in front of the main window, so a click on the toolbar or a panel no longer sends the document
        // behind it (#10893), nor does a dialog of the main window, which shows above both (#27049). On Windows, and on
        // X11 once the document window is marked as owned by the main window, a switch to another app does not either,
        // and it does not cover that app; on Wayland, and on X11 before that mark is set, it goes behind until the app
        // is active again.
        // The OS title (taskbar, window switcher, screen readers) is the text the window's title bar shows (#24803).
        let title = bar_title.shown(&Env::of(ui).words::<ShellWords>());
        let window = DocumentWindow::new(title).id(window_id(id)).first_placed(rect).level(WindowLevel::Palette);
        // This window's input hook runs as it is shown, with the edit and dialog state this pass has left so far (#28596).
        crate::type_tool::note_text_edit_open(app, ui.ctx());
        let inner = window.overlay(|o| o.size_limits(SizeLimits::at_least(MIN_SIZE))).show(ui, |ui, cx| {
            app.framework.windows.note_document(ui);
            layer = ui.layer_id();
            clicked |= ui.rect_contains_pointer(ui.max_rect()) && ui.input(|i| i.pointer.any_pressed());
            // Ctrl+Alt++ / Ctrl+Alt+- invert Resize Windows to Fit for this zoom only; the preference stays (#18196).
            // The zoom eases in over a few passes, so the press is kept until the pass that lands it. The key is
            // read from this window's own input: a native window's keys never reach the main window's.
            let pressed = ui.input(invert_resize_for_ctrl_alt_zoom).then_some(InvertedZoom { from: seen, frame });
            let inverted = pressed.or_else(|| ui.ctx().data(|d| d.get_temp::<InvertedZoom>(invert_key)));
            let preference = app.session.prefs().general.zoom_resizes_windows ^ inverted.is_some();
            if let Some(pressed) = pressed {
                ui.ctx().data_mut(|d| d.insert_temp(invert_key, pressed));
            }
            let mut shown_bar = None;
            if let Some(bar) = window_title_bar(ui, bar_title.clone()) {
                if bar.close {
                    cx.request_close();
                }
                let drag = dragged_over_main(ui, id, bar.rect, dock_target).map(|drag| (drag, ui.input(|i| i.modifiers.command)));
                // A second run of the body in one pass hears no events: the drop the first run saw stays.
                title_drag = drag.or(title_drag);
                bar_rect = Some(bar.rect);
                shown_bar = Some(bar);
            }
            // A press in this window ends a Properties › Transform field's hold on Enter (#18645).
            crate::panels::layer_props_ui::sync_transform_panel_focus(app, ui.ctx());
            // A window holding more than one document shows a tab row under its title bar (#19797).
            if let Some((tabs, selected)) = &tab_row {
                let large = crate::prefs_ui::large_tabs(app);
                let bar = &Env::of(ui).tokens.size.bar;
                let height = if large { bar.tab_large } else { bar.tab };
                let row = egui::Panel::top(egui::IdSalt::new(("floating document tabs", id)))
                    .resizable(false)
                    .exact_size(height)
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| {
                        // The app-wide look shortens titles short of room (#27806); a floating window's tabs keep
                        // whole titles.
                        let whole = |set: &mut Overrides| {
                            set.values.set(DocumentTabLook::Whole);
                        };
                        with_env(ui, whole, |ui| DocumentTabs::new(tl!("Documents"), tabs).selected(*selected).large(large).tear_off(true).show(ui))
                    });
                row_height = row.response.rect.height();
                tab_rows.push((id, row.inner));
            }
            // The window's status bar along its bottom, before the canvas takes the rest; a zoom typed into it applies
            // to the view the canvas draws this pass.
            let host = CanvasHost { idx: doc, window: Some(id), view: key.view };
            let viewport = ui.ctx().viewport_id();
            if viewport != egui::ViewportId::ROOT
                && WindowHost::of(ui.ctx())
                    .facts(viewport)
                    .is_some_and(|facts| facts.state == WindowState::Normal && facts.outer.is_some() && facts.scale.is_some())
            {
                // The commands routed here by the menu bar or a shortcut ordinarily run inside the canvas.
                // Put them after the app's queued requests so the window can honor the same final command.
                if super::document_display::queue_routed_commands(ui.ctx(), host.canvas_id(), &mut view) {
                    fit_or_fill = asked_fit_or_fill(&view);
                }
            }
            let shown = ToolHost::shown_space(ui.ctx(), host.canvas_id()).map(|space| space.view);
            let edited = egui::Panel::bottom(egui::IdSalt::new(("floating document status", id)))
                .resizable(false)
                .frame(egui::Frame::NONE)
                .show(ui, |ui| crate::panels::document_window_status(app, ui, host, shown))
                .inner;
            if let Some(edited) = edited {
                // The window's own scale, which its canvas builds its view with: it may sit on another display.
                let ppp = ui.ctx().pixels_per_point();
                view.set_from(&edited, ppp);
            }
            // A second run of the body in one pass continues from the first run's view; the wrap rule
            // compares with the view the window started the pass with, so both runs file the same ask.
            let ctx = ui.ctx().clone();
            // The keys of a native window reach only its own input; the main window's is read in `each_pass`.
            if ctx.viewport_id() != egui::ViewportId::ROOT {
                crate::eraser_ui::track_history_input(app, &ctx);
            }
            let (mut after, canvas, sampled) = crate::shortcuts::around_document_window(app, &ctx, key, |app| {
                let out = document_window_canvas(app, ui, host, key, view.clone(), focused);
                // After the canvas and its task bar: Esc goes to the layer shown last.
                if let Some(bar) = &shown_bar {
                    title_menu_pick = title_bar_menu(app, ui, id, key, bar).map(|command| (key, command)).or(title_menu_pick);
                }
                out
            });
            sampling_press |= sampled;
            if sampled {
                sampling_viewport = ui.ctx().viewport_id();
            }
            // An idle Esc straightens the rotated view after the canvas drew, in the app's own copy of it: neither
            // the view the canvas returned nor a fit computed from it may bring the old angle back when it is stored.
            let straightened = start.rotation != 0.0 && view_of(app, key).is_some_and(|view| view.rotation == 0.0);
            // The view the window's canvas showed this pass, kept by the tool host that ran in it.
            let drawn = ToolHost::shown_space(ui.ctx(), host.canvas_id()).map(|space| {
                let mut view = space.view;
                if straightened {
                    view.rotation = 0.0;
                }
                view
            });
            // Fit Screen and Fill Screen in a floating window size the window to the result, with the preference on
            // or off: Fit Screen to the image fitted to the free area, Fill Screen to the free area (#18195).
            let sized = fit_or_fill.and_then(|command| {
                let window = FitFillWindow::new(ui.ctx(), fit_fill_area)?;
                let free = window.free_canvas(canvas);
                let drawn = drawn?;
                let ppp = ui.ctx().pixels_per_point();
                let target = super::view_target(app, doc, ppp, super::scroll_bar_thickness(app, ui));
                // With a transform box, Fit Screen shows the box too and the window wraps around both (#27773).
                let boxed = (command == ViewCommands::FitOnScreen).then(|| super::document_display::fit_transform_box(app, host, ppp, target)).flatten();
                let fitted = fit_fill_view(command, &drawn, &start, canvas, free, &boxed.unwrap_or(target), ppp);
                let wanted = if command == ViewCommands::FillScreen {
                    free
                } else {
                    // Fit wraps the window's frame around the image at the fitted zoom.
                    let mut framed = fitted;
                    framed.rect = drawn.rect;
                    match boxed {
                        // The box's handles reach past its edges: the window keeps the fit's margin around them.
                        Some(boxed) => {
                            let margin = 2.0 * super::document_display::fit_box_margin(ppp) as f32;
                            wrapped_canvas(&framed, boxed.fitted_bounds().size(), canvas) + Vec2::splat(margin)
                        }
                        None => wrapped_canvas(&framed, doc_size, canvas),
                    }
                };
                Some((window, fitted, wanted))
            });
            if let Some((window, fitted, wanted)) = sized
                && let Some(place) = window.resize(ui.ctx(), canvas, wanted)
            {
                resized_to = Some(place);
                after.set_from(&fitted, ui.ctx().pixels_per_point());
                // The window now fits this zoom: no later pass wraps it again (#18194).
                ui.ctx().data_mut(|d| {
                    d.insert_temp(zoom_key, (key, after.zoom));
                    d.remove::<ViewKey>(refit_key);
                });
            } else if let Some(drawn) = drawn {
                // An animated zoom draws the eases between the old zoom and the asked one: the window fits the
                // camera the canvas comes to rest at, not the first eased frame.
                let settled = settled(drawn.zoom, ui.ctx().pixels_per_point(), after.zoom);
                let keeps_size = keeps_size_for(ui.ctx(), id, after.zoom);
                let preference = preference && !keeps_size;
                #[cfg(test)]
                if settled && wants_wrap(true, wrap_baseline(seen, refit), &start, &after) {
                    ui.ctx().data_mut(|d| d.insert_temp(wrap_decision_key(id), preference));
                }
                if settled
                    && wants_wrap(preference, wrap_baseline(seen, refit), &start, &after)
                    && let Some(window) = FitFillWindow::new(ui.ctx(), free_area)
                {
                    (resized_to, shows_whole_image) = window.wrap(ui.ctx(), canvas, wrapped_canvas(&drawn, doc_size, canvas));
                }
                // Only the pass that drew the document records its zoom: one that drew nothing, as a window
                // yet to be shown does, keeps the change pending for the pass that draws it (#18194). So does
                // an ease still running: the wrap waits for the zoom it lands on, unless it eases a Fit or
                // Fill, whose consumed request no later pass can see.
                // A window the OS has not reported yet could not wrap: its change stays pending too (#18198).
                let os = WindowHost::of(ui.ctx());
                let has_geometry = os.facts(ui.ctx().viewport_id()).is_some_and(|facts| facts.outer.is_some() && facts.scale.is_some());
                let settled = settled && reported(os.viewports_available(), has_geometry);
                if records_zoom(settled, &start, &after) {
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(zoom_key, (key, after.zoom));
                        d.remove::<ViewKey>(refit_key);
                    });
                    zoom_landed = true;
                }
                if settled && inverted.is_some_and(|inverted| inverted.ends(frame, after.zoom)) {
                    ui.ctx().data_mut(|d| d.remove::<InvertedZoom>(invert_key));
                }
            }
            if straightened {
                after.rotation = 0.0;
            }
            view = after;
        });
        let output = inner.output;
        // Not in the body, whose second run in a pass files the same ask as the first.
        if zoom_landed {
            ui.ctx().data_mut(|d| d.remove::<Option<f32>>(keep_size_key(id)));
        }
        let os_drag = os_move_over_main(app, ui.ctx(), id, output.response.id, bar_rect, dock_target).map(|drag| (drag, command_held(app, ui.ctx())));
        let docking: Vec<TabsDrag> =
            [title_drag, os_drag].into_iter().flatten().filter(|(_, command)| drags_dock(app, *command)).map(|(drag, _)| drag).collect();
        would_dock |= docking.contains(&TabsDrag::Held);
        if docking.contains(&TabsDrag::Dropped) {
            docked.push((id, key));
            continue;
        }
        follow_os_window(app, ui.ctx(), id, output.response.id);
        // After the OS's report of this pass, which still has the window where it was.
        keep_resized_place(app, id, resized_to);
        if let Some((_, restore_minimized)) = raise.filter(|(window, _)| *window == id) {
            raise_window(ui.ctx(), output.response.id, restore_minimized);
        }
        // Any view of the active document: its active view may be a second one that was minimised before this one.
        if follow_minimized(ui.ctx(), id, output.response.id) && active_key(app).is_some_and(|active| active.doc == key.doc) {
            // By key: a later window's close in this pass may shift the document's index.
            minimized_active = Some((id, key));
        }
        sync_inline_floating_rect(app, ui.ctx(), id, output.response.id, output.response.rect);
        fit_tab_row(app, ui.ctx(), id, row_height);
        if output.close_requested.is_some() {
            if views_of(app, key.doc).len() > 1 {
                // One of two views of a document (New Window for Document): closing it leaves the document open.
                closed.push(ClosedView { key, window: id, focused: output.focused, tab: false });
            } else {
                // Closing a floating document closes the document, as in the reference application, through the
                // guarded close the tab's × takes: a document with unsaved changes asks first, and the window stays
                // until it is answered (#16415). The window goes with the document.
                let doc_id = app.session.documents()[doc].doc.id;
                super::tabs::close_document(app, ui.ctx(), doc_id);
                // A window of tabs that outlives the close shows another view, which becomes the active one after
                // this pass's closes ([`activate_shown`]), as after the tab's × (#21700 review).
                if super::tabs::document_index(app, doc_id).is_none() {
                    closed_documents.push((id, output.focused, doc_id));
                }
            }
        }
        note_floating_focus(ui.ctx(), id, output.focus_gained);
        // Whether the app has already seen this window standing without the keyboard: from then on its keyboard came
        // from the user, whoever opened the window (#16891).
        let picked_return = returning.is_some() && clicked;
        if picked_return {
            // A pointer choice ends restoration, even without native focus acknowledgement.
            // Sampling below still defers activation rather than changing the painting target.
            returning = None;
            ui.ctx().data_mut(|data| data.remove::<ScreenModeReturn>(return_key));
        }
        let brought_forward = the_user_brought_it_forward(ui.ctx(), id, output.response.id);
        if (output.focus_gained || picked_return)
            && returning.is_none()
            && !app.canvas_tools.mover.dragging()
            && crate::layer_transfer::pointer_if_armed(app, ui.ctx()).is_none()
            && active_key(app) != Some(key)
        {
            if !brought_forward && !picked_return {
                // The keyboard went to a window the app opened itself: that is not a choice of document. The
                // document that was active when the command ran stays active, and its own window is the one to
                // bring in front of the run the command opened (#16891). No activation is due later either, so
                // the sampling case below does not apply to it.
                the_app_took_the_keyboard = true;
            } else if sampling_press && app.session.active_index() != Some(doc) {
                // Sampling keeps the session's active document. Its next non-sampling gesture or genuine keyboard
                // interaction promotes the sampled window in its own input pass, before commands can edit a document.
                mark_sample(ui.ctx(), id, key, sampling_viewport);
            } else {
                activate_view(app, key);
                activated_by = Some(id);
                ui.ctx().data_mut(|d| d.remove::<DeferredActivation>(deferred_activation_key()));
            }
        }
        // A view's × on this window's tab row closes with the window's close button's closes, which know whether the
        // window held the keyboard (#16893).
        for (_, row) in tab_rows.iter_mut().filter(|(window, _)| *window == id) {
            take_view_closes(&mut row.events, id, output.focused, &mut closed);
        }
        if output.focused {
            return_facts.ambiguous_focus |= return_facts.focused_view.is_some_and(|focused| focused != key);
            return_facts.focused_view = Some(key);
            return_facts.focused_window = Some(id);
        }
        if let Some(returning) = returning {
            let host = WindowHost::of(ui.ctx());
            let viewport = host.viewport_of(output.response.id);
            return_facts.windows_ready &= viewport.and_then(|viewport| host.facts(viewport)).is_some();
            if key == returning.view {
                return_facts.target_viewport = viewport;
                return_facts.target_focused = output.focused;
            } else {
                return_facts.other_focused |= output.focused;
            }
        }
        // The active document's own window needs no mark.
        mark_embedded_sample(ui.ctx(), id, key, sampling_viewport, sampling_press && app.session.active_index() != Some(doc));
        // The whole window, with the title row it has there above its body.
        pressed_window = press_on(ui.ctx(), layer, output.response.rect).then_some(id).or(pressed_window);
        shown_by_window.push((key, output.response.id));
        // A window that took the wanted size shows the whole image: centre it. One the work area capped
        // keeps the zoomed spot.
        if shows_whole_image {
            view.center = [size.width as f32 / 2.0, size.height as f32 / 2.0];
        }
        store_view(app, key, view);
    }
    // What was done on the windows' tab rows, once every window drew: a close there may shift document indices.
    for (_, row) in tab_rows {
        let _ = super::tabs::apply(app, ui.ctx(), row);
    }
    run_title_menu_pick(app, ui.ctx(), title_menu_pick);
    // Second views closed this pass go first, so none of them is picked as the minimised window's successor.
    close_views(app, ui.ctx(), closed, activated_by);
    for (window, focused, closed) in closed_documents {
        activate_shown(app, window, focused, activated_by, Some(closed));
    }
    if let Some((window, minimized)) = minimized_active
        && active_key(app).is_some_and(|active| active.doc == minimized.doc)
        && let Some(next) = frontmost_visible(app, ui.ctx(), window)
    {
        activate_view(app, next);
    }
    finish_screen_mode_return(app, ui.ctx(), returning, return_key, return_facts);
    settle_embedded_mark(app, ui.ctx(), pressed_window);
    // A window the app opened took the keyboard as it opened: the document that was active when the command ran is
    // still the active one, so its own window is the one the system should hold the keyboard in (#16891). The
    // request goes after the loop, because the window the command opened last is the one that took the keyboard.
    if the_app_took_the_keyboard {
        let host = WindowHost::of(ui.ctx());
        let active = active_key(app);
        if let Some((_, container)) = shown_by_window.iter().find(|(key, _)| Some(*key) == active)
            && let Some(viewport) = host.viewport_of(*container)
        {
            host.act(viewport, WindowAction::Focus);
        }
    }
    // A window whose title bar was dropped on the main window's tabs goes back into them, its document in front.
    for (id, key) in docked {
        would_dock = false;
        dock_last(app, id);
        activate_view(app, key);
        // The OS window closes in the next pass, the first that no longer shows it; nothing else may ask for one.
        ui.ctx().request_repaint();
    }
    if would_dock {
        mark_dock_area(app, ui);
    }
}

/// A view whose floating window's close button was pressed while its document has another view, or whose tab on a
/// floating window's tab row was closed.
#[derive(Clone, Copy, Debug)]
struct ClosedView {
    key: ViewKey,
    /// The floating window that showed it.
    window: u64,
    /// Whether that window held the keyboard.
    focused: bool,
    /// Closed by its tab's × (or a middle click) rather than the window's close button.
    tab: bool,
}

/// Runs the command picked in a window's title bar menu this pass, as the menu bar's runs, once every window drew: it
/// may open a dialog or a document. Not for a document whose window closed it in this pass: the command would reach the
/// document active after it.
fn run_title_menu_pick(app: &mut PhotocraftApp, ctx: &egui::Context, pick: Option<(ViewKey, &'static str)>) {
    if let Some((key, command)) = pick
        && super::tabs::document_index(app, key.doc).is_some()
    {
        activate_view(app, key);
        crate::shortcut_dispatch::dispatch(app, ctx, command);
    }
}

/// Moves the view closes among a floating window's tab-row `events` to `closed`, as closes in `window`, which held the
/// keyboard when `focused`.
fn take_view_closes(events: &mut Vec<DocumentTabsEvent<DocTab>>, window: u64, focused: bool, closed: &mut Vec<ClosedView>) {
    events.retain(|event| match event {
        DocumentTabsEvent::CloseRequested(DocTab::View(key)) => {
            closed.push(ClosedView { key: *key, window, focused, tab: true });
            false
        }
        _ => true,
    });
}

/// Closes the views whose window's close button or tab was pressed this pass ([`ClosedView`]). `activated_by` is the
/// floating window whose focus gain activated a view this pass: a later choice than any close's, which it keeps.
fn close_views(app: &mut PhotocraftApp, ctx: &egui::Context, closed: Vec<ClosedView>, activated_by: Option<u64>) {
    for ClosedView { key, window, focused, tab } in closed {
        let open = super::tabs::document_index(app, key.doc).is_some();
        let alone = if tab {
            // The tab's close, with its guards: a document's last view closes the document through the guarded close.
            let alone = views_of(app, key.doc).len() > 1;
            super::tabs::close_tab(app, ctx, key);
            alone && !views_of(app, key.doc).contains(&key)
        } else {
            // The window's close button keeps the tab's Perspective Crop guard.
            !super::tabs::perspective_crop_keeps(app, key) && close_view(app, key)
        };
        // A document's last tab whose guarded close went through: the document is gone, and the window of tabs shows
        // another document's view, which the document closed last may not have left active (#21700 review).
        let removed = tab && open && super::tabs::document_index(app, key.doc).is_none();
        if alone || removed {
            activate_shown(app, window, focused, activated_by, removed.then_some(key.doc));
        } else if !tab && views_of(app, key.doc) == [key] {
            // Both views of a document closed in one pass: the second is its last view by now, and closing it closes
            // the document through the guarded close.
            super::tabs::close_document(app, ctx, key.doc);
        }
    }
}

/// After a close in the floating window `window`, which held the keyboard when `focused`: a window of tabs stays with
/// its other tabs and keeps the keyboard, and no focus gain follows, so the view it shows now is the active one, as a
/// focus gain on it would make it (#16893). When the close took the document `closed` (`None` when it took only a
/// view), the neighbouring tab it picked first does not count as used, unless the window shows that document. Another
/// window that took the keyboard in this pass (`activated_by`) keeps the view its focus gain activated; a window that
/// is gone activates nothing.
fn activate_shown(app: &mut PhotocraftApp, window: u64, focused: bool, activated_by: Option<u64>, closed: Option<DocId>) {
    if focused
        && activated_by.is_none_or(|by| by == window)
        && let Some(shown) = window_shows(app, window)
        && active_key(app) != Some(shown)
    {
        // The neighbouring tab the close picked first was a stop-gap: only the view the window shows counts as used.
        if let Some(closed) = closed {
            app.session.discard_provisional_use(closed, shown.doc);
        }
        activate_view(app, shown);
    }
}

/// The view the floating window `window` shows, `None` once it is gone.
fn window_shows(app: &PhotocraftApp, window: u64) -> Option<ViewKey> {
    let (group, _) = app.ui.document_windows.floating.iter().find(|(group, _)| group.id == window)?;
    group.shown.or_else(|| group.documents.first().copied())
}

fn raise_window(ctx: &egui::Context, container: egui::Id, restore_minimized: bool) {
    let host = WindowHost::of(ctx);
    if let Some(viewport) = host.viewport_of(container) {
        let minimized = ctx.input(|input| input.raw.viewports.get(&viewport).and_then(|info| info.minimized) == Some(true));
        if restore_minimized || !minimized {
            host.act(viewport, WindowAction::Focus);
        }
    } else {
        craft::ui::runtime::overlay::raise(ctx, container);
    }
}

#[cfg(test)]
#[path = "activate_raises_floating_window_tests.rs"]
mod activate_raises_floating_window_tests;

/// Whether the floating document window `window` (the container `container`) took the keyboard because the user
/// brought it forward. The app has to have seen the window standing without the keyboard once for that: a window
/// that arrives holding it, as every window of Float All in Windows does as it opens, was opened by the app, and
/// its keyboard is not a choice of document (#16891).
///
/// Once the app has seen a window without the keyboard it reads every later focus gain of that window as the user's,
/// because it cannot tell the user's click from a window system that hands the keyboard back to the window it opened
/// last - which is also what a refused focus request leaves behind, on Windows among a run of windows that is still
/// being created. That case belongs to the manual look at the window system; no test of ours can tell the two apart.
fn the_user_brought_it_forward(ctx: &egui::Context, window: u64, container: egui::Id) -> bool {
    let host = WindowHost::of(ctx);
    // A window the system has told the app nothing about is not yet known to be standing without the keyboard.
    let standing = host.viewport_of(container).and_then(|viewport| host.facts(viewport)).is_some_and(|facts| !facts.focused);
    let key = egui::Id::unique(("document window without the keyboard", window));
    let seen = ctx.data(|d| d.get_temp::<bool>(key)).unwrap_or(false) || standing;
    if seen {
        ctx.data_mut(|d| d.insert_temp(key, true));
    }
    seen
}

/// The tab row of floating window `id` and its selected tab: one tab per view when the window holds more than one,
/// `None` otherwise.
fn window_tabs(app: &PhotocraftApp, id: u64) -> Option<(Vec<DocumentTab<DocTab>>, DocTab)> {
    let (group, _) = app.ui.document_windows.floating.iter().find(|(g, _)| g.id == id)?;
    if group.documents.len() < 2 {
        return None;
    }
    let docs = app.session.documents();
    let tabs: Vec<DocumentTab<DocTab>> = group
        .documents
        .iter()
        .filter_map(|&key| {
            let i = super::tabs::document_index(app, key.doc)?;
            let st = docs.get(i)?;
            let zoom = view_of(app, key).map_or(100.0, |v| v.zoom * 100.0);
            let title = super::tabs::tab_title_at(app, i, zoom);
            Some(DocumentTab::new(DocTab::View(key), title.clone()).tooltip(title).modified(st.is_dirty()).spaced_mark(true))
        })
        .collect();
    let selected = DocTab::View(group.shown.or_else(|| group.documents.first().copied())?);
    Some((tabs, selected))
}

/// A drag of a floating window by its title bar with the pointer over the main window's tabs, as of this pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TabsDrag {
    /// The button is still down.
    Held,
    /// The button went up here.
    Dropped,
}

/// Whether a floating window dragged over the main window's tabs docks into them: Preferences › Workspace › Enable
/// Floating Document Window Docking, which holding Ctrl (Cmd on macOS, `command`) reverses for the drag (#26018).
fn drags_dock(app: &PhotocraftApp, command: bool) -> bool {
    app.session.prefs().workspace.enable_floating_document_window_docking != command
}

/// The main window's tab strip as a place to dock a floating window, in its points. None while a dialog is open: the
/// window stays floating, shows no frame, and the document order cannot change under a dialog that holds a tab's
/// position (Apply Image's Source) or refuses `document.move` (the live-shape question).
fn dock_target(app: &PhotocraftApp) -> Option<Rect> {
    if app.dialog_open() { None } else { app.dock_drop_rect }
}

/// Whether Ctrl (Cmd on macOS) is down during an OS move, in which the app sees no key events: read from the OS
/// (`Services::command_down`), else the last the app's input told.
fn command_held(app: &PhotocraftApp, ctx: &egui::Context) -> bool {
    app.services.command_down.as_ref().and_then(|down| down()).unwrap_or_else(|| ctx.input(|i| i.modifiers.command))
}

/// Docks the floating window `id` into the main window's tabs, its documents behind the ones there: the tabs follow the
/// document order, so they move to its end (#26018). A document with another view in the tabs keeps its place: its views
/// stay side by side, and moving it would move a tab that was not dropped.
fn dock_last(app: &mut PhotocraftApp, id: u64) {
    let windows = &app.ui.document_windows;
    let mut views = windows.floating.iter().find(|(group, _)| group.id == id).map(|(group, _)| group.documents.clone()).unwrap_or_default();
    views.retain(|key| !windows.docked.iter().any(|group| group.documents.iter().any(|docked| docked.doc == key.doc)));
    close_window(app, id);
    let last = app.session.documents().len().saturating_sub(1);
    for key in views {
        if let Some(from) = super::tabs::document_index(app, key.doc)
            && from != last
            && let Err(error) = app.run("document.move", serde_json::json!({"document": from, "to": last}))
        {
            app.ui.status = error;
            app.ui.status_error = true;
        }
    }
}

/// Outlines the main window's document area, its tabs included, while a floating window held over the tabs would dock
/// into them (#26018).
fn mark_dock_area(app: &PhotocraftApp, ui: &egui::Ui) {
    let Some(tabs) = app.dock_drop_rect else { return };
    let area = app.document_arrange_area.map_or(tabs, |documents| tabs.union(documents));
    let stroke = egui::Stroke::new(Env::of(ui).tokens.stroke.thick, crate::theme::Tokens::get(ui.ctx()).accent);
    let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("floating document dock area"));
    ui.ctx().layer_painter(layer).rect_stroke(area, 0.0, stroke, egui::StrokeKind::Inside);
}

/// Whether an OS move of the floating window `window` (the container `container`) by its title bar (`bar`, in the
/// window's points) has the pointer on the bar over `target`, the main window's tab strip in its points, and whether it
/// ended there this pass. Where the platform answers the window's hit test (Windows, the app-drawn frame), the OS runs
/// the move and the app sees neither the press nor the release: the window moving from one pass to the next starts it,
/// the physical primary button going up (`Services::primary_down`) ends it, and the OS pointer (`Services::cursor_pos`)
/// says where (#16415).
fn os_move_over_main(
    app: &mut PhotocraftApp,
    ctx: &egui::Context,
    window: u64,
    container: egui::Id,
    bar: Option<Rect>,
    target: Option<Rect>,
) -> Option<TabsDrag> {
    let host = WindowHost::of(ctx);
    let facts = host.viewport_of(container).and_then(|viewport| host.facts(viewport))?;
    let (last_key, moving_key) = (egui::Id::unique(("floating document place", window)), egui::Id::unique(("floating document moving", window)));
    let previous = ctx.data(|d| d.get_temp::<Rect>(last_key));
    ctx.data_mut(|d| d.insert_temp(last_key, facts.inner));
    // A move keeps the size; a resize or a wrap to the zoom is no move.
    let moved = previous.is_some_and(|before| before.min != facts.inner.min && (before.size() - facts.inner.size()).length() < 0.5);
    let down = app.services.primary_down.as_ref()?();
    // The OS may run the whole move between two of the app's passes (Windows draws no frame of the app while it
    // moves a window), so a move first seen with the button up ends at once.
    let moving = ctx.data(|d| d.get_temp::<bool>(moving_key).unwrap_or(false)) || moved;
    if !moving {
        ctx.data_mut(|d| d.insert_temp(moving_key, false));
        return None;
    }
    if down {
        ctx.data_mut(|d| d.insert_temp(moving_key, true));
        // Nothing wakes the app when the OS move ends, or when Ctrl goes down or up in it: look again soon while it lasts.
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    } else {
        ctx.data_mut(|d| d.remove_temp::<bool>(moving_key));
    }
    let (bar, target, main) = (bar?, target?, host.facts(egui::ViewportId::ROOT)?);
    let pointer = app.services.cursor_pos.as_mut().and_then(|cursor| cursor(ctx))?;
    // The pointer is in the main window's points; the release on the bar is where the move held the window.
    let on_bar = bar.translate(facts.inner.min.to_vec2()).expand(2.0).contains(main.inner.min + pointer.to_vec2());
    (on_bar && target.contains(pointer)).then_some(if down { TabsDrag::Held } else { TabsDrag::Dropped })
}

/// Whether a move of the floating window `window` by its title bar (`bar`, in the window's points) has the pointer over
/// `target`, the main window's tab strip in its points (`PhotocraftApp::dock_drop_rect`), and whether it ends there this
/// pass: the press on the bar notes where the window was, and the release, which the runtime adds once the OS move ends,
/// drops the window when it moved and the pointer is over the strip (#16415). A click on the bar, which moves nothing,
/// drops nothing.
fn dragged_over_main(ui: &egui::Ui, window: u64, bar: Rect, target: Option<Rect>) -> Option<TabsDrag> {
    let ctx = ui.ctx();
    let host = WindowHost::of(ctx);
    let facts = host.facts(ctx.viewport_id())?;
    let key = egui::Id::unique(("floating document press", window));
    let (pressed, released, down, pos) =
        ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released(), i.pointer.primary_down(), i.pointer.interact_pos()));
    if pressed && pos.is_some_and(|p| bar.contains(p)) {
        ctx.data_mut(|d| d.insert_temp(key, facts.inner.min));
        return None;
    }
    let (start, drag) = if released {
        (ctx.data_mut(|d| d.remove_temp::<egui::Pos2>(key))?, TabsDrag::Dropped)
    } else if down {
        let start = ctx.data(|d| d.get_temp::<egui::Pos2>(key))?;
        // On macOS the OS runs the move and sends the app no pointer or key events, and a window move runs no pass:
        // ask the main window, whose pass paints the frame, to look again soon for as long as the press lasts. (Where
        // the framework adds the release on the first pass after the move starts, an extra pass would only end it sooner.)
        if cfg!(target_os = "macos") {
            ctx.request_repaint_after_for(std::time::Duration::from_millis(50), egui::ViewportId::ROOT);
        }
        (start, TabsDrag::Held)
    } else {
        return None;
    };
    let (target, main, pos) = (target?, host.facts(egui::ViewportId::ROOT)?, pos?);
    let over = target.translate(main.inner.min.to_vec2()).contains(facts.inner.min + pos.to_vec2());
    (start != facts.inner.min && over).then_some(drag)
}

/// Grows the floating window `window` by its tab row when the row appears and shrinks it by the row when the row goes,
/// so its canvas keeps its size as the window goes from one document to two and back (#20664). `row` is the height
/// of the tab row the window showed this pass, `0` without one; the window changes by how far it differs from the
/// row it was last fitted to, which also follows a row that changes height (Large Tabs).
fn fit_tab_row(app: &mut PhotocraftApp, ctx: &egui::Context, window: u64, row: f32) {
    let key = egui::Id::unique(("floating document tab row", window));
    // A window not yet fitted has no row in its rect: every floating window starts with one document (Float in Window,
    // a tab torn off, Float All) and gains a tab later (`join_active_window`, New Window for Document).
    let (fitted, mut owed, left) = ctx.data(|d| d.get_temp::<(f32, f32, f32)>(key)).unwrap_or((0.0, 0.0, 0.0));
    // A window whose height changed since it was fitted owes nothing; a new width alone keeps what it owes. Checked on
    // every pass, so a height that changes there and back counts too.
    let height = app.ui.document_windows.floating.iter().find(|(group, _)| group.id == window).map(|(_, rect)| rect.height());
    if owed > 0.0 && height.is_some_and(|height| (height - left).abs() >= 0.5) {
        owed = 0.0;
        ctx.data_mut(|d| d.insert_temp(key, (fitted, owed, left)));
    }
    let grow = row - fitted;
    if !grow.is_finite() || grow.abs() < 0.5 {
        return;
    }
    if let Some((_, rect)) = app.ui.document_windows.floating.iter_mut().find(|(group, _)| group.id == window) {
        let (bottom, owed) = fitted_bottom(rect.min.y, rect.max.y, fitted, owed, row);
        rect.max.y = bottom;
        let left = rect.height();
        ctx.data_mut(|d| d.insert_temp(key, (row, owed, left)));
        // The pass that drew the window is over: another places it at its new size without waiting for input.
        ctx.request_repaint();
    }
}

/// The bottom edge of a window from `top` to `bottom` once its tab row goes from `fitted` to `row`, and the height the
/// window still owes its row. Never below the window's smallest height, which the OS holds it at: a row taken off a
/// window at that height leaves the window as it is, and the next row is added to the height it really has. A row that
/// only changes height (a Large Tabs preview) keeps what the smallest height held back as owed and takes it from its
/// growth, so the row's way back leaves the window as it was (#26017).
fn fitted_bottom(top: f32, bottom: f32, fitted: f32, owed: f32, row: f32) -> (f32, f32) {
    let resized = fitted > 0.0 && row > 0.0;
    let mut owed = if resized { owed } else { 0.0 };
    let mut grow = row - fitted;
    if grow > 0.0 {
        let repaid = owed.min(grow);
        owed -= repaid;
        grow -= repaid;
    }
    let wanted = bottom + grow;
    let placed = wanted.max(top + MIN_SIZE.y);
    if resized {
        owed += placed - wanted;
    }
    (placed, owed)
}

/// Keeps `place`, where a zoom or a fit has just put the floating window `id` ([`FitFillWindow::place`]).
fn keep_resized_place(app: &mut PhotocraftApp, id: u64, place: Option<Rect>) {
    if let Some(place) = place
        && let Some((_, rect)) = app.ui.document_windows.floating.iter_mut().find(|(group, _)| group.id == id)
    {
        *rect = place;
    }
}

/// Keeps the rect the floating window `window` is placed at (`DocumentWindow::first_placed`, the container `container`)
/// where its OS window is. The placed rect is the caller's: the framework puts the window back there on every pass, so
/// without this a move by the title bar or by the OS snapped back at the next pass (#16415). A minimized or maximized
/// window keeps the normal rect.
fn follow_os_window(app: &mut PhotocraftApp, ctx: &egui::Context, window: u64, container: egui::Id) {
    let host = WindowHost::of(ctx);
    let viewport = host.viewport_of(container);
    if let Some(vp) = viewport {
        let key = egui::Id::unique(("floating document viewport", window));
        ctx.data_mut(|d| d.insert_temp(key, vp));
    }
    let Some(facts) = viewport.and_then(|vp| host.facts(vp)) else { return };
    if facts.state != WindowState::Normal {
        return;
    }
    // The outer origin with the inner size, as the framework places the window: it takes the rect's size as the inner
    // size, so the outer size of a decorated window (the system's title bar) would grow it by its frame every pass.
    let placed = Rect::from_min_size(facts.outer.unwrap_or(facts.inner).min, facts.inner.size());
    if !placed.is_finite() || placed.width() <= 0.0 || placed.height() <= 0.0 {
        return;
    }
    // Only a place the OS reports anew is where the window went: a size the app gave the rect since (a tab row's,
    // #20664) holds, though the facts of the passes before the OS applies it still have the window where it was. A
    // report that moves the window but keeps a side of the size the OS last reported is a move while that side is
    // pending: the window goes where the OS has it and keeps that side as the app gave it.
    let key = egui::Id::unique(("floating document reported", window));
    let last = ctx.data(|d| d.get_temp::<Rect>(key));
    if last == Some(placed) {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(key, placed));
    if let Some((_, rect)) = app.ui.document_windows.floating.iter_mut().find(|(group, _)| group.id == window) {
        *rect = match last {
            // Each side of the size on its own: a width the OS reports anew does not take a height the app gave the rect
            // that the OS has not applied yet, nor the other way round.
            Some(last) => {
                let width = if last.width() == placed.width() { rect.width() } else { placed.width() };
                let height = if last.height() == placed.height() { rect.height() } else { placed.height() };
                Rect::from_min_size(placed.min, egui::vec2(width, height))
            }
            None => placed,
        };
    }
}

/// The floating windows from the one focused longest ago to the one focused last, the main window as `None`: the
/// stacking order a minimized window's successor is taken from (#19794).
fn stacking_key() -> egui::Id {
    egui::Id::unique("floating document stacking")
}

/// Puts `window` (`None` for the main window) at the front of the stacking order.
pub(crate) fn raise_in_stacking(ctx: &egui::Context, window: Option<u64>) {
    ctx.data_mut(|d| {
        let stacking = d.get_temp_mut_or_default::<Vec<Option<u64>>>(stacking_key());
        stacking.retain(|stacked| *stacked != window);
        stacking.push(window);
    });
}

/// The floating windows from back to front: the windows never focused at the back in the order they stand in, then
/// the focused ones from the one focused longest ago to the one focused last, and the window of the active document
/// at the very front, since making a window's document active brings that window forward.
pub(crate) fn floating_back_to_front(app: &PhotocraftApp) -> Vec<u64> {
    let floating = &app.ui.document_windows.floating;
    let ids: Vec<u64> = floating.iter().map(|(group, _)| group.id).collect();
    let stacking = app.ctx().data(|d| d.get_temp::<Vec<Option<u64>>>(stacking_key())).unwrap_or_default();
    let focused: Vec<u64> = stacking.into_iter().flatten().filter(|window| ids.contains(window)).collect();
    let mut order: Vec<u64> = ids.into_iter().filter(|window| !focused.contains(window)).collect();
    order.extend(focused);
    let active = active_key(app);
    if let Some(front) = floating.iter().find(|(group, _)| active.is_some_and(|key| group.documents.contains(&key))).map(|(group, _)| group.id) {
        order.retain(|window| *window != front);
        order.push(front);
    }
    order
}

/// Whether the floating window `window` (the container `container`) is minimized now and was not in the last pass. A
/// focused window that is not minimized comes to the front of the stacking order.
fn follow_minimized(ctx: &egui::Context, window: u64, container: egui::Id) -> bool {
    let host = WindowHost::of(ctx);
    let Some(facts) = host.viewport_of(container).and_then(|viewport| host.facts(viewport)) else { return false };
    let minimized = facts.state == WindowState::Minimized;
    if facts.focused && !minimized {
        raise_in_stacking(ctx, Some(window));
    }
    let key = egui::Id::unique(("floating document minimized", window));
    let was = ctx.data_mut(|d| {
        let was = d.get_temp::<bool>(key).unwrap_or(false);
        d.insert_temp(key, minimized);
        was
    });
    minimized && !was
}

/// The view to activate when the floating window `minimized` goes away while its view is active: `None` when another
/// visible window still shows the active document (it stays active), otherwise the view of the frontmost visible window
/// other than `minimized`, in the stacking order (floating windows never focused behind those that were, the main
/// window last): a floating window that is not minimized shows its view, and the main window, while not minimized and
/// showing a document canvas, its docked view. `None` when no other view is visible.
fn frontmost_visible(app: &PhotocraftApp, ctx: &egui::Context, minimized: u64) -> Option<ViewKey> {
    let active = active_key(app)?.doc;
    let floating: Vec<u64> = app.ui.document_windows.floating.iter().map(|(group, _)| group.id).collect();
    let stacking = ctx.data_mut(|d| {
        let stacking = d.get_temp_mut_or_default::<Vec<Option<u64>>>(stacking_key());
        stacking.retain(|stacked| stacked.is_none_or(|window| floating.contains(&window)));
        stacking.clone()
    });
    let never_focused = floating.iter().rev().filter(|window| !stacking.contains(&Some(**window))).map(|window| Some(*window));
    let main_unstacked = (!stacking.contains(&None)).then_some(None);
    let visible = stacking.iter().rev().copied().chain(never_focused).chain(main_unstacked).filter_map(|window| match window {
        Some(window) if window == minimized => None,
        Some(window) => {
            let hidden = ctx.data(|d| d.get_temp::<bool>(egui::Id::unique(("floating document minimized", window)))).unwrap_or(false);
            let (group, _) = app.ui.document_windows.floating.iter().find(|(group, _)| group.id == window)?;
            let shown = group.shown.or_else(|| group.documents.first().copied())?;
            if hidden || super::tabs::document_index(app, shown.doc).is_none() { None } else { Some(shown) }
        }
        None => {
            let main_minimized = WindowHost::of(ctx).facts(egui::ViewportId::ROOT).is_some_and(|facts| facts.state == WindowState::Minimized);
            // The main window can be visible while Home or a job preview occupies its document area.
            if main_minimized || app.drop_canvas_rect.is_none() { None } else { super::tabs::main_canvas_key(app) }
        }
    });
    let mut next = None;
    for key in visible {
        if key.doc == active {
            return None;
        }
        next.get_or_insert(key);
    }
    next
}

/// Keeps the stored placement rectangle in sync for floating windows not backed by an OS viewport.
fn sync_inline_floating_rect(app: &mut PhotocraftApp, ctx: &egui::Context, id: u64, container: egui::Id, rect: Rect) {
    if let Some((_, r)) = app.ui.document_windows.floating.iter_mut().find(|(g, _)| g.id == id)
        && WindowHost::of(ctx).viewport_of(container).is_none()
        && rect.is_finite()
        && rect.width() > 0.0
    {
        *r = rect;
    }
}

/// Raises a floating window in the stacking order when it gains focus.
fn note_floating_focus(ctx: &egui::Context, id: u64, focus_gained: bool) {
    if focus_gained {
        raise_in_stacking(ctx, Some(id));
    }
}

/// Document windows ordered front-to-back by focus stacking: `Some(idx)` for floating window
/// index `idx` in `app.ui.document_windows.floating`, and `None` for the main window (`ROOT`).
/// Never-focused floating windows follow focused ones in reverse creation order, with `None` last
/// if the main window has not been recorded in the stacking order.
pub(crate) fn windows_front_to_back(app: &PhotocraftApp, ctx: &egui::Context) -> Vec<Option<usize>> {
    let floating = &app.ui.document_windows.floating;
    let stacking = ctx.data(|d| d.get_temp::<Vec<Option<u64>>>(stacking_key())).unwrap_or_default();
    let mut order = Vec::with_capacity(floating.len() + 1);
    for entry in stacking.iter().rev() {
        let mapped = match entry {
            Some(window_id) => {
                let Some(pos) = floating.iter().position(|(g, _)| g.id == *window_id) else { continue };
                Some(pos)
            }
            None => None,
        };
        if !order.contains(&mapped) {
            order.push(mapped);
        }
    }
    for pos in (0..floating.len()).rev() {
        if !order.contains(&Some(pos)) {
            order.push(Some(pos));
        }
    }
    if !order.contains(&None) {
        order.push(None);
    }
    order
}

/// The viewport facts for the floating window `window`, if it is rendered in an OS window.
pub(crate) fn viewport_facts(ctx: &egui::Context, window: u64) -> Option<craft::ui::runtime::windows::WindowFacts> {
    let key = egui::Id::unique(("floating document viewport", window));
    let viewport = ctx.data(|d| d.get_temp::<egui::ViewportId>(key))?;
    let host = WindowHost::of(ctx);
    host.facts(viewport)
}

/// Whether the floating window `window` is currently minimized in its OS window.
pub(crate) fn is_minimized(ctx: &egui::Context, window: u64) -> bool {
    viewport_facts(ctx, window).is_some_and(|f| f.state == WindowState::Minimized)
}

/// The title bar of a floating document window with the app-drawn frame (`Frame::Integrated`, the default on Windows
/// and Linux): the app mark, document title, move band and caption buttons. `DocumentWindow` leaves that bar to its
/// body there (#16415); without it the window could not be moved, minimized, maximized or closed. With the system's
/// frame the OS draws the bar, and where OS windows are unavailable the fallback layer has its own title row, so
/// nothing is drawn then. Returns the bar as shown, or `None` with no bar.
fn window_title_bar(ui: &mut egui::Ui, title: Title) -> Option<ShownBar> {
    let host = WindowHost::of(ui.ctx());
    if !host.viewports_available() || matches!(host.frame(), Frame::Native) {
        return None;
    }
    let mut mark = Rect::NOTHING;
    let out = TitleBar::new().show_titled(
        ui,
        title,
        |ui, _| {
            mark = crate::panels::brand::mark().show(ui).rect;
        },
        |_, _| {},
    );
    Some(ShownBar { rect: out.response.rect, close: out.close_requested, mark, response: out.response })
}

#[cfg(test)]
#[path = "floating_title_bar_icon_tests.rs"]
mod floating_title_bar_icon_tests;

/// A floating document window's title bar as this pass showed it.
struct ShownBar {
    /// Its rect, in the window's points.
    rect: Rect,
    /// Its Close was clicked.
    close: bool,
    /// The app mark's rect, in the window's points.
    mark: Rect,
    /// The bar's response, which its menu hangs from.
    response: egui::Response,
}

/// The entries of a floating document window's title bar menu, with the menu bar's labels and command ids; `None` is
/// a separator. The order is the reference application's (#27778).
const TITLE_BAR_MENU: [Option<(&str, &str)>; 7] = [
    Some(("Duplicate…", "image.duplicate")),
    Some(("Image Size…", "image.imageSize")),
    Some(("Canvas Size…", "image.canvasSize")),
    None,
    Some(("File Info…", "file.fileInfo")),
    None,
    Some(("Print…", "file.print")),
];

/// A floating window's title bar menu between passes.
#[derive(Clone, Copy, Default)]
struct TitleBarMenu {
    /// The view the open menu acts on and the point it hangs from.
    open: Option<(ViewKey, egui::Pos2)>,
    /// The last press of the secondary button in the window went down on the bar's move band.
    pressed_here: bool,
    /// The app's frame that last showed the bar.
    frame: u64,
}

/// The menu a right click on the title bar `bar` of the floating window `window` opens at the pointer (#27778), and
/// assistive technology's context menu action on the bar opens under it, in neither case while a dialog is open. The request makes the view `key`, which the window shows, the active one, so the entries are enabled as in the menu bar.
/// The app mark, the caption buttons and the resize edges open nothing. Returns the command picked in this pass.
fn title_bar_menu(app: &mut PhotocraftApp, ui: &mut egui::Ui, window: u64, key: ViewKey, bar: &ShownBar) -> Option<&'static str> {
    let ctx = ui.ctx().clone();
    let id = egui::Id::unique(("floating document title bar menu", window));
    let mut menu = ctx.data(|d| d.get_temp::<TitleBarMenu>(id)).unwrap_or_default();
    // A frame without the bar took its menu away: it stays closed when the bar shows again.
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    if menu.frame.saturating_add(1) < frame {
        menu = TitleBarMenu::default();
    }
    menu.frame = frame;
    let regions = WindowHost::of(&ctx).caption_regions(ctx.viewport_id());
    let on_band =
        |at: egui::Pos2| bar.rect.contains(at) && !bar.mark.contains(at) && regions.as_ref().is_some_and(|regions| regions.hit(at) == Some(WindowHit::Move));
    // A drag with the secondary button that began elsewhere (a brush resize on the canvas) and ends here is no click.
    let (pressed, ends_released) = ctx.input(|i| {
        let secondary = |event: &egui::Event| match event {
            egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, .. } => Some((*pos, *pressed)),
            _ => None,
        };
        let pressed = i.events.iter().rev().filter_map(secondary).find(|(_, pressed)| *pressed).map(|(at, _)| at);
        (pressed, i.events.iter().rev().find_map(secondary).is_some_and(|(_, pressed)| !pressed))
    });
    if let Some(at) = pressed {
        menu.pressed_here = on_band(at);
    }
    // Under a dialog nothing opens, whether the press never came (the modal drops it) or the system replays it with its
    // release in this pass (a caption click on Windows), after the modal dropped the presses.
    let clicked = Opener::context_release_at(&bar.response).filter(|&at| !app.dialog_open() && menu.pressed_here && on_band(at));
    // A release ends its press: one whose own press never came, as under a modal dialog, opens nothing.
    menu.pressed_here &= !ends_released;
    offer_context_menu(&ctx, bar.response.id);
    let requested = Opener::context_key_at(&bar.response).filter(|_| !app.dialog_open()).map(|rect| rect.left_bottom());
    if let Some(at) = clicked.or(requested) {
        if active_key(app) != Some(key) {
            activate_view(app, key);
            ctx.data_mut(|d| d.remove::<DeferredActivation>(deferred_activation_key()));
        }
        menu.open = Some((key, at));
    }
    // The menu goes when the window turns to another view.
    menu.open = menu.open.filter(|(view, _)| *view == key);
    let mut picked = None;
    if let Some((_, at)) = menu.open {
        let lang = crate::i18n::current();
        let entries: Vec<Entry<&'static str>> = TITLE_BAR_MENU
            .iter()
            .map(|entry| match *entry {
                Some((label, command)) => Entry::new(command, crate::i18n::tr_id(lang, command, label)).enabled(crate::menus::is_enabled(app, command)),
                None => Entry::separator(),
            })
            .collect();
        let mut open = true;
        picked = Menu::new(tl!("Document Window"))
            .opened_by(&bar.response, Trigger::Manual)
            .anchor(Anchor::Point(at))
            .open(Bind::bound(&mut open))
            .pick(ui, &entries)
            .picked;
        if !open || picked.is_some() {
            menu.open = None;
        }
    }
    ctx.data_mut(|d| d.insert_temp(id, menu));
    picked
}

/// The floating window and actual viewport whose Eyedropper sample deferred session activation.
#[derive(Clone, Copy)]
struct DeferredActivation {
    window: u64,
    /// The view the window showed when it sampled.
    view: ViewKey,
    viewport: egui::ViewportId,
}

/// Only the window that last gained OS focus through sampling has a deferred activation.
fn deferred_activation_key() -> egui::Id {
    egui::Id::unique("floating document window activation deferred")
}

/// A sample in a window drawn inside the main window, until the pass ends and it becomes the mark.
fn embedded_sample_key() -> egui::Id {
    egui::Id::unique("floating document window embedded sample")
}

/// The pass (of the main window) in which a key made its sampled window's document active.
fn sampled_key_pass_key() -> egui::Id {
    egui::Id::unique("floating document window sampled key pass")
}

/// A left or right press in this canvas: the tool's, or the one that opens its menu or picker, which work on the front
/// view (#16897). A press on the main window's canvas counts either button too.
fn tool_press_in_canvas(ui: &egui::Ui, rect: Rect) -> bool {
    use craft::behavior::PointerButton;
    let press = craft::ui::runtime::pointer::press_state(ui.ctx()).press;
    press.is_some_and(|press| matches!(press.button, PointerButton::Primary | PointerButton::Secondary)) && press_on(ui.ctx(), ui.layer_id(), rect)
}

/// A press of any button in `rect` of `layer`, with no other layer over it there.
fn press_on(ctx: &egui::Context, layer: egui::LayerId, rect: Rect) -> bool {
    let rect = ctx.layer_transform_to_global(layer).map_or(rect, |transform| transform * rect);
    craft::ui::runtime::pointer::press_state(ctx)
        .press
        .is_some_and(|press| rect.contains(press.origin) && ctx.layer_id_at(press.origin).is_none_or(|top| top == layer))
}

/// The canvas `host` of a document window, showing the view `key`, drawn in its own viewport.
/// Returns the view after this frame's input and the canvas rect.
///
/// While a framework modal is open in the main viewport, the framework drops presses, keys, wheel
/// and text in this viewport (`drop_under_modal`) and keeps moves and releases, so the canvas is as
/// inert as the main one's; no layer of its own is needed here.
pub(super) fn document_window_canvas(
    app: &mut PhotocraftApp,
    ui: &mut egui::Ui,
    host: CanvasHost,
    key: ViewKey,
    view: View,
    focused: bool,
) -> (View, Rect, bool) {
    let mut out = (view.clone(), Rect::NOTHING, false);
    egui::CentralPanel::default().frame(egui::Frame::NONE.fill(crate::theme::Tokens::get(ui.ctx()).canvas)).show(ui, |ui| {
        let rect = ui.available_rect_before_wrap();
        let doc = host.idx;
        let window = host.window.unwrap_or_default();
        // Only the tool's sampling callbacks use this read target; hover and a gesture owned
        // by another canvas never sample here. Do not depend on raw egui button transitions:
        // framework-injected pointer presses must take the same document-scoped path.
        let held_sample = super::tools::inactive_eyedropper_owns(app, host);
        let scoped = app.session.active_index() != Some(doc) && (super::sampling::plain_eyedropper(app, ui.ctx()) || held_sample);
        let mods = craft::ui::runtime::pointer::mods(ui.ctx());
        let focus_only = !scoped
            && app.session.active_index() != Some(doc)
            && app.ui.tool == crate::state::Tool::Eyedropper
            && !app.dialog_open()
            && (mods.shift || mods.cmd || mods.ctrl);
        // The runtime strips shortcut keys before this body. `keyed` retains real press/text/clipboard input for
        // this viewport (not release-only passes), so promotion happens at the input's origin, not a later drain
        // whose current OS focus might belong to a different window.
        // A mark inside the main window holds only while its window still shows the sampled view: the pass's settling
        // runs after this canvas, so a view that replaced it since (a close through a command, say) must not take the
        // key the mark awaits.
        let deferred = ui
            .ctx()
            .data(|d| d.get_temp::<DeferredActivation>(deferred_activation_key()))
            .filter(|pending| pending.viewport != egui::ViewportId::ROOT || window_shows(app, pending.window) == Some(pending.view));
        let keyed = deferred.is_some_and(|pending| {
            pending.window == window
                && pending.viewport == ui.ctx().viewport_id()
                && if pending.viewport == egui::ViewportId::ROOT {
                    // Inside the main window: the window sampled last holds the keyboard until a press elsewhere
                    // moves it. The framework holds a key after a press for the next pass, so a key in a press's
                    // own pass came before it.
                    ui.input(|i| i.viewport().focused) != Some(false)
                } else {
                    ui.input(|i| i.viewport().focused) == Some(true) && WindowHost::of(ui.ctx()).facts(pending.viewport).is_some_and(|facts| facts.focused)
                }
                && craft::ui::runtime::keys::keyed(ui.ctx())
        });
        let mut focused = focused;
        // Holding a modifier clears `scoped` without any key pressed, so inside the main window the mark alone
        // promotes nothing: it takes keyed input or a press in this canvas.
        let marked = deferred.is_some_and(|pending| pending.window == window && pending.viewport != egui::ViewportId::ROOT);
        // A key in this pass came before any press in it, so it belongs to the sampled window's document, whichever
        // window draws first: a modifier-click on this one must not make it active before that key runs. Either that
        // window already took the key in this pass, or its mark still waits for this one's turn.
        let pass = ui.ctx().cumulative_pass_nr_for(egui::ViewportId::ROOT);
        let key_is_sampled_windows = ui.ctx().data(|d| d.get_temp::<u64>(sampled_key_pass_key())) == Some(pass)
            || deferred.is_some_and(|pending| {
                pending.window != window
                    && pending.viewport == egui::ViewportId::ROOT
                    && ui.ctx().viewport_id() == egui::ViewportId::ROOT
                    && ui.input(|i| i.viewport().focused) != Some(false)
                    && craft::ui::runtime::keys::keyed(ui.ctx())
            });
        // By view: a press on the active document's other view (New Window, #16893) makes that view the front one
        // before its tools run, as a press on another document's window does.
        if active_key(app) != Some(key)
            && !app.dialog_open()
            && ((!scoped && !focus_only) || keyed)
            && ui.input(|i| i.viewport().focused) != Some(false)
            && (keyed || marked || tool_press_in_canvas(ui, rect))
        {
            // A focus gain and the first press can arrive in the same pass. The window reports the focus gain
            // after drawing its body, so switch the session here before a tool reads the previous document or view.
            activate_view(app, key);
            app.canvas_tools.activating_press = craft::ui::runtime::pointer::press_state(ui.ctx()).press.map(|press| (host, press));
            ui.ctx().data_mut(|d| {
                d.remove::<DeferredActivation>(deferred_activation_key());
                if keyed && deferred.is_some_and(|pending| pending.viewport == egui::ViewportId::ROOT) {
                    d.insert_temp(sampled_key_pass_key(), pass);
                }
            });
            focused = true;
        }
        let document = app.session.documents().get(doc).map(|state| state.doc.id);
        let (after, canvas) = if scoped && let Some(document) = document {
            super::sampling::in_inactive_document(app, document, f64::from(view.zoom), |app| canvas_view(app, ui, host, rect, view, focused))
        } else {
            canvas_view(app, ui, host, rect, view, focused)
        };
        if focus_only
            && !key_is_sampled_windows
            && matches!(canvas.press.phase, craft::behavior::PressPhase::Down { start, .. } | craft::behavior::PressPhase::Release { start, click: true, .. } if start.button == craft::behavior::PointerButton::Primary)
        {
            // The pressed window's view becomes its document's front view, as every other activation of a view does.
            activate_view(app, key);
            ui.ctx().data_mut(|d| d.remove::<DeferredActivation>(deferred_activation_key()));
        }
        // The host releases ownership during its finishing pass. That pass still belongs to the sample.
        let preserve_active = scoped && (held_sample || super::sampling::inactive_image_press(app, doc, &canvas));
        out = (after, rect, preserve_active);
    });
    out
}

#[cfg(test)]
#[path = "../zoom_fit_fill_floating_window_tests.rs"]
mod zoom_fit_fill_floating_window_tests;

#[cfg(test)]
#[path = "../zoom_all_windows_no_resize_tests.rs"]
mod zoom_all_windows_no_resize_tests;

#[cfg(test)]
#[path = "../zoom_resize_windows_corner_tests.rs"]
mod zoom_resize_windows_corner_tests;

#[cfg(test)]
#[path = "../screen_mode_return_resize_window_tests.rs"]
mod screen_mode_return_resize_window_tests;

#[cfg(test)]
#[path = "../zoom_ctrl_alt_inverts_resize_tests.rs"]
mod zoom_ctrl_alt_inverts_resize_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn view(zoom: f32, fit: bool, fill: bool) -> View {
        let pending = [(fit, craft::ui::canvas::ViewCommands::FitOnScreen), (fill, craft::ui::canvas::ViewCommands::FillScreen)]
            .into_iter()
            .filter_map(|(asked, command)| asked.then_some(craft::ui::canvas::ViewRequest::Place(command)))
            .collect();
        View { zoom, pending, ..View::default() }
    }

    #[test]
    fn a_zoom_edit_wraps_the_window_and_a_fit_or_an_unchanged_zoom_does_not() {
        // (preference, before, after, asks)
        let rows = [
            (true, view(1.0, false, false), view(2.0, false, false), true),
            (true, view(1.0, false, false), view(1.0, false, false), false),
            (true, view(1.0, false, false), view(2.0, true, false), false),
            (true, view(1.0, false, false), view(2.0, false, true), false),
            (true, view(1.0, true, false), view(2.0, false, false), false),
            (false, view(1.0, false, false), view(2.0, false, false), false),
            (true, view(f32::NAN, false, false), view(f32::NAN, false, false), false),
        ];
        for (i, (preference, before, after, asks)) in rows.iter().enumerate() {
            // A zoom edit inside the window: the window drew `before` last pass.
            assert_eq!(wants_wrap(*preference, before.zoom, before, after), *asks, "row {i}");
        }
    }
}

#[cfg(test)]
#[path = "floating_minimise_activates_next_tests.rs"]
mod floating_minimise_activates_next_tests;

#[cfg(test)]
#[path = "../zoom_click_inactive_floating_window_tests.rs"]
mod zoom_click_inactive_floating_window_tests;

#[cfg(test)]
#[path = "eyedropper_floating_window_tests.rs"]
pub(super) mod eyedropper_floating_window_tests;

#[cfg(test)]
#[path = "arrange_new_document_pane_tests.rs"]
mod arrange_new_document_pane_tests;

#[cfg(test)]
#[path = "new_tab_joins_floating_window_tests.rs"]
mod new_tab_joins_floating_window_tests;

#[cfg(test)]
#[path = "screen_mode_return_active_document_tests.rs"]
mod screen_mode_return_active_document_tests;

#[cfg(test)]
#[path = "floating_dock_option_tests.rs"]
mod floating_dock_option_tests;
