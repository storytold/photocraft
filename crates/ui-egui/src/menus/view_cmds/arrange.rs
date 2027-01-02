use craft::behavior::canvas::ZoomScheme;
use craft::behavior::kurbo::{Point, Rect as DocRect, Size};
use craft::behavior::placement::{cascade, cascade_rects};
use craft::ui::canvas::{CanvasScrollbars, CanvasSpace, ToolHost, ViewRequest};
use craft::ui::docking::{ArrangeCommands, ArrangeSpace, Arranged, arrange as run_arrange};
use craft::ui::shell::ScreenMode;
use photocraft_doc::DocId;

use super::{PhotocraftApp, Value, json};
use crate::canvas::document_display::CanvasHost;
use crate::canvas::document_windows::{front_key, host_of, initial_size, make_front, views_of};
use crate::state::{View, ViewKey};

/// Window › Arrange ids (`window.arrange.<name>`) and the framework command each runs: the one table that says which
/// ids exist.
const COMMANDS: [(&str, ArrangeCommands); 19] = [
    ("tileAllVertically", ArrangeCommands::TileAllVertically),
    ("tileAllHorizontally", ArrangeCommands::TileAllHorizontally),
    ("twoUpVertical", ArrangeCommands::TwoUpVertical),
    ("twoUpHorizontal", ArrangeCommands::TwoUpHorizontal),
    ("threeUpVertical", ArrangeCommands::ThreeUpVertical),
    ("threeUpHorizontal", ArrangeCommands::ThreeUpHorizontal),
    ("threeUpStacked", ArrangeCommands::ThreeUpStacked),
    ("fourUp", ArrangeCommands::FourUp),
    ("sixUp", ArrangeCommands::SixUp),
    ("consolidateAllToTabs", ArrangeCommands::ConsolidateAllToTabs),
    ("cascade", ArrangeCommands::Cascade),
    ("tile", ArrangeCommands::Tile),
    ("floatInWindow", ArrangeCommands::FloatInWindow),
    ("floatAllInWindows", ArrangeCommands::FloatAllInWindows),
    ("newWindowForDocument", ArrangeCommands::NewWindowForDocument),
    ("matchZoom", ArrangeCommands::MatchZoom),
    ("matchLocation", ArrangeCommands::MatchLocation),
    ("matchRotation", ArrangeCommands::MatchRotation),
    ("matchAll", ArrangeCommands::MatchAll),
];

/// The n-up layouts: the entries that show a check mark while the document area is arranged that way.
const N_UP: [&str; 7] = ["twoUpVertical", "twoUpHorizontal", "threeUpVertical", "threeUpHorizontal", "threeUpStacked", "fourUp", "sixUp"];

/// The command of the id's last part (`"fourUp"`), if there is one.
pub(super) fn command(k: &str) -> Option<ArrangeCommands> {
    COMMANDS.iter().find(|(name, _)| *name == k).map(|(_, command)| *command)
}

/// The check mark of an n-up entry: whether the document area shows that layout. `None` for the other entries.
pub(super) fn layout_checked(app: &PhotocraftApp, k: &str) -> Option<bool> {
    let arrangement = command(k)?.arrangement();
    N_UP.contains(&k).then(|| app.ui.document_windows.arrangement == Some(arrangement))
}

/// Where the app window stands on the desktop, in desktop points. The app's own rects (the document area's) are in
/// the app window's points, while a document window that opens as an OS window opens at a desktop rect
/// (`DocumentWindow::first_placed` takes the outer rect in desktop points, and `follow_os_window` reads one back once
/// the user moved the window): this is the offset between the two.
/// Zero where the app shows its document windows on the fallback layer inside its own window, and where the host has
/// not reported the app window's rect yet (before its first pass): both keep today's placement.
/// One fallback this gate does not read: the framework also shows the layer inside the app window while OS windows are
/// available, when the app window itself is full screen or (on Wayland) maximized — `opens_over` in craft-libs
/// `ui-contract/src/runtime/windows.rs`. `WindowHost::opens_windows()` answers for the viewport of the running pass,
/// not for the app window, so a command run from the menu cannot decide that here; the offset is still added, and the
/// epic's #16846 is where full-screen modes with floating document windows are worked.
fn desktop_origin(app: &PhotocraftApp) -> egui::Pos2 {
    let host = craft::ui::runtime::windows::WindowHost::of(app.ctx());
    if !host.viewports_available() {
        return egui::Pos2::ZERO;
    }
    host.facts(egui::ViewportId::ROOT).map_or(egui::Pos2::ZERO, |facts| facts.inner.min)
}

/// A finite `[x, y]` screen position within a sane range (window systems reject wild values). The point is one of the
/// app window's own points, where a torn-off tab was released, so it takes the same offset as the document area.
fn screen_position(v: &Value, app: &PhotocraftApp) -> Option<[f32; 2]> {
    const LIMIT: f64 = 1.0e6;
    let a = v.as_array().filter(|a| a.len() == 2)?;
    let n = |i: usize| a.get(i).and_then(Value::as_f64).filter(|x| x.is_finite() && x.abs() <= LIMIT).map(|x| x as f32);
    let (x, y) = (n(0)?, n(1)?);
    let origin = desktop_origin(app);
    Some([x + origin.x, y + origin.y])
}

/// The document area and the default size of windows in a cascade.
pub(super) fn space(app: &PhotocraftApp) -> ArrangeSpace<ViewKey> {
    // The framework places a new window on the desktop and cascades within this area, while the document area is a
    // rect of the app window's own points: move it across by where the app window stands.
    let area = app.document_arrange_area.unwrap_or(app.last_canvas_rect).translate(desktop_origin(app).to_vec2());
    let step = craft::ui::style::StyleCx::with_root(app.ctx(), |cx| cx.tokens.size.window.cascade);
    ArrangeSpace::new(area, area.size() * 0.5, step, app.session.active_index().and_then(|idx| front_key(app, idx)))
}

/// The cascade of Float All in Windows and Cascade: each window about 11 points right of and 24 points below the one
/// before, as the reference application measures it (#16892, #28370). A new document that opens in a floating window
/// keeps the theme's square step (`size.window.cascade`).
const FLOAT_ALL_STEP: egui::Vec2 = egui::vec2(11.0, 24.0);

/// The room a floating document window takes round its document's picture, in points: its title and status bars, the
/// rulers, the scroll bars and Fit on Screen's margin, so a window of the picture's size plus this shows the whole
/// document. Read off a floating window that shows one document, else off the main window's canvas plus the two bars
/// a document window adds, else from the theme alone.
pub(super) fn window_chrome(app: &PhotocraftApp, idx: usize) -> egui::Vec2 {
    let ctx = app.ctx();
    let (title, status, bar) = craft::ui::style::StyleCx::with_root(ctx, |cx| (cx.tokens.size.bar.title, cx.tokens.size.bar.status, cx.tokens.size.icon.md));
    let shown = |host: CanvasHost| shown_space(app, host).map(|space| space.view.rect);
    let measured = |room: egui::Vec2, view: egui::Vec2| Some(room - view).filter(|chrome| chrome.x >= 0.0 && chrome.y >= 0.0);
    let floating = app.ui.document_windows.floating.iter().filter(|(group, _)| group.documents.len() == 1).find_map(|(group, rect)| {
        let key = group.documents[0];
        let doc = crate::canvas::tabs::document_index(app, key.doc)?;
        measured(rect.size(), shown(CanvasHost { idx: doc, window: Some(group.id), view: key.view })?.size())
    });
    let docked = || {
        let doc = crate::canvas::tabs::main_canvas_document(app).filter(|_| app.ui.document_windows.arrangement.is_none())?;
        // The view can go on below the canvas, under the row it shares with the status bar. That strip is the
        // horizontal bar's, which `bars` below adds to a window.
        let view = shown(CanvasHost::main(doc))?;
        let overlap = (view.bottom() - app.last_canvas_rect.bottom()).clamp(0.0, bar);
        measured(app.last_canvas_rect.size() + egui::vec2(0.0, overlap), view.size()).map(|canvas| canvas + egui::vec2(0.0, title + status))
    };
    let frame = floating.or_else(docked).unwrap_or(egui::vec2(0.0, title + status));
    let bars = if app.ui.view.shows_scrollbars() { bar } else { 0.0 };
    let margin = 2.0 * crate::canvas::document_display::fit_margin_px(app, idx) / ctx.pixels_per_point();
    frame + egui::Vec2::splat(bars + margin)
}

/// The size Float in Window and Float All in Windows give document `idx`'s window: the document at its view's zoom
/// (100 % for a view not placed yet) with the window's chrome round it, no larger than `area`, the document area.
fn float_size(app: &PhotocraftApp, idx: usize, area: egui::Vec2) -> egui::Vec2 {
    let Some(st) = app.session.documents().get(idx) else { return area };
    let placed = |view: &&View| !view.pending.iter().any(|request| matches!(request, ViewRequest::Open | ViewRequest::Place(_)));
    let zoom = app.ui.views.get(idx).filter(placed).map(|view| view.zoom).filter(|zoom| zoom.is_finite() && *zoom > 0.0).unwrap_or(1.0);
    let chrome = window_chrome(app, idx);
    // `initial_size` takes the picture at one document pixel per `pixels_per_point / zoom` points.
    let picture = initial_size(st.doc.size, (area - chrome).max(egui::Vec2::ZERO), app.ctx().pixels_per_point() / zoom);
    (picture + chrome).min(area.max(picture))
}

/// The tab strip of the main window shows its last tab after Float in Window took the active document out of it, as
/// the reference application does (#16892).
fn show_last_tab(app: &mut PhotocraftApp) {
    let Some(last) = app.session.documents().iter().map(|st| st.doc.id).rfind(|doc| !document_is_floating(app, *doc)) else { return };
    let front = app.ui.extra_views.front(last);
    if let Some(group) = app.ui.document_windows.docked.iter_mut().find(|group| group.documents.iter().any(|key| key.doc == last)) {
        // The document's front view when this strip holds it, else its first view here.
        group.shown = group.documents.iter().copied().find(|key| *key == front).or_else(|| group.documents.iter().copied().find(|key| key.doc == last));
    }
}

/// Floats `key` into a window of its own at `rect`, or moves the window it is alone in. While the document area is
/// split the other panes stay (#28418), which the framework's `float` ends: a pane that still holds tabs keeps its place,
/// and an emptied one gives its room to the others as when its document closes. A last pane is the ordinary tab strip.
/// The floating window's id, `None` when no window holds `key`.
fn float_view(app: &mut PhotocraftApp, key: ViewKey, rect: egui::Rect) -> Option<u64> {
    let windows = &mut app.ui.document_windows;
    if windows.arrangement.is_none() || windows.docked.len() < 2 {
        return windows.float(&key, rect);
    }
    if let Some((group, at)) = windows.floating.iter_mut().find(|(group, _)| group.documents == [key]) {
        *at = rect;
        return Some(group.id);
    }
    let group = windows.docked.iter_mut().chain(windows.floating.iter_mut().map(|(group, _)| group)).find(|group| group.documents.contains(&key))?;
    let at = group.documents.iter().position(|held| *held == key)?;
    group.documents.remove(at);
    if group.shown == Some(key) {
        group.shown = group.documents.get(at).or_else(|| group.documents.last()).copied();
    }
    app.ui.split_at.close_empty_panes(windows);
    if windows.docked.len() < 2 {
        windows.arrangement = None;
    }
    Some(windows.new_window_for(&key, rect))
}

/// Use the actual document area for Arrange and place early floating windows before their viewports open.
pub(crate) fn document_area_laid_out(app: &mut PhotocraftApp, area: egui::Rect) {
    if !area.is_positive() {
        return;
    }
    app.document_arrange_area = Some(area);
    let pending = std::mem::take(&mut app.pending_float_placement);
    if pending.is_empty() {
        return;
    }
    let step = space(app).step;
    place_windows(app, egui::Vec2::splat(step), false, |id| pending.contains(&id));
}

/// Delay first placement until the real document area is known. Float All uses the same
/// cascade, but moves every window in the order chosen by the shared arrangement. `step` is the cascade's offset
/// right and down. A window takes its document's chrome on top of the picture (`with_chrome`) only for Float All, a
/// newly opened one keeps the picture's own size.
fn place_windows(app: &mut PhotocraftApp, step: egui::Vec2, with_chrome: bool, place: impl Fn(u64) -> bool) {
    let mut space = space(app);
    if with_chrome {
        space.area = area_without_strip(app, space.area);
    }
    let pixels_per_point = app.ctx().pixels_per_point();
    let sizes: Vec<Option<egui::Vec2>> = app
        .ui
        .document_windows
        .floating
        .iter()
        .map(|(group, _)| {
            let doc = group.shown.and_then(|key| crate::canvas::tabs::document_index(app, key.doc));
            place(group.id).then(|| match doc {
                Some(doc) if with_chrome => float_size(app, doc, space.area.size()),
                Some(doc) => initial_size(app.session.documents()[doc].doc.size, space.area.size(), pixels_per_point),
                None => space.size,
            })
        })
        .collect();
    cascade_windows(app, space.area, step, sizes);
}

/// `area`, the document area on the desktop, up to where it starts once no document is docked: the tab strip goes with
/// its last tab, but the area laid out last still lies below it while Float All in Windows runs (#28370).
fn area_without_strip(app: &PhotocraftApp, mut area: egui::Rect) -> egui::Rect {
    let docked = app.ui.document_windows.docked.iter().any(|group| !group.documents.is_empty());
    if let Some(strip) = app.dock_drop_rect.filter(|_| !docked && app.jobs.opens.is_empty()) {
        area.min.y = area.min.y.min(strip.min.y + desktop_origin(app).y);
    }
    area
}

/// Steps the floating windows down and across `area` in their order, `step` apart. Each takes its size of `sizes`; one
/// without a size stays as it stands, and the next one steps from it.
fn cascade_windows(app: &mut PhotocraftApp, area: egui::Rect, step: egui::Vec2, sizes: Vec<Option<egui::Vec2>>) {
    let mut previous = None;
    for ((_, rect), size) in app.ui.document_windows.floating.iter_mut().zip(sizes) {
        if let Some(size) = size {
            *rect = previous.map_or_else(
                || egui::Rect::from_min_size(area.min, size),
                |prior: egui::Rect| {
                    // The framework's cascade takes one step for both axes: each axis takes its own.
                    let across = cascade(prior, size, area, step.x).min.x;
                    let down = cascade(prior, size, area, step.y).min.y;
                    egui::Rect::from_min_size(egui::pos2(across, down), size)
                },
            );
        }
        previous = Some(*rect);
    }
}

/// The sizes Tile took from the floating windows: per window id, the size it had and the one Tile gave it.
type TiledSizes = std::collections::HashMap<u64, (egui::Vec2, egui::Vec2)>;

fn tiled_sizes_key() -> egui::Id {
    egui::Id::unique("floating document windows' sizes before Tile")
}

/// The size Cascade gives each floating window: the one it has, or while it still has the size Tile gave it, the one
/// it had before.
fn sizes_before_tile(app: &PhotocraftApp) -> Vec<(u64, egui::Vec2)> {
    // The window system may round a window's size to its pixels.
    const ROUNDING: f32 = 2.0;
    let tiled = app.ctx().data(|d| d.get_temp::<TiledSizes>(tiled_sizes_key())).unwrap_or_default();
    let size = |id: u64, now: egui::Vec2| match tiled.get(&id) {
        Some((before, tile)) if (now - *tile).abs().max_elem() < ROUNDING => *before,
        _ => now,
    };
    app.ui.document_windows.floating.iter().map(|(group, rect)| (group.id, size(group.id, rect.size()))).collect()
}

/// Remembers the sizes the floating windows had `before` Tile resized them, for Cascade.
fn remember_tiled(app: &PhotocraftApp, before: &[(u64, egui::Vec2)]) {
    let tile = |id: u64| app.ui.document_windows.floating.iter().find(|(group, _)| group.id == id).map(|(_, rect)| rect.size());
    let tiled: TiledSizes = before.iter().filter_map(|(id, size)| Some((*id, (*size, tile(*id)?)))).collect();
    app.ctx().data_mut(|d| d.insert_temp(tiled_sizes_key(), tiled));
}

/// Cascade: the floating windows step from the document area's top left as Float All in Windows places them, each at
/// its own size, as the reference application does (#28370). The framework's cascade gives them all one size.
fn cascade_floating(app: &mut PhotocraftApp) {
    let area = area_without_strip(app, space(app).area);
    let sizes = sizes_before_tile(app).into_iter().map(|(_, size)| Some(size)).collect();
    // Given back once: a window that gets Tile's size again later has it from the user.
    app.ctx().data_mut(|d| d.remove::<TiledSizes>(tiled_sizes_key()));
    cascade_windows(app, area, FLOAT_ALL_STEP, sizes);
}

/// The Window › Arrange items: the framework's layouts and window commands over `app.ui.document_windows`, and the
/// Match commands over the document views.
pub(super) fn arrange(app: &mut PhotocraftApp, k: &str, p: &Value) -> Result<Value, String> {
    let command = command(k).ok_or_else(|| format!("unknown arrangement {k}"))?;
    let given = |key: &str| p.get(key).is_some_and(|v| !v.is_null());
    if matches!(command, ArrangeCommands::FloatInWindow) && (given("document") || given("view") || given("position")) {
        return float_in_window(app, p);
    }
    if matches!(command, ArrangeCommands::ConsolidateAllToTabs) {
        let keep_front_tab = p.get("keepFrontTab").and_then(Value::as_bool).unwrap_or(false);
        consolidate_all_to_tabs(app, keep_front_tab);
        return Ok(json!({"arrange": k}));
    }
    if matches!(command, ArrangeCommands::NewWindowForDocument) {
        return new_window(app, k);
    }
    if matches!(command, ArrangeCommands::Cascade) {
        cascade_floating(app);
        return Ok(json!({"arrange": k}));
    }
    let before_tile = matches!(command, ArrangeCommands::Tile).then(|| sizes_before_tile(app));
    let mut space = space(app);
    if matches!(command, ArrangeCommands::FloatInWindow)
        && let Some(idx) = app.session.active_index()
    {
        // A view alone in a floating window keeps it.
        if let Some(front) = front_key(app, idx)
            && app.ui.document_windows.floating.iter().any(|(group, _)| group.documents == [front])
        {
            return Ok(json!({"arrange": k}));
        }
        if app.ui.document_windows.arrangement.is_some() {
            float_in_window(app, &Value::Null)?;
            return Ok(json!({"arrange": k}));
        }
        space.size = float_size(app, idx, space.area.size());
    }
    // The n-up, Tile All and Tile layouts cut the tab strip in the order it shows (#16884, #16887).
    if command.arrangement().group_count(0).is_some() && app.ui.document_windows.floating.is_empty() {
        strip_in_session_order(app);
    }
    // An n-up layout from panes split up already keeps those panes and joins or splits only what it needs (#19780). The
    // panes are read down each column of a grid, the docked ones before the floating windows, those back to front.
    let active = app.session.active().map(|st| st.doc.id);
    if N_UP.contains(&k)
        && joins_in_pane_order(&app.ui.document_windows, active)
        && command.arrangement().group_count(0).is_some_and(|panes| app.session.documents().len() >= panes)
    {
        strip_in_session_order(app);
        let back_to_front = crate::canvas::document_windows::floating_back_to_front(app);
        app.ui.document_windows.floating.sort_by_key(|(group, _)| back_to_front.iter().position(|window| *window == group.id));
        space = space.n_up_in_pane_order();
    }
    let stood: Vec<u64> = app.ui.document_windows.floating.iter().map(|(group, _)| group.id).collect();
    let arranged = run_arrange(&mut app.ui.document_windows, command, &space);
    if matches!(command, ArrangeCommands::FloatAllInWindows) {
        // The active document's window ends the cascade, opened last and on top; the others keep their order (#28371).
        if let Some(front) = app.session.active_index().and_then(|idx| front_key(app, idx)) {
            app.ui.document_windows.floating.sort_by_key(|(group, _)| group.documents.contains(&front));
        }
        place_windows(app, FLOAT_ALL_STEP, true, |_| true);
        // With no window to open, the keyboard goes nowhere by itself: a focus gain is the user's.
        if app.ui.document_windows.floating.iter().any(|(group, _)| !stood.contains(&group.id)) {
            crate::canvas::document_windows::keep_active_while_opening(app);
        }
    }
    if matches!(command, ArrangeCommands::FloatInWindow) {
        show_last_tab(app);
    }
    if let Some(before) = before_tile {
        remember_tiled(app, &before);
    }
    crate::canvas::document_area::apply_arranged(app, arranged);
    match arranged {
        Arranged::Views { zoom, location, rotation, .. } => match_views(app, zoom, location, rotation),
        _ => Ok(json!({"arrange": k})),
    }
}

/// Consolidate All to Tabs: the panes join one tab strip, the pane of the active document first, then the other panes
/// in pane order (down each column of a grid, the docked panes before the floating windows, those back to front), each
/// pane's tabs in their own order. The strip shows the session's document order, so the session takes the joined
/// order; the active document stays active. The cases the framework joins its ordinary way (a split the user made,
/// several docked panes beside several floating windows, a window of several tabs, a document in two windows) keep
/// the session's order, as before. With `keep_front_tab` (the tab menu's Consolidate All to Here) and one tab strip,
/// the tab in front in the strip becomes active first, so floating documents join after the strip's own tabs, back to front.
fn consolidate_all_to_tabs(app: &mut PhotocraftApp, keep_front_tab: bool) {
    let active = app.session.active().map(|st| st.doc.id);
    let in_pane_order = joins_in_pane_order(&app.ui.document_windows, active);
    // Read before the front tab becomes active: the window of a floating active document is the front one.
    let back_to_front = crate::canvas::document_windows::floating_back_to_front(app);
    if keep_front_tab
        && in_pane_order
        && app.ui.document_windows.docked.len() == 1
        && let Some(front) = crate::canvas::tabs::main_canvas_key(app)
    {
        crate::canvas::document_windows::activate_view(app, front);
    }
    if in_pane_order {
        strip_in_session_order(app);
        app.ui.document_windows.floating.sort_by_key(|(group, _)| back_to_front.iter().position(|window| *window == group.id));
    }
    let space = space(app).consolidate_in_pane_order();
    let arranged = run_arrange(&mut app.ui.document_windows, ArrangeCommands::ConsolidateAllToTabs, &space);
    crate::canvas::document_area::apply_arranged(app, arranged);
    if !in_pane_order {
        return;
    }
    let joined: Vec<DocId> = app.ui.document_windows.docked.first().map(|group| group.documents.iter().map(|key| key.doc).collect()).unwrap_or_default();
    let mut moved = false;
    for (to, id) in joined.iter().enumerate() {
        if let Some(from) = crate::canvas::tabs::document_index(app, *id)
            && from != to
        {
            app.session.move_document(from, to);
            moved = true;
        }
    }
    if moved {
        app.sync_views();
    }
}

/// One docked pane is the main tab strip, which shows the session's order; a tab drag moves only the session's
/// documents, so the pane takes that order before a layout reads it.
fn strip_in_session_order(app: &mut PhotocraftApp) {
    let session: Vec<DocId> = app.session.documents().iter().map(|st| st.doc.id).collect();
    if let [lone] = app.ui.document_windows.docked.as_mut_slice() {
        lone.documents.sort_by_key(|key| session.iter().position(|doc| *doc == key.doc));
    }
}

/// Whether Consolidate All to Tabs and the n-up layouts take `windows` in pane order: the active document stands in a
/// pane, every document in one window with one view, and the panes are an arrangement (one docked pane, or the docked
/// panes of a layout) with at most one floating window beside several docked panes, each floating window holding one
/// document. The framework's pane-order join falls back to its ordinary join otherwise.
fn joins_in_pane_order(windows: &craft::behavior::dock::DocumentWindows<ViewKey>, active: Option<DocId>) -> bool {
    let docked = windows.docked.iter();
    let floating = windows.floating.iter().map(|(group, _)| group);
    let mut seen = std::collections::HashSet::new();
    let once = docked.clone().chain(floating.clone()).flat_map(|group| &group.documents).all(|key| seen.insert(key.doc));
    let custom_split = windows.docked.len() > 1 && windows.arrangement.is_none();
    let mixed = windows.docked.len() > 1 && windows.floating.len() > 1;
    let grouped_float = floating.clone().any(|group| group.documents.len() != 1);
    once && !custom_split && !mixed && !grouped_float && active.is_some_and(|active| seen.contains(&active))
}

/// New Window for Document: a second view of the active document, as the reference application opens it (#16893,
/// #28420). The new view is a tab right after the document's front view in the same group, docked or floating, active,
/// at 100 % and centred, while the first view keeps its zoom; both show the same document, which stays one document.
/// A floating window grows by its tab row when it gets its second tab (`document_windows::fit_tab_row`).
fn new_window(app: &mut PhotocraftApp, k: &str) -> Result<Value, String> {
    let idx = app.session.active_index().ok_or("no document")?;
    let front = front_key(app, idx).ok_or("no document")?;
    let size = app.session.documents().get(idx).map(|st| st.doc.size).ok_or("no document")?;
    let windows = &app.ui.document_windows;
    let docked = windows.docked.iter().any(|group| group.documents.contains(&front));
    // A restored or hand-edited state may hold views numbered past `next`: the new view takes a number none holds.
    let held: Vec<u32> =
        windows.docked.iter().chain(windows.floating.iter().map(|(group, _)| group)).flat_map(|group| group.documents.iter().map(|key| key.view)).collect();
    app.ui.extra_views.reserve(held);
    let key = app.ui.extra_views.mint(front.doc);
    let windows = &mut app.ui.document_windows;
    let (group, at) = windows
        .docked
        .iter_mut()
        .chain(windows.floating.iter_mut().map(|(group, _)| group))
        .find_map(|group| group.documents.iter().position(|k| *k == front).map(|at| (group, at + 1)))
        .ok_or("the document has no window")?;
    group.documents.insert(at, key);
    group.shown = Some(key);
    let (w, h) = (size.width, size.height);
    let view = View { zoom: 1.0, center: [w as f32 / 2.0, h as f32 / 2.0], doc_size: [w, h], pending: Vec::new(), ..View::default() };
    app.ui.extra_views.insert(key, view);
    make_front(app, key);
    if docked {
        // The new tab is the one shown, also over an opening file's progress tab.
        app.jobs.focus = None;
        crate::canvas::document_area::apply_arranged(app, Arranged::Windows);
    }
    Ok(json!({"arrange": k, "view": key.view}))
}

/// Opens a new floating document window showing a fresh, unmirrored view of `doc` (or the active document when
/// `None`) (#28877, #8461). Returns the floating window's id, which `ui.window.close` and `ui.screenshot {window}`
/// accept.
pub(crate) fn open_floating_window(app: &mut PhotocraftApp, doc: Option<usize>) -> Result<u64, String> {
    let idx = match doc {
        Some(idx) => idx,
        None => app.session.active_index().ok_or("no document")?,
    };
    let (doc_id, dimensions) = app.session.documents().get(idx).map(|st| (st.doc.id, st.doc.size)).ok_or("no document")?;
    let windows = &app.ui.document_windows;
    // A restored or hand-edited state may hold views numbered past `next`: the new view takes a number none holds.
    let held: Vec<u32> =
        windows.docked.iter().chain(windows.floating.iter().map(|(group, _)| group)).flat_map(|group| group.documents.iter().map(|key| key.view)).collect();
    app.ui.extra_views.reserve(held);
    let key = app.ui.extra_views.mint(doc_id);
    let (w, h) = (dimensions.width, dimensions.height);
    // As in Arrange › New Window, a new window starts unmirrored (#8461), at 100 % and centred.
    let view = View { zoom: 1.0, center: [w as f32 / 2.0, h as f32 / 2.0], doc_size: [w, h], pending: Vec::new(), ..View::default() };
    app.ui.extra_views.insert(key, view);
    let space = space(app);
    let size = initial_size(dimensions, space.area.size(), app.ctx().pixels_per_point());
    let min = cascade_rects(space.area, size, app.ui.document_windows.floating.len() + 1, space.step).pop().map_or(space.area.min, |r| r.min);
    let rect = egui::Rect::from_min_size(min, size);
    let window = app.ui.document_windows.new_window_for(&key, rect);
    if app.document_arrange_area.is_none() {
        app.pending_float_placement.push(window);
    }
    crate::canvas::document_windows::activate_view(app, key);
    app.ctx().request_repaint();
    Ok(window)
}

/// Float in Window for a given document (default the active one), view of it (`ViewKey::view`, default its front
/// view) and screen position (`[x, y]` in points, default the next cascade slot): dragging a tab off the tab strip uses
/// all three. A view alone in a floating window keeps it.
fn float_in_window(app: &mut PhotocraftApp, p: &Value) -> Result<Value, String> {
    let idx = match p.get("document") {
        None | Some(Value::Null) => app.session.active_index().ok_or("no document")?,

        Some(v) => serde_json::from_value::<DocId>(v.clone())
            .ok()
            .and_then(|id| crate::canvas::tabs::document_index(app, id))
            .ok_or("document must be the id of an open document")?,
    };
    let (id, dimensions) = app.session.documents().get(idx).map(|st| (st.doc.id, st.doc.size)).ok_or("no document")?;
    let doc = match p.get("view") {
        None | Some(Value::Null) => app.ui.extra_views.front(id),
        Some(v) => v
            .as_u64()
            .and_then(|view| u32::try_from(view).ok())
            .map(|view| ViewKey { doc: id, view })
            .filter(|key| views_of(app, id).contains(key))
            .ok_or("view must be the number of a view of the document")?,
    };
    let position = match p.get("position") {
        None | Some(Value::Null) => None,
        Some(v) => Some(screen_position(v, app).ok_or("position must be [x, y] in points")?),
    };
    let space = space(app);
    // A view alone in a floating window keeps the window where it is.
    let kept = app.ui.document_windows.floating.iter().find(|(group, _)| group.documents == [doc]).map(|(_, rect)| *rect);
    // A document that opens in its own window (the Open documents as tabs preference off) keeps the picture's size.
    let opening = p.get("opening").and_then(Value::as_bool).unwrap_or(false);
    let size = kept.map_or_else(
        || if opening { initial_size(dimensions, space.area.size(), app.ctx().pixels_per_point()) } else { float_size(app, idx, space.area.size()) },
        |rect| rect.size(),
    );
    let min = match (position, kept) {
        (Some([x, y]), _) => egui::pos2(x, y),
        (None, Some(rect)) => rect.min,
        (None, None) => cascade_rects(space.area, size, app.ui.document_windows.floating.len() + 1, space.step).pop().map_or(space.area.min, |r| r.min),
    };
    let window = float_view(app, doc, egui::Rect::from_min_size(min, size)).ok_or("the document is in no window")?;
    // Panes that stay split keep the tabs they show.
    let one_strip = app.ui.document_windows.arrangement.is_none();
    if position.is_some() {
        if one_strip {
            // A tab dragged off the strip leaves the strip on its first tab, as before.
            app.ui.document_windows.docked.iter_mut().for_each(|group| group.shown = None);
        }
        app.pending_float_placement.retain(|id| *id != window);
    } else if kept.is_none() && app.document_arrange_area.is_none() {
        app.pending_float_placement.push(window);
    }
    if one_strip && position.is_none() && !opening {
        show_last_tab(app);
    }
    crate::canvas::document_windows::activate_view(app, doc);
    Ok(json!({"window": window}))
}

/// Match Zoom, Location and Rotation: each target uses its own zoom limits and shown canvas.
fn match_views(app: &mut PhotocraftApp, zoom: bool, loc: bool, rot: bool) -> Result<Value, String> {
    let i = app.session.active_index().ok_or("no document")?;
    let src = app.ui.views.get(i).cloned().ok_or("no document")?;
    let animated_zoom = app.session.prefs().general.animated_zoom;
    // A view not drawn yet has no `doc_size`, so the size comes from the document.
    let sizes: Vec<[u32; 2]> = app.session.documents().iter().map(|d| [d.doc.size.width, d.doc.size.height]).collect();
    // A default-mode crop turns the active view's camera; that turn is the crop's, not the view's own rotation
    // (which picking the Crop tool made 0), so it isn't copied (#9308).
    let crop = crate::crop_ui::turns_view(app);
    let rotation = if crop { 0.0 } else { src.rotation };
    // Match Rotation alone turns each view about its image's centre; with the location matched, that decides the position.
    let turn = rot && !loc;
    let spaces = if turn {
        Some(app.session.documents().iter().map(|d| view_body(app, app.ui.extra_views.front(d.doc.id))).collect())
    } else {
        loc.then(|| match_location_spaces(app))
    };
    let aspect = app.ui.view.display_aspect();
    let take = |d: usize, v: &mut View, space: Option<CanvasSpace>| {
        let [w, h] = sizes.get(d).copied().unwrap_or(v.doc_size);
        let size = Size::new(f64::from(w), f64::from(h));
        if zoom {
            v.request_zoom_animation(animated_zoom);
            v.zoom = ZoomScheme::PHOTOSHOP.clamp(f64::from(src.zoom), size) as f32;
        }
        if loc {
            let source = sizes[i];
            let target = sizes.get(d).copied().unwrap_or(v.doc_size);
            v.center = std::array::from_fn(|axis| {
                let (from, to) = (source[axis], target[axis]);
                let center = src.center[axis];
                if from == to || from == 0 || to == 0 { center } else { (f64::from(center) / f64::from(from) * f64::from(to)) as f32 }
            });
        }
        if rot && !(crop && d == i) {
            if turn {
                turn_about_image(v, rotation, size, space, aspect);
            } else {
                v.rotation = rotation;
            }
        }
        if let Some(space) = space.filter(|_| loc) {
            clamp_matched_location(v, size, space, aspect);
        }
        v.clear_pending();
    };
    for (d, v) in app.ui.views.iter_mut().enumerate() {
        if (loc || rot) && d == i {
            // The source keeps its camera, but a queued view command would move it off the matched one.
            v.clear_pending();
        } else {
            take(d, v, spaces.as_ref().and_then(|spaces| spaces.get(d).copied().flatten()));
        }
    }
    // The documents' other views (New Window for Document) match too, each within its document's range and on the
    // canvas that shows it.
    let full_screen = crate::canvas::document_windows::full_screen_shows_active(app);
    let owners: Vec<(ViewKey, usize, Option<CanvasSpace>)> = app
        .ui
        .extra_views
        .iter()
        .filter_map(|(key, _)| {
            let d = crate::canvas::tabs::document_index(app, key.doc)?;
            let space = if turn {
                view_body(app, *key)
            } else if loc && !full_screen {
                host_of(app, *key).and_then(|host| shown_space(app, host))
            } else {
                None
            };
            Some((*key, d, space))
        })
        .collect();
    for (key, d, space) in owners {
        if let Some(v) = app.ui.extra_views.get_mut(key) {
            take(d, v, space);
        }
    }
    // A command from a floating viewport repaints that viewport via the menu route.
    // The main canvas also needs a frame to show its newly matched camera.
    app.ctx().request_repaint_of(egui::ViewportId::ROOT);
    // Match Zoom and Match Location copy no rotation: they report the camera's as it is.
    Ok(json!({"zoom": src.zoom, "center": src.center, "rotation": if rot { rotation } else { src.rotation }}))
}

fn shown_space(app: &PhotocraftApp, host: CanvasHost) -> Option<CanvasSpace> {
    ToolHost::shown_space(app.ctx(), host.canvas_id())
        .filter(|space| space.view.rect.is_positive() && space.view.rect.is_finite() && space.pixels_per_point.is_finite() && space.pixels_per_point > 0.0)
}

/// The canvas body that shows the view `key`, or takes it once its tab is picked: a hidden tab gets the body of the
/// window, pane or tabbed canvas it is in. `None` before that canvas has drawn.
fn view_body(app: &PhotocraftApp, key: ViewKey) -> Option<CanvasSpace> {
    if crate::canvas::document_windows::full_screen_shows_active(app) {
        // The windows are put away: the main area shows whichever document is active.
        return shown_space(app, CanvasHost::main_front(app, app.session.active_index()?));
    }
    let shown = |key: ViewKey| host_of(app, key).and_then(|host| shown_space(app, host));
    let windows = &app.ui.document_windows;
    let front_tab = |documents: &[ViewKey], tab: Option<ViewKey>| tab.or_else(|| documents.first().copied()).and_then(shown);
    if let Some((group, _)) = windows.floating.iter().find(|(group, _)| group.documents.contains(&key)) {
        return front_tab(&group.documents, group.shown);
    }
    shown(key)
        .or_else(|| windows.docked.iter().find(|group| group.documents.contains(&key)).and_then(|group| front_tab(&group.documents, group.shown)))
        .or_else(|| crate::canvas::tabs::main_canvas_key(app).and_then(shown))
}

/// Match Rotation on one view: turns it to `rotation` about the centre of its image, which stays where it is on the
/// screen. An image centre out of sight in `space` comes to the middle, also when the angle is already the same
/// (#28288). Without a drawn canvas nothing says what is out of sight, so the position on the screen is kept.
fn turn_about_image(view: &mut View, rotation: f32, size: Size, space: Option<CanvasSpace>, aspect: f32) {
    let (room, ppp) = space.map_or((egui::Rect::ZERO, 1.0), |space| (space.view.rect, space.pixels_per_point));
    let image = Point::new(size.width / 2.0, size.height / 2.0);
    // Flip Horizontal mirrors the screen after the turn, so it cancels between the two mappings here and only changes the
    // sign of the offset's x: the result is the same for a mirrored view, and the flip need not be read.
    let before = view.canvas_view(room, ppp, false, aspect);
    let offset = before.map_vec(before.center - image);
    // A view still waiting for its first fit has no position to keep.
    let placed = !view.pending.iter().any(|request| matches!(request, ViewRequest::Open | ViewRequest::Place(_)));
    let visible = placed && (space.is_none() || (offset.x.abs() <= room.width() / 2.0 && offset.y.abs() <= room.height() / 2.0));
    if visible && view.rotation == rotation {
        return;
    }
    view.rotation = rotation;
    let center = if visible { image + view.canvas_view(room, ppp, false, aspect).unmap_vec(offset) } else { image };
    view.center = [center.x as f32, center.y as f32];
}

#[cfg(test)]
#[path = "arrange_match_rotation_position_tests.rs"]
mod arrange_match_rotation_position_tests;

/// Whether the document area shows panes: as there, only with an arrangement and at least two docked groups.
fn panes_show(app: &PhotocraftApp) -> bool {
    let windows = &app.ui.document_windows;
    windows.arrangement.is_some() && windows.docked.len() >= 2
}

/// The body of the main window's single canvas, which the picked docked tab takes over: the space of the view the main
/// area draws, the active docked one, else the first docked one. `None` while panes or a floating document in a
/// full-screen mode show there instead.
fn tab_body(app: &PhotocraftApp) -> Option<CanvasSpace> {
    if panes_show(app) || crate::canvas::document_windows::full_screen_shows_active(app) {
        return None;
    }
    let shown = crate::canvas::tabs::main_canvas_key(app)?;
    shown_space(app, CanvasHost { view: shown.view, ..CanvasHost::main(crate::canvas::tabs::document_index(app, shown.doc)?) })
}

/// What [`limit_activated_tab`] needs from before the activation: the active view and the body the tab takes over.
pub(crate) struct BeforeActivation {
    active: Option<ViewKey>,
    body: Option<CanvasSpace>,
}

impl BeforeActivation {
    pub(crate) fn capture(app: &PhotocraftApp) -> Self {
        Self { active: crate::canvas::document_windows::active_key(app), body: tab_body(app) }
    }
}

/// Brings the view of the tab just activated back into the normal scroll range, per axis, as the reference application
/// does (#28289): a larger image fills the canvas, a smaller one lies fully inside it. Zoom and angle stay. Floating
/// windows, panes, the full-screen modes and Overscroll off (whose canvas has its own limit) are left alone, and so is
/// a tab that was active already.
pub(crate) fn limit_activated_tab(app: &mut PhotocraftApp, before: &BeforeActivation) {
    let Some(key) = crate::canvas::document_windows::active_key(app).filter(|key| before.active != Some(*key)) else { return };
    if !app.session.prefs().tools.overscroll || app.ui.view.screen_mode != ScreenMode::Standard || panes_show(app) || crate::canvas::tabs::view_floats(app, key)
    {
        return;
    }
    // A tab opened and left again before it drew (an action's steps) has no body yet: this tab's own last one stands in.
    let Some(space) = before.body.or_else(|| {
        let idx = app.session.active_index()?;
        shown_space(app, CanvasHost { view: key.view, ..CanvasHost::main(idx) })
    }) else {
        return;
    };
    let Some(size) = app.session.active().map(|st| Size::new(f64::from(st.doc.size.width), f64::from(st.doc.size.height))) else { return };
    let aspect = app.ui.view.display_aspect();
    if let Some(view) = crate::canvas::document_windows::view_mut(app, key) {
        clamp_matched_location(view, size, space, aspect);
    }
}

/// Use the real body, after rulers and other chrome. In the ordinary tabbed layout, swapping a
/// docked tab takes over the currently shown main body, including for a tab that has never drawn.
fn match_location_spaces(app: &PhotocraftApp) -> Vec<Option<CanvasSpace>> {
    let windows = &app.ui.document_windows;
    let documents = app.session.documents();
    let full_screen = crate::canvas::document_windows::full_screen_shows_active(app);
    let arranged = panes_show(app);
    let tab_body = tab_body(app);
    documents
        .iter()
        .enumerate()
        .map(|(idx, state)| {
            let id = state.doc.id;
            if full_screen {
                return None;
            }
            let host = CanvasHost::primary(app, idx);
            let front = app.ui.extra_views.front(id);
            if host.window.is_some() || (arranged && windows.docked.iter().any(|group| group.shown == Some(front))) {
                shown_space(app, host)
            } else if arranged {
                windows
                    .docked
                    .iter()
                    .find(|group| group.documents.contains(&front))
                    .and_then(|group| group.shown.or_else(|| group.documents.first().copied()))
                    .and_then(|shown| {
                        let idx = crate::canvas::tabs::document_index(app, shown.doc)?;
                        shown_space(app, CanvasHost { view: shown.view, ..CanvasHost::main(idx) })
                    })
            } else if !document_is_floating(app, id) {
                tab_body
            } else {
                // A hidden tab of a floating window takes that window's body when picked, as a docked tab takes the main one.
                windows.floating.iter().filter(|(group, _)| group.documents.contains(&front)).find_map(|(group, _)| {
                    let shown = group.shown.or_else(|| group.documents.first().copied())?;
                    let idx = crate::canvas::tabs::document_index(app, shown.doc)?;
                    shown_space(app, CanvasHost { idx, window: Some(group.id), view: shown.view })
                })
            }
        })
        .collect()
}

/// Match, and activating a tab, use the usual no-overscroll edges for a larger image. A fitting screen axis moves
/// only far enough to put the entire image inside the canvas.
fn clamp_matched_location(view: &mut View, size: Size, space: CanvasSpace, aspect: f32) {
    let room = space.view.rect;
    // As in the scroll clamp, a horizontal mirror only exchanges the two symmetric edges.
    let proposed = view.canvas_view(room, space.pixels_per_point, false, aspect);
    let document = DocRect::from_origin_size(Point::ZERO, size);
    let image = egui::Rect::from_points(&proposed.quad(document));
    if room.contains_rect(image) {
        return;
    }
    let mut clamped = proposed;
    CanvasScrollbars::clamp(&mut clamped, document);
    let mut delta = proposed.map_vec(clamped.center - proposed.center);
    // A fitting axis only needs to move by the distance its nearer edge overflows.
    let fit = |image: egui::Rangef, room: egui::Rangef| (image.min - room.min).min(0.0) + (image.max - room.max).max(0.0);
    if image.width() <= room.width() {
        delta.x = fit(image.x_range(), room.x_range());
    }
    if image.height() <= room.height() {
        delta.y = fit(image.y_range(), room.y_range());
    }
    // Combine the axis decisions in screen space before updating even a rotated view.
    if delta != egui::Vec2::ZERO {
        let center = proposed.center + proposed.unmap_vec(delta);
        view.center = [center.x as f32, center.y as f32];
    }
}

#[cfg(test)]
#[path = "../arrange_match_location_clamp_tests.rs"]
mod arrange_match_location_clamp_tests;

/// Whether `doc` shows in floating windows only: a view of it floats and none is docked.
pub(crate) fn document_is_floating(app: &PhotocraftApp, doc: DocId) -> bool {
    let windows = &app.ui.document_windows;
    windows.floating.iter().any(|(group, _)| group.documents.iter().any(|key| key.doc == doc))
        && !windows.docked.iter().any(|group| group.documents.iter().any(|key| key.doc == doc))
}

#[cfg(test)]
#[path = "../arrange_match_location_fraction_tests.rs"]
mod arrange_match_location_fraction_tests;

#[cfg(test)]
#[path = "arrange_float_size_tests.rs"]
mod arrange_float_size_tests;
