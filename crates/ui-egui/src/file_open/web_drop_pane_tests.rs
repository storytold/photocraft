//! #24251: the web shell asks `dropped_on_canvas` where a drop lands and places the files in the active document. A
//! drop on a canvas showing another document activates that document first, as a desktop drop does
//! (`canvas::window_drop`), so the files go to the document they were dropped on.

use egui::vec2;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::file_open::CanvasDropFate;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A real app window with two documents, the second active.
fn harness() -> H {
    let mut h = Harness::builder().with_size(vec2(1280.0, 800.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        for n in 1..=2 {
            app.run("file.new", json!({"width": 320, "height": 240, "name": format!("doc-{n}.png")})).unwrap();
        }
        app
    });
    h.run_steps(4);
    h
}

/// What `dropped_on_canvas` answers for one image dropped with the pointer at `at`.
fn drop_at(h: &mut H, at: egui::Pos2) -> Vec<CanvasDropFate> {
    let ctx = h.ctx.clone();
    h.state_mut().services.cursor_pos = Some(Box::new(move |_: &egui::Context| Some(at)));
    h.state_mut().dropped_on_canvas(&ctx, &["photo.png".to_string()], egui::Modifiers::NONE).0
}

#[test]
fn a_web_drop_on_another_arranged_pane_activates_that_pane_s_document() {
    let mut h = harness();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.tile", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().session.active_index(), Some(1), "the last new document is active");
    let app = h.state();
    let cells = crate::canvas::arranged_cells(app, app.last_canvas_rect).expect("two documents are tiled");
    let first = cells.iter().find(|(d, _)| *d == 0).expect("the first document has a pane").1;
    assert_eq!(drop_at(&mut h, first.center()), [CanvasDropFate::Place], "a canvas drop places the image");
    assert_eq!(h.state().session.active_index(), Some(0), "the drop activates the pane's document, which the shell places in");
}

/// Two views of one document have their own zoom: the drop is read with the view under the pointer.
#[test]
fn a_web_drop_on_another_view_of_the_document_activates_that_view() {
    let mut h = harness();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.newWindowForDocument", json!({})).unwrap();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.tile", json!({})).unwrap();
    h.run_steps(4);
    let app = h.state();
    let front = crate::canvas::document_windows::active_key(app).expect("a view is active");
    let cells = crate::canvas::document_area::arranged_view_cells(app, app.last_canvas_rect).expect("the views are tiled");
    let (host, _, cell) =
        cells.into_iter().find(|(host, d, _)| app.session.documents()[*d].doc.id == front.doc && host.view != front.view).expect("the document's other view");
    assert_eq!(drop_at(&mut h, cell.center()), [CanvasDropFate::Place]);
    let now = crate::canvas::document_windows::active_key(h.state()).unwrap();
    assert_eq!((now.doc, now.view), (front.doc, host.view), "the view under the pointer is active");
}

#[test]
fn a_web_drop_on_the_main_canvas_while_a_floating_document_is_active_activates_the_shown_document() {
    let mut h = harness();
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
    assert_eq!(drop_at(&mut h, at), [CanvasDropFate::Place], "a canvas drop places the image");
    assert_eq!(h.state().session.active_index(), Some(0), "the drop activates the document the canvas shows");
}

/// A drop on another pane applies the Free Transform still open in the document it leaves, and the file placed there
/// stays: the box is not taken for another document's and cancelled.
#[test]
fn a_web_drop_on_another_pane_keeps_the_file_placed_in_the_open_transform_of_the_active_one() {
    let mut h = harness();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.tile", json!({})).unwrap();
    h.run_steps(4);
    let png = {
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 4, "height": 4, "background": "white"})).unwrap();
        photocraft_io::export(&s.active().unwrap().doc, "p.png", &Default::default()).unwrap().bytes
    };
    let app = h.state_mut();
    let layers = app.session.active().unwrap().doc.layers.len();
    let doc = app.session.active().unwrap().doc.id;
    app.drop_places.push_back((doc, crate::file_open::DropPlace::Bytes("first.png".into(), png)));
    app.place_next_dropped(&ctx);
    assert!(app.ui.transform.is_some(), "the placed file is in Free Transform");
    assert_eq!(app.session.active().unwrap().doc.layers.len(), layers + 1);
    let cells = crate::canvas::arranged_cells(app, app.last_canvas_rect).expect("two documents are tiled");
    let first = cells.iter().find(|(d, _)| *d == 0).expect("the first document has a pane").1;
    assert_eq!(drop_at(&mut h, first.center()), [CanvasDropFate::Place]);
    let app = h.state();
    assert_eq!(app.session.active_index(), Some(0));
    assert_eq!(app.session.documents()[1].doc.layers.len(), layers + 1, "the file placed in the other pane stays");
    assert!(app.ui.transform.is_none(), "the open box was applied where it was made");
}

/// The tab strip, not the shell, opens files dropped on it, at the slot between two tabs: the shell asks first.
#[test]
fn a_web_drop_is_on_the_tab_strip_only_where_the_strip_shows() {
    let mut h = harness();
    let ctx = h.ctx.clone();
    let strip = h.state().dock_drop_rect.expect("the tab strip shows with two documents");
    let canvas = h.state().drop_canvas_rect.expect("the canvas shows");
    h.state_mut().services.cursor_pos = Some(Box::new(move |_: &egui::Context| Some(strip.center())));
    assert!(h.state_mut().dropped_on_tab_strip(&ctx), "a point of the strip");
    h.state_mut().services.cursor_pos = Some(Box::new(move |_: &egui::Context| Some(canvas.center())));
    assert!(!h.state_mut().dropped_on_tab_strip(&ctx), "a point of the canvas");
}

/// A drop over a frame carries that frame to the web shell, as a desktop drop fills it.
#[test]
fn a_web_drop_over_a_frame_carries_the_frame() {
    let mut h = harness();
    let frame = h.state_mut().run("layer.new.frame", json!({"x": 80, "y": 60, "width": 100, "height": 80})).unwrap()["layer"].as_u64().unwrap();
    h.run_steps(4);
    let ctx = h.ctx.clone();
    for (at, want) in [([130.0, 100.0], Some(crate::file_open::CanvasDropTarget::Frame(photocraft_doc::LayerId(frame)))), ([20.0, 200.0], None)] {
        let at = crate::canvas::testing::to_screen(h.state(), at);
        h.state_mut().services.cursor_pos = Some(Box::new(move |_: &egui::Context| Some(at)));
        assert_eq!(h.state_mut().dropped_on_canvas(&ctx, &["photo.png".to_string()], egui::Modifiers::NONE), (vec![CanvasDropFate::Place], want));
    }
}
