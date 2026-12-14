//! #24251: the web shell asks `dropped_on_canvas` where a drop lands and places the files in the active document. A
//! drop on a canvas showing another document activates that document first, as a desktop drop does
//! (`canvas::window_drop`), so the files go to the document they were dropped on.

use egui::vec2;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;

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
fn drop_at(h: &mut H, at: egui::Pos2) -> Vec<bool> {
    let ctx = h.ctx.clone();
    h.state_mut().services.cursor_pos = Some(Box::new(move |_: &egui::Context| Some(at)));
    h.state_mut().dropped_on_canvas(&ctx, &["photo.png".to_string()])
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
    assert_eq!(drop_at(&mut h, first.center()), [true], "a canvas drop places the image");
    assert_eq!(h.state().session.active_index(), Some(0), "the drop activates the pane's document, which the shell places in");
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
    assert_eq!(drop_at(&mut h, at), [true], "a canvas drop places the image");
    assert_eq!(h.state().session.active_index(), Some(0), "the drop activates the document the canvas shows");
}
