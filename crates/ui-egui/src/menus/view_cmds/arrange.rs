use craft::behavior::canvas::ZoomScheme;
use craft::behavior::kurbo::{Point, Rect as DocRect, Size};
use craft::behavior::placement::{cascade, cascade_rects};
use craft::ui::canvas::{CanvasScrollbars, CanvasSpace, ToolHost};
use craft::ui::docking::{ArrangeCommands, ArrangeSpace, Arranged, arrange as run_arrange};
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
    place_windows(app, |id| pending.contains(&id));
}

/// Delay first placement until the real document area is known. Float All uses the same
/// cascade, but moves every window in the order chosen by the shared arrangement.
fn place_windows(app: &mut PhotocraftApp, place: impl Fn(u64) -> bool) {
    let space = space(app);
    let pixels_per_point = app.ctx().pixels_per_point();
    let documents = app.session.documents();
    let mut previous = None;
    for (group, rect) in &mut app.ui.document_windows.floating {
        if place(group.id) {
            let size = documents
                .iter()
                .find(|st| Some(st.doc.id) == group.shown.map(|key| key.doc))
                .map_or(space.size, |st| initial_size(st.doc.size, space.area.size(), pixels_per_point));
            *rect = previous.map_or_else(|| egui::Rect::from_min_size(space.area.min, size), |prior| cascade(prior, size, space.area, space.step));
        }
        previous = Some(*rect);
    }
}

/// The Window › Arrange items: the framework's layouts and window commands over `app.ui.document_windows`, and the
/// Match commands over the document views.
pub(super) fn arrange(app: &mut PhotocraftApp, k: &str, p: &Value) -> Result<Value, String> {
    let command = command(k).ok_or_else(|| format!("unknown arrangement {k}"))?;
    let given = |key: &str| p.get(key).is_some_and(|v| !v.is_null());
    if matches!(command, ArrangeCommands::FloatInWindow) && (given("document") || given("view") || given("position")) {
        return float_in_window(app, p);
    }
    if matches!(command, ArrangeCommands::NewWindowForDocument) {
        return new_window(app, k);
    }
    let mut space = space(app);
    let pixels_per_point = app.ctx().pixels_per_point();
    if matches!(command, ArrangeCommands::FloatInWindow)
        && let Some(idx) = app.session.active_index()
        && let Some(dimensions) = app.session.documents().get(idx).map(|st| st.doc.size)
    {
        // A view alone in a floating window keeps it.
        if let Some(front) = front_key(app, idx)
            && app.ui.document_windows.floating.iter().any(|(group, _)| group.documents == [front])
        {
            return Ok(json!({"arrange": k}));
        }
        space.size = initial_size(dimensions, space.area.size(), pixels_per_point);
    }
    let arranged = run_arrange(&mut app.ui.document_windows, command, &space);
    if matches!(command, ArrangeCommands::FloatAllInWindows) {
        place_windows(app, |_| true);
    }
    crate::canvas::document_area::apply_arranged(app, arranged);
    match arranged {
        Arranged::Views { zoom, location, rotation, .. } => match_views(app, zoom, location, rotation),
        _ => Ok(json!({"arrange": k})),
    }
}

/// New Window for Document: a second view of the active document, as the reference application opens it (#16893).
/// While the document's front view is docked, the new view is a tab right after it in the same group, active, at
/// 100 % and centred, while the first view keeps its zoom; both show the same document, which stays one document.
/// While the front view floats, the new view opens in a floating window of its own, starting from a copy of the front
/// view, as before (not measured in the reference), and comes to the front as a new tab does.
fn new_window(app: &mut PhotocraftApp, k: &str) -> Result<Value, String> {
    let idx = app.session.active_index().ok_or("no document")?;
    let front = front_key(app, idx).ok_or("no document")?;
    let size = app.session.documents().get(idx).map(|st| st.doc.size).ok_or("no document")?;
    let docked = app.ui.document_windows.docked.iter().position(|group| group.documents.contains(&front));
    // A restored or hand-edited state may hold views numbered past `next`: the new view takes a number none holds.
    let held: Vec<u32> = app
        .ui
        .document_windows
        .docked
        .iter()
        .chain(app.ui.document_windows.floating.iter().map(|(group, _)| group))
        .flat_map(|group| group.documents.iter().map(|key| key.view))
        .collect();
    app.ui.extra_views.reserve(held);
    let key = app.ui.extra_views.mint(front.doc);
    match docked.and_then(|g| app.ui.document_windows.docked.get_mut(g)) {
        Some(group) => {
            let at = group.documents.iter().position(|k| *k == front).map_or(group.documents.len(), |at| at + 1);
            group.documents.insert(at, key);
            group.shown = Some(key);
            let (w, h) = (size.width, size.height);
            let view = View { zoom: 1.0, center: [w as f32 / 2.0, h as f32 / 2.0], doc_size: [w, h], pending: Vec::new(), ..View::default() };
            app.ui.extra_views.insert(key, view);
            make_front(app, key);
            // The new tab is the one shown, also over an opening file's progress tab.
            app.jobs.focus = None;
            crate::canvas::document_area::apply_arranged(app, Arranged::Windows);
        }
        None => {
            let view = app.ui.views.get(idx).cloned().ok_or("no document")?;
            let around = space(app);
            let window = initial_size(size, around.area.size(), app.ctx().pixels_per_point());
            let space = ArrangeSpace::new(around.area, window, around.step, Some(key));
            let arranged = run_arrange(&mut app.ui.document_windows, ArrangeCommands::NewWindowForDocument, &space);
            crate::canvas::document_area::apply_arranged(app, arranged);
            app.ui.extra_views.insert(key, view);
            // The new window's view is the one the tools, the Navigator and the View menu work on, as a new tab's is.
            make_front(app, key);
        }
    }
    Ok(json!({"arrange": k, "view": key.view}))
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
    let size = kept.map_or_else(|| initial_size(dimensions, space.area.size(), app.ctx().pixels_per_point()), |rect| rect.size());
    let min = match (position, kept) {
        (Some([x, y]), _) => egui::pos2(x, y),
        (None, Some(rect)) => rect.min,
        (None, None) => cascade_rects(space.area, size, app.ui.document_windows.floating.len() + 1, space.step).pop().map_or(space.area.min, |r| r.min),
    };
    let window = app.ui.document_windows.float(&doc, egui::Rect::from_min_size(min, size)).ok_or("the document is in no window")?;
    if position.is_some() {
        app.pending_float_placement.retain(|id| *id != window);
    } else if kept.is_none() && app.document_arrange_area.is_none() {
        app.pending_float_placement.push(window);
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
        if loc && d == i {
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
            let space = if loc && !full_screen { host_of(app, *key).and_then(|host| shown_space(app, host)) } else { None };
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

/// Use the real body, after rulers and other chrome. In the ordinary tabbed layout, swapping a
/// docked tab takes over the currently shown main body, including for a tab that has never drawn.
fn match_location_spaces(app: &PhotocraftApp) -> Vec<Option<CanvasSpace>> {
    let windows = &app.ui.document_windows;
    let documents = app.session.documents();
    let full_screen = crate::canvas::document_windows::full_screen_shows_active(app);
    // As in the document area, panes show only with an arrangement and at least two docked groups.
    let arranged = windows.arrangement.is_some() && windows.docked.len() >= 2;
    // The ordinary tabbed canvas shows the view the main area draws: the active docked one, else the first docked one.
    let tab_body = (!arranged && !full_screen)
        .then(|| crate::canvas::tabs::main_canvas_key(app))
        .flatten()
        .and_then(|shown| shown_space(app, CanvasHost { view: shown.view, ..CanvasHost::main(crate::canvas::tabs::document_index(app, shown.doc)?) }));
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

/// Match uses the usual no-overscroll edges for a larger image. A fitting screen axis moves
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
