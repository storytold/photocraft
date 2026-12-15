use craft::behavior::canvas::ZoomScheme;
use craft::behavior::kurbo::{Point, Rect as DocRect, Size};
use craft::behavior::placement::{cascade, cascade_rects};
use craft::ui::canvas::{CanvasScrollbars, CanvasSpace, ToolHost, ViewRequest};
use craft::ui::docking::{ArrangeCommands, ArrangeSpace, Arranged, arrange as run_arrange};
use photocraft_doc::DocId;

use super::{PhotocraftApp, Value, json};
use crate::canvas::document_display::CanvasHost;
use crate::canvas::document_windows::initial_size;
use crate::state::View;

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
pub(super) fn space(app: &PhotocraftApp) -> ArrangeSpace<DocId> {
    // The framework places a new window on the desktop and cascades within this area, while the document area is a
    // rect of the app window's own points: move it across by where the app window stands.
    let area = app.document_arrange_area.unwrap_or(app.last_canvas_rect).translate(desktop_origin(app).to_vec2());
    let step = craft::ui::style::StyleCx::with_root(app.ctx(), |cx| cx.tokens.size.window.cascade);
    ArrangeSpace::new(area, area.size() * 0.5, step, app.session.active().map(|st| st.doc.id))
}

/// Float All in Windows' cascade: each window about 11 points right of and 24 points below the one before, as the
/// reference application measures it (#16892). A new document that opens in a floating window keeps the theme's
/// square step (`size.window.cascade`).
const FLOAT_ALL_STEP: egui::Vec2 = egui::vec2(11.0, 24.0);

/// The room a floating document window takes round its document's picture, in points: its title and status bars, the
/// rulers, the scroll bars and Fit on Screen's margin, so a window of the picture's size plus this shows the whole
/// document. Read off a floating window that shows one document, else off the main window's canvas plus the two bars
/// a document window adds, else from the theme alone.
pub(super) fn window_chrome(app: &PhotocraftApp, idx: usize) -> egui::Vec2 {
    let ctx = app.ctx();
    let (title, status, bar) = craft::ui::style::StyleCx::with_root(ctx, |cx| (cx.tokens.size.bar.title, cx.tokens.size.bar.status, cx.tokens.size.icon.md));
    let shown = |host: CanvasHost| shown_space(app, host).map(|space| space.view.rect.size());
    let measured = |room: egui::Vec2, view: egui::Vec2| Some(room - view).filter(|chrome| chrome.x >= 0.0 && chrome.y >= 0.0);
    let floating = app.ui.document_windows.floating.iter().filter(|(group, _)| group.documents.len() == 1).find_map(|(group, rect)| {
        let doc = crate::canvas::tabs::document_index(app, group.documents[0])?;
        measured(rect.size(), shown(CanvasHost { idx: doc, window: Some(group.id) })?)
    });
    let docked = || {
        let doc = crate::canvas::tabs::main_canvas_document(app).filter(|_| app.ui.document_windows.arrangement.is_none())?;
        measured(app.last_canvas_rect.size(), shown(CanvasHost::main(doc))?).map(|canvas| canvas + egui::vec2(0.0, title + status))
    };
    let frame = floating.or_else(docked).unwrap_or(egui::vec2(0.0, title + status));
    let bars = if app.ui.view.hides_chrome() { 0.0 } else { bar };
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
    let last = app.session.documents().iter().map(|st| st.doc.id).rfind(|doc| !document_is_floating(app, *doc));
    if let Some(last) = last
        && let Some(group) = app.ui.document_windows.docked.iter_mut().find(|group| group.documents.contains(&last))
    {
        group.shown = Some(last);
    }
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
    let space = space(app);
    let pixels_per_point = app.ctx().pixels_per_point();
    let sizes: Vec<Option<egui::Vec2>> = app
        .ui
        .document_windows
        .floating
        .iter()
        .map(|(group, _)| {
            let doc = group.shown.and_then(|id| crate::canvas::tabs::document_index(app, id));
            place(group.id).then(|| match doc {
                Some(doc) if with_chrome => float_size(app, doc, space.area.size()),
                Some(doc) => initial_size(app.session.documents()[doc].doc.size, space.area.size(), pixels_per_point),
                None => space.size,
            })
        })
        .collect();
    let mut previous = None;
    for ((_, rect), size) in app.ui.document_windows.floating.iter_mut().zip(sizes) {
        if let Some(size) = size {
            *rect = previous.map_or_else(
                || egui::Rect::from_min_size(space.area.min, size),
                |prior: egui::Rect| {
                    // The framework's cascade takes one step for both axes: each axis takes its own.
                    let across = cascade(prior, size, space.area, step.x).min.x;
                    let down = cascade(prior, size, space.area, step.y).min.y;
                    egui::Rect::from_min_size(egui::pos2(across, down), size)
                },
            );
        }
        previous = Some(*rect);
    }
}

/// The Window › Arrange items: the framework's layouts and window commands over `app.ui.document_windows`, and the
/// Match commands over the document views.
pub(super) fn arrange(app: &mut PhotocraftApp, k: &str, p: &Value) -> Result<Value, String> {
    let command = command(k).ok_or_else(|| format!("unknown arrangement {k}"))?;
    let given = |key: &str| p.get(key).is_some_and(|v| !v.is_null());
    if matches!(command, ArrangeCommands::FloatInWindow) && (given("document") || given("position")) {
        return float_in_window(app, p);
    }
    if matches!(command, ArrangeCommands::ConsolidateAllToTabs) {
        consolidate_all_to_tabs(app);
        return Ok(json!({"arrange": k}));
    }
    let mut space = space(app);
    let pixels_per_point = app.ctx().pixels_per_point();
    if matches!(command, ArrangeCommands::FloatInWindow | ArrangeCommands::NewWindowForDocument)
        && let Some(st) = app.session.active()
    {
        if matches!(command, ArrangeCommands::FloatInWindow) && app.ui.document_windows.floating.iter().any(|(group, _)| group.documents == [st.doc.id]) {
            return Ok(json!({"arrange": k}));
        }
        space.size = match command {
            ArrangeCommands::FloatInWindow => app.session.active_index().map_or(space.size, |idx| float_size(app, idx, space.area.size())),
            _ => initial_size(st.doc.size, space.area.size(), pixels_per_point),
        };
    }
    // The n-up, Tile All and Tile layouts cut the tab strip in the order it shows (#16884, #16887).
    if command.arrangement().group_count(0).is_some() && app.ui.document_windows.floating.is_empty() {
        strip_in_session_order(app);
    }
    // An n-up layout from panes split up already keeps those panes and joins or splits only what it needs (#19780). The
    // panes are read down each column of a grid, the docked ones before the floating windows, those back to front.
    // 3-up Horizontal and 3-up Stacked were not measured from split panes and keep joining and cutting as before.
    let active = app.session.active().map(|st| st.doc.id);
    if matches!(k, "twoUpVertical" | "twoUpHorizontal" | "threeUpVertical" | "fourUp" | "sixUp")
        && joins_in_pane_order(&app.ui.document_windows, active)
        && command.arrangement().group_count(0).is_some_and(|panes| app.session.documents().len() >= panes)
    {
        strip_in_session_order(app);
        let back_to_front = crate::canvas::document_windows::floating_back_to_front(app);
        app.ui.document_windows.floating.sort_by_key(|(group, _)| back_to_front.iter().position(|window| *window == group.id));
        space = space.n_up_in_pane_order();
    }
    let arranged = run_arrange(&mut app.ui.document_windows, command, &space);
    if matches!(command, ArrangeCommands::FloatAllInWindows) {
        place_windows(app, FLOAT_ALL_STEP, true, |_| true);
    }
    if matches!(command, ArrangeCommands::FloatInWindow) {
        show_last_tab(app);
    }
    crate::canvas::document_area::apply_arranged(app, arranged);
    if matches!(command, ArrangeCommands::NewWindowForDocument) {
        keep_own_view(app);
    }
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
/// the session's order, as before.
fn consolidate_all_to_tabs(app: &mut PhotocraftApp) {
    let active = app.session.active().map(|st| st.doc.id);
    let in_pane_order = joins_in_pane_order(&app.ui.document_windows, active);
    if in_pane_order {
        strip_in_session_order(app);
        let back_to_front = crate::canvas::document_windows::floating_back_to_front(app);
        app.ui.document_windows.floating.sort_by_key(|(group, _)| back_to_front.iter().position(|window| *window == group.id));
    }
    let space = space(app).consolidate_in_pane_order();
    let arranged = run_arrange(&mut app.ui.document_windows, ArrangeCommands::ConsolidateAllToTabs, &space);
    crate::canvas::document_area::apply_arranged(app, arranged);
    if !in_pane_order {
        return;
    }
    let joined: Vec<DocId> = app.ui.document_windows.docked.first().map(|group| group.documents.clone()).unwrap_or_default();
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
        lone.documents.sort_by_key(|id| session.iter().position(|doc| doc == id));
    }
}

/// Whether Consolidate All to Tabs and the n-up layouts take `windows` in pane order: the active document stands in a pane, every
/// document in one window, and the panes are an arrangement (one docked pane, or the docked panes of a layout) with
/// at most one floating window beside several docked panes, each floating window holding one document. The
/// framework's pane-order join falls back to its ordinary join otherwise.
fn joins_in_pane_order(windows: &craft::behavior::dock::DocumentWindows<DocId>, active: Option<DocId>) -> bool {
    let docked = windows.docked.iter();
    let floating = windows.floating.iter().map(|(group, _)| group);
    let mut seen = std::collections::HashSet::new();
    let once = docked.clone().chain(floating.clone()).flat_map(|group| &group.documents).all(|doc| seen.insert(*doc));
    let custom_split = windows.docked.len() > 1 && windows.arrangement.is_none();
    let mixed = windows.docked.len() > 1 && windows.floating.len() > 1;
    let grouped_float = floating.clone().any(|group| group.documents.len() != 1);
    once && !custom_split && !mixed && !grouped_float && active.is_some_and(|active| seen.contains(&active))
}

/// Gives the window New Window for Document just opened its own copy of its document's view, so the two scroll and
/// zoom apart.
fn keep_own_view(app: &mut PhotocraftApp) {
    let Some((group, _)) = app.ui.document_windows.floating.last() else { return };
    let Some(view) = group.documents.first().and_then(|doc| crate::canvas::tabs::document_index(app, *doc)).and_then(|doc| app.ui.views.get(doc)).cloned()
    else {
        return;
    };
    app.ui.window_views.insert(group.id, view);
}

/// Float in Window for a given document (default the active one) and screen position (`[x, y]` in points, default the
/// next cascade slot): dragging a tab off the tab strip uses both. A document alone in a floating window keeps it.
fn float_in_window(app: &mut PhotocraftApp, p: &Value) -> Result<Value, String> {
    let idx = match p.get("document") {
        None | Some(Value::Null) => app.session.active_index().ok_or("no document")?,

        Some(v) => serde_json::from_value::<DocId>(v.clone())
            .ok()
            .and_then(|id| crate::canvas::tabs::document_index(app, id))
            .ok_or("document must be the id of an open document")?,
    };
    let id = app.session.documents()[idx].doc.id;
    let position = match p.get("position") {
        None | Some(Value::Null) => None,
        Some(v) => Some(screen_position(v, app).ok_or("position must be [x, y] in points")?),
    };
    let space = space(app);
    // A document alone in a floating window keeps the window where it is.
    let kept = app.ui.document_windows.floating.iter().find(|(group, _)| group.documents == [id]).map(|(_, rect)| *rect);
    // A document that opens in its own window (the Open documents as tabs preference off) keeps the picture's size.
    let opening = p.get("opening").and_then(Value::as_bool).unwrap_or(false);
    let size = kept.map_or_else(
        || {
            if opening {
                initial_size(app.session.documents()[idx].doc.size, space.area.size(), app.ctx().pixels_per_point())
            } else {
                float_size(app, idx, space.area.size())
            }
        },
        |rect| rect.size(),
    );
    let min = match (position, kept) {
        (Some([x, y]), _) => egui::pos2(x, y),
        (None, Some(rect)) => rect.min,
        (None, None) => cascade_rects(space.area, size, app.ui.document_windows.floating.len() + 1, space.step).pop().map_or(space.area.min, |r| r.min),
    };
    let window = app.ui.document_windows.float(&id, egui::Rect::from_min_size(min, size)).ok_or("the document is in no window")?;
    if position.is_some() {
        // A tab dragged off the strip leaves the strip on its first tab, as before.
        app.ui.document_windows.docked.iter_mut().for_each(|group| group.shown = None);
        app.pending_float_placement.retain(|id| *id != window);
    } else if kept.is_none() && app.document_arrange_area.is_none() {
        app.pending_float_placement.push(window);
    }
    if position.is_none() && !opening {
        show_last_tab(app);
    }
    app.session.set_active(idx);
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
    let spaces = loc.then(|| match_location_spaces(app));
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
            v.rotation = rotation;
        }
        if let Some(space) = space {
            clamp_matched_location(v, size, space, aspect);
        }
        v.clear_pending();
    };
    for (d, v) in app.ui.views.iter_mut().enumerate() {
        if !loc || d != i {
            take(d, v, spaces.as_ref().and_then(|spaces| spaces.get(d).copied().flatten()));
        }
    }
    // The windows with a view of their own (New Window for Document) match too, each within its document's range.
    let owners: Vec<(u64, usize)> = app
        .ui
        .document_windows
        .floating
        .iter()
        .filter_map(|(group, _)| Some((group.id, crate::canvas::tabs::document_index(app, group.shown.or_else(|| group.documents.first().copied())?)?)))
        .collect();
    for (window, d) in owners {
        let space = if loc && !crate::canvas::document_windows::full_screen_shows_active(app) {
            shown_space(app, CanvasHost { idx: d, window: Some(window) })
        } else {
            None
        };
        if let Some(v) = app.ui.window_views.get_mut(&window) {
            take(d, v, space);
        }
    }
    // Match Zoom and Match Location copy no rotation: they report the camera's as it is.
    Ok(json!({"zoom": src.zoom, "center": src.center, "rotation": if rot { rotation } else { src.rotation }}))
}

fn shown_space(app: &PhotocraftApp, host: CanvasHost) -> Option<CanvasSpace> {
    ToolHost::shown_space(app.ctx(), host.canvas_id())
        .filter(|space| space.view.rect.is_positive() && space.view.rect.is_finite() && space.pixels_per_point.is_finite() && space.pixels_per_point > 0.0)
}

/// Use the real body, after rulers and other chrome. In the ordinary tabbed layout, swapping a
/// docked tab takes over the currently shown main body, including for a tab that has never drawn.
fn match_location_spaces(app: &PhotocraftApp) -> Vec<Option<CanvasSpace>> {
    let windows = &app.ui.document_windows;
    let documents = app.session.documents();
    let full_screen = crate::canvas::document_windows::full_screen_shows_active(app);
    // As in the document area, panes show only with an arrangement and at least two docked groups.
    let arranged = windows.arrangement.is_some() && windows.docked.len() >= 2;
    // The ordinary tabbed canvas shows the document the main area draws: the active docked one, else the first docked one.
    let tab_body = (!arranged && !full_screen)
        .then(|| crate::canvas::tabs::main_canvas_document(app))
        .flatten()
        .and_then(|shown| shown_space(app, CanvasHost::main(shown)));
    documents
        .iter()
        .enumerate()
        .map(|(idx, state)| {
            let id = state.doc.id;
            if full_screen {
                return None;
            }
            let host = CanvasHost::primary(app, idx);
            if host.window.is_some() || (arranged && windows.docked.iter().any(|group| group.shown == Some(id))) {
                shown_space(app, host)
            } else if !document_is_floating(app, id) {
                tab_body
            } else {
                None
            }
        })
        .collect()
}

/// Match uses the usual no-overscroll edges even while manual overscroll is enabled. A screen
/// axis that already contains the entire image keeps its requested position.
fn clamp_matched_location(view: &mut View, size: Size, space: CanvasSpace, aspect: f32) {
    let room = space.view.rect;
    // As in the scroll clamp, a horizontal mirror only exchanges the two symmetric edges.
    let proposed = view.canvas_view(room, space.pixels_per_point, false, aspect);
    let document = DocRect::from_origin_size(Point::ZERO, size);
    let image = egui::Rect::from_points(&proposed.quad(document));
    let keep_x = image.left() >= room.left() && image.right() <= room.right();
    let keep_y = image.top() >= room.top() && image.bottom() <= room.bottom();
    if keep_x && keep_y {
        return;
    }
    let mut clamped = proposed;
    if !CanvasScrollbars::clamp(&mut clamped, document) {
        return;
    }
    let center = if keep_x || keep_y {
        // Combine the two axis decisions in screen coordinates, even when the image is turned.
        let mut delta = proposed.map_vec(clamped.center - proposed.center);
        if keep_x {
            delta.x = 0.0;
        }
        if keep_y {
            delta.y = 0.0;
        }
        proposed.center + proposed.unmap_vec(delta)
    } else {
        clamped.center
    };
    view.center = [center.x as f32, center.y as f32];
}

#[cfg(test)]
#[path = "../arrange_match_location_clamp_tests.rs"]
mod arrange_match_location_clamp_tests;

/// Whether `doc` shows in a floating window.
pub(crate) fn document_is_floating(app: &PhotocraftApp, doc: DocId) -> bool {
    app.ui.document_windows.floating.iter().any(|(group, _)| group.documents.contains(&doc))
}

#[cfg(test)]
#[path = "../arrange_match_location_fraction_tests.rs"]
mod arrange_match_location_fraction_tests;

#[cfg(test)]
#[path = "arrange_float_size_tests.rs"]
mod arrange_float_size_tests;
