//! The document canvas on the framework's `Canvas`: the view binding, the navigation options from Preferences, the
//! pasteboard, the canvas controls of the body in their order, the document's picture (a GPU picture or the CPU
//! composite, and the Channels panel's view over it), and the tool host that runs between the controls and the picture.

use craft::behavior::canvas::ZoomScheme;
use craft::behavior::geometry::crop::normalized_angle;
use craft::behavior::geometry::quad::Homography;
use craft::behavior::kurbo::{Point, Rect as Rect64, Size};
use craft::behavior::{CanvasView, CursorPriority, GesturePhase, PixelSize};
use craft::host::target::{Caps, WindowChrome, WindowState};
use craft::imaging::ui::SelectionOverlay;
use craft::ui::canvas::{
    Autoscroll, Canvas, CanvasOutput, CanvasScrollbars, CanvasSpace, CoveredEdges, Extent, NavigationOptions, PageBorder, PageFrame, Pasteboard,
    PasteboardColor, PixelRect, RasterDisplay, RasterSource, RotateView, ScrollBounds, ToolHost, ToolHostResponse, ViewCommands, ViewRequest, ViewTarget,
    WheelScheme, canvas_space, easing_view, ruler_guide, tool_pass,
};
use craft::ui::canvas_controls::{GuidesOutput, path_runs};
use craft::ui::contract::{Bind, Props, Show, ShowContainer, grip_band};
use craft::ui::primitives::Checker;
use craft::ui::runtime::commands::{CommandChain, take_around};
use craft::ui::runtime::cursor;
use craft::ui::runtime::env::{Env, Label};
use craft::ui::runtime::focus::{self, FocusTarget};
use craft::ui::runtime::overlay::{self, Rank};
use craft::ui::runtime::windows::WindowHost;
use craft::ui::style::{DataColor, StyleCx};
use egui::{Color32, Pos2, Rect};

use super::display::BakedChecker;
use super::gpu_picture::{GpuPicture, GpuRequest, gpu_picture};
use super::raster_source::{CompositePrep, OverlayPrep};
use super::{Document, PhotocraftApp, View, tools};
use crate::gpu_canvas::CheckerUnder;
use photocraft_doc::LayerId;
use photocraft_geom::Rect as DRect;

#[cfg(test)]
#[path = "checker_alpha_linear_gpu_tests.rs"]
mod checker_alpha_linear_gpu_tests;
#[cfg(test)]
#[path = "checkerboard_screen_pixels_tests.rs"]
mod checkerboard_screen_pixels_tests;
#[cfg(test)]
#[path = "ctrl_shift_wheel_page_tests.rs"]
mod ctrl_shift_wheel_page_tests;
#[cfg(test)]
#[path = "image_scroll_bounds_tests.rs"]
mod image_scroll_bounds_tests;
#[cfg(test)]
#[path = "layer_edges_drawing_tests.rs"]
mod layer_edges_drawing_tests;

#[cfg(test)]
#[path = "line_border_color_tests.rs"]
mod line_border_color_tests;

#[cfg(test)]
#[path = "zoom_fit_margin_tests.rs"]
mod zoom_fit_margin_tests;

#[cfg(test)]
#[path = "zoom_fit_transform_box_tests.rs"]
mod zoom_fit_transform_box_tests;

#[cfg(test)]
#[path = "zoom_minimum_limits_tests.rs"]
mod zoom_minimum_limits_tests;

#[cfg(test)]
#[path = "opening_zoom_ladder_tests.rs"]
mod opening_zoom_ladder_tests;

#[cfg(test)]
#[path = "hand_scroll_all_windows_tests.rs"]
mod hand_scroll_all_windows_tests;

#[cfg(test)]
#[path = "hand_glide_own_document_tests.rs"]
mod hand_glide_own_document_tests;

#[cfg(test)]
#[path = "eyedropper_drag_info_coordinates_tests.rs"]
mod eyedropper_drag_info_coordinates_tests;

/// Adds the time since `started` (ms), spent on `part` of this pass's picture, to `total`: what a Properties-panel drag
/// step costs (`adjust_preview::live_drawn`).
fn picture_cost(ctx: &egui::Context, total: &mut Option<f64>, part: &'static str, started: f64) {
    *total.get_or_insert(0.0) += crate::gpu_canvas::now_ms() - started;
    #[cfg(test)]
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Vec<&'static str>>(picture_cost_trace_id()).push(part));
    #[cfg(not(test))]
    let _ = (ctx, part);
}

/// Where [`picture_cost`] lists the parts it counted (tests).
#[cfg(test)]
pub(crate) fn picture_cost_trace_id() -> egui::Id {
    egui::Id::unique("trace-picture-cost")
}

/// The document point the Info panel reads after the pass of canvas `id`, whose pointer is over `hovered`.
///
/// An Eyedropper drag outside its view leaves the last point inside it there, over another view of the document too
/// (#27174). The release arrives in this pass's input before the tools run, so the button still held decides, not the
/// gesture the host ends later in the pass. A pass that releases the primary button ends the press even when a new one
/// starts in the same pass: that new press did not begin on this view, so nothing is kept.
fn info_point(app: &PhotocraftApp, ui: &egui::Ui, id: egui::Id, primary: bool, hovered: Option<[f64; 2]>) -> Option<[f64; 2]> {
    let held = app.ui.tool == crate::state::Tool::Eyedropper && ui.input(|i| i.pointer.any_down() && !i.pointer.button_released(egui::PointerButton::Primary));
    match app.canvas_tools.eyedropper.sampling_on(ui.ctx()).filter(|_| held) {
        Some(sampled) if sampled != id => app.hover_doc,
        None if primary => hovered,
        _ => hovered.or(app.hover_doc),
    }
}

#[cfg(test)]
#[path = "pattern_preview_tile_bounds_tests.rs"]
mod pattern_preview_tile_bounds_tests;

#[cfg(test)]
pub(crate) fn free_transform_focus_trace_id() -> egui::Id {
    egui::Id::unique("trace-free-transform-focus")
}

fn overlay_blocks_transform_focus(ctx: &egui::Context) -> bool {
    let Some(top) = overlay::top(ctx) else { return false };
    let Some(mut root) = overlay::entry(ctx, top) else { return true };
    while let Some(parent) = root.parent.and_then(|id| overlay::entry(ctx, id)).filter(|entry| !entry.exiting) {
        root = parent;
    }
    // A plain floating task bar or panel has a focus scope, but only takes keys inside it.
    // The stack orders families by their highest rank, so a Window/Toast-only family at
    // the top rules out a live popup or modal above the document.
    overlay::family(ctx, root.id)
        .into_iter()
        .any(|id| overlay::entry(ctx, id).is_none_or(|entry| !entry.exiting && !matches!(entry.rank, Rank::Window | Rank::Toast)))
}

impl View {
    /// This view as the framework's canvas view of `rect` at `ppp` device pixels per point, mirrored by View › Flip
    /// Horizontal and stretched by View › Pixel Aspect Ratio Correction.
    pub(crate) fn canvas_view(&self, rect: Rect, ppp: f32, flip: bool, aspect: f32) -> CanvasView {
        let center = Point::new(f64::from(self.center[0]), f64::from(self.center[1]));
        CanvasView::new(rect, center, CanvasView::points_per_unit(f64::from(self.zoom), ppp))
            .rotation(f64::from(self.rotation))
            .flip_x(flip)
            .aspect(f64::from(aspect))
    }

    /// Takes `zoom` points per document unit, shown at `ppp` device pixels per point, and leaves the centre and rotation.
    pub(crate) fn set_zoom(&mut self, zoom: f64, ppp: f32) {
        self.zoom = (zoom * f64::from(ppp)) as f32;
    }

    /// Takes the zoom, centre and rotation of `view`, shown at `ppp` device pixels per point.
    pub(crate) fn set_from(&mut self, view: &CanvasView, ppp: f32) {
        self.zoom = (view.zoom * f64::from(ppp)) as f32;
        self.center = [view.center.x as f32, view.center.y as f32];
        self.rotation = kept_angle(view.rotation) as f32;
    }
}

/// A view rotation in degrees as the app keeps it: an angle in -180..=180 comes back exactly, so -180 and 180 are both
/// kept as given; any other angle is brought into (-180, 180], and one that is not finite is 0.
pub(crate) fn kept_angle(deg: f64) -> f64 {
    if (-180.0..=180.0).contains(&deg) { deg } else { normalized_angle(deg) }
}

/// Where a document canvas is shown: view `view` of document `idx` (`ViewKey::view`) in document window `window`
/// (Window › New Window, a floating document) or in the main document area (`None`). A window id names one canvas
/// wherever the window draws (its own viewport or the main one), and one document can show in both the main area and a
/// window, or in two panes of the main area as two views (#16893), so the window and the view are the canvas's
/// identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CanvasHost {
    pub idx: usize,
    pub window: Option<u64>,
    pub view: u32,
}

impl CanvasHost {
    /// Document `idx`'s first view in the main window's document area.
    pub fn main(idx: usize) -> Self {
        Self { idx, window: None, view: 0 }
    }

    /// Document `idx`'s front view (`ExtraViews::front`) in the main window's document area.
    pub(crate) fn main_front(app: &PhotocraftApp, idx: usize) -> Self {
        let view = super::document_windows::front_key(app, idx).map_or(0, |key| key.view);
        Self { idx, window: None, view }
    }

    /// The canvas that shows document `idx`'s own view, the one the Navigator, the status bar's zoom, the tools and
    /// the dialogs' canvas picks work on: its front view (the active tab's or window's), in the floating document
    /// window that draws it, else in the main document area. A document's other views (New Window for Document) are
    /// never its own canvas.
    pub(crate) fn primary(app: &PhotocraftApp, idx: usize) -> Self {
        let main = Self::main_front(app, idx);
        // The full-screen modes show a floating document in the main document area, its window put away (#16846).
        if super::document_windows::full_screen_shows_active(app) {
            return main;
        }
        let Some(front) = super::document_windows::front_key(app, idx) else { return main };
        let window = app.ui.document_windows.floating.iter().find(|(g, _)| g.shown.or_else(|| g.documents.first().copied()) == Some(front)).map(|(g, _)| g.id);
        Self { window, ..main }
    }

    /// Whether this canvas shows document `idx`'s own view ([`primary`](Self::primary)).
    pub(crate) fn is_primary(self, app: &PhotocraftApp) -> bool {
        self == Self::primary(app, self.idx)
    }

    /// The canvas's id, under which it keeps its zoom ease and its tool host's state.
    pub(crate) fn canvas_id(self) -> egui::Id {
        egui::Id::unique(("pc-canvas", self))
    }
}

#[cfg(test)]
/// The zoom (device pixels per document pixel at `ppp`) and centre the document view shows on `host`'s canvas: the
/// view on screen of the canvas's zoom ease while one runs, else `view`'s own. For the panels that read the view
/// outside the canvas's pass.
pub(crate) fn shown_camera(ctx: &egui::Context, host: CanvasHost, view: &View, ppp: f32) -> (f32, [f32; 2]) {
    match easing_view(ctx, host.canvas_id()) {
        Some(eased) => ((eased.zoom * f64::from(ppp)) as f32, [eased.center.x as f32, eased.center.y as f32]),
        None => (view.zoom, view.center),
    }
}

/// The active document's own canvas ([`CanvasHost::primary`]) as its last pass showed it, rect included: the tool
/// host keeps the space it ran in, so no view is stored beside it. `None` before the first pass and with no document.
pub fn active_view(app: &PhotocraftApp) -> Option<CanvasView> {
    let idx = app.session.active_index()?;
    ToolHost::shown_space(app.ctx(), CanvasHost::primary(app, idx).canvas_id()).map(|space| space.view)
}

/// The document point under the screen point `pos` of the active document's main canvas; `None` when `pos` is outside
/// the canvas.
pub(crate) fn doc_point_at(app: &PhotocraftApp, pos: Pos2) -> Option<Point> {
    active_view(app).filter(|_| active_canvas_rect(app).contains(pos)).map(|view| view.to_doc(pos))
}

/// The screen rect of the active document's main canvas, rulers excluded; nothing before it is shown. A docked canvas
/// ends with the document area: its view goes on below, under the row it shares with the status bar ([`show`]).
pub(crate) fn active_canvas_rect(app: &PhotocraftApp) -> Rect {
    let Some((idx, view)) = app.session.active_index().zip(active_view(app)) else { return Rect::NOTHING };
    let docked = CanvasHost::primary(app, idx).window.is_none();
    let bottom = if docked { app.last_canvas_rect.bottom() } else { f32::INFINITY };
    view.rect.with_max_y(view.rect.bottom().min(bottom))
}

/// `rect` of the canvas `ui` shows, as [`active_canvas_rect`] of any canvas: without the strip under the status bar,
/// where `ui` is clipped.
pub(crate) fn above_status(ui: &egui::Ui, rect: Rect) -> Rect {
    rect.with_max_y(rect.bottom().min(ui.clip_rect().bottom()))
}

/// Whether the pointer at `pos` is over the canvas `ui` shows in `space`: not over the status bar, under which the view
/// goes on, nor over another layer.
pub(crate) fn over_canvas(ui: &egui::Ui, space: &CanvasSpace, pos: Pos2) -> bool {
    above_status(ui, space.view.rect).contains(pos) && ui.ctx().layer_id_at(pos).is_none_or(|layer| layer == ui.layer_id())
}

/// Whether the selection's marching ants show on the canvas `host`, and where: `Some(offset)` is the whole-pixel offset
/// a floating piece or a selection drag shows them at, `(0, 0)` otherwise; `None` hides them. The one answer the body
/// reads for `SelectionOverlay::visible` and its offset. Five conditions hide them: Selection Edges off or hidden
/// by Extras ([`PhotocraftApp::selection_edges_visible`]), a Polygonal or Magnetic Lasso outline that is open in this canvas (it replaces the selection when made), a Patch or Content-Aware Move drag
/// (which replaces it on the active document, never a floating piece), Content-Aware Move's Transform On Drop
/// box, which draws them where it puts them, and a crop frame that stands for the selection
/// ([`crate::crop_ui::hides_ants`]) on the canvas that draws it, the document's own ([`CanvasHost::primary`]).
pub(crate) fn ants_shown(app: &PhotocraftApp, host: CanvasHost) -> Option<(i32, i32)> {
    let CanvasHost { idx, window, .. } = host;
    let doc = app.session.documents().get(idx).map(|st| st.doc.id);
    let outlined = doc.is_some_and(|doc| app.canvas_tools.selection.replaces_selection_on(doc, window));
    if !app.selection_edges_visible(doc) || outlined || crate::cam_transform::active(app) {
        return None;
    }
    let active = app.session.active_index() == Some(idx);
    let floating = super::tools::selection::floating_outline(app, idx).is_some();
    if active && crate::crop_ui::hides_ants(app) && host.is_primary(app) {
        return None;
    }
    if active && !floating && app.canvas_tools.retouch.replaces_selection() {
        return None;
    }
    Some(if active { super::tools::selection::shown_offset(app).unwrap_or((0, 0)) } else { (0, 0) })
}

/// Whether PhotoCraft's tool moves the view of document `idx` with the pointer this pass: the Crop tool in its default
/// mode slides the active document's view under a fixed frame. The canvas then shows the view unaligned.
pub(crate) fn view_follows_pointer(app: &PhotocraftApp, idx: usize) -> bool {
    crate::crop_ui::moves_view(app) && app.session.active_index() == Some(idx)
}

/// The user's navigation preferences and Hand tool option.
pub(crate) fn navigation(app: &PhotocraftApp) -> NavigationOptions {
    let p = app.session.prefs();
    let mut options = NavigationOptions::default();
    options.wheel = if p.general.zoom_with_scroll_wheel { WheelScheme::Zoom } else { WheelScheme::Scroll };
    // The framework limits this opt-in to discrete vertical Ctrl+Shift wheels on Windows/Linux.
    options.ctrl_shift_wheel_pages = true;
    options.animated_zoom = p.general.animated_zoom;
    options.zoom_clicked_point_to_center = p.tools.zoom_clicked_point_to_center;
    options.flick_panning = p.tools.enable_flick_panning;
    options.scroll_all_windows = app.ui.tool_options.hand_scroll_all;
    options.overscroll = p.tools.overscroll;
    options.pinch_zooms = p.enhanced_controls.zoom_with_trackpad_pinch;
    options.trackpad_rotate = p.enhanced_controls.rotate_view_with_trackpad;
    options.touch_gestures = p.enhanced_controls.touch_gestures;
    options.rotate_all_windows = app.ui.tool_options.rotate_all_windows;
    // H and a press below the fit zoom show the fit zoom until the release, as above it (#18847).
    options.birds_eye_below_fit = true;
    options
}

/// The transparency checkerboard of Preferences › Transparency & Gamut, `None` when it is off.
pub(crate) fn checkerboard(app: &PhotocraftApp) -> Option<Checker> {
    checker_cells(app).map(|(square, [light, dark])| {
        let color = |c: [u8; 3]| DataColor::new(Color32::from_rgb(c[0], c[1], c[2]));
        Checker::new().size(square).colors(color(light), color(dark))
    })
}

/// The [`checkerboard`]'s cell side in screen pixels, and its light and dark colours.
pub(crate) fn checker_cells(app: &PhotocraftApp) -> Option<(f32, [[u8; 3]; 2])> {
    let preview = crate::prefs_ui::transparency_grid_preview(app);
    let grid = preview.as_ref().unwrap_or(&app.session.prefs().transparency_and_gamut);
    grid.square().map(|square| (square, grid.colors()))
}

/// Mixes the [`checkerboard`]'s cells (`cells`, as [`checker_cells`] returns them) under `image`, a picture drawn one
/// texel to a device pixel: every pixel comes out opaque. With the checkerboard off, transparency shows white, as on
/// the canvas. The canvas mixes in linear light only with the cells baked in, which a 32-bit document (`float`) does not
/// have and the checkerboard off has no cells for; those mix the display-encoded values.
pub(crate) fn mix_cells_under(cells: Option<(f32, [[u8; 3]; 2])>, float: bool, image: &mut egui::ColorImage) {
    let linear = cells.is_some() && !float;
    let (cell, colors) = cells.unwrap_or((1.0, [[255; 3]; 2]));
    BakedChecker::flat(cell, colors).mix(image, [0, 0], linear);
}

/// The checkerboard mixed under the opened image of a comparison, as the picture of `doc` mixes its own.
fn compared_checker(app: &PhotocraftApp, doc: &Document, view: &CanvasView, ppp: f32) -> Option<BakedChecker> {
    let (cell, colors) = checker_cells(app).filter(|_| doc.depth != photocraft_doc::SampleType::F32)?;
    BakedChecker::of(view, ppp, cell, colors)
}

/// The room Fit on Screen leaves around the document on each side, in screen pixels: 11, and 10 in a Bitmap document,
/// as the reference application measures it.
const FIT_MARGIN_PX: f32 = 11.0;
const FIT_MARGIN_BITMAP_PX: f32 = 10.0;

/// The room Fit on Screen leaves around document `idx` on each side, in screen pixels.
pub(crate) fn fit_margin_px(app: &PhotocraftApp, idx: usize) -> f32 {
    let bitmap = app.session.documents().get(idx).is_some_and(|st| st.doc.mode == photocraft_doc::ColorMode::Bitmap);
    if bitmap { FIT_MARGIN_BITMAP_PX } else { FIT_MARGIN_PX }
}

/// How thick the scroll bars along the canvas's bottom and right edges are, in points; 0 when the screen mode hides
/// them. Document chrome draws them `size.icon.md` thick, with no margin.
pub(crate) fn scroll_bar_thickness(app: &PhotocraftApp, ui: &egui::Ui) -> f32 {
    if app.ui.view.shows_scrollbars() { craft::ui::runtime::env::Env::of(ui).tokens.tokens().size.icon.md } else { 0.0 }
}

/// Stops a tool's auto-pan at the visible image edge while keeping the stored view in whole-canvas coordinates.
pub(super) fn autoscroll_view(view: &mut CanvasView, step: egui::Vec2, size: Size, covered: CoveredEdges) -> bool {
    let visible_rect = covered.uncovered(view.rect);
    let mut visible = *view;
    visible.rect = visible_rect;
    visible.center = view.to_doc(visible_rect.center());
    let Some(moved) = Autoscroll::scroll(&mut visible, step, size) else { return false };
    view.center += moved;
    true
}

/// What the view commands fit and fill: the document, its artboard (the active board, else the last, production's
/// Fit Artboard), and the resolutions Print Size and Actual Pixels read. Fit Layers asks [`layer_bounds`] itself. Fit
/// on Screen fits inside the part of the canvas the scroll bars, `bars` points thick, leave, with a margin of whole
/// screen pixels at `pixels_per_point`, and enlarges a small document up to the greatest zoom.
pub(crate) fn view_target(app: &PhotocraftApp, idx: usize, pixels_per_point: f32, bars: f32) -> ViewTarget {
    let doc = &app.session.documents()[idx].doc;
    let margin_px = fit_margin_px(app, idx);
    let pixels_per_point = if pixels_per_point.is_finite() && pixels_per_point > 0.0 { pixels_per_point } else { 1.0 };
    let pages = super::artboard_ui::pages(app, idx);
    let screen_ppi = app.session.prefs().units_and_rulers.screen_resolution;
    // Print Size uses whole screen ppi. Keep sub-1 values from older settings usable.
    // Image navigation and its scrollbars share the pasteboard limits with Overscroll off.
    let mut target = ViewTarget::new(Size::new(f64::from(doc.size.width), f64::from(doc.size.height)))
        .scroll(ScrollBounds::Image)
        .ppi(f64::from(doc.resolution_dpi))
        .screen_ppi(if screen_ppi >= 1.0 { screen_ppi.floor() } else { screen_ppi })
        .fit_margin(f64::from(margin_px / pixels_per_point))
        .fit_ceiling(ZoomScheme::PHOTOSHOP.max_device())
        .covered(CoveredEdges::new(0.0, 0.0, bars, bars));
    if let Some(page) = pages.iter().find(|p| p.active == Some(true)).or_else(|| pages.last()) {
        target = target.artboard(page.rect);
    }
    target
}

/// The room Fit on Screen leaves on each side when it shows a transform box too, in screen pixels: the box's handles
/// stand half outside it. Measured in the reference application, as is the document pixel around the box (#27773).
const FIT_MARGIN_BOX_PX: f32 = 18.0;
const FIT_BOX_OUTSET: f64 = 1.0;

/// The greatest zoom of a fit the app places a view with.
const PLACED_FIT_CEILING: f64 = 1.0;

/// Whether the last Fit on Screen `pending` asks for is the app placing the view (a new, floating or cropped document),
/// which stops at 100 %, and not the user's command, which enlarges a small document to fill the view.
fn places_fit(pending: &[ViewRequest]) -> bool {
    pending.iter().rev().find(|request| request.command() == ViewCommands::FitOnScreen).is_some_and(|request| matches!(request, ViewRequest::Place(_)))
}

/// Whether the last Fit on Screen `pending` asks for is the user's command (a menu row, a shortcut, an action step), and
/// not the app placing the view or opening a document, which fit the document alone.
fn user_fit(pending: &[ViewRequest]) -> bool {
    pending.iter().rev().find(|request| request.command() == ViewCommands::FitOnScreen).is_some_and(|request| matches!(request, ViewRequest::Command(_)))
}

/// Queues the view commands routed to canvas `id` (a shortcut's) after the ones the app asked of `view`, and says whether
/// there were any. The canvas would run them itself without telling the app first.
pub(super) fn queue_routed_commands(ctx: &egui::Context, id: egui::Id, view: &mut View) -> bool {
    let mut any = false;
    while let Some((command, _)) = take_around::<ViewCommands>(ctx, id, &CommandChain::default()) {
        view.request(command);
        any = true;
    }
    any
}

/// `target` for a pass that runs the Fit on Screen the user asked of `view` on `host`: with a transform box there, the
/// fit shows the box along with the document, so handles outside a small canvas come into view. A view the app places
/// itself or opens a document in (a new document's fit) fits the document alone.
fn with_transform_box(app: &mut PhotocraftApp, host: CanvasHost, view: &View, pixels_per_point: f32, target: ViewTarget) -> ViewTarget {
    if !user_fit(&view.pending) {
        return target;
    }
    fit_transform_box(app, host, pixels_per_point, target).unwrap_or(target)
}

/// `target` with the transform box on `host`'s canvas as what Fit on Screen shows too. `None` without a box there, and
/// with one inside the document, which is in view with the document alone. A document's other views (New Window for
/// Document) draw the Move tool's controls, but never an open Free Transform's box.
pub(super) fn fit_transform_box(app: &mut PhotocraftApp, host: CanvasHost, pixels_per_point: f32, target: ViewTarget) -> Option<ViewTarget> {
    if app.ui.transform.is_some() && !host.is_primary(app) {
        return None;
    }
    let shown = super::transform_controls::shown_box(app, host.idx)?;
    let document = target.fitted_bounds();
    if document.union(shown) == document {
        return None;
    }
    Some(target.fit_area(shown.inflate(FIT_BOX_OUTSET, FIT_BOX_OUTSET)).fit_margin(fit_box_margin(pixels_per_point)))
}

/// The room Fit on Screen leaves on each side when it shows a transform box, in points.
pub(super) fn fit_box_margin(pixels_per_point: f32) -> f64 {
    f64::from(FIT_MARGIN_BOX_PX / pixels_per_point)
}

/// Choose the same margin, transform box and zoom ceiling as Fit on Screen when there is no layer to fit.
fn resolve_layer_fit(pending: &mut [ViewRequest], bounds: impl Fn() -> Rect64) {
    for request in pending {
        if *request == ViewRequest::Command(ViewCommands::FitLayers) && bounds() == Rect64::ZERO {
            *request = ViewRequest::Command(ViewCommands::FitOnScreen);
        }
    }
}

/// The bounds Fit Layers shows in `doc`, whose active layer is `active` and selection `selected`: the selected layers'
/// content, or zero when the app should run Fit on Screen instead.
fn layer_bounds(doc: &Document, active: Option<LayerId>, selected: &[LayerId]) -> Rect64 {
    let mut layers = DRect::EMPTY;
    // A selection made entirely of artboards fits their frames. Mixed selections still fit pixel content.
    let ids = photocraft_engine::selected_in(doc, active, selected);
    let single = ids.len() == 1;
    let mut boards = Some(DRect::EMPTY);
    for id in ids {
        let Some(layer) = doc.layer(id) else { continue };
        if let Some(board) = layer.artboard() {
            boards = boards.map(|bounds| bounds.union(&board.rect));
        } else {
            boards = None;
            if let Some(surface) = layer.surface() {
                layers = layers.union(&surface.content_bounds());
            }
        }
    }
    if let Some(bounds) = boards {
        // Artboard frames fit as they are, wherever they lie.
        return layer_fit_bounds(bounds, doc.bounds(), false);
    }
    layer_fit_bounds(layers, doc.bounds(), single)
}

#[cfg(test)]
#[path = "view_fit_layers_fallback_tests.rs"]
mod view_fit_layers_fallback_tests;

fn layer_fit_bounds(layers: DRect, canvas: DRect, single: bool) -> Rect64 {
    // Only a single, partly overhanging layer falls back. Keep fitting wholly outside or enclosing layers as before.
    let crosses_edge = single && !canvas.contains_rect(&layers) && !layers.contains_rect(&canvas) && !layers.intersect(&canvas).is_empty();
    if layers.is_empty() || crosses_edge {
        return Rect64::ZERO;
    }
    Rect64::new(f64::from(layers.x0), f64::from(layers.y0), f64::from(layers.x1), f64::from(layers.y1))
}

#[cfg(test)]
#[path = "view_fit_layers_artboards_tests.rs"]
mod view_fit_layers_artboards_tests;

/// One document view's canvas this pass.
pub(crate) struct CanvasPass<'a> {
    pub ctx: &'a egui::Context,
    pub host: CanvasHost,
    pub doc: &'a std::sync::Arc<Document>,
    /// The display the canvas is on (`None`: the main window's).
    pub output: Option<u32>,
    pub rect: Rect,
    pub ppp: f32,
    pub flip: bool,
    pub aspect: f32,
}

/// What a canvas pass leaves for the caller.
pub(crate) struct Shown {
    /// The canvas's output, for the canvas menu.
    pub output: CanvasOutput,
    /// What the tool host did this pass.
    pub response: ToolHostResponse,
    /// The guides' output (their context request), when the body showed them.
    pub guides: Option<GuidesOutput>,
    /// Where an overlay (the Crop frame's parts, the text editor) was asked for its menu by a secondary press, and the
    /// modifiers held then: the overlay takes that press, so the tool host never reports it.
    pub overlay_context: Option<(Pos2, craft::keymap::Mods)>,
}

/// The document's picture as prepared for this pass, before the app is borrowed shared.
enum Prepared {
    Gpu(GpuPicture),
    Cpu(CompositePrep),
}

/// A view that mixes no cells into its texels (`prepared` keeps none) lets the composite kept for document `doc` on
/// `output` go, unless another view still reads it.
fn release_unmixed(app: &mut PhotocraftApp, ctx: &egui::Context, (doc, output): (photocraft_doc::DocId, Option<u32>), prepared: Option<&Prepared>) {
    if matches!(prepared, Some(Prepared::Cpu(prep)) if prep.keeps_unmixed()) {
        return;
    }
    if let Some(logs) = app.raster_logs.get_mut(&super::display::cache_key(doc, output)) {
        logs.release_unmixed(ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT));
    }
}

/// The pasteboard colour of document `idx`: its slot's in Preferences › Interface (the screen mode's, or Artboards for a
/// document with artboards), else black in Full Screen Mode (the backdrop there) and the theme's canvas otherwise.
fn pasteboard_color(app: &PhotocraftApp, idx: usize) -> PasteboardColor {
    let slot = crate::prefs_ui::pasteboard_slot(app, app.session.documents().get(idx).map(|st| &*st.doc));
    match crate::prefs_ui::slot_color(app, slot) {
        Some(color) => PasteboardColor::Custom(DataColor::new(color)),
        None if app.ui.view.hides_chrome() => PasteboardColor::Black,
        None => PasteboardColor::Default,
    }
}

/// Keep the drawn rulers inside the resize grips of a restored Windows window with an app-drawn frame.
fn ruler_canvas_rect(ui: &egui::Ui, rect: Rect) -> Rect {
    let ctx = ui.ctx();
    let shell = WindowHost::of(ctx).shell();
    if !shell.caps.contains(Caps::OS_RESIZES_UNDECORATED) || shell.window.chrome != WindowChrome::Integrated || shell.window.state != WindowState::Normal {
        return rect;
    }

    let to_viewport = ctx.layer_transform_to_global(ui.layer_id()).unwrap_or_default();
    let bounds = to_viewport * rect;
    let window = ctx.viewport_rect();
    let grip = StyleCx::with_root(ctx, |cx| grip_band(cx.tokens));
    // Include one physical pixel so a hit on the very first ruler pixel is outside the resize grip.
    let pixel = 1.0 / ctx.pixels_per_point();
    let mut inside = window.shrink(grip + pixel);
    // Corner grips reach twice as far along their horizontal edges.
    let corner = 2.0 * grip + pixel;
    if bounds.top() < window.top() + corner || bounds.bottom() > window.bottom() - corner {
        inside.min.x += grip;
        inside.max.x -= grip;
    }
    let inset = bounds.intersect(inside);
    if inset.is_positive() && inset != bounds { to_viewport.inverse() * inset } else { rect }
}

/// The Navigator's source for `doc`: the picture's parameters when it draws the document's own textures, else none. Only
/// the document's own canvas (`primary`) sets it, so another view's picture leaves it alone.
fn set_navigator_source(app: &mut PhotocraftApp, primary: bool, doc: photocraft_doc::DocId, picture: Option<&GpuPicture>, given: &CanvasView) {
    if !primary {
        return;
    }
    match picture {
        Some(picture) if picture.shows_document() && app.navigator_plain.contains(&doc) => {
            app.navigator_gpu.insert(doc, picture.params(given));
        }
        _ => {
            app.navigator_gpu.remove(&doc);
        }
    }
}

/// Reports whether `host`'s canvas draws on the GPU. The render path and the Navigator's picture are kept per document:
/// its own canvas reports them. Another view of it may be mirrored when this one is not, and would turn them over and
/// back on every repaint.
fn report_render_path(app: &mut PhotocraftApp, host: CanvasHost, doc: u64, gpu_ok: bool) {
    if app.gpu.is_none() || !host.is_primary(app) {
        return;
    }
    if gpu_ok {
        crate::render_path::view_ok(app, doc);
    } else {
        crate::render_path::view_cpu(app, doc);
    }
}

/// Shows document `pass.host.idx` in a framework `Canvas` over `pass.rect` through `view`: the canvas folds the wheel,
/// pinch, page keys, view commands and the Overscroll clamp into the view, eases PhotoCraft's own eased zooms, and its
/// body shows the pasteboard and the canvas controls, runs the tool host on the canvas's tool input, and last shows
/// the document's picture into the slot the canvas reserved under the controls, so the picture shows what this pass's
/// press and moves did. `view` is the view after the canvas's pass.
pub(crate) fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui, view: &mut View, pass: &CanvasPass<'_>) -> Shown {
    let (ctx, host, idx, doc, output, rect, ppp) = (pass.ctx, pass.host, pass.host.idx, pass.doc, pass.output, pass.rect, pass.ppp);
    let mut rect = if app.ui.extras.rulers { ruler_canvas_rect(ui, rect) } else { rect };
    // Over a row shared with the status bar the view goes on under the row by the thickness of a bar, the strip that the
    // horizontal bar covers in every other canvas: Fit on Screen, scrolling and the tools measure the same everywhere.
    // The presses the canvas takes and its controls end at the top of the row, and at the vertical bar. Its picture does
    // not: the status bar is painted above it (`SharedRow::paint_status`), like the bars.
    let scroll = Env::of(ui).get::<super::document_area::ScrollRow>().0;
    let clip = ui.clip_rect();
    let mut ruler_rect = rect;
    if let Some(row) = scroll {
        let thickness = scroll_bar_thickness(app, ui);
        ruler_rect.max.x -= thickness;
        ui.shrink_clip_rect(ruler_rect);
        rect.max.y = row.top() + thickness;
    }
    let given = view.canvas_view(rect, ppp, pass.flip, pass.aspect);
    let id = host.canvas_id();
    // A discrete zoom eases from the view it was asked for in. A measuring run starts no ease, so the request waits for
    // the pass that shows the canvas.
    let measuring = craft::ui::runtime::measure::active(ctx);
    let from = view.zoom_from.map_or(given, |(zoom, center)| View { zoom, center, ..view.clone() }.canvas_view(rect, ppp, pass.flip, pass.aspect));
    let ease = (view.zoom_animating && !measuring)
        .then(|| (from, view.zoom_anchor.map(|(doc, screen)| (Point::new(doc[0], doc[1]), Pos2::new(screen[0], screen[1])))));
    let jumped = view.zoom_jumping && !measuring;
    if !measuring {
        view.zoom_animating = false;
        view.zoom_jumping = false;
        view.zoom_anchor = None;
        view.zoom_from = None;
    }
    // What is on screen until the canvas runs: the view of a zoom ease running, else the view given.
    let drawn = easing_view(ctx, id).map_or(given, |mut eased| {
        eased.rect = rect;
        eased
    });

    let border = match app.session.prefs().interface.border(crate::prefs_ui::pasteboard_slot(app, Some(&**doc))) {
        photocraft_engine::prefs::CanvasBorder::DropShadow => PageBorder::DropShadow,
        photocraft_engine::prefs::CanvasBorder::Line => PageBorder::Line,
        _ => PageBorder::None,
    };
    let pattern = app.ui.view.pattern_preview_of(Some(doc.id));
    // A flipped or pixel-aspect-corrected view draws through the CPU path (the GPU canvas shader has no mirroring or
    // non-square pixels). Rotation stays on the GPU: it is a view uniform.
    let gpu_ok = crate::gpu_canvas::gpu_view_ok(pass.flip, view.rotation, pass.aspect);
    report_render_path(app, host, doc.id.0, gpu_ok);
    let label = super::tabs::tab_title_at(app, idx, view.zoom * 100.0);
    let mut navigation = navigation(app);
    // A view told to jump jumps for its queued commands too.
    navigation.animated_zoom &= !jumped;
    let follows_pointer = view_follows_pointer(app, idx);
    // The document grid uses device pixels, just like 100% zoom. Checker paints in this viewport's points.
    let checker = checkerboard(app).map(|mut checker| {
        checker.size = checker.size.map(|size| size / ppp);
        checker
    });
    // A press on a ruler strip places a guide, and the rulers report it only inside the canvas's pass, after this snap is
    // built: a double press that places one (while an edit is open) commits it in that first pass. Say so now, as the
    // guide drag later in the pass does.
    if !measuring && app.ui.extras.rulers && app.session.active_index() == Some(idx) && super::rulers::strip_pressed(ui, ruler_rect) {
        app.guide_dragging = true;
    }
    let snap = super::snap_ui::snap(app, idx);
    let mut target = view_target(app, idx, ppp, scroll_bar_thickness(app, ui));
    let state = &app.session.documents()[idx];
    let (fit_doc, active, selected) = (std::sync::Arc::clone(&state.doc), state.active_layer, state.selected_layers.clone());
    // Ask for the pixel bounds only on a Fit Layers pass, and walk the tiles just once.
    let bounds = std::cell::LazyCell::new(move || layer_bounds(&fit_doc, active, &selected));
    let fit_layers = || Some(*bounds);
    // What a shortcut's Fit on Screen shows (a transform box too) and how far it enlarges are decided before the pass, so
    // the app has to know of it by then. In the pass of a placed fit it comes after that one. While the Hand tool's
    // overview is on, the canvas takes no view commands, so what is routed to it is left there.
    if !measuring && (places_fit(&view.pending) || tools::birds_eye_view(app, idx).is_none()) {
        queue_routed_commands(ctx, id, view);
        resolve_layer_fit(&mut view.pending, || *bounds);
    }
    if places_fit(&view.pending) {
        target = target.fit_ceiling(PLACED_FIT_CEILING);
    }
    let target = with_transform_box(app, host, view, ppp, target);
    let pasteboard = pasteboard_color(app, idx);
    let primary = host.is_primary(app);
    // Where the tool takes a press over the canvas controls this pass, asked before the canvas shows.
    let regions = tools::claimed_regions(app, ctx, host);

    // A new document's fit, made again while the window settles around its canvas (#24491). Followed by the document,
    // its window and view, not by the canvas id: that one moves with the document's index when another one closes.
    let fit_key = egui::Id::unique(("open fit", doc.id.0, host.window, host.view));
    if !measuring {
        super::open_fit::before_pass(ctx, fit_key, view, rect.size(), ppp);
    }
    // The view commands asked of this view (a menu row, an action step, a new document's fit) run in the canvas's pass.
    let queued = view.pending.clone();
    let mut bound = given;
    // The centred smart line is measured on the GPU canvas only; over a picture drawn on the CPU it stays opaque (#25436).
    // A document the GPU canvas gives up on (too large for its textures) shows that only once its picture is prepared,
    // after the lines: the canvas's last pass tells, and a line shows only while a drag goes on.
    let cpu_key = id.with("cpu picture");
    let on_cpu = app.gpu.is_none() || !gpu_ok || ctx.data(|data| data.get_temp::<bool>(cpu_key)).unwrap_or(false);
    let mut canvas = Canvas::new(label.clone())
        .id(id)
        .view(Bind::bound(&mut bound))
        .document(target)
        .layer_bounds(&fit_layers)
        .queued(&queued)
        .snap(snap)
        .pasteboard(pasteboard)
        .navigation(navigation)
        // The canvas shows the rulers along its top and left edges, and its view lies inside the strips.
        .with_rulers(super::rulers::strips(app, host))
        .view_follows_pointer(follows_pointer)
        .precise_cursors(app.session.prefs().cursors.other == photocraft_engine::prefs::OtherCursor::Precise)
        .whole_pixel_smart_lines(on_cpu)
        .tool_regions(regions);
    if let Some((from, anchor)) = ease {
        canvas = canvas.ease_from(from, anchor);
    } else if jumped {
        canvas = canvas.jumped();
    }
    if let Some((x, y)) = super::rulers::texts_in(app, idx, Some(&drawn)) {
        canvas = canvas.rulers(x, y);
    }
    let mut guides = None;
    let mut turned = None;
    // What the CPU display read from the composite this pass, and how long its pass took.
    let mut cpu_read: Option<(PixelRect, f64)> = None;
    // How long bringing the picture up to date took this pass (ms), for a Properties-panel drag that cannot keep up
    // (`adjust_preview::live_drawn`); `None` when the pass prepared no picture. The CPU display, a channel view's
    // overlay and the pixel grid also draw in this time; the GPU picture is painted later, outside it, so only its
    // preparation counts.
    let mut picture_ms: Option<f64> = None;
    // What the tool host did; none in a measuring run, where it does not run.
    let mut hosted: Option<ToolHostResponse> = None;
    let mut overlay_context = None;
    let shown = canvas.show_at(ui, rect, |ui, body| {
        let Some(space) = canvas_space(&body.env) else { return };
        if !measuring && app.session.active_index() == Some(idx) {
            let hovered = ui.input(|i| i.pointer.hover_pos()).filter(|pos| over_canvas(ui, &space, *pos)).map(|pos| {
                let at = space.view.to_doc(pos);
                [at.x, at.y]
            });
            let next = info_point(app, ui, id, primary, hovered);
            // Only the document's own view settles the pointer's place (`info_point`): another view of it measuring first
            // leaves the Info panel's place to the own view's pass.
            if primary {
                crate::panels::info::note_hover_frame(ctx);
            }
            if app.hover_doc != next {
                app.hover_doc = next;
                // The Info panel may have already drawn earlier in this frame.
                ctx.request_repaint();
            }
        }
        pasteboards(app, ui, body.rect, idx, border, label.clone());
        let scroll_bar = scroll_bar_thickness(app, ui);
        let canvas = super::compare_split::CompareCanvas {
            shows: primary && app.session.active_index() == Some(idx),
            rect: body.rect,
            view: &space.view,
            output,
            label: &label,
            grid: checker.is_some(),
            checker: compared_checker(app, doc, &space.view, ppp).filter(|_| !pattern),
            gpu: !on_cpu,
            scroll_bar,
        };
        let frame = Frame { checker: checker.as_ref(), edge: border == PageBorder::Line, mapping: None, pattern, region: None, region_fill: None };
        let opened_grid = super::compare_split::show(app, ui, &canvas, |display| frame.apply(display));
        let ruler = ruler_guide(&body.env);
        super::rulers::guide_pointer(ui.ctx(), &space.view, ruler);
        guides = super::rulers::show(app, ui, host, ruler);
        // The snap of the next pass reads it.
        if app.session.active_index() == Some(idx) {
            app.guide_dragging = ruler.is_some_and(|drag| matches!(drag.phase, GesturePhase::Begin | GesturePhase::Update))
                || guides.as_ref().is_some_and(|g| g.edit.response.dragged());
        }
        if let Some(layer) = crate::type_tool::special_mode_mask_layer(app, idx) {
            // The ordinary Type selection stays visible over the tint. The glyphs are the shown
            // document's, so a type preview moves them before it is applied (#20797).
            let (shown, key) = super::display_doc(app, idx);
            crate::type_tool::mask_tint_of(app, ui, body.rect, &shown, key, layer);
        }
        selection_controls(app, ui, body.rect, host, &label);
        // The Levels clipping display, over the picture and under the controls: it joins the canvas's picture slot
        // after the picture.
        let mut clipping = if primary { crate::levels_clipping::shapes(app, ctx, &space.view, idx) } else { Vec::new() };
        // Color Range's Selection Preview: the dialog's proxy mask, drawn by the selection overlay without ants.
        if let Some(preview) = crate::color_range_ui::selection_preview(app, ctx) {
            SelectionOverlay::new(format!("{label} Selection Preview"), &*preview.mask)
                .visible(false)
                .reduction(preview.reduction)
                .preview(preview.mode)
                .show_at(ui, body.rect);
        }
        if app.ui.view.tile_grid {
            super::tile_overlay::show(ui, app, idx);
        }
        // What the controls report for the host's pass.
        let mut body_shown = tools::BodyShown::default();
        let rails = scroll.map(|row| Rect::from_min_max(egui::pos2(row.left(), rect.top()), rect.max));
        let live = canvas_controls(app, ui, body.rect, (host, output, rails), &space, &mut turned, &mut body_shown);
        // The Free Transform preview joins the picture slot after the document, which is prepared after the tools.
        let transform_picture = std::mem::take(&mut body_shown.transform_picture);
        // The body can run more than once in a frame; a report from any of its runs counts.
        if let Some(context) = body_shown.crop.as_mut().and_then(craft::draw::ui::CropShown::take_context) {
            overlay_context = Some(context);
        }
        // A secondary press the text editor took, for the type edit menu.
        if let Some(context) = app.canvas_tools.type_tool.take_context() {
            overlay_context = Some(context);
        }
        // The tools run after the controls, which take a press first, and before the picture, which shows the stroke
        // or edit they made from this pass's input.
        if let Some(input) = tool_pass(&body.env) {
            // An ⌥-click the window manager took never arrives; say so (alt_grab.rs). Tools run on the document's own canvas only.
            if primary {
                let (tool, active) = (app.ui.tool, !app.dialog_open());
                crate::alt_grab::watch(app, ui.ctx(), egui::Id::unique(("pc-alt-grab", host.idx)), above_status(ui, input.rect), tool, active);
                if tool == crate::state::Tool::RotateView {
                    body_shown.move_snap = craft::ui::canvas::canvas_snap(&body.env);
                }
            }
            app.tip_cell = None;
            let response = tools::run(app, ui, host, &input, body_shown, target.covered);
            // The outline of a tip shows in the whole view. Ask for the same cursor again, short of the status bar: of two
            // requests with one priority the later one counts.
            if let Some(wanted) = response.cursor.as_ref().filter(|_| scroll.is_some()) {
                let region = cursor::CursorRegion::new(ui.layer_id(), above_status(ui, space.view.rect));
                cursor::request_within(ctx, wanted.clone(), CursorPriority::Tool, region);
            }
            crate::tools::brush_feedback::show_tip_cell(ui, app, body.rect, response.cursor.as_ref());
            hosted = Some(response);
        }
        // The picture shows the document as the tools left it: a commit (a crop) can replace it.
        let current = app.session.documents().get(idx).map(|state| std::sync::Arc::clone(&state.doc));
        let doc = current.as_ref().unwrap_or(doc);
        let size = PixelSize::new(doc.size.width, doc.size.height);
        // A channel view or mask tint composites the drawn value again on the CPU, whatever draws the picture.
        let overlay_started = crate::gpu_canvas::now_ms();
        let overlay = OverlayPrep::new(app, ctx, idx, output, live.as_ref());
        if overlay.is_some() {
            picture_cost(ctx, &mut picture_ms, "overlay", overlay_started);
        }
        // The picture is prepared after the controls, so a gradient's live proposal shows in the pass that made it.
        let picture_started = crate::gpu_canvas::now_ms();
        let picture = gpu_ok
            .then(|| {
                let (xf, target) = (if jumped { &space.view } else { &drawn }, &given);
                // PLAN: `live` is the field canvas-widgets-w32 adds to `GpuRequest` (cw.P19); its name follows w32's decision.
                gpu_picture(app, &GpuRequest { ctx, host, doc, output, view: xf, target, zoom: view.zoom, render_zoom: view.zoom, live: live.as_ref() })
            })
            .flatten();
        set_navigator_source(app, primary, doc.id, picture.as_ref(), &given);
        // 32-bit documents show other values in the reference application, not measured in full: they keep the blended mix.
        let cells = checker_cells(app).filter(|_| doc.depth != photocraft_doc::SampleType::F32);
        // Copies of the picture continue one checkerboard, whose cells the document's own pixels do not repeat.
        let baked = cells.filter(|_| !pattern).and_then(|(cell, colors)| BakedChecker::of(&space.view, ppp, cell, colors));
        let prepared = match picture {
            Some(picture) => Some(Prepared::Gpu(picture)),
            None => {
                // A mapped picture has no pixels past the document, and an overlay lies on the whole of it.
                // The pixel grid reads the picture in document pixels where the zoom on screen (a zoom ease may run
                // between the stored one and the target) is past its own threshold.
                let grid_reads = app.ui.view.shows(app.ui.view.show.pixel_grid) && craft::ui::canvas_controls::PixelGrid::shows_at(space.zoom_device());
                let whole = pattern || crate::crop_ui::shows_beyond_canvas(app) || overlay.is_some() || grid_reads;
                let shown = (!whole).then(|| (view.zoom, super::textures::redraw_focus(&given, &drawn)));
                CompositePrep::in_view_over_checker(app, ctx, idx, output, live.as_ref(), shown, (baked, cells.is_some())).map(Prepared::Cpu)
            }
        };
        release_unmixed(app, ctx, (doc.id, output), prepared.as_ref());
        if let Some(prepared) = &prepared {
            picture_cost(ctx, &mut picture_ms, "picture", picture_started);
            ctx.data_mut(|data| data.insert_temp(cpu_key, matches!(prepared, Prepared::Cpu(_))));
        }
        // A Move drag's picture of the layers, at the pointer, in every view of the dragged document (its render was
        // taken for all of them at the start of the frame, `move_ui::collect_snapshot`). Drawn after the document is
        // prepared, which hides the layers: the pass that hides them draws it.
        clipping.extend(crate::move_ui::snapshot_shapes(app, ctx, &space.view, idx));
        // The grid reads the committed composite: with the GPU picture on there is no CPU one yet, and one with the
        // checkerboard mixed in has the cells' colours, which matters only at the zooms the grid draws at.
        let baked_grid = baked.is_some() && craft::ui::canvas_controls::PixelGrid::shows_at(space.zoom_device());
        let grid_prep = (app.ui.view.shows(app.ui.view.show.pixel_grid) && (baked_grid || matches!(prepared, Some(Prepared::Gpu(_)))))
            .then(|| CompositePrep::new(app, ctx, idx, output, live.as_ref().filter(|_| matches!(prepared, Some(Prepared::Cpu(_))))))
            .flatten();
        // The canvas edge isn't outlined while the pixels past it show (Photoshop's crop preview), nor while the Crop
        // tool hides everything outside its box (Show Cropped Area off). Both belong to the active document's frame.
        let cropped = app.session.active_index() == Some(idx);
        let beyond = cropped && crate::crop_ui::shows_beyond_canvas(app);
        let edge = border == PageBorder::Line && !beyond && !(cropped && crate::crop_ui::hides_canvas_edge(app));
        let region = beyond.then(|| crate::crop_ui::frame(app)).flatten().map(|frame| {
            // An upright frame previews the pixels its crop keeps; a turned one all that it touches.
            if frame.angle == 0.0 {
                let [x, y, width, height] = crate::crop_ui::kept_pixels(frame.rect);
                return PixelRect::new(x as i32, y as i32, (x + width) as i32, (y + height) as i32);
            }
            let r = frame.turned_bounds();
            PixelRect::new(r.x0.floor() as i32, r.y0.floor() as i32, r.x1.ceil() as i32, r.y1.ceil() as i32)
        });
        // What a crop that grows the canvas adds to a Background previews in its fill colour, as on the monitor.
        let region_fill = region.and_then(|_| crate::crop_ui::grown_fill(app, doc)).and_then(|c| {
            let (display, _) = super::display::canvas_display(app, doc, output);
            let one = photocraft_compose::Buffer::filled(DRect::from_xywh(0, 0, 1, 1), [c[0], c[1], c[2], 1.0]);
            super::display::display_image(display.as_deref(), &one).pixels.first().copied()
        });
        // The layers' pixels in that region: the picture itself ends at the canvas.
        let mut past_canvas = super::crop_past_canvas::shapes(app, ctx, host, output, &space.view, region.filter(|_| !pattern));
        // Round the frame the visible layers show to their end (#35248), on the canvas that draws the shield over them and
        // unless Show Cropped Area is off. The region is the box around all of it.
        let shaded = region.filter(|_| primary && !pattern && !crate::crop_ui::hides_canvas_edge(app));
        let (around, extent) = super::crop_past_canvas::surroundings(app, ctx, host, output, &space.view, shaded);
        past_canvas.extend(around);
        let region = region.map(|frame| extent.map_or(frame, |extent| frame.union(&extent)));
        let app: &PhotocraftApp = app;
        let (gpu, composite) = match prepared {
            Some(Prepared::Gpu(picture)) => (Some(picture), None),
            Some(Prepared::Cpu(prep)) => (None, Some(prep.source(app))),
            None => (None, None),
        };
        let overlay = overlay.map(|prep| prep.source(app));
        let bounds = gpu.as_ref().map(GpuPicture::bounds).or_else(|| composite.as_ref().map(|c| c.bounds())).unwrap_or_else(|| doc.bounds());
        let mapping = (bounds != doc.bounds() || composite.as_ref().is_some_and(|c| c.is_part())).then(|| placement(bounds));
        let frame = Frame { checker: checker.as_ref(), edge, mapping, pattern, region, region_fill };
        if let Some(picture) = &gpu {
            let under = cells.map(|(cell, [light, dark])| CheckerUnder {
                // As the raster display places it: a light cell at the picture's top-left corner.
                origin: space.view.to_screen(Point::new(f64::from(bounds.x0), f64::from(bounds.y0))),
                cell,
                light,
                dark,
            });
            frame.apply(RasterDisplay::painted(label.clone(), size, picture.clone().into_paint(under))).picture().show_at(ui, body.rect);
        } else if let Some(composite) = &composite {
            let started = crate::gpu_canvas::now_ms();
            // View › Pixel Art Preview: one document pixel per screen pixel zoomed out, never an average (#9831).
            let display = RasterDisplay::new(label.clone(), composite as &dyn RasterSource).unfiltered(app.ui.view.pixel_art_preview);
            let out = frame.apply(display).picture().show_at(ui, body.rect);
            cpu_read = out.read.map(|read| (read, crate::gpu_canvas::now_ms() - started));
            picture_cost(ctx, &mut picture_ms, "cpu display", started);
        }
        if let Some(overlay) = &overlay {
            let started = crate::gpu_canvas::now_ms();
            let display =
                RasterDisplay::new(Label::Empty, overlay as &dyn RasterSource).id_salt("pc-channel-view").unfiltered(app.ui.view.pixel_art_preview).picture();
            let display = match mapping {
                Some(frame) => display.mapped(frame, 1),
                None => display,
            };
            display.show_at(ui, body.rect);
            picture_cost(ctx, &mut picture_ms, "overlay display", started);
        }
        space.paint_picture(ctx, past_canvas);
        // The moving pixels over the document, which hides the layer they come from, and under the controls.
        if !crate::transform_tool::live_mask_drawn(app) {
            space.paint_picture(ctx, transform_picture);
        }
        space.paint_picture(ctx, clipping);
        // Layer Edges is above the picture and below the guides and selection controls.
        if let Some(edges) = super::transform_controls::layer_edges(app, idx) {
            space.paint_picture(ctx, layer_edge_shapes(&space.view, ppp, &edges));
        }
        // The grid is drawn over the picture.
        if app.ui.view.shows(app.ui.view.show.pixel_grid) {
            let own = grid_prep.map(|prep| prep.source(app));
            let source: Option<&dyn RasterSource> = own.as_ref().or(composite.as_ref()).map(|c| c as &dyn RasterSource);
            // The grid reads the drawn value's pixels again, so its time is part of what a drag step costs.
            let started = crate::gpu_canvas::now_ms();
            if super::compare_split::pixel_grid(ui, body.rect, &label, source, opened_grid.as_ref()) {
                picture_cost(ctx, &mut picture_ms, "pixel grid", started);
            }
        }
        // Pattern Preview's tile bounds mark the document itself among its copies.
        if crate::view_cmds::doc_instance(app, doc.id).is_some_and(|instance| app.ui.view.shows_tile_bounds(instance)) {
            space.paint_picture(ctx, tile_bounds_shapes(&space.view, ppp, doc.size.width, doc.size.height));
        }
    });
    if scroll.is_some() {
        ui.set_clip_rect(clip);
    }
    // The refresh the CPU display made is the app's to record: the display reports what it read.
    if let Some((read, ms)) = cpu_read.filter(|(read, _)| !read.is_empty()) {
        let px = u64::from(read.width().unsigned_abs()) * u64::from(read.height().unsigned_abs());
        let whole = u64::from(doc.size.width) * u64::from(doc.size.height);
        app.perf.record(if px >= whole { "full" } else { "rect" }, px, ms, 0.0);
    }
    // A pass that prepared no picture drew nothing of the drag's value, so it tells nothing of its cost.
    if let Some(ms) = picture_ms {
        crate::adjust_preview::live_drawn(app, doc.id, ms);
    }
    // A measuring run ran none of them; the real run did, and commands asked while it ran wait for the next pass.
    if !measuring {
        view.pending.drain(..queued.len().min(view.pending.len()));
    }
    if let Some(rulers) = &shown.output.rulers {
        super::rulers::run_rulers(app, rulers);
        if app.session.active_index() == Some(idx) {
            super::rulers::zero_pointer(ctx, rect, rulers);
        }
    }
    let canvas_output = shown.output;
    // The active canvas now has a current keyboard stop. Take it once, after a layer box was shown.
    #[cfg(test)]
    let trace_focus = ctx.data(|data| data.get_temp::<bool>(free_transform_focus_trace_id()).unwrap_or(false));
    #[cfg(test)]
    if trace_focus && app.ui.transform.as_ref().is_some_and(|transform| transform.canvas_focus_pending) {
        eprintln!(
            "canvas={:?}, measuring={measuring}, primary={primary}, active={:?}, idx={idx}, dialog={}, popup={}, blocking_overlay={}, top={:?}, egui_focus={:?}",
            canvas_output.response.id,
            app.session.active_index(),
            app.dialog_open(),
            ctx.any_popup_open(),
            overlay_blocks_transform_focus(ctx),
            overlay::top(ctx).and_then(|id| overlay::entry(ctx, id)).map(|entry| (entry.id, entry.rank)),
            ctx.memory(|memory| memory.focused()),
        );
    }
    if !measuring
        && primary
        && app.session.active_index() == Some(idx)
        && (app.ui.transform.as_ref().is_some_and(|transform| transform.canvas_focus_pending) || app.canvas_tools.crop.canvas_focus_pending)
        && !app.dialog_open()
        && !ctx.any_popup_open()
        && !overlay_blocks_transform_focus(ctx)
    {
        let canvas = canvas_output.response.id;
        let focused = focus::focused_rec(ctx);
        #[cfg(test)]
        if trace_focus {
            eprintln!("canvas focus gate accepted: registered={:?}", focused.as_ref().map(|rec| (rec.stop.id, focus::takes_letters(&rec.stop.keys))));
        }
        if !ctx.text_edit_focused() && focused.is_some_and(|rec| rec.stop.id != canvas && !focus::takes_letters(&rec.stop.keys)) {
            focus::request(ctx, FocusTarget::Id(canvas));
            #[cfg(test)]
            if trace_focus {
                eprintln!("canvas focus immediately after request={:?}", ctx.memory(|memory| memory.focused()));
            }
        }
        if let Some(transform) = app.ui.transform.as_mut() {
            transform.canvas_focus_pending = false;
        }
        app.canvas_tools.crop.canvas_focus_pending = false;
    }
    let response = hosted.unwrap_or_default();
    // The host also echoes the canvas's view (for example when rulers inset its rect). Only an actual tool
    // edit takes precedence over the scroll bars or compass.
    let tool_view = response.view.filter(|next| Some(*next) != canvas_output.view);
    if let Some(next) = tool_view.or(turned).or(canvas_output.view) {
        view.set_from(&next, ppp);
    }
    if !measuring {
        super::open_fit::after_pass(ctx, fit_key, &queued, view, rect.size(), ppp);
    }
    Shown { output: canvas_output, response, guides, overlay_context }
}

/// The document's pasteboard, and for an artboard document a second one over the boards that leaves the shown layers
/// uncovered (the layers' pixels past a board show through).
fn pasteboards(app: &mut PhotocraftApp, ui: &mut egui::Ui, rect: Rect, idx: usize, border: PageBorder, label: String) {
    let Some(doc) = app.session.documents().get(idx).map(|state| state.doc.clone()) else { return };
    let page = [PageFrame::new(Rect64::new(0.0, 0.0, f64::from(doc.size.width), f64::from(doc.size.height)))];
    let pages = super::artboard_ui::pages(app, idx);
    if pages.is_empty() {
        Pasteboard::new(label, &page).border(border).show_at(ui, rect);
        return;
    }
    let (shown, revision) = super::display_doc(app, idx);
    // The shown layers depend on View › Show Active Layer Only (#9705), which the preview key has no part of.
    let revision = revision ^ super::display::active_only_key(app, &doc);
    let Some(st) = app.session.documents().get(idx) else { return };
    // A tile that fails to read scans as not opaque, and reads again without moving the revision.
    let key = crate::scratch_reads::with(revision);
    let uncovered = app.doc_queries.uncovered(&app.session, st, key, || super::artboard_ui::uncovered(&shown));
    Pasteboard::new(label, &pages).border(border).uncovered(&uncovered).show_at(ui, rect);
}

/// The colour of Pattern Preview's tile bounds: the light blue the reference application draws, RGB (85, 142, 240).
const TILE_BOUNDS_COLOR: Color32 = Color32::from_rgb(85, 142, 240);

/// Pattern Preview's tile bounds around a `width` x `height` document: a solid ring one device pixel wide whose left and
/// top lines lie on the document's first column and row and whose right and bottom lines lie on the first pixel past
/// it, at any zoom. Only the document itself is outlined, not its copies.
fn tile_bounds_shapes(view: &CanvasView, ppp: f32, width: u32, height: u32) -> Vec<egui::Shape> {
    let mut path = craft::behavior::kurbo::BezPath::new();
    let (w, h) = (f64::from(width), f64::from(height));
    path.move_to((0.0, 0.0));
    path.line_to((w, 0.0));
    path.line_to((w, h));
    path.line_to((0.0, h));
    path.close_path();
    let Some((points, _)) = path_runs(view, &path).into_iter().next() else { return Vec::new() };
    let Ok(mut corners): Result<[Pos2; 4], _> = points.try_into() else { return Vec::new() };
    let pixel = ppp.recip();
    if view.rotation == 0.0 {
        let snapped = corners.map(|corner| egui::pos2((corner.x * ppp).round() * pixel, (corner.y * ppp).round() * pixel));
        // A document narrower than a device pixel on screen keeps its own edges rather than rounding to nothing.
        if snapped[1] != snapped[0] && snapped[3] != snapped[0] {
            corners = snapped;
        }
    }
    let [a, b, c, d] = corners;
    let (along_x, along_y) = (b - a, d - a);
    if along_x.length() == 0.0 || along_y.length() == 0.0 {
        return Vec::new();
    }
    // One device pixel along the document's own x and y, whatever the view's flip.
    let x = along_x * (pixel / along_x.length());
    let y = along_y * (pixel / along_y.length());
    let outer = [a, b + x, c + x + y, d + y];
    let inner = [a + x + y, b + y, c, d + x];
    let mut mesh = egui::Mesh::default();
    for point in outer.into_iter().chain(inner) {
        mesh.colored_vertex(point, TILE_BOUNDS_COLOR);
    }
    for i in 0..4 {
        let next = (i + 1) % 4;
        mesh.add_triangle(i, next, i + 4);
        mesh.add_triangle(next, next + 4, i + 4);
    }
    vec![egui::Shape::mesh(mesh)]
}

/// Paint one device pixel inside each layer rectangle. A filled mesh keeps the line solid
/// blue while preserving the layer's boundary at fractional device coordinates.
fn layer_edge_shapes(view: &CanvasView, ppp: f32, edges: &craft::behavior::kurbo::BezPath) -> Vec<egui::Shape> {
    let pixel = ppp.recip();
    path_runs(view, edges)
        .into_iter()
        .filter_map(|(points, _)| {
            let mut outer: [Pos2; 4] = points.try_into().ok()?;
            if view.rotation == 0.0 {
                let bounds = Rect::from_two_pos(outer[0], outer[2]);
                let snap = |point: f32| (point * ppp).round() * pixel;
                let min = egui::pos2(bounds.min.x.max(snap(bounds.min.x)), bounds.min.y.max(snap(bounds.min.y)));
                let max = egui::pos2(bounds.max.x.min(snap(bounds.max.x)), bounds.max.y.min(snap(bounds.max.y)));
                // Keep fractional edges where the nearest grid line lies outside the layer.
                // A thin axis keeps its original bounds if the remaining interval is empty.
                for corner in &mut outer {
                    if min.x < max.x {
                        corner.x = corner.x.clamp(min.x, max.x);
                    }
                    if min.y < max.y {
                        corner.y = corner.y.clamp(min.y, max.y);
                    }
                }
            }
            let [a, b, c, d] = outer;
            let x = b - a;
            let y = d - a;
            let (width, height) = (x.length(), y.length());
            if width == 0.0 || height == 0.0 {
                return None;
            }
            let x = x * (pixel / width).min(0.5);
            let y = y * (pixel / height).min(0.5);
            let inner = [a + x + y, b - x + y, c - x - y, d + x - y];
            let mut mesh = egui::Mesh::default();
            for point in outer.into_iter().chain(inner) {
                mesh.colored_vertex(point, Color32::from_rgb(0, 0, 255));
            }
            for i in 0..4 {
                let next = (i + 1) % 4;
                mesh.add_triangle(i, next, i + 4);
                mesh.add_triangle(next, next + 4, i + 4);
            }
            Some(egui::Shape::mesh(mesh))
        })
        .collect()
}

/// How document `idx` shows its selection outside a Selection Brush drag: where its marching ants are ([`ants_shown`];
/// `None` hides them) and whether the Selection Brush's tint shows in their place. While the Selection Brush is active
/// the tint replaces the ants wherever they would show (#16849).
pub(crate) fn selection_look(app: &PhotocraftApp, host: CanvasHost) -> (Option<(i32, i32)>, bool) {
    let ants = ants_shown(app, host);
    let tinted = ants.is_some() && crate::selection_brush_preview::tints_selection(app);
    (ants.filter(|_| !tinted), tinted)
}

/// The selection's marching ants, or the selection a Selection Brush drag will commit as a tint in their place (#20340).
/// While the Selection Brush is active the selection itself shows as that tint, without ants (#16849).
fn selection_controls(app: &mut PhotocraftApp, ui: &mut egui::Ui, rect: Rect, host: CanvasHost, label: &str) {
    let idx = host.idx;
    let color = app.ui.tool_options.selection_brush_overlay;
    // Selection Edges off hides the preview as it hides the tint the stroke leaves.
    let doc = app.session.documents().get(idx).map(|st| st.doc.id);
    let edges = app.selection_edges_visible(doc);
    if edges && let Some(preview) = app.session.documents().get(idx).and_then(|st| crate::selection_brush_preview::live(app, st.doc.id)) {
        RasterDisplay::new(format!("{label} Selection Brush preview"), &preview.source(color) as &dyn RasterSource).show_at(ui, rect);
        return;
    }
    let (ants, tinted) = selection_look(app, host);
    // Where a floating piece's selection shows; the tint takes the ants' place there too.
    let offset = ants_shown(app, host).unwrap_or((0, 0));
    if let Some(state) = app.session.documents().get(idx) {
        let doc = state.doc.clone();
        if let Some(selection) = doc.selection.as_ref() {
            if tinted {
                let tint = crate::selection_brush_preview::SelectionTint::new(selection, [doc.size.width, doc.size.height], color);
                let display = RasterDisplay::new(format!("{label} Selection Brush overlay"), &tint as &dyn RasterSource);
                // A floating piece's selection shows at its offset, as its ants would.
                let display = match offset {
                    (0, 0) => display,
                    (dx, dy) => display.mapped(placement(DRect::from_xywh(dx, dy, doc.size.width, doc.size.height)), 1),
                };
                display.show_at(ui, rect);
            }
            let mask = super::outline::SurfaceMask::new(selection, selection.generation(), [doc.size.width, doc.size.height]);
            // The map is `transform_tool::selection_map` while a Free Transform carries the selection.
            let mut overlay = SelectionOverlay::new(label.to_owned(), &mask).visible(ants.is_some()).offset(ants.map_or([0, 0], |(x, y)| [x, y]));
            if let Some(map) = crate::transform_tool::selection_map(app, doc.id) {
                overlay = overlay.mapped(map);
            }
            overlay.show_at(ui, rect);
        }
    }
}

/// The controls the tools show over the document on display `output`, in the order that decides who takes a press: a
/// control shown later is above the earlier ones. Returns the gradient's live proposal, which the picture of the same
/// pass shows, and puts what the Crop tool's frame and the Free Transform box reported in `reported`, for the host's
/// pass.
fn canvas_controls(
    app: &mut PhotocraftApp,
    ui: &mut egui::Ui,
    rect: Rect,
    (host, output, rails): (CanvasHost, Option<u32>, Option<Rect>),
    space: &CanvasSpace,
    turned: &mut Option<CanvasView>,
    reported: &mut tools::BodyShown,
) -> Option<(photocraft_doc::LayerId, photocraft_doc::Fill)> {
    let pointer = ui.input(|i| i.pointer.hover_pos());
    let now = ui.input(|i| i.time);
    let primary = host.is_primary(app);
    crate::distort_ui::show_in_canvas(app, ui, rect, primary && app.session.active_index() == Some(host.idx));
    if primary && app.session.active_index() == Some(host.idx) {
        crate::blur_pins::overlay(app, ui, rect);
    }
    let doc = app.session.documents()[host.idx].doc.id;
    if let Some(shown) = crate::vector_ui::overlay::show_paths(app, ui, rect, doc, &space.view) {
        let frame = craft::ui::runtime::pointer::frame(ui.ctx());
        // The window chrome shown further down over the canvas's layer: the scroll bars along the right and bottom
        // edges (only when shown) and the rotation compass (only when the view is turned).
        let bars = scroll_bar_thickness(app, ui);
        let mut chrome = Vec::new();
        if bars > 0.0 {
            chrome.push(Rect::from_min_max(egui::pos2(rect.right() - bars, rect.top()), rect.max));
            chrome.push(Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - bars), rect.max));
        }
        if RotateView::visible(space.view.rotation) {
            chrome.push(RotateView::compass_rect(ui, rect));
        }
        let pointer = crate::direct_select::edits::PassPointer::of(&frame, space, &chrome, ui);
        crate::direct_select::edits::apply(app, &shown.output, &shown.refs, app.ui.tool, frame.mods, pointer);
    }
    // The active document's own canvas has the editor; its other views show the edit without one, and other documents nothing.
    if app.session.active_index() == Some(host.idx) {
        crate::type_tool::canvas_controls(app, ui, rect, output, primary);
    }
    crate::type_path_placement::show(app, ui, rect);
    // Only the document's own canvas shows and drives the open Free Transform (production's `paint_primary_overlays`):
    // a New Window copy of the document shows no box, and its tool keeps its presses.
    let session = if primary { crate::transform_tool::show_in_canvas(app, ui, rect, now, doc) } else { crate::transform_tool::SessionShown::default() };
    let session_box_shown = session.shown;
    reported.transform_snapped = session.snapped;
    reported.transform_picture = session.picture;
    crate::cam_transform::show(app, ui, rect);
    super::transform_controls::show(app, ui, rect, host.idx, session_box_shown);
    crate::transform_tool::show_held_notice(app, ui.ctx());
    crate::move_box::show(app, ui, rect);
    crate::move_hover::show(app, ui, rect, pointer);
    crate::move_distance::show(app, ui, rect, pointer);
    let own_canvas = primary && app.session.active_index() == Some(host.idx);
    crate::artboard_tool::show_overlay(app, ui, rect, own_canvas);
    crate::frame_tool::show(app, ui, rect);
    crate::shape_controls::show(app, ui);
    let live = crate::gradient_ui::live_overlay::show(app, ui, rect, host);
    crate::slice_ui::canvas_controls(ui, app, rect, host.idx);
    crate::symmetry_ui::canvas_controls(ui, app, rect);
    if primary && app.session.active_index() == Some(host.idx) {
        crate::perspective_crop_ui::body(app, ui, rect);
    }
    crate::analysis::canvas::body(app, ui, rect, host);
    // The frame is the active document's: another document on screen shows none (#18368).
    if primary && app.session.active_index() == Some(host.idx) {
        reported.crop = super::tools::crop::show_frame(app, ui, rect);
    }
    // The scroll bars (Standard Screen Mode only) and the rotation compass change the view they are bound to. They are
    // window chrome that works with every tool, so they are shown after the tools' controls: a control shown later is
    // above the earlier ones, and the Crop frame covers the whole canvas (its outside turns the frame; #16231). They
    // declare parts only over the bars and the compass, so a press elsewhere still reaches the controls below.
    let mut shown = space.view;
    // The task bars float above everything, so they stay inside the canvas short of the scroll bars: a bar that slides
    // over a crop frame larger than the view would otherwise sit on the horizontal bar and take its presses (#16231).
    let mut bar_area = rect;
    let clip = ui.clip_rect();
    if app.ui.view.shows_scrollbars() {
        let thickness = scroll_bar_thickness(app, ui);
        bar_area.max -= egui::vec2(thickness, thickness);
        let size = app.session.documents()[host.idx].doc.size;
        let bounds = Rect64::from_origin_size(Point::ZERO, Size::new(f64::from(size.width), f64::from(size.height)));
        // The bars reach past the canvas body, up beside the ruler and down into the shared row.
        if let Some(rails) = rails {
            ui.set_clip_rect(rails);
        }
        CanvasScrollbars::new("Scroll bars", Bind::bound(&mut shown), bounds)
            .scroll_bounds(ScrollBounds::Image)
            .overscroll(app.session.prefs().tools.overscroll)
            .covered(CoveredEdges::new(0.0, 0.0, thickness, thickness))
            .document_chrome()
            .show_at(ui, rails.unwrap_or(rect));
    }
    if RotateView::visible(shown.rotation) {
        // The compass lies over the vertical bar's edge, as without the shared row.
        if let Some(rails) = rails {
            ui.set_clip_rect(clip.union(rails));
        }
        let mut rotation = shown.rotation;
        RotateView::new("Rotate View", Bind::bound(&mut rotation), shown.flip_x).show_at(ui, RotateView::compass_rect(ui, rect));
        shown.rotation = rotation;
    }
    if rails.is_some() {
        ui.set_clip_rect(clip);
    }
    // One contextual task bar per window: the active document's tile carries it, not the tile drawn last, and of two
    // views of that document only the front one's (#16893).
    if app.session.active_index() == Some(host.idx) && super::document_windows::front_key(app, host.idx).is_some_and(|front| front.view == host.view) {
        contextual_task_bar(app, ui, bar_area, primary);
    }
    crate::vector_ui::shapes::show_preview(app, ui, rect, &space.view);
    let active = app.session.active_index() == Some(host.idx);
    crate::tools::brush_feedback::show(ui, app, rect, pointer, active);
    // A press belongs to the active document, so only its tile shows the "Choose an object" rectangle.
    if app.session.active_index() == Some(host.idx) {
        crate::adjustment_brush::show_choose_rect(app, ui, rect);
    }
    if shown != space.view {
        *turned = Some(shown);
    }
    live
}

fn contextual_task_bar(app: &mut PhotocraftApp, ui: &mut egui::Ui, bar_area: Rect, primary: bool) {
    // The box of a dropped patch is not tied to the primary view and has a bar of its own; no other bar takes its place
    // (#33101).
    // Cancel and Done close the box inside show, and the selection's bar waits a pass, as after Free Transform.
    if app.ui.transform.is_none() && crate::cam_transform::active(app) {
        crate::transform_task_bar::show(app, ui, bar_area);
        return;
    }
    // The other forms' buttons edit, which waits for the comparison's end.
    if super::compare_split::on(app) {
        crate::tools::compare_task_bar::show(app, ui, bar_area);
        return;
    }
    let mut drawn = crate::crop_task_bar::show(app, ui, bar_area);
    if primary {
        let transform = crate::transform_task_bar::show(app, ui, bar_area);
        // Cancel and Done can close the box inside show. The newly eligible bar shares its id and must wait a pass (#26590).
        if transform && app.ui.transform.is_none() {
            return;
        }
        drawn |= transform;
        drawn |= crate::shape_task_bar::show(app, ui, bar_area);
        drawn |= crate::tools::gradient_task_bar::show(app, ui, bar_area);
        drawn |= crate::tools::type_tool::task_bar::show(app, ui, bar_area);
        drawn |= crate::tools::adjustment_brush::task_bar(app, ui, bar_area);
        // The bar after Remove Background takes the mask bar's place (#19674), which takes the image bar's (#16753).
        if crate::tools::cutout_task_bar::show(app, ui, bar_area) || crate::tools::mask_task_bar::show(app, ui, bar_area) {
            // Load as selection makes the selection bar eligible inside show; it shares the id and waits a pass (#23457).
            return;
        }
    }
    drawn |= crate::frame_tool::task_bar::show(ui, app, bar_area);
    drawn |= crate::tools::selection_task_bar::show(app, ui, bar_area);
    // The image bar is the fallback: a pass where another bar drew (one that ended in it, say) shows none.
    if !drawn {
        crate::tools::place_action_bar::draw(app, ui, bar_area);
    }
}

#[cfg(test)]
#[path = "../tools/perspective_crop_tiled_panes_tests.rs"]
mod perspective_crop_tiled_panes_tests;

/// The colour of the canvas border under Preferences › Interface › Border: Line, in every theme: black, as measured in
/// the reference application.
const LINE_BORDER_COLOR: Color32 = Color32::BLACK;

/// How the document's picture sits on the canvas: the transparency checkerboard under it, its edge, where a reduced or
/// size-changing picture lies, the pixels past it Crop previews, and View › Pattern Preview's copies around it.
struct Frame<'c> {
    checker: Option<&'c Checker>,
    edge: bool,
    mapping: Option<Homography>,
    pattern: bool,
    region: Option<PixelRect>,
    /// The colour of the region past the document (a crop's grown Background), over the checkerboard.
    region_fill: Option<Color32>,
}

impl Frame<'_> {
    fn apply<'d>(&self, display: RasterDisplay<'d>) -> RasterDisplay<'d> {
        let display = match self.checker {
            Some(checker) => display.checkerboard(*checker),
            None => display,
        };
        let display = if self.edge { display.outlined().outline_color(LINE_BORDER_COLOR) } else { display };
        let display = match self.mapping {
            Some(frame) => display.mapped(frame, 1),
            None => display,
        };
        let display = match self.region {
            Some(region) => display.extent(Extent::Region(region)),
            None => display,
        };
        let display = match self.region_fill {
            Some(fill) => display.region_fill(fill),
            None => display,
        };
        if self.pattern { display.extent(Extent::Tiled) } else { display }
    }
}

/// The unit square onto `bounds`, the document area a reduced or size-changing picture covers.
fn placement(bounds: DRect) -> Homography {
    let (x0, y0) = (f64::from(bounds.x0), f64::from(bounds.y0));
    let (w, h) = (f64::from(bounds.width()), f64::from(bounds.height()));
    Homography::from_rows([[w, 0.0, x0], [0.0, h, y0], [0.0, 0.0, 1.0]])
}

#[cfg(test)]
mod tests {
    use egui::Modifiers;
    use serde_json::json;

    use super::*;
    use crate::canvas::testing;
    use crate::state::Tool;

    /// A 64×64 document with a 16×16 selection, shown by a first pass.
    fn app() -> Box<PhotocraftApp> {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
        app.sync_views();
        app.session.execute("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
        testing::frame(&mut app);
        app
    }

    /// #15529: a fitting document can still move through its scroll bars when Overscroll is on.
    #[test]
    fn canvas_scrollbars_follow_overscroll_with_rulers() {
        use egui::accesskit::Role;
        use egui::{Event, PointerButton, pos2, vec2};
        use egui_kittest::kittest::{NodeT, Queryable};

        let mut h = egui_kittest::Harness::builder().with_size(vec2(1200.0, 800.0)).with_pixels_per_point(1.0).build_eframe(move |cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
            app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
            app.ui.extras.rulers = true;
            app
        });
        h.run_steps(6);
        assert!(h.state().ui.extras.rulers, "the rulers are shown");
        let view = &mut h.state_mut().ui.views[0];
        view.zoom = 1.0;
        view.center = [200.0, 150.0];
        view.clear_pending();
        h.run_steps(3);
        // The bars cover the canvas's bottom and right edges, `bar` points thick: a document smaller than the view is
        // centred in the part they leave, and they measure that part.
        let bar = h.get_by_role_and_label(Role::ScrollBar, "Vertical scroll bar").rect().width();
        let centred = Point::new(200.0 + f64::from(bar) / 2.0, 150.0 + f64::from(bar) / 2.0);

        for overscroll in [false, true] {
            h.state_mut().session.prefs.edit(|prefs| prefs.tools.overscroll = overscroll);
            h.run_steps(3);
            let view = testing::view(h.state()).expect("the document is shown");
            assert_eq!(view.zoom, 1.0, "100% at one pixel per point");
            assert_eq!(view.center, centred, "centred in the part the {bar} point bars leave");
            assert!(view.rect.width() > 600.0 && view.rect.height() > 450.0, "the 400 × 300 document fits");

            let horizontal = h.get_by_role_and_label(Role::ScrollBar, "Horizontal scroll bar");
            let vertical = h.get_by_role_and_label(Role::ScrollBar, "Vertical scroll bar");
            let track = horizontal.rect();
            let thumb_center = vertical.rect().center();
            // The top arrow now stands beside the ruler. It is as long as the bar is thick.
            let top = vertical.rect().top() - vertical.rect().width();
            assert!((top - h.state().last_canvas_rect.top()).abs() < 0.5, "the vertical bar starts beside the ruler: {top}");
            // With Overscroll the track reaches into the pasteboard until 100 screen points of the document (all of a
            // shorter one) stay in view at the opposite edge (#16328): the document plus, on each side, the visible
            // length less those points. The scroll room is that less the visible length.
            let room = |length: f32, document: f64| if overscroll { f64::from(length) + document - 2.0 * document.min(100.0) } else { 0.0 };
            let x_room = room(view.rect.width() - bar, 400.0);
            let y_room = room(view.rect.height() - bar, 300.0);
            assert_eq!(horizontal.accesskit_node().max_numeric_value(), Some(x_room), "horizontal scroll room with Overscroll {overscroll}");
            assert_eq!(vertical.accesskit_node().max_numeric_value(), Some(y_room), "vertical scroll room with Overscroll {overscroll}");

            // On a fitting document a page press reaches the end of the scrollable range.
            let at = pos2(track.right() - 3.0, track.center().y);
            h.hover_at(at);
            h.run_steps(2);
            for pressed in [true, false] {
                h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
                h.run_steps(2);
            }
            let paged = testing::view(h.state()).expect("the document is shown");
            assert!((paged.center.x - (view.center.x + x_room / 2.0)).abs() < 0.5, "track page position with Overscroll {overscroll}: {paged:?}");
            assert_eq!(paged.center.y, view.center.y);

            // The vertical thumb is centred and its drag can move only its own axis.
            h.hover_at(thumb_center);
            h.run_steps(2);
            h.drag_at(thumb_center);
            h.run_steps(1);
            for distance in [8.0, 24.0, 40.0] {
                h.hover_at(thumb_center + vec2(0.0, distance));
                h.run_steps(1);
            }
            h.event(Event::PointerButton { pos: thumb_center + vec2(0.0, 40.0), button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
            h.run_steps(2);
            let dragged = testing::view(h.state()).expect("the document is shown");
            assert_eq!(dragged.center.x, paged.center.x);
            if overscroll {
                assert!(dragged.center.y > view.center.y + 10.0 && dragged.center.y <= view.center.y + y_room / 2.0, "{dragged:?}");
            } else {
                assert_eq!(dragged.center.y, view.center.y);
            }
        }

        // Turning Overscroll off after both axes have moved restores the centred view.
        h.state_mut().session.prefs.edit(|prefs| prefs.tools.overscroll = false);
        h.run_steps(3);
        assert_eq!(testing::view(h.state()).expect("the document is shown").center, centred);
        for label in ["Horizontal scroll bar", "Vertical scroll bar"] {
            let bar = h.get_by_role_and_label(Role::ScrollBar, label);
            assert_eq!(bar.accesskit_node().max_numeric_value(), Some(0.0), "{label} after turning Overscroll off");
        }
    }

    /// #16231: with the Crop tool active the scroll bars still scroll the view. The crop frame is shown after them and
    /// covers the whole canvas (its outside turns the frame), so it took every press on them before.
    #[test]
    fn canvas_scrollbars_scroll_while_the_crop_tool_is_active() {
        use egui::accesskit::Role;
        use egui::{Event, PointerButton, vec2};
        use egui_kittest::kittest::Queryable;

        let mut h = egui_kittest::Harness::builder().with_size(vec2(1200.0, 800.0)).with_pixels_per_point(1.0).build_eframe(move |cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
            app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
            app.ui.tool = Tool::Crop;
            app
        });
        h.run_steps(6);
        // 400 % makes the document larger than the window, so both bars have room to scroll.
        let view = &mut h.state_mut().ui.views[0];
        view.zoom = 4.0;
        view.center = [200.0, 150.0];
        view.clear_pending();
        h.run_steps(4);
        let frame = h.state().canvas_tools.crop.tool.frame();
        assert!(frame.is_some(), "the Crop tool shows its default frame");

        for (label, along) in [("Horizontal scroll bar", vec2(40.0, 0.0)), ("Vertical scroll bar", vec2(0.0, 40.0))] {
            let before = testing::view(h.state()).expect("the document is shown");
            // The view is centred, so the thumb lies over the middle of its track.
            let thumb = h.get_by_role_and_label(Role::ScrollBar, label).rect().center();
            h.hover_at(thumb);
            h.run_steps(2);
            h.drag_at(thumb);
            h.run_steps(1);
            for step in [0.25, 0.5, 1.0] {
                h.hover_at(thumb + along * step);
                h.run_steps(1);
            }
            h.event(Event::PointerButton { pos: thumb + along, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
            h.run_steps(2);
            let after = testing::view(h.state()).expect("the document is shown");
            if along.x > 0.0 {
                assert!(after.center.x > before.center.x + 10.0, "{label} drag scrolls the view: {before:?} -> {after:?}");
                assert_eq!(after.center.y, before.center.y, "{label} drag keeps the other axis");
            } else {
                assert!(after.center.y > before.center.y + 10.0, "{label} drag scrolls the view: {before:?} -> {after:?}");
                assert_eq!(after.center.x, before.center.x, "{label} drag keeps the other axis");
            }
            let tool = &h.state().canvas_tools.crop.tool;
            assert_eq!(tool.frame(), frame, "{label} drag leaves the crop frame alone");
            assert!(!tool.modified(), "{label} drag starts no crop edit");
        }
    }

    /// Four conditions decide whether the selection's ants show; each hides them alone, and Escape on an open polygon
    /// outline brings them back.
    #[test]
    fn selection_ants_visibility() {
        let mut app = app();
        let idx = app.session.active_index().unwrap();
        assert_eq!(ants_shown(&app, CanvasHost::main(idx)), Some((0, 0)), "a selection shows its ants");

        app.ui.view.show.selection_edges = false;
        assert_eq!(ants_shown(&app, CanvasHost::main(idx)), None, "Selection Edges off hides them");
        app.ui.view.show.selection_edges = true;

        // A Polygonal or Magnetic Lasso outline left open replaces the selection when made: its ants are hidden until
        // it ends.
        for tool in [Tool::PolygonLasso, Tool::MagneticLasso] {
            app.ui.tool = tool;
            testing::click(&mut app, [30.0, 30.0], Modifiers::NONE);
            testing::click(&mut app, [50.0, 30.0], Modifiers::NONE);
            assert!(app.canvas_tools.selection.outline_open(), "{tool:?}");
            assert_eq!(ants_shown(&app, CanvasHost::main(idx)), None, "an open {tool:?} outline hides them");
            testing::key(&mut app, egui::Key::Escape, Modifiers::NONE);
            assert!(!app.canvas_tools.selection.outline_open(), "{tool:?}");
            assert_eq!(ants_shown(&app, CanvasHost::main(idx)), Some((0, 0)), "Escape ends the {tool:?} outline and shows them again");
        }

        // A Patch or Content-Aware Move drag that lassos a new selection replaces the old one while it runs.
        app.ui.tool_options.cam_transform_on_drop = false;
        for tool in [Tool::Patch, Tool::ContentAwareMove] {
            app.session.execute("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
            app.ui.tool = tool;
            testing::press(&mut app, [30.0, 30.0], Modifiers::NONE);
            testing::move_to(&mut app, [45.0, 40.0], Modifiers::NONE);
            assert_eq!(ants_shown(&app, CanvasHost::main(idx)), None, "a {tool:?} drag hides them");
            testing::release(&mut app, [45.0, 40.0], Modifiers::NONE);
        }

        // Content-Aware Move's Transform On Drop box draws the ants where it puts them.
        app.session.execute("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
        app.ui.tool_options.cam_transform_on_drop = true;
        assert!(crate::cam_transform::begin(&mut app, [20, 8]), "the dropped patch gets a box");
        assert_eq!(ants_shown(&app, CanvasHost::main(idx)), None, "the Transform On Drop box hides them");
        crate::cam_transform::cancel(&mut app);
        assert_eq!(ants_shown(&app, CanvasHost::main(idx)), Some((0, 0)), "cancelling the box shows them again");

        // A floating piece shows them at its offset.
        app.session.execute("select.float", json!({"dx": 4, "dy": 3})).unwrap();
        assert_eq!(ants_shown(&app, CanvasHost::main(idx)), Some((4, 3)), "a floating piece's ants follow its offset");
    }
}
