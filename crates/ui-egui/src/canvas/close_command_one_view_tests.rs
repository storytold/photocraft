//! #28425: Ctrl+W and File > Close on one of two views of a document close that view only and ask nothing; the
//! document's last view closes the document through the unsaved-changes question.

use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use serde_json::json;

use super::super::document_windows::{front_key, views_of};
use super::super::tabs::main_canvas_key;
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

/// As tabs, as panes and with the active view in a floating window, by the shortcut and by the menu command.
#[test]
fn close_takes_only_the_active_view_and_the_last_view_asks() {
    for layout in ["tabs", "window.arrange.twoUpVertical", "window.arrange.floatInWindow"] {
        for close in [ctrl_w as fn(&mut App), file_close] {
            let (mut h, first, second) = two_views(true);
            if layout != "tabs" {
                invoke(&mut h, layout);
            }
            assert_eq!(front_key(h.state(), 0), Some(second), "{layout}");

            close(&mut h);
            let app = h.state();
            assert!(app.discard.is_none(), "{layout}: closing one of two views asks nothing");
            assert_eq!(app.session.documents().len(), 1, "{layout}: the document stays open");
            assert!(app.session.documents()[0].is_dirty(), "{layout}: with its changes");
            assert_eq!(views_of(app, first.doc), [first], "{layout}: only the active view closed");
            assert_eq!(main_canvas_key(app), Some(first), "{layout}: the other view shows in the main window");
            assert!(pane_views(app, app.last_canvas_rect).is_none(), "{layout}: and fills the document area");
            assert!(app.ui.document_windows.floating.is_empty(), "{layout}: the closed view leaves no window");

            close(&mut h);
            assert!(h.state().discard.is_some(), "{layout}: the last view's close asks about the changes");
            assert_eq!(h.state().session.documents().len(), 1);
        }
    }
}

#[test]
fn an_unchanged_document_closes_with_its_last_view() {
    let (mut h, first, _) = two_views(false);
    ctrl_w(&mut h);
    assert_eq!(views_of(h.state(), first.doc), [first]);
    ctrl_w(&mut h);
    assert!(h.state().session.documents().is_empty());
}

/// A pending Perspective Crop keeps both views against the command, as against the tab's close button, and asks nothing.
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
    let app = h.state();
    assert!(app.framework.dialogs.open_dialogs().is_empty(), "no crop question");
    assert_eq!(views_of(app, first.doc), [first, second]);
    assert!(crate::perspective_crop_ui::quad(app).is_some());
}

/// A close that names its document, or says what to do with its changes, is about the document, not a view.
#[test]
fn a_close_that_names_the_document_closes_every_view() {
    for params in [json!({"document": 0}), json!({"save": false})] {
        let (mut h, ..) = two_views(false);
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, "file.close", params.clone()).unwrap();
        h.run_steps(4);
        assert!(h.state().session.documents().is_empty(), "{params}");
    }
}

/// A floating window of tabs stays when the active view in it closes, and the document it shows then is the active
/// one, so a second Ctrl+W there does not reach into the main window.
#[test]
fn a_window_of_tabs_activates_the_tab_it_shows_next() {
    let (mut h, first, second) = two_views(true);
    invoke(&mut h, "window.arrange.floatInWindow");
    h.state_mut().run("file.new", json!({"width": 200, "height": 100, "name": "W2"})).unwrap();
    h.run_steps(4);
    let w2 = ViewKey::first(h.state().session.active().unwrap().doc.id);
    assert_eq!(h.state().ui.document_windows.floating[0].0.documents, [second, w2]);
    super::super::document_windows::activate_view(h.state_mut(), second);
    h.run_steps(4);

    file_close(&mut h);
    let app = h.state();
    assert_eq!(views_of(app, first.doc), [first]);
    assert_eq!(app.ui.document_windows.floating[0].0.documents, [w2]);
    assert_eq!(app.session.active().unwrap().doc.id, w2.doc);
}

/// W1 in two views and W2, all three in one floating window with W1's second view active and a red rectangle on its
/// layer, and Free Transform open with its box moved 50 px right.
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
/// its own document first, not left to the switch, which drops a refused one.
#[test]
fn a_close_that_hands_over_to_another_document_applies_the_transform_first() {
    let (mut h, first, _, w2) = window_with_open_transform();
    file_close(&mut h);
    let app = h.state();
    assert!(app.ui.transform.is_none(), "the box closed");
    assert_eq!(views_of(app, first.doc), [first]);
    assert_eq!(app.session.active().unwrap().doc.id, w2.doc);
    let top = app.session.documents()[0].doc.layers.last().unwrap();
    assert_eq!(top.surface().unwrap().content_bounds(), photocraft_geom::Rect::new(150, 140, 250, 200), "the move was applied");
}

/// A transform the engine refuses keeps both views and the box, with the reason in the status line.
#[test]
fn a_close_keeps_both_views_when_the_transform_is_refused() {
    let (mut h, first, second, _) = window_with_open_transform();
    let t = h.state_mut().ui.transform.as_mut().unwrap();
    t.edit_box(|b| b.quad = [[0.0, 0.0], [4.0e6, 0.0], [4.0e6, 4.0e6], [0.0, 4.0e6]].map(|[x, y]: [f64; 2]| (x, y).into()));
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
}

/// A control client's Close did not authorize applying the transform: it is refused with the box untouched, and the
/// client's own apply, then Close, goes through.
#[test]
fn a_control_close_does_not_apply_the_transform_itself() {
    let (mut h, first, second, w2) = window_with_open_transform();
    let ctx = h.ctx.clone();
    h.state_mut().control_invoked = true;
    let refused = crate::menus::invoke(h.state_mut(), &ctx, "file.close", json!({}));
    h.state_mut().control_invoked = false;
    assert!(refused.is_err(), "{refused:?}");
    h.run_steps(4);
    let app = h.state();
    assert!(app.ui.transform.is_some(), "the box is untouched");
    assert_eq!(views_of(app, first.doc), [first, second]);

    crate::transform_tool::commit(h.state_mut());
    h.run_steps(4);
    file_close(&mut h);
    let app = h.state();
    assert_eq!(views_of(app, first.doc), [first]);
    assert_eq!(app.session.active().unwrap().doc.id, w2.doc);
}

/// An unchanged box on a smart object adds a history step when applied, so a control client's Close is refused for it
/// too and leaves the box open.
#[test]
fn a_control_close_does_not_apply_an_unchanged_smart_object_box() {
    let (mut h, first, second, _) = window_with_open_transform();
    crate::transform_tool::cancel(h.state_mut());
    h.state_mut().run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    invoke(&mut h, "edit.freeTransform");
    assert!(h.state().ui.transform.as_ref().is_some_and(|t| t.untouched()));

    let ctx = h.ctx.clone();
    h.state_mut().control_invoked = true;
    let refused = crate::menus::invoke(h.state_mut(), &ctx, "file.close", json!({}));
    h.state_mut().control_invoked = false;
    assert!(refused.is_err(), "{refused:?}");
    h.run_steps(4);
    let app = h.state();
    assert!(app.ui.transform.is_some(), "the box stays open");
    assert_eq!(views_of(app, first.doc), [first, second], "both views stay");
}
