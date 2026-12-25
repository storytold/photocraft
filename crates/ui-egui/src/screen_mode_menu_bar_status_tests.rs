//! Full Screen Mode With Menu Bar shows no status bar and no scroll bars (#31565): the real app window and the real
//! `view.screenMode.*` commands, read from the accessibility tree.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn app_window(documents: usize) -> AppHarness {
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        for _ in 0..documents {
            app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        }
        app
    });
    h.run_steps(8);
    h
}

fn invoke(h: &mut AppHarness, id: &str) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, id, json!({})).unwrap();
    h.run_steps(6);
}

/// How many status bars (by their zoom fields) and scroll bars of the canvas the window shows.
fn bars(h: &AppHarness) -> (usize, usize) {
    let scroll = |label| h.query_all_by_role_and_label(Role::ScrollBar, label).count();
    (h.query_all_by_label("Zoom").count(), scroll("Horizontal scroll bar") + scroll("Vertical scroll bar"))
}

/// The menu bar, the options bar, the toolbar and the panel dock.
fn kept(h: &AppHarness) -> [bool; 4] {
    let has = |label| h.query_all_by_label_contains(label).next().is_some();
    [has("File"), has("Auto-Select"), has("Move Tool"), has("Create a new layer")]
}

#[test]
fn full_screen_with_menu_bar_hides_the_status_bar_and_the_scroll_bars_until_standard() {
    let mut h = app_window(1);
    let standard = bars(&h);
    assert_eq!(standard, (1, 2), "Standard shows the status bar and both scroll bars");
    assert_eq!(kept(&h), [true; 4]);
    let status = h.get_by_role_and_label(Role::Group, "Status").rect();
    let canvas = h.state().last_canvas_rect;

    invoke(&mut h, "view.screenMode.fullScreenWithMenuBar");
    assert_eq!(bars(&h), (0, 0));
    assert_eq!(kept(&h), [true; 4], "the menu bar, the options bar, the toolbar and the panels stay");
    assert!((h.state().last_canvas_rect.bottom() - status.bottom()).abs() <= 1.0, "the canvas takes the status bar's room");

    invoke(&mut h, "view.screenMode.standard");
    assert_eq!(bars(&h), standard);
    assert_eq!(h.state().last_canvas_rect, canvas);
}

#[test]
fn a_status_bar_switched_off_stays_off_after_full_screen_with_menu_bar() {
    let mut h = app_window(1);
    h.state_mut().ui.panels.status_bar = false;
    h.run_steps(6);
    for mode in ["fullScreenWithMenuBar", "standard"] {
        invoke(&mut h, &format!("view.screenMode.{mode}"));
        assert_eq!(bars(&h).0, 0, "{mode}");
    }
    assert_eq!(bars(&h).1, 2, "the scroll bars return");
}

#[test]
fn arranged_documents_show_no_status_or_scroll_bars_in_full_screen_with_menu_bar() {
    let mut h = app_window(2);
    invoke(&mut h, "window.arrange.tileAllVertically");
    let standard = bars(&h);
    assert!(standard.0 >= 2 && standard.1 >= 4, "each pane has its own bars: {standard:?}");
    invoke(&mut h, "view.screenMode.fullScreenWithMenuBar");
    assert_eq!(bars(&h), (0, 0));
    invoke(&mut h, "view.screenMode.standard");
    assert_eq!(bars(&h), standard);
}
