//! #8461: View › Flip Horizontal mirrors the active view alone, so a document's normal and mirrored picture show side
//! by side; its check mark is the active view's.

use craft::ui::canvas::ToolHost;
use egui::vec2;
use egui_kittest::Harness;
use serde_json::json;

use super::super::document_windows::{activate_view, active_key, host_of, view_of, views_of};
use crate::PhotocraftApp;
use crate::state::ViewKey;
use crate::theme::AppTheme;

type App = Harness<'static, Box<PhotocraftApp>>;

const FLIP: &str = "view.flipHorizontal";

fn app_with_document() -> App {
    let mut h = Harness::builder().with_size(vec2(1400.0, 800.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300, "name": "W1"})).unwrap();
        app
    });
    h.run_steps(4);
    h
}

fn invoke(h: &mut App, id: &str) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, id, json!({})).unwrap();
    h.run_steps(4);
}

fn activate(h: &mut App, key: ViewKey) {
    activate_view(h.state_mut(), key);
    h.run_steps(4);
}

/// Whether the canvas of `key` drew its document mirrored in its last pass.
fn mirrored(h: &App, key: ViewKey) -> bool {
    let host = host_of(h.state(), key).expect("the view is shown");
    ToolHost::shown_space(h.state().ctx(), host.canvas_id()).expect("the canvas has drawn").view.flip_x
}

/// View › Flip Horizontal's check mark, from the menu model the app shows.
fn checked(h: &mut App) -> bool {
    let ctx = h.ctx.clone();
    let rows = crate::menus::model(h.state_mut(), &ctx).rows();
    crate::menus::row(rows, FLIP).and_then(|row| row.kind.checked()).expect("a check item")
}

#[test]
fn flip_horizontal_mirrors_only_the_active_one_of_two_views() {
    let mut h = app_with_document();
    invoke(&mut h, "window.arrange.newWindowForDocument");
    invoke(&mut h, "window.arrange.twoUpVertical");
    let active = active_key(h.state()).unwrap();
    let other = views_of(h.state(), active.doc).into_iter().find(|key| *key != active).expect("a second view");
    assert!(!mirrored(&h, active) && !mirrored(&h, other) && !checked(&mut h));

    invoke(&mut h, FLIP);
    assert!(mirrored(&h, active) && !mirrored(&h, other), "only the active view is mirrored");
    assert!(checked(&mut h));

    activate(&mut h, other);
    assert!(mirrored(&h, active) && !mirrored(&h, other), "each view keeps its own when the other is activated");
    assert!(!checked(&mut h), "the entry is unchecked in the view that is not mirrored");

    activate(&mut h, active);
    assert!(checked(&mut h));
    invoke(&mut h, FLIP);
    assert!(!mirrored(&h, active) && !mirrored(&h, other) && !checked(&mut h), "a second flip turns the view back");
}

/// The same in a floating window, and for two documents: the flip stays with the view it was chosen in.
#[test]
fn a_flip_stays_with_its_view_in_a_floating_window_and_with_its_document() {
    let mut h = app_with_document();
    let first = active_key(h.state()).unwrap();
    h.state_mut().run("file.new", json!({"width": 200, "height": 300, "name": "W2"})).unwrap();
    h.run_steps(4);
    let second = active_key(h.state()).unwrap();
    invoke(&mut h, "window.arrange.floatInWindow");
    invoke(&mut h, FLIP);
    assert!(mirrored(&h, second) && !mirrored(&h, first), "only the floating window's document is mirrored");
    invoke(&mut h, "window.arrange.newWindowForDocument");
    let new = active_key(h.state()).unwrap();
    assert!(new != second && !mirrored(&h, new) && !checked(&mut h), "a new window starts unmirrored");
    assert!(view_of(h.state(), second).expect("the view it came from is open").flip_horizontal, "the view it came from stays mirrored");
    activate(&mut h, first);
    assert!(!checked(&mut h));
    invoke(&mut h, "window.arrange.consolidateAllToTabs");
    activate(&mut h, second);
    assert!(mirrored(&h, second) && checked(&mut h), "the flip moved to the tab with its view");
}

/// `ui.window.open` (through `window.newWindowForDocument`) opens a drawn floating window that starts unmirrored
/// while the view it came from stays mirrored (#8461, #28877).
#[test]
fn a_window_opened_by_automation_is_drawn_unmirrored() {
    let mut h = app_with_document();
    let first = active_key(h.state()).unwrap();
    invoke(&mut h, FLIP);
    assert!(mirrored(&h, first) && checked(&mut h));
    invoke(&mut h, "window.newWindowForDocument");
    let new = active_key(h.state()).unwrap();
    assert!(new != first && !mirrored(&h, new) && !checked(&mut h), "the new window is drawn unmirrored and active");
    assert!(mirrored(&h, first), "the view it came from stays drawn mirrored");
}
