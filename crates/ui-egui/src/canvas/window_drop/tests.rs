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
fn a_file_dropped_while_pdf_presentation_is_open_joins_its_source_files() {
    let (dir, file) = png_file("pdfpres");
    let mut h = harness(0);
    crate::dialogs::pdf_presentation_ui::open(h.state_mut());
    h.run_steps(4);
    // The dialog is modal, and the framework refuses OS files on the layers below a modal unless the
    // target opts in: the drop must reach the window's target through it, on the dialog's own rect too.
    let middle = h.ctx.content_rect().center();
    drop_at(&mut h, &file, middle);
    h.run_steps(2);
    assert_eq!(h.state().session.documents().len(), 0, "the drop opens no document");
    let open = h
        .state()
        .framework
        .dialogs
        .open_dialogs()
        .into_iter()
        .find(|d| d.key.as_deref() == Some(crate::dialogs::pdf_presentation_ui::COMMAND))
        .expect("the dialog stays open");
    let listed: Vec<String> = h
        .state()
        .framework
        .dialogs
        .get_by_id::<craft::ui::patterns::form_dialogs::HostedParamDialog>(open.id)
        .expect("the dialog is a hosted form")
        .fields()
        .list("files")
        .map(|items| {
            items
                .iter()
                .filter_map(|v| match v {
                    craft::ui::patterns::form_dialogs::FieldValue::Text(path) => Some(path.clone()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(listed, vec![file.to_string_lossy().into_owned()], "the dropped file joined the Source Files list");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_second_drop_appends_without_losing_the_first() {
    let (dir, file) = png_file("pdfpres-two");
    let other_dir = std::env::temp_dir().join(format!("photocraft-window-drop-pdfpres-two-b-{}", std::process::id()));
    std::fs::create_dir_all(&other_dir).unwrap();
    let other = other_dir.join("second.png");
    std::fs::copy(&file, &other).unwrap();
    let mut h = harness(0);
    crate::dialogs::pdf_presentation_ui::open(h.state_mut());
    h.run_steps(4);
    let middle = h.ctx.content_rect().center();
    drop_at(&mut h, &file, middle);
    h.run_steps(2);
    drop_at(&mut h, &other, middle);
    h.run_steps(2);
    let open = h
        .state()
        .framework
        .dialogs
        .open_dialogs()
        .into_iter()
        .find(|d| d.key.as_deref() == Some(crate::dialogs::pdf_presentation_ui::COMMAND))
        .expect("the dialog stays open");
    let listed: Vec<String> = h
        .state()
        .framework
        .dialogs
        .get_by_id::<craft::ui::patterns::form_dialogs::HostedParamDialog>(open.id)
        .expect("the dialog is a hosted form")
        .fields()
        .list("files")
        .map(|items| {
            items
                .iter()
                .filter_map(|v| match v {
                    craft::ui::patterns::form_dialogs::FieldValue::Text(path) => Some(path.clone()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(
        listed,
        vec![file.to_string_lossy().into_owned(), other.to_string_lossy().into_owned()],
        "the second drop appends to the list the first one started, in the drop's order"
    );
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&other_dir);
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
        assert_eq!(places, [true]);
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
