//! Edit › Copy / Cut / Paste for path components (Photoshop's Path Selection clipboard):
//! while the Path Selection tool has components selected, the Edit menu's Copy and Cut take
//! those components onto the engine's path clipboard and Paste lays them down centred on the
//! view — appended to the path selected in the Paths panel, as in Photoshop, or as a new
//! saved path "Pasted Path" when nothing is selected there. The Edit commands and shortcuts
//! (⌘C/X/V) keep their ids: this intercepts them in `PhotocraftApp::run` before the engine
//! dispatch, so menus, the canvas context menu, agents and MCP all agree.

use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::path_components;
use crate::tools::vector_ui::paths_panel::{PathEntry, PathRow, path_rows};

/// The live component selection as copy/cut address it: the engine's target params for the
/// selected path plus every subpath of each selected component (a `PathOp::Join` subpath
/// belongs to its component, so it is included). `None` with no components selected, another
/// tool active, or a selection gone stale.
pub(crate) fn live_selection(app: &PhotocraftApp) -> Option<Value> {
    let (r, path, heads) = path_components::selected(app)?;
    let components = path.components();
    let subpaths: Vec<usize> =
        heads.iter().flat_map(|h| components.iter().find(|c| c.start == *h).map(|c| c.clone().collect::<Vec<_>>()).unwrap_or_default()).collect();
    if subpaths.is_empty() {
        return None;
    }
    let mut params = r.params(app);
    if let Some(o) = params.as_object_mut() {
        o.insert("subpaths".into(), json!(subpaths));
    }
    Some(params)
}

/// The Paths panel's explicit selection — where Edit › Paste puts the copied components, as
/// in Photoshop: an existing Work Path / layer-path / saved-path row, as the engine's path
/// commands address it. `None` when nothing (or a stale row) is selected, so the paste
/// becomes a new saved "Pasted Path" instead.
fn panel_target(app: &PhotocraftApp) -> Option<Value> {
    let st = app.session.active()?;
    let sel = app.ui.selected_path.as_deref()?;
    let rows = path_rows(&st.doc, st.active_layer);
    let key = |r: &PathEntry| match r.kind {
        PathRow::Work => "work".to_string(),
        PathRow::Layer => "layer".to_string(),
        PathRow::Saved => r.name.clone(),
    };
    let row = rows.iter().find(|r| key(r) == sel)?;
    Some(match row.kind {
        PathRow::Work => json!({"name": "work"}),
        // The layer row addresses the active layer's shape path (or its vector mask).
        PathRow::Layer => json!({"name": "layer"}),
        PathRow::Saved => json!({"name": row.name}),
    })
}

/// The document coordinates of the active view's centre: where Photoshop centres a pasted path.
/// Edit › Copy/Cut/Paste for path components; `None` = not this context, dispatch as usual.
pub(crate) fn intercept(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    // A newer OS clipboard image supersedes a path clip, like any newer clip: refresh the import
    // first — its freshness guard leaves an unchanged OS image (and known-fresh internal
    // content) alone, and learns the baseline it needs to order the two clips. Routing then
    // dispatches whatever is still the freshest clip. A successful refresh installed the
    // newest OS clip: the paste dispatch below must not re-import over it (like the menu's
    // paste in `invoke`). A request the explicit-mode dispatch rejects (an invalid `as`,
    // placement/target options or a non-pixel target) must not import here either: the
    // rejection would still clear the path clip. `target: "pixels"` is supported and refreshes.
    if id == "edit.paste"
        && app.session.path_clipboard.is_some()
        && app.services.clipboard_get_image.is_some()
        && params.get("as").is_none_or(|mode| matches!(mode.as_str(), Some("pixels" | "path" | "shape")))
        && ["inPlace", "clampToCanvas", "document", "layer", "layers", "path"].iter().all(|key| params.get(key).is_none())
        && params.get("target").is_none_or(|target| target.as_str() == Some("pixels"))
        && !app.clip_read_for_paste
        // The refresh needs a document: without one the paste fails at the no-document check,
        // and the refresh would have replaced the path clip with an OS image before that.
        && app.session.active().is_some()
    {
        // The refresh reads the OS bitmap once for this paste: the explicit paste modes take
        // that read, so the clipboard image is not read and hashed a second time.
        let read = app.read_os_bitmap_now();
        if app.import_os_clipboard(Some(read.clone()), None).unwrap_or(false) {
            app.clip_read_for_paste = true;
        }
        app.paste_bitmap_read = Some(read);
    }
    // The intercept only takes the plain menu/shortcut form: explicit params address the
    // command elsewhere (a mask, a channel, a layer), and a live component selection must not
    // redirect a caller's request (review on #10482).
    let plain = params.as_object().map_or(params.is_null(), |o| o.is_empty());
    match id {
        "edit.copy" | "edit.cut" if plain => {
            let params = live_selection(app)?;
            let cmd = if id == "edit.copy" { "path.copy" } else { "path.cut" };
            let r = app.run(cmd, params);
            if r.is_ok() && cmd == "path.cut" {
                // The indices addressed the path as it was; the cut changed it.
                crate::direct_select::cancel_stale(app);
            }
            Some(r)
        }
        // A path clip pastes into the active document only; with none open the OS clipboard
        // (a new document from its image) is the only route, as usual. `as` (Paste As: pixels,
        // path, shape) and an explicit `target` address the paste elsewhere and pass through.
        // The pixel-only placement and target options belong to the ordinary paste as well:
        // the path command does not know them, so such a request takes the normal route and
        // imports the newer image. The path's own options — `center`, an explicit `name`,
        // `layer` — stay with the path paste.
        "edit.paste"
            if app.session.path_clipboard.is_some()
                && app.session.active().is_some()
                && params.get("target").is_none()
                && params.get("as").is_none()
                && ["inPlace", "clampToCanvas", "document", "layers"].iter().all(|key| params.get(key).is_none()) =>
        {
            // Photoshop pastes path components in place; an explicit centre still wins (the
            // engine defaults to in place, so the params pass through unchanged).
            let mut p = params.clone();
            // A null request is an empty request: the panel's target must still be merged
            // into it, or the paste would go to the path the components came from.
            if p.is_null() {
                p = json!({});
            }
            // Photoshop pastes into the path selected in the Paths panel; only with nothing
            // selected does the paste become a new saved "Pasted Path" (selected afterwards).
            let target = panel_target(app);
            // An explicit destination wins: the panel's selection is only the target when the
            // caller named none.
            if let (Some(o), Some(t)) = (p.as_object_mut(), target.as_ref().and_then(Value::as_object))
                && !o.contains_key("name")
            {
                o.extend(t.clone());
            }
            let r = app.run("path.paste", p);
            if target.is_none()
                && let Ok(result) = &r
                && let Some(name) = result.get("name").and_then(Value::as_str)
            {
                // Photoshop selects the pasted path in the Paths panel.
                app.ui.selected_path = Some(name.into());
            }
            Some(r)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    //! Edit › Copy/Cut/Paste for path components: the engine clipboard (`path_clip_cmds`) plus
    //! this intercept's routing — selected-component copy, cut with one undo step, Paste into
    //! the panel-selected path, else a new saved "Pasted Path".

    use photocraft_doc::{LayerContent, LayerId};
    use serde_json::json;

    use crate::PhotocraftApp;
    use crate::canvas::{ToolEvent, tool_event};
    use crate::state::Tool;
    use craft::draw::ui::VectorMode;

    /// The mocked OS bitmap clipboard, as in `app::clipboard_tests`.
    type OsImage = std::sync::Arc<std::sync::Mutex<Option<(u32, u32, Vec<u8>)>>>;

    /// A fresh app with a 200×200 document, drawing shapes with the Pen.
    fn app() -> PhotocraftApp {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
        app.ui.tool = Tool::Pen;
        app.ui.tool_options.vector_mode = VectorMode::Shape;
        *app
    }

    /// One Pen click at `(x, y)`.
    fn click(app: &mut PhotocraftApp, x: f64, y: f64) {
        tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, egui::Modifiers::NONE);
        tool_event(app, ToolEvent::Up { x, y }, egui::Modifiers::NONE);
    }

    /// A closed square with the Pen, from `(x, y)` with side `side`; the closing click lands on
    /// the first anchor exactly, so it closes at any zoom (a half-unit offset can sit outside
    /// the click-to-close tolerance on small shapes).
    fn square(app: &mut PhotocraftApp, x: f64, y: f64, side: f64) {
        for (dx, dy) in [(0.0, 0.0), (side, 0.0), (side, side), (0.0, side), (0.0, 0.0)] {
            click(app, x + dx, y + dy);
        }
    }

    /// The active layer as its `(id, shape layer)`; panics on any other layer.
    fn shape(app: &PhotocraftApp) -> (LayerId, photocraft_doc::ShapeLayer) {
        let st = app.session.active().unwrap();
        let id = st.active_layer.unwrap();
        match &st.doc.layer(id).unwrap().content {
            LayerContent::Shape(sh) => (id, sh.clone()),
            _ => panic!("not a shape layer"),
        }
    }

    /// The saved path named `name`, cloned.
    fn saved(app: &PhotocraftApp, name: &str) -> Option<photocraft_doc::Path> {
        app.session.active().unwrap().doc.paths.iter().find(|p| p.name == name).map(|p| p.path.clone())
    }

    /// Two squares on one shape layer, the inner one selected with the black arrow.
    fn two_squares_inner_selected() -> (PhotocraftApp, LayerId) {
        let mut app = app();
        square(&mut app, 20.0, 20.0, 120.0);
        app.ui.tool_options.pen_path_op = "combine".into();
        square(&mut app, 60.0, 60.0, 40.0);
        app.ui.tool = Tool::PathSelection;
        crate::path_components::press(&mut app, [80.0, 80.0], false);
        let (id, _) = shape(&app);
        (app, id)
    }

    #[test]
    fn copy_pastes_the_selected_component_as_pasted_path() {
        let (mut app, id) = two_squares_inner_selected();
        // Edit › Copy routes to the path clipboard (the pixel clipboard is replaced)…
        app.run("edit.copy", json!({})).unwrap();
        let clip = app.session.path_clipboard.as_ref().expect("the component is on the path clipboard");
        assert_eq!(clip.path.subpaths.len(), 1);
        assert_eq!(clip.path.subpaths[0].knots[0].anchor, photocraft_geom::Point::new(60.0, 60.0));
        assert!(app.session.clipboard.is_none(), "a path clip replaces the pixel clip");
        assert_eq!(shape(&app).1.path.subpaths.len(), 2, "copy leaves the shape alone");
        // …and Edit › Paste lays it down as "Pasted Path": the component's centre (80, 80)
        // lands on the paste centre (100, 100). The drawn shape's "layer" row is deselected
        // first (a user clicks the panel's empty area): with no Paths panel row selected the
        // paste becomes a new saved path.
        app.ui.selected_path = None;
        app.run("edit.paste", json!({"center": [100.0, 100.0]})).unwrap();
        let pasted = saved(&app, "Pasted Path").expect("the pasted path");
        assert_eq!(pasted.subpaths.len(), 1);
        assert_eq!(pasted.subpaths[0].knots[0].anchor, photocraft_geom::Point::new(80.0, 80.0));
        assert_eq!(app.ui.selected_path.as_deref(), Some("Pasted Path"), "Photoshop selects the pasted path");
        assert_eq!(shape(&app).0, id);
        assert_eq!(shape(&app).1.path.subpaths.len(), 2, "the shape is untouched");
        // Another untargeted paste keeps the first path and selects the new numbered one.
        app.ui.selected_path = None;
        app.run("edit.paste", json!({"center": [120.0, 100.0]})).unwrap();
        assert!(saved(&app, "Pasted Path").is_some(), "the earlier paste survives");
        assert!(saved(&app, "Pasted Path 2").is_some(), "the second paste has a unique name");
        assert_eq!(app.ui.selected_path.as_deref(), Some("Pasted Path 2"), "the panel selects the new path");
    }

    #[test]
    fn paste_appends_into_the_panel_selected_path() {
        let (mut app, _) = two_squares_inner_selected();
        // Copy first, then pick the paste's target in the Paths panel: the component selection
        // belongs to the panel row it was made on, so the switch comes after the copy.
        app.run("edit.copy", json!({})).unwrap();
        app.run("path.set", json!({"name": "Sister", "path": {"subpaths": [{"closed": true, "knots": [[150, 20], [190, 20], [190, 60], [150, 60]]}]}}))
            .unwrap();
        app.ui.selected_path = Some("Sister".into());
        // Paste lands in the panel-selected "Sister": appended at the paste centre, no new
        // saved path, and the panel selection stays.
        app.run("edit.paste", json!({"center": [100.0, 100.0]})).unwrap();
        let sister = saved(&app, "Sister").unwrap();
        assert_eq!(sister.subpaths.len(), 2, "the copied component appended to the selected path");
        assert_eq!(sister.subpaths[1].knots[0].anchor, photocraft_geom::Point::new(80.0, 80.0));
        assert!(saved(&app, "Pasted Path").is_none(), "a targeted paste creates no saved path");
        assert_eq!(app.ui.selected_path.as_deref(), Some("Sister"), "the panel selection stays");
    }

    #[test]
    fn cut_takes_the_component_in_one_undoable_step() {
        let (mut app, _) = two_squares_inner_selected();
        let steps = app.session.active().unwrap().history.past_len();
        app.run("edit.cut", json!({})).unwrap();
        assert_eq!(shape(&app).1.path.subpaths.len(), 1, "the cut component left the shape");
        assert!(app.session.path_clipboard.is_some(), "and landed on the clipboard");
        assert!(app.ui.direct_selection.anchors.is_empty(), "the cut cleared the selection");
        assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1, "one history step");
        assert!(app.session.undo());
        assert_eq!(shape(&app).1.path.subpaths.len(), 2, "undo restores the cut component");
    }

    /// The intercept only takes the plain Edit › Copy/Cut: an explicit target (here a colour
    /// channel) keeps its own dispatch — a selected component must not redirect the request.
    #[test]
    fn copy_with_explicit_params_keeps_its_pixel_target() {
        let (mut app, _) = two_squares_inner_selected();
        app.run("edit.copy", json!({"target": {"color": 0}})).unwrap();
        assert!(app.session.path_clipboard.is_none(), "the component was not hijacked");
        assert!(app.session.clipboard.is_some(), "the channel copied as a pixel clip");
        assert_eq!(shape(&app).1.path.subpaths.len(), 2, "the shape is untouched");
    }

    /// Paste precedence, one clipboard: an OS image displaces a path clip only after the app has
    /// a baseline. The first observation (here: the first paste's read) only learns the
    /// baseline — the older OS image cannot displace the fresh copy; once the baseline exists,
    /// a changed OS image wins and an unchanged one never displaces.
    #[test]
    fn paste_prefers_a_newer_os_image() {
        let os = std::sync::Arc::new(std::sync::Mutex::new(None::<(u32, u32, Vec<u8>)>));
        let (a, b) = (os.clone(), os.clone());
        let services = crate::Services { clipboard_get_image: Some(Box::new(move || Ok(b.lock().unwrap().clone()))), ..Default::default() };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
        app.ui.tool = Tool::Pen;
        app.ui.tool_options.vector_mode = VectorMode::Shape;
        // The big square like the other helpers: on a tiny shape the framework's press
        // classification can take the closing click as a new anchor instead of a close.
        square(&mut app, 20.0, 20.0, 120.0);
        let shape_id = shape(&app).0;
        app.ui.tool = Tool::PathSelection;
        let paste = |app: &mut PhotocraftApp| app.run("edit.paste", json!({"center": [20.0, 20.0]})).unwrap();

        // No baseline yet — the OS image (older than the copy) cannot displace the fresh clip;
        // the paste's read only learns the baseline.
        *os.lock().unwrap() = Some((2, 2, [0u8, 255u8, 0, 255].repeat(4)));
        crate::path_components::press(&mut app, [80.0, 80.0], false);
        app.run("edit.copy", json!({})).unwrap();
        app.ui.selected_path = None;
        paste(&mut app);
        assert!(saved(&app, "Pasted Path").is_some(), "the older OS image did not displace the path clip");
        assert!(app.session.clipboard.is_none(), "and it was not installed as a pixel clip");
        // With the baseline, a changed OS image supersedes the clip: ⌘V pastes the pixels.
        *os.lock().unwrap() = Some((2, 2, [255u8, 0u8, 0, 255].repeat(4)));
        paste(&mut app);
        assert!(app.session.path_clipboard.is_none(), "the newer OS image replaced the path clip");
        assert_eq!(
            app.session.active().unwrap().doc.layer(app.session.active().unwrap().active_layer.unwrap()).unwrap().surface().map(|s| s.content_bounds().width()),
            Some(2),
            "the OS image pasted as a new layer"
        );
        // An unchanged OS image never displaces a fresh copy. (The pixel paste left its layer
        // active and the panel holds "Pasted Path"; the black arrow targets the panel-selected
        // path, so select the shape and clear the panel for the press to reach it again.)
        app.run("layer.select", json!({"layer": shape_id.0})).unwrap();
        app.ui.selected_path = None;
        crate::path_components::press(&mut app, [80.0, 80.0], false);
        app.run("edit.copy", json!({})).unwrap();
        app.run("edit.paste", json!({"center": [140.0, 140.0]})).unwrap();
        assert!(app.session.clipboard.is_none(), "the unchanged image did not install a pixel clip");
        assert!(app.session.path_clipboard.is_some(), "and the fresh path clip survived");
        let first: Vec<_> = saved(&app, "Pasted Path 2").unwrap().subpaths[0].knots.iter().map(|k| k.anchor).collect();
        assert_eq!(first[0], photocraft_geom::Point::new(80.0, 80.0), "the paste centred the component on (140, 140)");
        // The next paste inserted too: paste at another centre and the new numbered path follows.
        app.ui.selected_path = None;
        app.run("edit.paste", json!({"center": [130.0, 130.0]})).unwrap();
        let anchors: Vec<_> = saved(&app, "Pasted Path 3").unwrap().subpaths[0].knots.iter().map(|k| k.anchor).collect();
        assert_eq!(anchors[0], photocraft_geom::Point::new(70.0, 70.0), "the paste centred the new component on (130, 130)");
        drop(a);
    }

    /// The keyboard route, as a person's ⌘C/⌘V takes it: the modifier goes down first (the
    /// frames between switch the overlay to Direct Selection's look), then C fires Edit › Copy,
    /// which the intercept routes to the component clipboard, not the pixel copy — and V pastes
    /// the component back into its own path, in place, with no view centre injected on the way.
    #[test]
    fn the_cmd_c_keystroke_copies_the_component() {
        let (mut app, id) = two_squares_inner_selected();
        crate::canvas::testing::modifiers(&mut app, egui::Modifiers::COMMAND);
        crate::canvas::testing::key(&mut app, egui::Key::C, egui::Modifiers::COMMAND);
        assert!(app.session.path_clipboard.is_some(), "⌘C took the component onto the path clipboard");
        crate::canvas::testing::key(&mut app, egui::Key::V, egui::Modifiers::COMMAND);
        let sh = shape(&app).1;
        assert_eq!(sh.path.subpaths.len(), 3, "⌘V returned the component to its path");
        assert_eq!(sh.path.subpaths[2].knots[0].anchor, photocraft_geom::Point::new(60.0, 60.0), "in place, not view-centred");
        assert_eq!(shape(&app).0, id);
        assert!(saved(&app, "Pasted Path").is_none(), "no new saved path on the keyboard route");
    }

    /// Paste As (`as`: pixels/path/shape) and explicit params keep their own dispatch even with a
    /// path clip set: the one-clipboard paste intercept only takes the plain paste.
    #[test]
    fn paste_as_routes_past_the_path_clipboard() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 40, "height": 40})).unwrap();
        app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[5, 5], [15, 5], [15, 15], [5, 15]]}]}})).unwrap();
        app.run("path.copy", json!({"name": "work", "subpaths": [0]})).unwrap();
        assert!(app.session.path_clipboard.is_some());
        // Paste As with nothing on the OS clipboard: an error about the empty paste, and the
        // path clip untouched — the request was not rerouted to path.paste.
        assert!(app.run("edit.paste", json!({"as": "pixels"})).is_err());
        assert!(app.session.path_clipboard.is_some(), "Paste As leaves the path clip alone");
        assert!(saved(&app, "Pasted Path").is_none(), "no path was pasted");
    }

    /// A pixel clip pastes as pixels even beside a path component selection: the one clipboard
    /// holds the newest kind, and Paste does what matches it (Photoshop pastes the pixels).
    #[test]
    fn a_pixel_clip_pastes_as_pixels_beside_a_path_selection() {
        let (mut app, _) = two_squares_inner_selected();
        // Copy pixels: no component selected, so Edit › Copy takes the layer.
        app.ui.direct_selection = Default::default();
        app.run("edit.copy", json!({})).unwrap();
        assert!(app.session.clipboard.is_some() && app.session.path_clipboard.is_none(), "the pixel copy replaced the path clip");
        // Select the inner square again, so the paste runs beside a component selection.
        crate::path_components::press(&mut app, [80.0, 80.0], false);
        let (source_id, _) = shape(&app);
        let layers = app.session.active().unwrap().doc.walk().len();
        app.run("edit.paste", json!({})).unwrap();
        assert_eq!(app.session.active().unwrap().doc.walk().len(), layers + 1, "the pixel clip pasted as a new layer");
        let source = app.session.active().unwrap().doc.layer(source_id).unwrap();
        let photocraft_doc::LayerContent::Shape(sh) = &source.content else { panic!("the source layer is no longer a shape") };
        assert_eq!(sh.path.subpaths.len(), 2, "no path was touched");
    }
    /// A selected component's joined subpath copies and pastes with it: live_selection expands
    /// the component to all its subpaths, PathOp::Join included (review on #10482).
    #[test]
    fn a_joined_component_copies_and_pastes_whole() {
        let mut app = app();
        square(&mut app, 20.0, 20.0, 120.0);
        app.ui.tool_options.pen_path_op = "combine".into();
        square(&mut app, 60.0, 60.0, 40.0);
        let (id, _) = shape(&app);
        // Join the inner square to the outer: one component spanning both subpaths.
        let k = |x: f64, y: f64| json!({"anchor": [x, y]});
        app.run(
            "shape.edit",
            json!({"layer": id.0, "path": {"subpaths": [
                {"closed": true, "knots": [k(20.0, 20.0), k(140.0, 20.0), k(140.0, 140.0), k(20.0, 140.0)]},
                {"closed": true, "op": "join", "knots": [k(60.0, 60.0), k(100.0, 60.0), k(100.0, 100.0), k(60.0, 100.0)]},
            ]}}),
        )
        .unwrap();
        app.ui.tool = Tool::PathSelection;
        // Press between the squares: even-odd counts the outer subpath only there (the join's
        // interior cancels out), so the hit lands on the one component spanning both.
        crate::path_components::press(&mut app, [50.0, 50.0], false);
        assert_eq!(crate::path_components::selected(&app).map(|(.., heads)| heads), Some(vec![0]), "the joined component is one");
        app.run("edit.copy", json!({})).unwrap();
        let clip = app.session.path_clipboard.as_ref().expect("the component is on the path clipboard");
        assert_eq!(clip.path.subpaths.len(), 2, "the joined component copies both subpaths");
        app.ui.selected_path = None;
        app.run("edit.paste", json!({"center": [100.0, 50.0]})).unwrap();
        let pasted = saved(&app, "Pasted Path").expect("the pasted path");
        assert_eq!(pasted.subpaths.len(), 2, "and pastes whole");
        assert_eq!(pasted.components().len(), 1, "the pasted component stays one component");
    }

    /// With no explicit centre or panel row, Paste returns the component to the path it was
    /// copied from, in place, as Photoshop pastes path components: the shape gains a duplicate
    /// of the component at the original coordinates, and no saved path appears — wherever the
    /// view is panned.
    #[test]
    fn paste_without_a_centre_returns_the_component_to_its_path_in_place() {
        let (mut app, id) = two_squares_inner_selected();
        app.run("edit.copy", json!({})).unwrap();
        app.sync_views();
        {
            let v = &mut app.ui.views[0];
            v.zoom = 1.0;
            v.center = [60.0, 40.0];
            v.clear_pending();
        }
        app.ui.selected_path = None;
        app.run("edit.paste", json!({})).unwrap();
        let sh = shape(&app).1;
        assert_eq!(sh.path.subpaths.len(), 3, "the copy appended to the same path");
        let anchors: Vec<_> = sh.path.subpaths[2].knots.iter().map(|k| k.anchor).collect();
        assert_eq!(
            anchors,
            vec![
                photocraft_geom::Point::new(60.0, 60.0),
                photocraft_geom::Point::new(100.0, 60.0),
                photocraft_geom::Point::new(100.0, 100.0),
                photocraft_geom::Point::new(60.0, 100.0),
            ],
            "in place: the copied component's coordinates, not the view centre"
        );
        assert!(saved(&app, "Pasted Path").is_none(), "no new saved path");
        assert_eq!(shape(&app).0, id, "still the same layer");
    }

    /// Paste As with an OS SVG that is unchanged since its import must not clear a newer path
    /// clip: the unchanged-SVG check counts the path clipboard as a current internal copy, like
    /// the bitmap import's freshness rule does. A changed OS bitmap, on the other hand, still
    /// imports and displaces the path clip (one clipboard).
    #[test]
    fn paste_as_keeps_a_newer_path_clip_when_the_os_svg_is_unchanged() {
        const SOURCE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><path d="M2 2 L38 2 L38 18 L2 18 Z" fill="#335577"/></svg>"##;
        let image: OsImage = std::sync::Arc::default();
        let read = image.clone();
        let services = crate::Services {
            clipboard_get_svg: Some(Box::new(|| Ok(Some(SOURCE.as_bytes().to_vec())))),
            clipboard_get_image: Some(Box::new(move || Ok(read.lock().unwrap().clone()))),
            ..Default::default()
        };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
        // Paste As shape imports the OS SVG (first observation: nothing to compare it against).
        app.run("edit.paste", json!({"as": "shape"})).unwrap();
        // The OS clipboard then mirrors the SVG's raster; a plain paste takes the bitmap over
        // the vectors, establishing the signature baseline a later change is measured against.
        *image.lock().unwrap() = Some((2, 1, vec![0, 0, 255, 255, 0, 0, 255, 255]));
        app.run("edit.paste", json!({})).unwrap();
        // A newer path clip replaces the pixel clipboard (one clipboard); the pen adds the
        // square to the pasted SVG shape, addressed by id.
        app.ui.tool = Tool::Pen;
        app.ui.tool_options.vector_mode = VectorMode::Shape;
        square(&mut app, 20.0, 20.0, 50.0);
        let (id, _) = shape(&app);
        app.run("path.copy", json!({"name": "layer", "layer": id.0, "subpaths": [0]})).unwrap();
        assert!(app.session.path_clipboard.is_some() && app.session.clipboard.is_none());
        // Paste As pixels with the unchanged mirror: nothing newer to import, so the paste has
        // nothing to lay down — and the path clip must survive it.
        let _ = app.run("edit.paste", json!({"as": "pixels"}));
        assert!(app.session.path_clipboard.is_some(), "the unchanged older SVG must not clear the newer path clip");
        // A changed OS bitmap imports after all and displaces the path clip.
        *image.lock().unwrap() = Some((2, 1, vec![0, 255, 0, 255, 0, 255, 0, 255]));
        app.run("edit.paste", json!({"as": "pixels"})).unwrap();
        let clip = app.session.clipboard.as_ref().expect("the changed bitmap is the session clipboard now");
        assert_eq!(clip.bounds, photocraft_geom::Rect::new(0, 0, 2, 1));
        assert_eq!(clip.surface.rgba(0, 0), [0.0, 1.0, 0.0, 1.0], "Paste As pixels imported the changed bitmap");
        assert!(app.session.path_clipboard.is_none(), "and the changed bitmap displaced the path clip");
    }

    /// A Paste As request rejected by the engine must not run the path clipboard's refresh
    /// import, which would clear the path clip as a side effect. The supported layer-composite
    /// target still refreshes.
    #[test]
    fn invalid_paste_as_requests_leave_the_path_clip_alone() {
        let image: OsImage = std::sync::Arc::default();
        let read = image.clone();
        let services = crate::Services { clipboard_get_image: Some(Box::new(move || Ok(read.lock().unwrap().clone()))), ..Default::default() };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
        // Establish the signature baseline: a first paste imports the OS image (no path clip
        // yet), so a later change imports immediately instead of only learning the baseline.
        *image.lock().unwrap() = Some((2, 1, vec![0, 0, 255, 255, 0, 0, 255, 255]));
        app.run("edit.paste", json!({})).unwrap();
        app.ui.tool = Tool::Pen;
        app.ui.tool_options.vector_mode = VectorMode::Shape;
        square(&mut app, 20.0, 20.0, 50.0);
        let (id, _) = shape(&app);
        app.run("path.copy", json!({"name": "layer", "layer": id.0, "subpaths": [0]})).unwrap();
        // The OS image changed: the refresh would import it — and clear the path clip.
        *image.lock().unwrap() = Some((2, 1, vec![0, 255, 0, 255, 0, 255, 0, 255]));
        let err = app.run("edit.paste", json!({"as": "bogus"})).unwrap_err();
        assert!(err.contains("`as` must be"), "{err}");
        for params in [
            json!({"as": "pixels", "inPlace": true}),
            json!({"as": "pixels", "clampToCanvas": false}),
            json!({"as": "pixels", "document": 1}),
            json!({"as": "pixels", "layer": 1}),
            json!({"as": "pixels", "layers": [1]}),
            json!({"as": "pixels", "path": "work"}),
            json!({"as": "pixels", "target": "mask"}),
        ] {
            let err = app.run("edit.paste", params.clone()).unwrap_err();
            assert!(err.contains("explicit Paste"), "{params}: {err}");
            assert!(app.session.path_clipboard.is_some(), "{params}: the rejected command must not clear the path clip");
            assert!(app.session.clipboard.is_none(), "{params}: and must not install the OS image either");
        }
        // `target: "pixels"` is the supported explicit-mode target, so its refresh still runs.
        app.run("edit.paste", json!({"as": "pixels", "target": "pixels"})).unwrap();
        assert!(app.session.path_clipboard.is_none(), "the supported request imported the changed OS image");
        assert_eq!(app.session.clipboard.as_ref().unwrap().surface.rgba(0, 0), [0.0, 1.0, 0.0, 1.0]);
    }

    /// Paste As path asks for vectors: when the path clipboard's refresh installed a changed OS
    /// bitmap (which carries none), the unchanged OS SVG is still read and pasted.
    #[test]
    fn paste_as_path_after_a_refresh_imports_the_unchanged_os_svg() {
        const SOURCE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><path d="M2 2 L38 2 L38 18 L2 18 Z" fill="#335577"/></svg>"##;
        let image: OsImage = std::sync::Arc::default();
        let read = image.clone();
        let services = crate::Services {
            clipboard_get_svg: Some(Box::new(|| Ok(Some(SOURCE.as_bytes().to_vec())))),
            clipboard_get_image: Some(Box::new(move || Ok(read.lock().unwrap().clone()))),
            ..Default::default()
        };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
        app.run("edit.paste", json!({"as": "shape"})).unwrap();
        // A newer path clip.
        app.ui.tool = Tool::Pen;
        app.ui.tool_options.vector_mode = VectorMode::Shape;
        square(&mut app, 20.0, 20.0, 50.0);
        let (id, _) = shape(&app);
        app.run("path.copy", json!({"name": "layer", "layer": id.0, "subpaths": [0]})).unwrap();
        // The OS bitmap changed: the refresh installs it (no vectors) and the path clip yields.
        *image.lock().unwrap() = Some((2, 1, vec![0, 255, 0, 255, 0, 255, 0, 255]));
        app.run("edit.paste", json!({"as": "path"})).unwrap();
        let clip = app.session.clipboard.as_ref().expect("Paste As path leaves a clipboard");
        assert!(clip.svg.is_some(), "Paste As path read the unchanged OS SVG after the refresh");
        assert!(saved(&app, "Pasted Path 1").is_some(), "Paste As path inserted the imported vectors into the document");
        assert!(app.session.path_clipboard.is_none(), "the OS clip displaced the path clip on the way");
    }

    /// An SVG import records the actual OS bitmap's signature, not its own raster mirror's: an
    /// unchanged clipboard bitmap must not be imported over a newer path clip on Paste As pixels.
    #[test]
    fn an_unchanged_clipboard_bitmap_survives_paste_as_beside_a_path_clip() {
        const SOURCE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><path d="M2 2 L38 2 L38 18 L2 18 Z" fill="#335577"/></svg>"##;
        // The OS clipboard holds the SVG and a bitmap that is not the SVG's raster mirror
        // (for example replaced after the copy in another app).
        let image: OsImage = std::sync::Arc::default();
        let read = image.clone();
        let services = crate::Services {
            clipboard_get_svg: Some(Box::new(|| Ok(Some(SOURCE.as_bytes().to_vec())))),
            clipboard_get_image: Some(Box::new(move || Ok(read.lock().unwrap().clone()))),
            ..Default::default()
        };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
        *image.lock().unwrap() = Some((2, 1, vec![0, 0, 255, 255, 0, 0, 255, 255]));
        app.run("edit.paste", json!({"as": "shape"})).unwrap();
        // A newer path clip.
        app.ui.tool = Tool::Pen;
        app.ui.tool_options.vector_mode = VectorMode::Shape;
        square(&mut app, 20.0, 20.0, 50.0);
        let (id, _) = shape(&app);
        app.run("path.copy", json!({"name": "layer", "layer": id.0, "subpaths": [0]})).unwrap();
        // Paste As pixels with the bitmap unchanged since the SVG import.
        let _ = app.run("edit.paste", json!({"as": "pixels"}));
        assert!(app.session.path_clipboard.is_some(), "the unchanged clipboard bitmap must not displace the newer path clip");
        assert!(app.session.clipboard.is_none(), "and nothing was imported to paste");
    }

    /// A null request is an empty request: the Paths panel's selection still decides where the
    /// paste goes, as it does for `{}`.
    #[test]
    fn a_null_paste_request_pastes_into_the_panel_selected_path() {
        let mut app = app();
        square(&mut app, 20.0, 20.0, 40.0);
        app.ui.tool = Tool::PathSelection;
        crate::path_components::press(&mut app, [40.0, 40.0], false);
        app.run("edit.copy", json!({})).unwrap();
        assert!(app.session.path_clipboard.is_some(), "the component is on the path clipboard");
        app.run("path.set", json!({"name": "Sister", "path": {"subpaths": [{"closed": true, "knots": [[5, 5], [15, 5], [15, 15], [5, 15]]}]}})).unwrap();
        app.ui.selected_path = Some("Sister".into());
        app.run("edit.paste", serde_json::Value::Null).unwrap();
        assert_eq!(saved(&app, "Sister").unwrap().subpaths.len(), 2, "the panel's path received the component");
    }

    /// An explicit destination wins over the Paths panel's selection: the caller named the path.
    #[test]
    fn an_explicit_paste_destination_wins_over_the_panel_selection() {
        let mut app = app();
        square(&mut app, 20.0, 20.0, 40.0);
        app.ui.tool = Tool::PathSelection;
        crate::path_components::press(&mut app, [40.0, 40.0], false);
        app.run("edit.copy", json!({})).unwrap();
        let rect = json!({"subpaths": [{"closed": true, "knots": [[5, 5], [15, 5], [15, 15], [5, 15]]}]});
        app.run("path.set", json!({"name": "Sister", "path": rect})).unwrap();
        app.run("path.set", json!({"name": "Destination", "path": rect})).unwrap();
        app.ui.selected_path = Some("Sister".into());
        app.run("edit.paste", json!({"name": "Destination"})).unwrap();
        assert_eq!(saved(&app, "Destination").unwrap().subpaths.len(), 2, "the named path received the component");
        assert_eq!(saved(&app, "Sister").unwrap().subpaths.len(), 1, "the panel's path did not");
    }

    /// A paste without a document is refused — and the path clip survives it: the refresh that
    /// would have replaced the path clip with a newer OS image does not happen.
    #[test]
    fn a_refused_paste_keeps_the_path_clip() {
        let image: OsImage = std::sync::Arc::default();
        let read = image.clone();
        let services = crate::Services { clipboard_get_image: Some(Box::new(move || Ok(read.lock().unwrap().clone()))), ..Default::default() };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
        app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[20, 20], [60, 20], [60, 60], [20, 60]]}]}})).unwrap();
        app.run("path.copy", json!({"name": "work", "subpaths": [0]})).unwrap();
        // The OS image is observed once: the baseline beside the path clip.
        *image.lock().unwrap() = Some((2, 2, vec![255; 16]));
        app.run("edit.paste", json!({})).unwrap();
        assert!(app.session.path_clipboard.is_some());
        // A newer OS image and no document: the paste is refused, and the clip is still there.
        *image.lock().unwrap() = Some((2, 2, [0, 255, 0, 255].repeat(4)));
        app.run("file.closeAll", json!({})).unwrap();
        assert!(app.session.active().is_none(), "no document is open");
        assert!(app.run("edit.paste", json!({})).is_err(), "the paste without a document is refused");
        assert!(app.session.path_clipboard.is_some(), "the refused paste kept the path clip");
    }

    /// The path clipboard's refresh reads the OS bitmap; the explicit paste mode reuses that
    /// read instead of reading the clipboard image a second time.
    #[test]
    fn an_explicit_paste_reuses_the_bitmap_read_of_the_path_clipboard_refresh() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let reads = std::sync::Arc::new(AtomicUsize::new(0));
        let r = reads.clone();
        let services = crate::Services {
            clipboard_get_image: Some(Box::new(move || {
                r.fetch_add(1, Ordering::SeqCst);
                Ok(Some((1, 1, vec![255; 4])))
            })),
            ..Default::default()
        };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
        app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[20, 20], [60, 20], [60, 60], [20, 60]]}]}})).unwrap();
        app.run("path.copy", json!({"name": "work", "subpaths": [0]})).unwrap();
        let _ = app.run("edit.paste", json!({"as": "pixels"}));
        assert_eq!(reads.load(Ordering::SeqCst), 1, "one paste reads the clipboard image once");
    }
}
