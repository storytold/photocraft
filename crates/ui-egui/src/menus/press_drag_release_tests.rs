//! #775, #21770, #27029: on Windows and Linux a menu title opens its menu on the press, so one press, drag and release
//! picks an item, in the menu or in a submenu, as an OS menu bar does. The whole app, with its own title bar and Windows' captions.

use craft::window::policy::{CaptionFamily, Captions, Decision, Desktop, DesktopKind, Frame};
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

fn windowed() -> H {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout: craft::window::Layout::default() });
        let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
        PhotocraftApp::setup_window(&cc.egui_ctx, crate::theme::AppTheme::pro(), Decision { frame, overridden: None, desktop }, None);
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        app
    });
    h.run_steps(8);
    h
}

fn button(h: &mut H, pos: Pos2, pressed: bool) {
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(2);
}

fn view_menu_open(h: &H) -> bool {
    h.query_by_role_and_label(Role::MenuItem, "Proof Setup").is_some()
}

#[test]
fn press_drag_release_runs_a_menu_item() {
    let mut h = windowed();
    let rulers = h.state().ui.extras.rulers;
    let title = h.get_by_label("View").rect().center();
    h.event(Event::PointerMoved(title));
    h.run_steps(1);
    button(&mut h, title, true);
    assert!(view_menu_open(&h), "the menu opens on the press");

    let item = h.get_by_role_and_label(Role::MenuItemCheckBox, "Rulers").rect().center();
    for k in 1..=8 {
        h.event(Event::PointerMoved(title + (item - title) * (k as f32 / 8.0)));
        h.run_steps(1);
    }
    button(&mut h, item, false);
    h.run_steps(2);
    assert_ne!(h.state().ui.extras.rulers, rulers, "releasing on Rulers ran it");
    assert!(!view_menu_open(&h), "and closed the menu");

    // A click on the title opens the menu and leaves it open; a click on the item then runs it.
    h.event(Event::PointerMoved(title));
    h.run_steps(1);
    button(&mut h, title, true);
    button(&mut h, title, false);
    h.run_steps(2);
    assert!(view_menu_open(&h), "a click leaves the menu open");
    let item = h.get_by_role_and_label(Role::MenuItemCheckBox, "Rulers").rect().center();
    h.event(Event::PointerMoved(item));
    h.run_steps(1);
    button(&mut h, item, true);
    button(&mut h, item, false);
    h.run_steps(2);
    assert_eq!(h.state().ui.extras.rulers, rulers, "clicking Rulers ran it again");
    assert!(!view_menu_open(&h), "and closed the menu");
}

#[test]
fn press_drag_release_runs_an_item_of_a_submenu() {
    let mut h = windowed();
    let edges = h.state().ui.view.show.layer_edges;
    let title = h.get_by_label("View").rect().center();
    h.event(Event::PointerMoved(title));
    h.run_steps(1);
    button(&mut h, title, true);

    let show = h.get_by_role_and_label(Role::MenuItem, "Show").rect().center();
    h.event(Event::PointerMoved(show));
    h.run_steps(3);
    let item = h.get_by_role_and_label(Role::MenuItemCheckBox, "Layer Edges").rect().center();
    h.event(Event::PointerMoved(item));
    h.run_steps(3);
    button(&mut h, item, false);
    h.run_steps(2);
    assert_ne!(h.state().ui.view.show.layer_edges, edges, "releasing on Layer Edges ran it once");
    assert!(!view_menu_open(&h), "and closed the menus");
}
