//! #28525: after a visit to another document the Eraser's Shift+click erases a lone dab, not a line
//! from the point erased before the visit.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

const FIRST: [f64; 2] = [60.75, 60.75];
const SECOND: [f64; 2] = [160.75, 60.75];
const THIRD: [f64; 2] = [260.75, 60.75];

fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 320, "height": 120, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 16, "hardness": 1.0}})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#ffffff"})).unwrap();
    app.session.tools.brush.smoothing.amount = 0.0;
    app.ui.tool = tool;
    app.sync_views();
    testing::shown(&mut app);
    let scale = app.canvas_ppp();
    let view = &mut app.ui.views[0];
    view.zoom = scale;
    view.clear_pending();
    app
}

/// Whether the red layer is still red at column `x` of the row the clicks are on.
fn untouched(app: &PhotocraftApp, x: i32) -> bool {
    let st = app.session.active().unwrap();
    let [r, g, _, a] = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, 60);
    a > 0.9 && r > g + 0.5
}

fn line(app: &PhotocraftApp, from: [f64; 2], to: [f64; 2]) -> bool {
    (from[0] as i32 + 12..to[0] as i32 - 12).all(|x| !untouched(app, x))
}

fn no_line(app: &PhotocraftApp, from: [f64; 2], to: [f64; 2]) -> bool {
    (from[0] as i32 + 12..to[0] as i32 - 12).all(|x| untouched(app, x))
}

/// Opens another document and comes back, by closing it or by switching to the first one.
fn visit(app: &mut PhotocraftApp, close: bool) {
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    if close {
        app.run("file.close", json!({})).unwrap();
    } else {
        let ctx = app.ctx().clone();
        crate::menus::invoke(app, &ctx, "window.nextDocument", json!({})).unwrap();
    }
    assert_eq!(app.session.active().unwrap().doc.size.width, 320, "the first document is active again");
}

#[test]
fn the_eraser_forgets_its_point_and_starts_again_from_the_next_dab() {
    for close in [true, false] {
        let mut app = app(Tool::Eraser);
        testing::click(&mut app, FIRST, Modifiers::NONE);
        visit(&mut app, close);
        testing::click(&mut app, SECOND, Modifiers::SHIFT);
        assert!(!untouched(&app, 160), "closed: {close}: the dab at the click");
        assert!(no_line(&app, FIRST, SECOND), "closed: {close}: and no line to it");
        testing::click(&mut app, THIRD, Modifiers::SHIFT);
        assert!(line(&app, SECOND, THIRD), "closed: {close}: the next line starts at that dab");
    }
}

/// A save that ends while another document is in front makes its own document active for a moment.
#[test]
fn a_save_of_another_document_is_no_visit() {
    let mut app = app(Tool::Eraser);
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    let other = app.active_doc_id().unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "window.nextDocument", json!({})).unwrap();
    testing::click(&mut app, FIRST, Modifiers::NONE);
    app.with_document(other, |app| {
        app.saved(other, 1, "other.psd", &[], false);
        Ok(())
    })
    .unwrap();
    testing::click(&mut app, SECOND, Modifiers::SHIFT);
    assert!(line(&app, FIRST, SECOND));
}

#[test]
fn without_a_visit_and_with_the_brush_the_line_stays() {
    for (tool, visits) in [(Tool::Eraser, false), (Tool::Brush, true)] {
        let mut app = app(tool);
        testing::click(&mut app, FIRST, Modifiers::NONE);
        if visits {
            visit(&mut app, true);
        }
        testing::click(&mut app, SECOND, Modifiers::SHIFT);
        assert!(line(&app, FIRST, SECOND), "{tool:?}, visits: {visits}");
    }
}
