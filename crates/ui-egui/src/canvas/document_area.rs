//! The main window's document area: the canvas panel with the tab strip and the documents, the Home screen, and the
//! panes of a Window › Arrange n-up or Tile arrangement.

use std::cell::RefCell;

use craft::behavior::PressPhase;
use craft::behavior::dock::Arrangement;
use craft::ui::canvas::{PanePress, SplitAt, SplitViews, ToolHost};
use craft::ui::contract::{Bind, MemoProps, ShowContainer as _};
use craft::ui::docking::Arranged;
use craft::ui::runtime::env::{EnvValue, with_values};
use craft::ui::shell::CanvasPanel;
use craft::ui::style::StyleCx;
use egui::Rect;

use super::document_display::CanvasHost;
use super::document_windows::{activate_view, front_key, store_view, view_mut, view_of};
use super::start_screen::start_screen;
use super::tabs::{self, document_index, main_canvas_document, main_canvas_key};
use super::textures::retain_gpu_documents;
use super::{PhotocraftApp, canvas_view};
use super::{sampling, tools};
use crate::state::ViewKey;

/// The room the status bar leaves on its row for the scroll bars of the one canvas above it
/// (`status_bar::document_area_status`); `None` where a canvas keeps its bars to itself. The canvas's memo keys on it.
#[derive(Clone, Copy, Default, PartialEq, EnvValue, MemoProps)]
pub(super) struct ScrollRow(pub Option<Rect>);

/// The canvas panel with the tab strip and the document, or the Home screen; then drops layers dragged onto another
/// document (`layer_transfer`). The tabs and documents are a memoized view keyed by `region_versions::canvas`, and the
/// dock's column around the area replays with that version too: the app work every pass needs ([`each_pass`]) runs
/// outside both, before the window's body.
pub fn document_area(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let shared = crate::panels::status_bar::document_area_status(app, ui);
    crate::transform_tool::poll_preview(app, ui.ctx());
    // Files the OS drops on the main window outside the tab strip: the Home screen has no other target (#16588).
    let dropped = super::window_drop::take(ui, ui.max_rect());
    if crate::jobs_ui::batch_preview(app, ui) {
        // The preview replaces the tabs: a floating window dropped meanwhile docks nowhere (#16415).
        app.dock_drop_rect = None;
        // It replaces the canvas too: a file dropped where the canvas was opens, not into the hidden document.
        app.drop_canvas_rect = None;
        app.ui.task_bar_shown = None;
    } else {
        crate::distort_ui::drop_foreign(app, ui.ctx());
        if app.home_screen_up() {
            // The Home screen hides the tabs: a floating window dropped on it docks nowhere (#16415).
            app.dock_drop_rect = None;
            app.drop_canvas_rect = None;
            app.ui.task_bar_shown = None;
            start_screen(app, ui);
        } else {
            with_values(
                ui,
                |values| {
                    values.set(ScrollRow(shared.as_ref().map(|row| row.scroll)));
                },
                |ui| crate::panels::region_versions::show_canvas(app, ui, documents),
            );
            if let Some(row) = shared {
                row.paint_status(ui);
            }
        }
        // The Shift+Alt+right-click HUD Color Picker (#6098), while its gesture is held.
        crate::color_hud::show(app, ui);
    }
    if let Some(files) = dropped {
        super::window_drop::open(app, ui.ctx(), files);
    }
}

/// The document area's work of every pass, which the window's body runs before the dock: the GPU canvas's documents
/// and their texture budget, a Content-Aware Scale step, the blocks background redraws landed, the tablet settings, and
/// what a tool switch or a layer switch leaves behind (a pending crop, a Properties eyedropper). A replayed view or dock
/// column runs none of its own code, so none of this lives in them. A Batch preview in place of the documents
/// ([`crate::jobs_ui::batch_preview`]) holds all of it back.
pub(crate) fn each_pass(app: &mut PhotocraftApp, ctx: &egui::Context) {
    // Input anywhere in the window ends the new documents' open fits, also of a canvas this pass replays (#24491).
    super::open_fit::each_pass(ctx);
    // A Hand glide whose canvas is off screen ends here, also when no canvas runs a tool pass to see it go.
    tools::each_pass_retire_hand_glide(app);
    if crate::jobs_ui::batch_preview_key(app).is_some() {
        return;
    }
    if shows_empty_workspace(app) {
        // No canvas to register: Tab still hides the panels, as over a document (#27196).
        craft::ui::runtime::focus::host_empty_canvas(ctx);
    }
    crate::gradient_ui::live_overlay::prune_shared_selections(app);
    retain_gpu_documents(app);
    // A Move drag's finished snapshot render, taken once for every view of the document (before any is prepared).
    crate::move_ui::collect_snapshot(app, ctx);
    publish_shown(app);
    crate::transform_tool::poll_preview(app, ctx);
    crate::cas_transform::tick(app, ctx);
    crate::background_redraw::poll_all(app);
    super::drag_picture::each_pass(app, ctx);
    crate::layer_transfer::prepare(app, ctx);
    // Pen pressure/tilt for the tools' events (mouse = 1.0), unless Preferences › Tools › Use Tablet Pressure is off;
    // the pen's eraser end selects the Eraser.
    app.stylus.use_pressure = app.session.prefs().tools.use_tablet_pressure;
    let curve = app.session.prefs().tools.pressure_curve.clone();
    app.stylus.set_pressure_curve(&curve);
    crate::stylus::Stylus::sync_eraser_tool(app);
    crate::eraser_ui::track_history_input(app, ctx);
    // A Properties Levels/Curves eyedropper left behind by a tool or layer switch is dropped.
    crate::layer_picker::prune(app);
    // A crop left pending when another tool was picked is applied or dropped.
    crate::crop_ui::each_pass(app);
}

/// Whether the document area is the empty workspace: no document open, opening or waiting on its open
/// prompt, and not the Home screen.
fn shows_empty_workspace(app: &mut PhotocraftApp) -> bool {
    app.session.documents().is_empty() && app.jobs.opens.is_empty() && !crate::open_prompt::waiting(app) && !app.home_screen_up()
}

/// Where each pane of Window › Arrange's n-up or Tile arrangement is in `rect`, with the document it shows: pane `i` is
/// docked group `i` of `app.ui.document_windows`, showing that group's shown document, in the rect `SplitViews`
/// places it in with the dividers at `app.ui.split_at`. `None` with no arrangement or fewer than two docked groups:
/// the single canvas fills the area.
pub(super) fn arranged_panes(app: &PhotocraftApp, rect: Rect) -> Option<Vec<(usize, Rect)>> {
    Some(pane_views(app, rect)?.into_iter().map(|(_, d, pane)| (d, pane)).collect())
}

/// [`arranged_panes`] with the view each pane shows: two panes can show two views of one document (#16893).
pub(crate) fn pane_views(app: &PhotocraftApp, rect: Rect) -> Option<Vec<(ViewKey, usize, Rect)>> {
    Some(arranged_groups(app, rect)?.into_iter().map(|(_, key, d, pane)| (key, d, pane)).collect())
}

/// [`pane_views`] with the docked group each pane shows: `(group, view, document, rect)`.
fn arranged_groups(app: &PhotocraftApp, rect: Rect) -> Option<Vec<(usize, ViewKey, usize, Rect)>> {
    let windows = &app.ui.document_windows;
    let panes = app.ui.split_at.window_panes(windows, rect, crate::direction::is_rtl())?;
    Some(
        windows
            .docked
            .iter()
            .zip(panes)
            .enumerate()
            .filter_map(|(g, (group, pane))| {
                let shown = group.shown.or_else(|| group.documents.first().copied())?;
                Some((g, shown, document_index(app, shown.doc)?, pane))
            })
            .collect(),
    )
}

/// The view and document of the inactive tile whose main canvas owns a context request in a tiled arrangement: a pane
/// that does not show the active document's front view, which may be another view of the active document (#16893).
pub(super) fn inactive_tiled_view(app: &PhotocraftApp, canvas: egui::Id) -> Option<(ViewKey, usize)> {
    let windows = &app.ui.document_windows;
    let tiled = matches!(windows.arrangement, Some(Arrangement::Tile | Arrangement::TileAllVertically | Arrangement::TileAllHorizontally));
    if !tiled || windows.docked.len() < 2 {
        return None;
    }
    let active = super::document_windows::active_key(app)?;
    windows
        .docked
        .iter()
        .filter_map(|group| group.shown.or_else(|| group.documents.first().copied()))
        .filter_map(|key| Some((key, document_index(app, key.doc)?)))
        .find(|&(key, idx)| key != active && CanvasHost { view: key.view, ..CanvasHost::main(idx) }.canvas_id() == canvas)
}

/// The document of [`inactive_tiled_view`].
#[cfg(test)]
pub(super) fn inactive_tiled_document(app: &PhotocraftApp, canvas: egui::Id) -> Option<usize> {
    inactive_tiled_view(app, canvas).map(|(_, idx)| idx)
}

/// The arranged canvases' display and drop areas, inside each pane's tab and status bars.
pub(crate) fn arranged_cells(app: &PhotocraftApp, rect: Rect) -> Option<Vec<(usize, Rect)>> {
    Some(arranged_view_cells(app, rect)?.into_iter().map(|(_, d, cell)| (d, cell)).collect())
}

/// [`arranged_cells`] with the canvas each cell shows.
pub(crate) fn arranged_view_cells(app: &PhotocraftApp, rect: Rect) -> Option<Vec<(CanvasHost, usize, Rect)>> {
    let heights = pane_bar_heights(app);
    let info = window_info_group(app);
    let cells = arranged_groups(app, rect)?
        .into_iter()
        .map(|(group, key, d, pane)| (CanvasHost { view: key.view, ..CanvasHost::main(d) }, d, PaneLayout::new(pane, heights, group == info).canvas));
    Some(cells.collect())
}

/// The docked group whose pane's status bar also shows the status message and the running jobs: the active
/// document's, or the first while the active document floats.
fn window_info_group(app: &PhotocraftApp) -> usize {
    let active = app.session.active_index().and_then(|idx| front_key(app, idx));
    active.and_then(|key| app.ui.document_windows.docked.iter().position(|group| group.documents.contains(&key))).unwrap_or(0)
}

/// The heights of a pane's tab bar (a tab's, or a title's with Large Tabs on) and of its status bar, 0 while
/// none shows.
fn pane_bar_heights(app: &PhotocraftApp) -> (f32, f32) {
    StyleCx::with_root(app.ctx(), |cx| {
        let size = &cx.tokens.size.bar;
        let tabs = if crate::prefs_ui::large_tabs(app) { size.title } else { size.tab };
        (tabs, if crate::panels::status_bar::shown(app) { size.status } else { 0.0 })
    })
}

/// An arranged pane's rows: its tab bar along the top, its status bar along the bottom and the canvas between them, so
/// the bars are outside the tools and drop targets of the canvas.
struct PaneLayout {
    tabs: Rect,
    canvas: Rect,
    status: Rect,
}

impl PaneLayout {
    /// `info` is the pane whose bar carries the status message and the running jobs ([`window_info_group`]): its
    /// status row is taken first, so the bar shows however short the pane is, and the tab bar and the canvas share
    /// what is left.
    fn new(pane: Rect, (tabs, status): (f32, f32), info: bool) -> Self {
        let (top, bottom) = if info {
            let bottom = pane.bottom() - status.min(pane.height());
            (pane.top() + if bottom - pane.top() > tabs { tabs } else { 0.0 }, bottom)
        } else {
            // With an exceptionally short pane, preserve a canvas before adding either full-height bar.
            let top = pane.top() + if pane.height() > tabs { tabs } else { 0.0 };
            (top, pane.bottom() - if pane.bottom() - top > status { status } else { 0.0 })
        };
        Self {
            tabs: Rect::from_x_y_ranges(pane.x_range(), pane.top()..=top),
            canvas: Rect::from_x_y_ranges(pane.x_range(), top..=bottom),
            status: Rect::from_x_y_ranges(pane.x_range(), bottom..=pane.bottom()),
        }
    }
}

/// A child of `ui` that fills `rect` and draws only inside it, named by `salt`; it takes no room in `ui`.
fn pane_row(ui: &mut egui::Ui, rect: Rect, salt: impl std::hash::Hash + std::fmt::Debug) -> egui::Ui {
    let mut row = ui.new_child(egui::UiBuilder::new().id_salt(salt).max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)));
    row.set_clip_rect(rect.intersect(ui.clip_rect()));
    row
}

/// Tell the GPU canvas which documents are on screen (the arranged panes or the main canvas's, plus the shown
/// document of every floating window): they split the display texture budget, and the textures of the others are
/// freed first. Only a change of that set (or a document's size) re-splits it, so switching between shown documents
/// or windows moves no texture.
pub(crate) fn publish_shown(app: &PhotocraftApp) {
    let Some(gpu) = &app.gpu else { return };
    let docs = app.session.documents();
    let mut shown: Vec<usize> = match arranged_panes(app, app.last_canvas_rect) {
        Some(cells) => cells.into_iter().map(|(d, _)| d).collect(),
        None => single_canvas_document(app).into_iter().collect(),
    };
    if !super::document_windows::full_screen_shows_active(app) {
        shown.extend(app.ui.document_windows.floating.iter().filter_map(|(group, _)| group.shown).filter_map(|key| document_index(app, key.doc)));
    }
    let mut shown: Vec<(u64, u64)> = shown.into_iter().filter_map(|d| docs.get(d)).map(|st| (st.doc.id.0, gpu.canvas_bytes(&st.doc))).collect();
    shown.sort_unstable();
    shown.dedup();
    gpu.show_documents(&shown);
}

/// What the document area does after Window › Arrange changed the document windows (top-w15 calls it after
/// `arrange`). A new n-up or Tile arrangement starts from even panes; every document keeps its zoom and view centre,
/// as the reference application's layouts do (#16885), so it shows centred in its new pane. Tile is a pane per open
/// document, floating windows docked first (the framework's `arrange` consolidates before it splits). The other window
/// commands and the Match commands leave the panes and views alone.
pub(crate) fn apply_arranged(app: &mut PhotocraftApp, arranged: Arranged) {
    if arranged == Arranged::Windows && app.ui.document_windows.arrangement.is_some() {
        app.ui.split_at = SplitAt::default();
    }
}

/// The height of the band at the top of the document area that takes a floating window's drop where no tab strip
/// shows: a tab's height.
const DOCK_BAND: f32 = 32.0;

/// Whether the document area shows the panes of an arrangement, each with bars of its own, and not one canvas, an
/// opening file's progress or a Batch preview.
pub(crate) fn panes_show(app: &PhotocraftApp) -> bool {
    app.jobs.focus.is_none()
        && crate::jobs_ui::batch_preview_key(app).is_none()
        && !app.session.documents().is_empty()
        && arranged_panes(app, app.last_canvas_rect).is_some_and(|panes| !panes.is_empty())
}

fn documents(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    // The web build's drop path reads where the canvas is (`file_open::target_at`); set again when one shows.
    app.drop_canvas_rect = None;
    // A run that shows no canvas of the active document shows no crop task bar (`crop_task_bar::show` reports one).
    app.ui.task_bar_shown = None;
    // A floating window's title bar docks on the tab strip (`tabs::strip` sets its rect); where no strip shows, on a
    // band of a tab's height at the top of the area, where the strip would be.
    let area = ui.max_rect();
    app.dock_drop_rect = Some(Rect::from_min_size(area.min, egui::vec2(area.width(), DOCK_BAND.min(area.height()))));
    // Files opening in the background (#210) have tabs before they have documents.
    let opening = !app.jobs.opens.is_empty();
    // Window › Arrange's panes each show a tab bar of their own (`arranged`), in place of the window's; an opening
    // file's progress shown in their place brings the window's back, to return to a document from.
    let has_tabs = !panes_show(app) && (opening || app.ui.document_windows.docked.iter().any(|group| !group.documents.is_empty()));
    // The tabs region and the document run one after the other inside `show`, each with the app to itself.
    let out = {
        let large_tabs = crate::prefs_ui::large_tabs(app);
        let shared = RefCell::new(&mut *app);
        let mut panel = CanvasPanel::new().opening(opening).large_tabs(large_tabs);
        if has_tabs {
            panel = panel.tabs(|ui, cx| tabs::strip(&mut shared.borrow_mut(), ui, cx));
        }
        panel.show(ui, |ui, cx| document(&mut shared.borrow_mut(), ui, cx.rect))
    };
    // Auto Show the Home Screen off: double-clicking the empty workspace shows File › Open, as in Photoshop (#5367).
    if out.empty_double && app.session.documents().is_empty() && app.jobs.opens.is_empty() {
        let _ = app.open_dialog_file();
    }
}

/// The document the single canvas of the main window shows: the active document while the full-screen modes show it
/// in place of the floating windows (#16846), else the active docked document or the first docked one.
pub(crate) fn single_canvas_document(app: &PhotocraftApp) -> Option<usize> {
    if super::document_windows::full_screen_shows_active(app) {
        return app.session.active_index();
    }
    main_canvas_document(app)
}

/// Whether the canvas of `doc` in floating window `window` (`None`: the main document area) is on screen now.
pub(crate) fn canvas_is_shown(app: &PhotocraftApp, doc: photocraft_doc::DocId, window: Option<u64>) -> bool {
    let Some(idx) = document_index(app, doc) else { return false };
    match window {
        None => match arranged_panes(app, app.last_canvas_rect) {
            Some(cells) => cells.iter().any(|(shown, _)| *shown == idx),
            None => single_canvas_document(app) == Some(idx),
        },
        Some(id) => {
            !super::document_windows::full_screen_shows_active(app)
                && app
                    .ui
                    .document_windows
                    .floating
                    .iter()
                    .any(|(group, _)| group.id == id && group.shown.or_else(|| group.documents.first().copied()).is_some_and(|key| key.doc == doc))
        }
    }
}

/// [`canvas_is_shown`] for one view of the document: whether the canvas showing view `view` of `doc` in floating window
/// `window` (`None`: the main document area) is on screen now. Another view of the same document in the same place
/// does not count, nor does a minimized floating window.
pub(crate) fn canvas_view_is_shown(app: &PhotocraftApp, doc: photocraft_doc::DocId, window: Option<u64>, view: u32) -> bool {
    let is_it = |key: ViewKey| key.doc == doc && key.view == view;
    match window {
        None => match pane_views(app, app.last_canvas_rect) {
            Some(panes) => panes.iter().any(|(key, _, _)| is_it(*key)),
            None => single_canvas_key(app).is_some_and(is_it) && document_index(app, doc).is_some() && single_canvas_document(app) == document_index(app, doc),
        },
        Some(id) => {
            !super::document_windows::full_screen_shows_active(app)
                && document_index(app, doc).is_some()
                && !super::document_windows::is_minimized(app.ctx(), id)
                && app
                    .ui
                    .document_windows
                    .floating
                    .iter()
                    .any(|(group, _)| group.id == id && group.shown.or_else(|| group.documents.first().copied()).is_some_and(is_it))
        }
    }
}

/// The view the single canvas of the main window shows, of [`single_canvas_document`]: the active document's front
/// view in the full-screen modes, else [`main_canvas_key`].
pub(crate) fn single_canvas_key(app: &PhotocraftApp) -> Option<ViewKey> {
    if super::document_windows::full_screen_shows_active(app) {
        return front_key(app, app.session.active_index()?);
    }
    main_canvas_key(app)
}

/// The document pane: an opening file's progress, the arranged panes, or the single canvas. With no docked document
/// it shows nothing over the surround: a floating document belongs to its own window, and drawing it here too would
/// show the same page twice. The full-screen modes are the exception: with every document floating they show the
/// active one here, without its window ([`single_canvas_document`]).
fn document(app: &mut PhotocraftApp, ui: &mut egui::Ui, rect: Rect) {
    // A pass that will be discarded lays the area out where it will not show (the toolbar changed its columns to fit
    // the window, #13426): windows waiting for their first place take it from the pass that shows.
    if !ui.is_sizing_pass() && !ui.ctx().will_discard() {
        crate::view_cmds::document_area_laid_out(app, rect);
    }
    // A tab click switches documents before any canvas is drawn this pass.
    publish_shown(app);
    let n = app.session.documents().len();
    if let Some(job) = app.jobs.focus.or_else(|| (n == 0).then(|| app.jobs.opens.last().map(|o| o.job)).flatten()) {
        crate::jobs_ui::open_card(app, ui, job);
        return;
    }
    let Some(active) = app.session.active_index() else { return };
    tabs::remember_shown_tab(app);
    let Some(idx) = single_canvas_document(app) else { return };
    let Some(key) = single_canvas_key(app).filter(|key| document_index(app, key.doc) == Some(idx)) else { return };
    // The panel's document area (`CanvasPanelOutput::document`).
    app.last_canvas_rect = rect;
    app.last_canvas_layer = ui.layer_id();
    app.drop_canvas_rect = Some(rect);
    if arranged(app, ui, rect, active) {
        return;
    }
    let Some(view) = view_of(app, key) else { return };
    // The active document's front view is the one the tools work on, and the one its canvas stores itself.
    let mut primary = active == idx && front_key(app, idx) == Some(key);
    // While the active document (or its front view) floats, a press on the main canvas activates the view it shows:
    // the canvas output reports the press, the app activates (as `SplitViews` reports `activated`).
    let host = CanvasHost { view: key.view, ..CanvasHost::main(idx) };
    // A plain Eyedropper press on another document samples it through this canvas (its view's zoom) without
    // activating it. The active document's other view is not "inactive": its press samples and activates the view.
    let scoped = idx != active && ((view.zoom >= 1.0 && sampling::plain_eyedropper(app, ui.ctx())) || tools::inactive_eyedropper_owns(app, host));
    // An Eyedropper press that does not sample (a modifier held, or a lower zoom) activates the document after
    // `canvas_view` runs `NoTool`, without sampling it (#17719).
    let focus_only = !scoped && idx != active && app.ui.tool == crate::state::Tool::Eyedropper && !app.dialog_open();
    if !primary && !app.dialog_open() && !scoped && !focus_only && super::document_windows::tool_press_in_canvas(ui, rect) {
        // A tool press on the docked canvas while a floating window is active must switch the active document and
        // view before `canvas_view` runs the tools, so strokes and edits land in the clicked docked window rather
        // than the floating one (#35459).
        activate_view(app, key);
        app.canvas_tools.activating_press = craft::ui::runtime::pointer::press_state(ui.ctx()).press.map(|press| (host, press));
        super::document_windows::clear_deferred_activation(ui.ctx());
        primary = true;
    }
    let (after, output) = if scoped {
        let doc = app.session.documents()[idx].doc.id;
        let zoom = f64::from(view.zoom);
        sampling::in_inactive_document(app, doc, zoom, |app| canvas_view(app, ui, host, rect, view, primary))
    } else {
        canvas_view(app, ui, host, rect, view, primary)
    };
    if !primary {
        // `canvas_view` stores only the primary canvas's view: every other view (an inactive document's sampling drag
        // included) keeps its scroll here.
        store_view(app, key, after);
        if matches!(output.press.phase, PressPhase::Down { .. }) && !(scoped && sampling::inactive_image_press(app, idx, &output)) {
            activate_view(app, key);
        }
    }
}

/// Window › Arrange's n-up or Tile arrangement: a canvas per pane in `SplitViews`, each pane with its own tab bar over
/// the documents of its group and its own status bar (the zoom field and the readout of the document it shows). The
/// active document is the active pane; a press on another pane or a tab of its bar activates that document, a zoom
/// typed into a pane's field zooms only that pane's document, and a divider drag moves the panes. Returns false when no
/// arrangement shows.
fn arranged(app: &mut PhotocraftApp, ui: &mut egui::Ui, rect: Rect, active: usize) -> bool {
    let Some(layout) = app.ui.document_windows.arrangement else { return false };
    // The active document's front view shows in its group's pane, whichever tab chose it.
    let Some(active_key) = front_key(app, active) else { return false };
    for group in &mut app.ui.document_windows.docked {
        if group.documents.contains(&active_key) {
            group.shown = Some(active_key);
        }
    }
    let Some(groups) = arranged_groups(app, rect) else { return false };
    let heights = pane_bar_heights(app);
    let info = window_info_group(app);
    let count = app.ui.document_windows.docked.len();
    let columns = app.ui.document_windows.columns().to_vec();
    // `None` while the active document floats: then no pane is the active one, and a press on any of them activates it.
    let active_pane = app.ui.document_windows.docked.iter().position(|group| group.shown == Some(active_key));
    let shown: Vec<Option<ViewKey>> = app.ui.document_windows.docked.iter().map(|group| group.shown).collect();
    // The panes are laid out from the dividers as this pass starts; an edit of them lands after the pass.
    let mut at = app.ui.split_at.clone();
    // Keep the canvas hit targets in place before the next press. Only an accepted image press
    // suppresses activation, so keyboard activation and the title controls keep their route.
    let eyedropper = app.ui.tool == crate::state::Tool::Eyedropper && !app.dialog_open();
    let plain_eyedropper = sampling::plain_eyedropper(app, ui.ctx());
    let pane_press = if eyedropper { PanePress::Interact } else { PanePress::Select };
    let mut sampled = None;
    let views = SplitViews::new(tl!("Documents"), layout, Bind::bound(&mut at)).count(count).columns(columns);
    let views = views.active(active_pane.unwrap_or(0)).active_elsewhere(active_pane.is_none());
    let out = views.pane_press(pane_press).show(ui, |ui, _| {
        for &(group, key, d, pane) in &groups {
            let Some(view) = view_of(app, key) else { continue };
            let canvas = PaneLayout::new(pane, heights, group == info).canvas;
            let host = CanvasHost { view: key.view, ..CanvasHost::main(d) };
            // Another document's pane samples at its own view's zoom; the active document's other view is not scoped.
            let scoped = d != active && ((plain_eyedropper && view.zoom >= 1.0) || tools::inactive_eyedropper_owns(app, host));
            let (v, output) = if scoped {
                let doc = app.session.documents()[d].doc.id;
                let zoom = f64::from(view.zoom);
                sampling::in_inactive_document(app, doc, zoom, |app| canvas_view(app, ui, host, canvas, view, false))
            } else {
                canvas_view(app, ui, host, canvas, view, key == active_key)
            };
            if scoped && sampling::inactive_image_press(app, d, &output) {
                sampled = Some(key);
            }
            if key != active_key {
                store_view(app, key, v);
            }
        }
    });
    app.ui.split_at = at;
    let selected = out.output.activated.and_then(|pane| shown.get(pane).copied().flatten()).filter(|key| Some(*key) != sampled);
    // SplitViews places a hit surface above each inactive canvas to handle its first press. Each pane's bars are
    // siblings drawn after it, above those surfaces, so a tab, its close button and the zoom field of an inactive pane
    // take their own presses.
    let mut strips = Vec::with_capacity(groups.len());
    let mut zooms = Vec::new();
    for &(group, key, d, pane) in &groups {
        let layout = PaneLayout::new(pane, heights, group == info);
        let salt = ("arranged pane", group);
        if layout.tabs.height() > 0.0 {
            let mut row = pane_row(ui, layout.tabs, (salt, "tabs"));
            strips.push((tabs::pane_tabs(app, &mut row, group), egui::Id::unique((salt, "tab menu"))));
        }
        if layout.status.height() > 0.0 {
            // The view the pane's canvas showed this pass, as a floating window's status bar reads its own.
            let host = CanvasHost { view: key.view, ..CanvasHost::main(d) };
            let shown = ToolHost::shown_space(ui.ctx(), host.canvas_id()).map(|space| space.view);
            let mut row = pane_row(ui, layout.status, (salt, "status"));
            // The active pane's bar holds what the window's single one does besides the readout: the status message and
            // the running jobs. While the active document floats, the first pane's does.
            let edited = crate::panels::status_bar::pane_status(app, &mut row, layout.status, host, shown, group == info);
            if let Some(edited) = edited {
                zooms.push((key, edited.zoom));
            }
        }
    }
    if let Some(key) = selected {
        activate_view(app, key);
    }
    // A zoom typed into a pane's status bar zooms that pane's view about its centre, and no other.
    let ppp = app.canvas_ppp();
    for (key, zoom) in zooms {
        if let Some(view) = view_mut(app, key) {
            view.set_zoom(zoom, ppp);
        }
    }
    // The bars name views by identity, so a close on one bar cannot shift what another bar's events point at.
    for (out, menu) in strips {
        tabs::apply_pane(app, ui, out, menu);
    }
    if super::document_windows::active_key(app) != Some(active_key) {
        // The panes drew before the press activated another view: run the pass again, so this frame already shows the
        // contextual task bar on the new active pane and not on the pane that was active.
        ui.ctx().request_discard("a pressed pane became the active document");
    }
    true
}

#[cfg(test)]
#[path = "arrange_closed_pane_tests.rs"]
mod arrange_closed_pane_tests;

#[cfg(test)]
#[path = "arrange_keeps_zoom_tests.rs"]
mod arrange_keeps_zoom_tests;

#[cfg(test)]
#[path = "document_tab_consolidate_enabled_tests.rs"]
mod document_tab_consolidate_enabled_tests;

#[cfg(test)]
#[path = "status_bar_in_document_area_tests.rs"]
mod status_bar_in_document_area_tests;

#[cfg(test)]
#[path = "status_bar_split_panes_tests.rs"]
mod status_bar_split_panes_tests;

#[cfg(test)]
#[path = "arrange_new_window_tab_tests.rs"]
mod arrange_new_window_tab_tests;

#[cfg(test)]
#[path = "flip_active_view_tests.rs"]
mod flip_active_view_tests;

#[cfg(test)]
#[path = "close_command_one_view_tests.rs"]
mod close_command_one_view_tests;

#[cfg(test)]
#[path = "eyedropper_inactive_right_click_tests.rs"]
mod eyedropper_inactive_right_click_tests;

#[cfg(test)]
#[path = "eyedropper_inactive_document_tests.rs"]
mod eyedropper_inactive_document_tests;

#[cfg(test)]
#[path = "eyedropper_views_tests.rs"]
mod eyedropper_views_tests;

#[cfg(test)]
#[path = "tab_without_document_tests.rs"]
mod tab_without_document_tests;

#[cfg(test)]
#[path = "floating_to_docked_brush_tests.rs"]
mod floating_to_docked_brush_tests;
