//! #16588: files the OS drops on the main window outside the tab strip open again, as before the framework move: on
//! the Home screen they open, on the canvas they are placed, and on the tab strip they open once, at its slot.

use std::sync::Arc;

use egui::vec2;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A dropped file that exists only as a path, as the desktop gives it.
#[derive(Debug)]
struct DroppedPath(std::path::PathBuf);

impl egui::DroppedFile for DroppedPath {
    fn path(&self) -> &std::path::Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        Err("a desktop drop is read from its path".into())
    }
}

/// A real app window with `docs` documents, the pointer at a position the test sets.
fn harness(docs: usize) -> H {
    let mut h = Harness::builder().with_size(vec2(1280.0, 800.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let services = crate::Services {
            import: Some(Box::new(|name: &str, bytes: &[u8], opts: &photocraft_io::ImportOptions| {
                photocraft_io::import_with_options(name, bytes, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
            })),
            ..Default::default()
        };
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), services);
        for n in 1..=docs {
            app.run("file.new", json!({"width": 320, "height": 240, "name": format!("doc-{n}.png")})).unwrap();
        }
        app
    });
    h.run_steps(4);
    h
}

/// A PNG of a white `w`×`h` image written to a fresh folder, and the folder.
fn png_file(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("photocraft-window-drop-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    let bytes = photocraft_io::export(&s.active().unwrap().doc, "p.png", &Default::default()).unwrap().bytes;
    let file = dir.join("photo.png");
    std::fs::write(&file, bytes).unwrap();
    (dir, file)
}

/// Holds `file` over the window at `at` for a few passes, as the OS does while dragging, then drops it there.
fn drop_at(h: &mut H, file: &std::path::Path, at: egui::Pos2) {
    h.event(egui::Event::PointerMoved(at));
    for _ in 0..3 {
        h.input_mut().hovered_files = vec![egui::HoveredFile { path: Some(file.to_path_buf()), mime: "image/png".into() }];
        h.step();
    }
    h.input_mut().hovered_files.clear();
    h.input_mut().dropped_files.push(Arc::new(DroppedPath(file.to_path_buf())));
    h.run_steps(3);
}

fn doc_names(h: &H) -> Vec<String> {
    h.state().session.documents().iter().map(|d| d.doc.name.clone()).collect()
}

#[test]
fn a_file_dropped_on_the_home_screen_opens() {
    let (dir, file) = png_file("home");
    let mut h = harness(0);
    assert!(h.state_mut().home_screen_up(), "no document open: the Home screen shows");
    let middle = h.ctx.content_rect().center();
    drop_at(&mut h, &file, middle);
    assert_eq!(doc_names(&h), vec!["photo.png".to_string()], "the dropped file opens as a document");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_dropped_on_the_canvas_is_placed_in_the_document() {
    let (dir, file) = png_file("canvas");
    let mut h = harness(1);
    let canvas = h.state().drop_canvas_rect.expect("the canvas is shown");
    let layers = h.state().session.active().unwrap().doc.layers.len();
    drop_at(&mut h, &file, canvas.center());
    // Placement decodes on a worker: frame count does not imply completion.
    let t = std::time::Instant::now();
    while h.state().session.active().unwrap().doc.layers.len() == layers && t.elapsed() < std::time::Duration::from_secs(30) {
        h.step();
    }
    assert_eq!(doc_names(&h), vec!["doc-1.png".to_string()], "a canvas drop opens no document");
    assert_eq!(h.state().session.active().unwrap().doc.layers.len(), layers + 1, "the file is placed as a layer");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_dropped_on_a_tab_opens_once_at_its_slot() {
    let (dir, file) = png_file("tab");
    let mut h = harness(2);
    let tab = egui_kittest::kittest::Queryable::query_all_by_role(&h, egui::accesskit::Role::Tab)
        .find(|n| egui_kittest::kittest::NodeT::accesskit_node(n).label().is_some_and(|l| l.contains("doc-1.png")))
        .expect("the first document's tab shows")
        .rect();
    drop_at(&mut h, &file, tab.center());
    let names = doc_names(&h);
    assert_eq!(names.len(), 3, "the tab strip takes the drop alone, so the file opens once: {names:?}");
    // The window's own target would open it after every document; the strip opens it at the gap by the tab.
    assert_eq!(names.last().map(String::as_str), Some("doc-2.png"), "it opens at the strip's slot, not at the end: {names:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Waits up to 30 s, stepping, until `done`.
fn step_until(h: &mut H, done: impl Fn(&H) -> bool) {
    let t = std::time::Instant::now();
    while !done(h) && t.elapsed() < std::time::Duration::from_secs(30) {
        h.step();
    }
}

fn layers(h: &H, doc: usize) -> usize {
    h.state().session.documents()[doc].doc.layers.len()
}

#[test]
fn a_file_dropped_on_another_artboard_is_centred_on_the_active_one() {
    check_artboard_drop(false);
}

#[test]
fn a_browser_file_drop_keeps_the_artboard_active_at_the_drop_while_its_bytes_are_read() {
    check_artboard_drop(true);
}

/// Measured in the reference application (#22469): a file dropped on one board, or between two, is centred on the active
/// one, above the active layer.
fn check_artboard_drop(browser: bool) {
    let (dir, file) = png_file(if browser { "artboard-browser" } else { "artboard-desktop" });
    let mut h = harness(1);
    let mut board = |name, rect| {
        let result = h.state_mut().run("layer.new.artboard", json!({"rect": rect, "name": name})).unwrap();
        photocraft_doc::LayerId(result["layer"].as_u64().unwrap())
    };
    let other = board("Left", [20, 20, 120, 150]);
    let target = board("Right", [160, 20, 150, 170]);
    // Two layers on the active board, the lower one active: the file goes between them.
    let mut layer = |params| photocraft_doc::LayerId(h.state_mut().run("layer.new.layer", params).unwrap()["layer"].as_u64().unwrap());
    let lower = layer(json!({}));
    let upper = layer(json!({}));
    h.state_mut().run("layer.select", json!({"layer": lower.0})).unwrap();
    h.run_steps(6);
    assert_eq!(h.state().session.active().unwrap().doc.artboard_of(lower), Some(target));

    // Over the board that is not active.
    let at = crate::canvas::testing::to_screen(h.state(), if browser { [22.0, 125.0] } else { [75.0, 125.0] });
    if browser {
        h.state_mut().run("prefs.set", json!({"path": "general.alwaysCreateSmartObjectsWhenPlacing", "value": false})).unwrap();
        let inbox: crate::PlaceInbox = Default::default();
        h.state_mut().services.place_inbox = Some(inbox.clone());
        h.event(egui::Event::PointerMoved(at));
        h.step();
        let ctx = h.ctx.clone();
        let (places, destination) = h.state_mut().dropped_on_canvas(&ctx, &["photo.png".to_owned()]);
        assert_eq!(places, [crate::file_open::CanvasDropFate::Place]);
        assert!(matches!(destination, Some(crate::file_open::CanvasDropTarget::Artboard(id)) if id == target));
        let doc = h.state().session.active().unwrap().doc.id;
        h.state_mut().run("layer.select", json!({"layer": other.0})).unwrap();
        h.step();
        inbox.lock().unwrap().push((doc, "photo.png".into(), std::fs::read(&file).unwrap(), destination));
    } else {
        drop_at(&mut h, &file, at);
    }
    step_until(&mut h, |h| h.state().session.active().unwrap().active_layer != Some(if browser { other } else { lower }));
    let st = h.state().session.active().unwrap();
    let id = st.active_layer.expect("the drop places a layer");
    let placed = st.doc.layer(id).unwrap();
    assert_eq!(placed.name, "photo");
    assert_eq!(doc_names(&h), ["doc-1.png"]);
    let bounds = photocraft_compose::layer_bounds(placed, st.doc.bounds());
    let rect = st.doc.layer(target).unwrap().artboard().unwrap().rect;
    assert!(
        (bounds.x0 + bounds.x1 - rect.x0 - rect.x1).abs() <= 2 && (bounds.y0 + bounds.y1 - rect.y0 - rect.y1).abs() <= 2,
        "the placed image is centred on the board {rect:?}, got {bounds:?}"
    );
    assert_eq!(st.doc.artboard_of(id), Some(target), "the file goes to the board active at the drop");
    let order: Vec<_> = st.doc.layer(target).unwrap().children().unwrap().iter().map(|l| l.id).collect();
    let want = if browser { [lower, upper, id] } else { [lower, id, upper] };
    assert_eq!(order, want, "above the active layer, or on top of a board left meanwhile");

    crate::transform_tool::commit(h.state_mut());
    h.state_mut().run("edit.undo", json!({})).unwrap();
    let st = h.state().session.active().unwrap();
    assert!(st.doc.layer(id).is_none(), "one undo removes the placed layer");
    assert!(st.doc.layer(target).is_some() && st.doc.layer(other).is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_dropped_on_another_arranged_pane_is_placed_in_that_pane_s_document() {
    let (dir, file) = png_file("tile");
    let mut h = harness(2);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.tile", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().session.active_index(), Some(1), "the last new document is active");
    let app = h.state();
    let cells = crate::canvas::arranged_cells(app, app.last_canvas_rect).expect("two documents are tiled");
    let first = cells.iter().find(|(d, _)| *d == 0).expect("the first document has a pane").1;
    let before = (layers(&h, 0), layers(&h, 1));
    drop_at(&mut h, &file, first.center());
    step_until(&mut h, |h| layers(h, 0) != before.0 || layers(h, 1) != before.1);
    assert_eq!((layers(&h, 0), layers(&h, 1)), (before.0 + 1, before.1), "the file goes to the pane it was dropped on");
    assert_eq!(h.state().session.active_index(), Some(0), "the drop activates that pane's document");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_dropped_on_the_main_canvas_while_a_floating_document_is_active_goes_to_the_shown_document() {
    let (dir, file) = png_file("floating");
    let mut h = harness(2);
    let ctx = h.ctx.clone();
    let floating = serde_json::to_value(h.state().session.documents()[1].doc.id).unwrap();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.floatInWindow", json!({"document": floating})).unwrap();
    h.run_steps(6);
    assert_eq!(h.state().session.active_index(), Some(1), "the floating document is active");
    let canvas = h.state().drop_canvas_rect.expect("the main canvas shows the docked document");
    // A point of the main canvas no floating window covers.
    let at = (1..10)
        .flat_map(|i| (1..10).map(move |j| canvas.lerp_inside(vec2(i as f32 / 10.0, j as f32 / 10.0))))
        .find(|&p| ctx.layer_id_at(p).is_none_or(|l| l.order == egui::Order::Background))
        .expect("part of the main canvas is uncovered");
    let before = (layers(&h, 0), layers(&h, 1));
    drop_at(&mut h, &file, at);
    step_until(&mut h, |h| layers(h, 0) != before.0 || layers(h, 1) != before.1);
    assert_eq!((layers(&h, 0), layers(&h, 1)), (before.0 + 1, before.1), "the file goes to the document the canvas shows");
    assert_eq!(h.state().session.active_index(), Some(0), "the drop activates that document");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_dropped_where_the_canvas_was_during_a_batch_preview_opens() {
    use photocraft_engine::jobs::Started;
    let (dir, file) = png_file("batch");
    let mut h = harness(1);
    let canvas = h.state().drop_canvas_rect.expect("the canvas is shown");
    let before = layers(&h, 0);
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let Started::Job(_) = h
        .state_mut()
        .session
        .start_job(
            "file.automate.batch",
            json!({}),
            "Batch",
            false,
            move |ctx| {
                let mut scratch = photocraft_engine::Session::new();
                scratch.execute("file.new", json!({"name": "input.png", "width": 16, "height": 12}))?;
                ctx.publish_batch_preview("/source/input.png", scratch.active().map(|state| state.doc.clone()));
                let _ = ready_tx.send(());
                while done_rx.try_recv().is_err() {
                    ctx.check()?;
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                ctx.publish_batch_preview("/source/input.png", None);
                Ok(json!({"files": []}))
            },
            |_, result| Ok(result),
        )
        .unwrap()
    else {
        panic!("batch did not start as a job")
    };
    ready_rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
    step_until(&mut h, |h| egui_kittest::kittest::Queryable::query_by_label(h, "Batch preview").is_some());
    drop_at(&mut h, &file, canvas.center());
    step_until(&mut h, |h| h.state().session.documents().len() > 1);
    let _ = done_tx.send(());
    assert_eq!(layers(&h, 0), before, "nothing is placed in the document the preview hides");
    assert_eq!(doc_names(&h), vec!["doc-1.png".to_string(), "photo.png".to_string()], "the file opens");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A one-document window whose document is in Indexed Color.
fn indexed_harness() -> H {
    let mut h = harness(1);
    h.state_mut().run("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "forced": "none"})).unwrap();
    h.run_steps(2);
    h
}

/// #19764: a file dropped on an Indexed Color document's canvas places nothing and says why in an alert.
#[test]
fn a_file_dropped_on_an_indexed_document_s_canvas_is_refused_with_an_alert() {
    let (dir, file) = png_file("indexed");
    let mut h = indexed_harness();
    let canvas = h.state().drop_canvas_rect.expect("the canvas is shown");
    let (before, history) = (layers(&h, 0), h.state().session.active().unwrap().history.past_len());
    drop_at(&mut h, &file, canvas.center());
    h.run_steps(4);
    assert_eq!(crate::dialogs::alerts::alerts(h.state()).len(), 1, "an alert says placing is not available");
    assert_eq!(layers(&h, 0), before, "nothing is placed");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history, "no history state");
    assert_eq!(doc_names(&h), vec!["doc-1.png".to_string()], "the file does not open either");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #19764: files that wait in the place queue (a web drop, several files picked in File › Place Embedded) are refused
/// with the alert too, not placed one by one.
#[test]
fn queued_places_into_an_indexed_document_are_refused_with_an_alert() {
    let (dir, file) = png_file("indexed-queue");
    let mut h = indexed_harness();
    let (before, history) = (layers(&h, 0), h.state().session.active().unwrap().history.past_len());
    let doc = h.state().active_doc_id().unwrap();
    let ctx = h.ctx.clone();
    let path = file.to_string_lossy().into_owned();
    h.state_mut().place_picked(&ctx, doc, vec![crate::file_dialog::PickedFile::Path(path.clone()), crate::file_dialog::PickedFile::Path(path)]);
    h.run_steps(4);
    assert_eq!(crate::dialogs::alerts::alerts(h.state()).len(), 1, "one alert says placing is not available");
    assert_eq!(layers(&h, 0), before, "nothing is placed");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history, "no history state");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A folder dropped on an Indexed document's canvas still reports that it is a folder, not the Indexed refusal.
#[test]
fn a_folder_dropped_on_an_indexed_document_s_canvas_is_reported_as_a_folder() {
    let (dir, _) = png_file("indexed-folder");
    let mut h = indexed_harness();
    let canvas = h.state().drop_canvas_rect.expect("the canvas is shown");
    drop_at(&mut h, &dir, canvas.center());
    h.run_steps(4);
    assert!(crate::dialogs::alerts::alerts(h.state()).is_empty(), "no Indexed refusal for a folder");
    assert!(h.state().ui.status_error, "the folder is reported as an error");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_dropped_on_an_embedded_floating_document_canvas_is_placed_in_that_document() {
    let (dir, file) = png_file("embedded-floating");
    let mut h = harness(2);
    let ctx = h.ctx.clone();
    let floating_doc = serde_json::to_value(h.state().session.documents()[1].doc.id).unwrap();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.floatInWindow", json!({"document": floating_doc})).unwrap();
    h.run_steps(4);
    crate::menus::invoke(h.state_mut(), &ctx, "document.activate", json!({"document": 0})).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().session.active_index(), Some(0));

    let win_id = h.state().ui.document_windows.floating[0].0.id;
    let doc2 = h.state().session.documents()[1].doc.id;
    let host = crate::canvas::document_display::CanvasHost { idx: 1, window: Some(win_id), view: crate::state::ViewKey::first(doc2).view };
    let canvas = craft::ui::canvas::ToolHost::shown_space(&ctx, host.canvas_id()).expect("floating canvas is shown").view.rect;

    // Web builds route through `dropped_on_canvas`: hovering/dropping on the floating canvas
    // must classify as placement and activate that floating document before reading `active()`.
    h.event(egui::Event::PointerMoved(canvas.center()));
    h.step();
    assert_eq!(h.state_mut().dropped_on_canvas(&ctx, &["probe.png".to_string()]).0, vec![crate::file_open::CanvasDropFate::Place]);
    assert_eq!(h.state().session.active_index(), Some(1));

    crate::menus::invoke(h.state_mut(), &ctx, "document.activate", json!({"document": 0})).unwrap();
    h.run_steps(2);
    let before = (layers(&h, 0), layers(&h, 1));
    drop_at(&mut h, &file, canvas.center());
    step_until(&mut h, |h| layers(h, 0) != before.0 || layers(h, 1) != before.1);
    assert_eq!((layers(&h, 0), layers(&h, 1)), (before.0, before.1 + 1), "the file is placed in the floating document");
    assert_eq!(doc_names(&h), vec!["doc-1.png".to_string(), "doc-2.png".to_string()], "no new document opens");
    assert_eq!(h.state().session.active_index(), Some(1), "the drop activates the floating document");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_dropped_on_a_native_floating_document_window_places_on_its_canvas_and_opens_on_its_bar() {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;

    #[derive(Default)]
    struct NativeHost {
        windows: HashMap<egui::ViewportId, egui::Rect>,
        events: HashMap<egui::ViewportId, Vec<egui::Event>>,
        hovered: HashMap<egui::ViewportId, Vec<egui::HoveredFile>>,
        dropped: HashMap<egui::ViewportId, Vec<Arc<dyn egui::DroppedFile + Send + Sync>>>,
        pointer: HashMap<egui::ViewportId, egui::Pos2>,
        focused_cmds: Vec<egui::ViewportId>,
        time: f64,
    }

    impl NativeHost {
        fn infos(&self) -> egui::ViewportIdMap<egui::ViewportInfo> {
            let info = |rect: egui::Rect| egui::ViewportInfo {
                inner_rect: Some(rect),
                outer_rect: Some(rect),
                focused: Some(false),
                native_pixels_per_point: Some(1.0),
                ..Default::default()
            };
            std::iter::once((egui::ViewportId::ROOT, info(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0)))))
                .chain(self.windows.iter().map(|(&id, &rect)| (id, info(rect))))
                .collect()
        }
    }

    let (dir, file) = png_file("native-floating");
    let second_file = dir.join("other.png");
    std::fs::copy(&file, &second_file).unwrap();

    let host = Rc::new(RefCell::new(NativeHost::default()));
    let render_host = Rc::clone(&host);
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
        let id = viewport.ids.this;
        let (input, infos_snapshot) = {
            let mut h = render_host.borrow_mut();
            let pos = viewport.builder.position.unwrap_or(egui::pos2(1320.0, 90.0));
            let size = viewport.builder.inner_size.unwrap_or(vec2(500.0, 400.0));
            let rect = *h.windows.entry(id).or_insert_with(|| egui::Rect::from_min_size(pos, size));
            let infos = h.infos();
            let input = egui::RawInput {
                viewport_id: id,
                viewports: infos.clone(),
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, rect.size())),
                events: std::mem::take(h.events.entry(id).or_default()),
                hovered_files: h.hovered.get(&id).cloned().unwrap_or_default(),
                dropped_files: std::mem::take(h.dropped.entry(id).or_default()),
                focused: false,
                time: Some(h.time),
                ..Default::default()
            };
            (input, infos)
        };
        let _ = infos_snapshot;
        let mut out = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
        out.textures_delta.clear();
        let mut h = render_host.borrow_mut();
        for (&vp, vp_out) in &out.viewport_output {
            if vp_out.commands.contains(&egui::ViewportCommand::Focus) {
                h.focused_cmds.push(vp);
            }
        }
    });

    let cursor_host = Rc::clone(&host);
    let mut h = Harness::builder().with_size(vec2(1280.0, 800.0)).with_max_steps(64).build_eframe(move |cc| {
        use craft::window::policy::{CaptionFamily, Captions, Decision, Desktop, DesktopKind, Frame};
        let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout: craft::window::Layout::default() });
        let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
        PhotocraftApp::setup_window_with_preferences(
            &cc.egui_ctx,
            crate::theme::AppTheme::pro(),
            Decision { frame, overridden: None, desktop },
            None,
            &photocraft_engine::prefs::Interface::default(),
            Arc::new(craft::window::system::NoWindows),
        );
        cc.egui_ctx.set_embed_viewports(false);
        let cursor_host = Rc::clone(&cursor_host);
        let services = crate::Services {
            import: Some(Box::new(|name: &str, bytes: &[u8], opts: &photocraft_io::ImportOptions| {
                photocraft_io::import_with_options(name, bytes, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
            })),
            cursor_pos: Some(Box::new(move |ctx: &egui::Context| cursor_host.borrow().pointer.get(&ctx.viewport_id()).copied())),
            ..Default::default()
        };
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), services);
        app.run("file.new", json!({"width": 320, "height": 240, "name": "doc-1.png"})).unwrap();
        app.run("file.new", json!({"width": 320, "height": 240, "name": "doc-2.png"})).unwrap();
        let doc2 = app.session.documents()[1].doc.id;
        app.ui.document_windows.float(&crate::state::ViewKey::first(doc2), egui::Rect::from_min_size(egui::pos2(1320.0, 90.0), vec2(500.0, 400.0))).unwrap();
        app.run("document.activate", json!({"document": 0})).unwrap();
        app
    });

    let step_native = |h: &mut H, host: &Rc<RefCell<NativeHost>>| {
        let (infos, dt_time) = {
            let mut nh = host.borrow_mut();
            nh.time += 1.0 / 60.0;
            (nh.infos(), nh.time)
        };
        h.input_mut().viewports = infos;
        h.input_mut().time = Some(dt_time);
        h.step();
        let mut nh = host.borrow_mut();
        for (&vp, vp_out) in &h.output().viewport_output {
            if vp_out.commands.contains(&egui::ViewportCommand::Focus) {
                nh.focused_cmds.push(vp);
            }
        }
    };

    for _ in 0..6 {
        step_native(&mut h, &host);
    }
    let child_vp = *host.borrow().windows.keys().next().expect("native floating viewport opened");
    let win_id = h.state().ui.document_windows.floating[0].0.id;
    let doc2 = h.state().session.documents()[1].doc.id;
    let space = craft::ui::canvas::ToolHost::shown_space(
        &h.ctx,
        crate::canvas::document_display::CanvasHost { idx: 1, window: Some(win_id), view: crate::state::ViewKey::first(doc2).view }.canvas_id(),
    )
    .expect("floating canvas rendered");
    let canvas = space.view.rect;

    // 1. Drop onto the floating window's canvas: places as a layer in doc-2.png and focuses the child viewport.
    let before = (layers(&h, 0), layers(&h, 1));
    host.borrow_mut().pointer.insert(child_vp, canvas.center());
    host.borrow_mut().events.entry(child_vp).or_default().push(egui::Event::PointerMoved(canvas.center()));
    for _ in 0..3 {
        host.borrow_mut().hovered.insert(child_vp, vec![egui::HoveredFile { path: Some(file.clone()), mime: "image/png".into() }]);
        step_native(&mut h, &host);
    }
    host.borrow_mut().hovered.remove(&child_vp);
    host.borrow_mut().events.entry(child_vp).or_default().push(egui::Event::PointerMoved(canvas.center()));
    host.borrow_mut().dropped.entry(child_vp).or_default().push(Arc::new(DroppedPath(file.clone())));
    let t = std::time::Instant::now();
    while layers(&h, 1) == before.1 && doc_names(&h).len() == 2 && t.elapsed() < std::time::Duration::from_secs(10) {
        step_native(&mut h, &host);
    }
    assert_eq!((layers(&h, 0), layers(&h, 1)), (before.0, before.1 + 1), "placed in floating document (docs={:?})", doc_names(&h));
    assert_eq!(doc_names(&h), vec!["doc-1.png".to_string(), "doc-2.png".to_string()], "canvas drop opens no new document");
    assert_eq!(h.state().session.active_index(), Some(1), "canvas drop activates floating document");
    assert!(host.borrow().focused_cmds.contains(&child_vp), "floating viewport received focus");

    // 2. Commit Free Transform, then drop onto the floating window's title bar (above the canvas): opens as a new document.
    crate::transform_tool::commit(h.state_mut());
    for _ in 0..2 {
        step_native(&mut h, &host);
    }
    let bar_point = egui::pos2(canvas.center().x, (canvas.min.y * 0.5).max(8.0));
    assert!(!canvas.contains(bar_point), "bar_point is above the canvas");
    host.borrow_mut().pointer.insert(child_vp, bar_point);
    host.borrow_mut().events.entry(child_vp).or_default().push(egui::Event::PointerMoved(bar_point));
    for _ in 0..3 {
        host.borrow_mut().hovered.insert(child_vp, vec![egui::HoveredFile { path: Some(second_file.clone()), mime: "image/png".into() }]);
        step_native(&mut h, &host);
    }
    host.borrow_mut().hovered.remove(&child_vp);
    host.borrow_mut().events.entry(child_vp).or_default().push(egui::Event::PointerMoved(bar_point));
    host.borrow_mut().dropped.entry(child_vp).or_default().push(Arc::new(DroppedPath(second_file.clone())));
    let t = std::time::Instant::now();
    while doc_names(&h).len() < 3 && t.elapsed() < std::time::Duration::from_secs(30) {
        step_native(&mut h, &host);
    }
    assert_eq!(doc_names(&h), vec!["doc-1.png".to_string(), "doc-2.png".to_string(), "other.png".to_string()], "title-bar drop opens a document");
    assert_eq!(layers(&h, 1), before.1 + 1, "title-bar drop does not place a layer");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_drop_on_an_inactive_floating_document_commits_the_previous_document_s_transform() {
    let (dir, file) = png_file("floating-transform-commit");
    let second_file = dir.join("second.png");
    std::fs::copy(&file, &second_file).unwrap();
    let mut h = harness(2);
    let ctx = h.ctx.clone();
    let floating_doc = serde_json::to_value(h.state().session.documents()[1].doc.id).unwrap();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.floatInWindow", json!({"document": floating_doc})).unwrap();
    h.run_steps(4);
    crate::menus::invoke(h.state_mut(), &ctx, "document.activate", json!({"document": 0})).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().session.active_index(), Some(0));

    let main_canvas = h.state().drop_canvas_rect.expect("main canvas is shown");
    let win_id = h.state().ui.document_windows.floating[0].0.id;
    let doc2 = h.state().session.documents()[1].doc.id;
    let host = crate::canvas::document_display::CanvasHost { idx: 1, window: Some(win_id), view: crate::state::ViewKey::first(doc2).view };
    let floating_canvas = craft::ui::canvas::ToolHost::shown_space(&ctx, host.canvas_id()).expect("floating canvas is shown").view.rect;

    let before = (layers(&h, 0), layers(&h, 1));
    drop_at(&mut h, &file, main_canvas.center());
    step_until(&mut h, |h| h.state().ui.transform.is_some());
    assert_eq!(layers(&h, 0), before.0 + 1, "first placement is open in doc 0");

    // Dropping a second file onto inactive floating doc 1 must commit doc 0's transform in doc 0
    // (preserving its placed layer) and place the second file in doc 1.
    drop_at(&mut h, &second_file, floating_canvas.center());
    step_until(&mut h, |h| layers(h, 1) > before.1);
    assert_eq!(h.state().session.active_index(), Some(1), "floating document became active");
    assert_eq!(layers(&h, 0), before.0 + 1, "previous document's placed layer was committed, not cancelled");
    assert_eq!(layers(&h, 1), before.1 + 1, "second file placed in floating document");
    assert_eq!(doc_names(&h), vec!["doc-1.png".to_string(), "doc-2.png".to_string()]);
    let _ = std::fs::remove_dir_all(&dir);
}
