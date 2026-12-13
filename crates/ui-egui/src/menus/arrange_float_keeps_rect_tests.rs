use serde_json::json;

use crate::{PhotocraftApp, Services};

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    for (width, height) in [(3000, 2000), (2000, 1500)] {
        app.run("file.new", json!({"width": width, "height": height})).unwrap();
    }
    app.sync_views();
    app.last_canvas_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0));
    app
}

fn invoke(app: &mut PhotocraftApp, params: serde_json::Value) -> serde_json::Value {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "window.arrange.floatInWindow", params).unwrap()
}

/// #23876: the menu's parameterless Float in Window went through the shared arrange code, which replaced the rect of a
/// window holding only the active document with the next cascade slot.
#[test]
fn the_menu_float_keeps_a_window_the_user_moved_and_resized() {
    let mut app = app();
    let doc = app.session.active().unwrap().doc.id;
    let first = invoke(&mut app, json!({}));
    let window = first["window"].as_u64().expect("the reply names the window");
    let user = egui::Rect::from_min_size(egui::pos2(420.0, 130.0), egui::vec2(640.0, 480.0));
    app.ui.document_windows.floating.last_mut().unwrap().1 = user;
    let again = invoke(&mut app, json!({}));
    assert_eq!(again, json!({"window": window}), "the same window");
    assert_eq!(app.ui.document_windows.floating.len(), 1);
    assert_eq!(app.ui.document_windows.floating[0].0.documents, vec![doc]);
    assert_eq!(app.ui.document_windows.floating[0].1, user, "the window keeps the place and size the user gave it");
}

/// Without a position, a document already alone in a floating window keeps the whole window rect, not just its corner.
#[test]
fn float_in_window_with_the_document_keeps_the_users_rect() {
    let mut app = app();
    let doc = app.session.active().unwrap().doc.id;
    invoke(&mut app, json!({"document": doc.0}));
    let user = egui::Rect::from_min_size(egui::pos2(120.0, 80.0), egui::vec2(800.0, 600.0));
    app.ui.document_windows.floating[0].1 = user;
    invoke(&mut app, json!({"document": doc.0}));
    assert_eq!(app.ui.document_windows.floating[0].1, user);
}

/// A docked document still floats into the next cascade slot at half the document area.
#[test]
fn the_menu_float_still_puts_a_docked_document_in_the_next_slot() {
    let mut app = app();
    let doc = app.session.active().unwrap().doc.id;
    let space = super::space(&app);
    let slot = craft::behavior::placement::cascade_rects(space.area, space.size, 1, space.step).pop().unwrap();
    invoke(&mut app, json!({}));
    let (group, rect) = &app.ui.document_windows.floating[0];
    assert_eq!(group.documents, vec![doc]);
    assert_eq!(*rect, slot);
}
