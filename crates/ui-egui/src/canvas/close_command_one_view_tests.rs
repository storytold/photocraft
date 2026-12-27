//! #28425: Ctrl+W and File > Close on one of two views of a document close that view only and ask nothing; the
//! document's last view closes the document through the unsaved-changes question.

use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use serde_json::json;

use super::super::document_windows::{front_key, views_of};
use super::super::tabs::{main_canvas_key, tab_item};
use super::pane_views;
use crate::PhotocraftApp;
use crate::state::ViewKey;
use crate::theme::AppTheme;

type App = Harness<'static, Box<PhotocraftApp>>;

fn invoke(h: &mut App, id: &str) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, id, json!({})).unwrap();
    h.run_steps(4);
}

fn ctrl_w(h: &mut App) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::W);
    h.run_steps(4);
}

fn file_close(h: &mut App) {
    invoke(h, "file.close");
}

/// The document W1 in two views, the second one active, changed when `changed`.
fn two_views(changed: bool) -> (App, ViewKey, ViewKey) {
    let mut h = Harness::builder().with_size(vec2(1600.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300, "name": "W1"})).unwrap();
        if changed {
            app.run("layer.new.layer", json!({})).unwrap();
        }
        app
    });
    h.run_steps(4);
    invoke(&mut h, "window.arrange.newWindowForDocument");
    let first = ViewKey::first(h.state().session.documents()[0].doc.id);
    let second = front_key(h.state(), 0).unwrap();
    assert_ne!(first, second);
    assert_eq!(h.state().session.documents()[0].is_dirty(), changed);
    (h, first, second)
}

/// As tabs and with the active view in a floating window by the shortcut, as panes by the menu command; the last view by
/// both.
#[test]
fn close_takes_only_the_active_view_and_the_last_view_asks() {
    let (mut h, first, _) = two_views(true);
    for (layout, close) in [("tabs", ctrl_w as fn(&mut App)), ("window.arrange.floatInWindow", ctrl_w), ("window.arrange.twoUpVertical", file_close)] {
        if layout != "tabs" {
            invoke(&mut h, "window.arrange.newWindowForDocument");
            invoke(&mut h, layout);
        }
        assert_eq!(views_of(h.state(), first.doc).len(), 2, "{layout}");
        assert_ne!(front_key(h.state(), 0), Some(first), "{layout}: the new view is active");
        let app = h.state();
        assert_eq!(app.ui.document_windows.floating.len(), usize::from(layout == "window.arrange.floatInWindow"), "{layout}: windows");
        assert_eq!(pane_views(app, app.last_canvas_rect).is_some(), layout == "window.arrange.twoUpVertical", "{layout}: panes");

        close(&mut h);
        let app = h.state();
        assert!(app.discard.is_none(), "{layout}: closing one of two views asks nothing");
        assert_eq!(app.session.documents().len(), 1, "{layout}: the document stays open");
        assert!(app.session.documents()[0].is_dirty(), "{layout}: with its changes");
        assert_eq!(views_of(app, first.doc), [first], "{layout}: only the active view closed");
        assert_eq!(main_canvas_key(app), Some(first), "{layout}: the other view shows in the main window");
        assert!(pane_views(app, app.last_canvas_rect).is_none(), "{layout}: and fills the document area");
        assert!(app.ui.document_windows.floating.is_empty(), "{layout}: the closed view leaves no window");
    }

    for (close, what) in [(ctrl_w as fn(&mut App), "Ctrl+W"), (file_close, "File > Close")] {
        close(&mut h);
        assert!(h.state().discard.is_some(), "{what} on the last view asks about the changes");
        assert_eq!(h.state().session.documents().len(), 1, "{what}");
        h.state_mut().discard = None;
        h.run_steps(2);
    }
}

/// A pending Perspective Crop keeps both views against the command and the tab menu's Close (review of #17781), and
/// asks nothing. Without the quad the tab menu closes its view alone.
#[test]
fn a_pending_perspective_crop_keeps_both_views() {
    let (mut h, first, second) = two_views(true);
    let app = h.state_mut();
    app.ui.tool = crate::Tool::PerspectiveCrop;
    let quad = [[40.0, 30.0], [360.0, 30.0], [360.0, 270.0], [40.0, 270.0]].map(|[x, y]| craft::behavior::kurbo::Point::new(x, y));
    app.canvas_tools.perspective.tool.set(Some(quad));
    h.run_steps(4);

    ctrl_w(&mut h);
    assert!(h.state().ui.status_error, "the shortcut says why nothing closed");
    let ctx = h.ctx.clone();
    assert!(crate::menus::invoke(h.state_mut(), &ctx, "file.close", json!({})).is_err());
    h.run_steps(4);
    assert_eq!(views_of(h.state(), first.doc), [first, second], "the command");
    tab_item(h.state_mut(), &ctx, first, "file.close", json!({"document": 0}));
    h.run_steps(2);
    let app = h.state();
    assert!(app.framework.dialogs.open_dialogs().is_empty(), "no crop question");
    assert!(app.discard.is_none());
    assert_eq!(views_of(app, first.doc), [first, second], "the tab menu");
    assert!(crate::perspective_crop_ui::quad(app).is_some());

    crate::perspective_crop_ui::cancel(h.state_mut());
    h.run_steps(2);
    tab_item(h.state_mut(), &ctx, first, "file.close", json!({"document": 0}));
    h.run_steps(2);
    assert_eq!(views_of(h.state(), first.doc), [second], "without a quad the view closes alone");
    assert_eq!(h.state().session.documents().len(), 1);
}

/// A plain close of an unchanged document takes one view at a time and closes the document with its last view without a
/// question. A close that names its document, or says what to do with its changes, is about the document, not a view.
#[test]
fn a_close_that_names_the_document_closes_every_view() {
    let (mut h, first, _) = two_views(false);
    ctrl_w(&mut h);
    assert_eq!(views_of(h.state(), first.doc), [first]);
    ctrl_w(&mut h);
    assert!(h.state().discard.is_none());
    assert!(h.state().session.documents().is_empty(), "a plain close of an unchanged last view closes the document without a question");
    for params in [json!({"document": 0}), json!({"save": false})] {
        if h.state().session.documents().is_empty() {
            h.state_mut().run("file.new", json!({"width": 400, "height": 300, "name": "W1"})).unwrap();
            h.run_steps(4);
            invoke(&mut h, "window.arrange.newWindowForDocument");
        }
        let doc = h.state().session.documents()[0].doc.id;
        assert_eq!(views_of(h.state(), doc).len(), 2);
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, "file.close", params.clone()).unwrap();
        h.run_steps(4);
        assert!(h.state().session.documents().is_empty(), "{params}");
    }
}

/// W1 with one view in the main window and its second one, active, in a floating window with W2; a red rectangle on
/// W1's layer, and Free Transform open with its box moved 50 px right and 40 px down.
fn window_with_open_transform() -> (App, ViewKey, ViewKey, ViewKey) {
    let (mut h, first, second) = two_views(true);
    invoke(&mut h, "window.arrange.floatInWindow");
    h.state_mut().run("file.new", json!({"width": 200, "height": 100, "name": "W2"})).unwrap();
    h.run_steps(4);
    let w2 = ViewKey::first(h.state().session.active().unwrap().doc.id);
    super::super::document_windows::activate_view(h.state_mut(), second);
    h.run_steps(4);
    let app = h.state_mut();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 60})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    invoke(&mut h, "edit.freeTransform");
    let t = h.state_mut().ui.transform.as_mut().expect("Free Transform is open");
    t.edit_box(|b| *b = b.moved((50.0, 40.0).into()));
    h.run_steps(2);
    (h, first, second, w2)
}

/// The window's next tab shows another document, which the close makes active: the open Free Transform is applied in
/// its own document first, not left to the switch, which drops a refused one. A transform the engine refuses keeps both
/// views and the box, with the reason in the status line.
#[test]
fn a_close_that_hands_over_to_another_document_applies_the_transform_first() {
    let (mut h, first, second, w2) = window_with_open_transform();
    let mut moved = None;
    h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| {
        moved = Some(b.quad);
        b.quad = [[0.0, 0.0], [4.0e6, 0.0], [4.0e6, 4.0e6], [0.0, 4.0e6]].map(|[x, y]: [f64; 2]| (x, y).into());
    });
    h.run_steps(2);
    ctrl_w(&mut h);
    assert!(h.state().ui.status_error, "the shortcut says why nothing closed");
    let ctx = h.ctx.clone();
    assert!(crate::menus::invoke(h.state_mut(), &ctx, "file.close", json!({})).is_err(), "the refusal is an error, not a reply that closed nothing");
    h.run_steps(4);
    let app = h.state();
    assert!(app.ui.transform.is_some(), "the box stays open");
    assert_eq!(views_of(app, first.doc), [first, second], "both views stay");
    assert_eq!(app.session.active().unwrap().doc.id, first.doc, "this document stays active");
    assert!(app.discard.is_none());

    h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| b.quad = moved.unwrap());
    h.run_steps(2);
    file_close(&mut h);
    let app = h.state();
    assert!(app.ui.transform.is_none(), "the box closed");
    assert_eq!(views_of(app, first.doc), [first]);
    assert_eq!(app.ui.document_windows.floating[0].0.documents, [w2], "the window stays with its other tab");
    assert_eq!(app.session.active().unwrap().doc.id, w2.doc);
    let top = app.session.documents()[0].doc.layers.last().unwrap();
    assert_eq!(top.surface().unwrap().content_bounds(), photocraft_geom::Rect::new(150, 140, 250, 200), "the move was applied");
}

/// File > Close as a control client's command.
fn control_close(h: &mut App) -> Result<serde_json::Value, String> {
    let ctx = h.ctx.clone();
    h.state_mut().control_invoked = true;
    let out = crate::menus::invoke(h.state_mut(), &ctx, "file.close", json!({}));
    h.state_mut().control_invoked = false;
    h.run_steps(4);
    out
}

/// A control client's Close did not authorize applying the transform: it is refused with the box untouched. An
/// unchanged box on a smart object counts too, as applying it adds a history step. Without a box the Close goes through.
#[test]
fn a_control_close_does_not_apply_the_transform_itself() {
    let (mut h, first, second, w2) = window_with_open_transform();
    let refused = |h: &mut App, what: &str| {
        let quad = h.state().ui.transform.as_ref().unwrap().quad_array();
        let history = |h: &App| (h.state().session.documents()[0].revision, h.state().session.documents()[0].history.generation());
        let before = history(h);
        let refused = control_close(h);
        assert!(refused.is_err(), "{what}: {refused:?}");
        assert_eq!(h.state().ui.transform.as_ref().map(|t| t.quad_array()), Some(quad), "{what}: the box stays as it was");
        assert_eq!(history(h), before, "{what}: no history step");
        assert_eq!(views_of(h.state(), first.doc), [first, second], "{what}: both views stay");
    };
    refused(&mut h, "a moved box");

    crate::transform_tool::cancel(h.state_mut());
    h.state_mut().run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    invoke(&mut h, "edit.freeTransform");
    assert!(h.state().ui.transform.as_ref().is_some_and(|t| t.untouched()));
    refused(&mut h, "an unchanged box on a smart object");

    crate::transform_tool::cancel(h.state_mut());
    h.run_steps(4);
    control_close(&mut h).expect("without a box the Close goes through");
    let app = h.state();
    assert_eq!(views_of(app, first.doc), [first]);
    assert_eq!(app.session.active().unwrap().doc.id, w2.doc);
}
