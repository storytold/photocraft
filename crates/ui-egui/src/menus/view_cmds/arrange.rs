use craft::behavior::canvas::ZoomScheme;
use craft::ui::docking::{ArrangeCommands, ArrangeSpace, Arranged, arrange as run_arrange};
use photocraft_doc::DocId;

use super::{PhotocraftApp, Value, json};
use crate::canvas::document_windows::{front_key, make_front, views_of};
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

/// The area and sizes the framework's arrangements work in: the document area, not the app's whole content. New
/// windows take half of it; a window that follows its document's size is resized by `DocumentWindow` afterwards.
pub(super) fn space(app: &PhotocraftApp) -> ArrangeSpace<ViewKey> {
    // The framework places a new window on the desktop and cascades within this area, while the document area is a
    // rect of the app window's own points: move it across by where the app window stands.
    let area = app.last_canvas_rect.translate(desktop_origin(app).to_vec2());
    let step = craft::ui::style::StyleCx::with_root(app.ctx(), |cx| cx.tokens.size.window.cascade);
    ArrangeSpace::new(area, area.size() * 0.5, step, app.session.active_index().and_then(|idx| front_key(app, idx)))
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
    let space = space(app);
    let arranged = run_arrange(&mut app.ui.document_windows, command, &space);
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
/// view, as before (not measured in the reference).
fn new_window(app: &mut PhotocraftApp, k: &str) -> Result<Value, String> {
    let idx = app.session.active_index().ok_or("no document")?;
    let front = front_key(app, idx).ok_or("no document")?;
    let size = app.session.documents().get(idx).map(|st| st.doc.size).ok_or("no document")?;
    let docked = app.ui.document_windows.docked.iter().position(|group| group.documents.contains(&front));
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
            crate::canvas::document_area::apply_arranged(app, Arranged::Windows);
        }
        None => {
            let view = app.ui.views.get(idx).cloned().ok_or("no document")?;
            let around = space(app);
            let space = ArrangeSpace::new(around.area, around.size, around.step, Some(key));
            let arranged = run_arrange(&mut app.ui.document_windows, ArrangeCommands::NewWindowForDocument, &space);
            crate::canvas::document_area::apply_arranged(app, arranged);
            app.ui.extra_views.insert(key, view);
        }
    }
    Ok(json!({"arrange": k, "view": key.view}))
}

/// Float in Window for a given document (default the active one), view of it (`ViewKey::view`, default its front
/// view) and screen position (`[x, y]` in points, default the next cascade slot): dragging a tab off the tab strip uses
/// all three. A view alone in a floating window keeps it.
fn float_in_window(app: &mut PhotocraftApp, p: &Value) -> Result<Value, String> {
    let id = match p.get("document") {
        None | Some(Value::Null) => app.session.active().ok_or("no document")?.doc.id,

        Some(v) => serde_json::from_value::<DocId>(v.clone())
            .ok()
            .filter(|id| app.session.documents().iter().any(|st| st.doc.id == *id))
            .ok_or("document must be the id of an open document")?,
    };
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
    // A document alone in a floating window keeps the window where it is.
    let kept = app.ui.document_windows.floating.iter().find(|(group, _)| group.documents == [doc]).map(|(_, rect)| rect.min);
    let min = match (position, kept) {
        (Some([x, y]), _) => egui::pos2(x, y),
        (None, Some(min)) => min,
        (None, None) => craft::behavior::placement::cascade_rects(space.area, space.size, app.ui.document_windows.floating.len() + 1, space.step)
            .pop()
            .map_or(space.area.min, |r| r.min),
    };
    let window = app.ui.document_windows.float(&doc, egui::Rect::from_min_size(min, space.size)).ok_or("the document is in no window")?;
    crate::canvas::document_windows::activate_view(app, doc);
    Ok(json!({"window": window}))
}

/// Match Zoom, Location and Rotation: every view takes the active view's values, each zoom within its own
/// document's range.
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
    let take = |d: usize, v: &mut crate::state::View| {
        if zoom {
            let [w, h] = sizes.get(d).copied().unwrap_or(v.doc_size);
            v.request_zoom_animation(animated_zoom);
            v.zoom = ZoomScheme::PHOTOSHOP.clamp(f64::from(src.zoom), craft::behavior::kurbo::Size::new(f64::from(w), f64::from(h))) as f32;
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
        v.clear_pending();
    };
    for (d, v) in app.ui.views.iter_mut().enumerate() {
        take(d, v);
    }
    // The documents' other views (New Window for Document) match too, each within its document's range.
    let owners: Vec<(ViewKey, usize)> =
        app.ui.extra_views.iter().filter_map(|(key, _)| Some((*key, crate::canvas::tabs::document_index(app, key.doc)?))).collect();
    for (key, d) in owners {
        if let Some(v) = app.ui.extra_views.get_mut(key) {
            take(d, v);
        }
    }
    // Match Zoom and Match Location copy no rotation: they report the camera's as it is.
    Ok(json!({"zoom": src.zoom, "center": src.center, "rotation": if rot { rotation } else { src.rotation }}))
}

/// Whether `doc` shows in floating windows only: a view of it floats and none is docked.
pub(crate) fn document_is_floating(app: &PhotocraftApp, doc: DocId) -> bool {
    let windows = &app.ui.document_windows;
    windows.floating.iter().any(|(group, _)| group.documents.iter().any(|key| key.doc == doc))
        && !windows.docked.iter().any(|group| group.documents.iter().any(|key| key.doc == doc))
}

#[cfg(test)]
#[path = "../arrange_match_location_fraction_tests.rs"]
mod arrange_match_location_fraction_tests;
