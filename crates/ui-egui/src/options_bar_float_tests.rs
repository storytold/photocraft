//! The options bar floats and docks (#19792): a drag of its grip floats it anywhere but the top band, which docks it;
//! Lock Workspace keeps a docked bar docked; Reset Workspace docks it; the place is kept per workspace; and the
//! automation interface floats and docks it and reads its state in `ui.inspect`.

use egui::accesskit::Role;
use egui::{PointerButton, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::theme::AppTheme;

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness(document: bool) -> H {
    let mut h = Harness::builder().with_size(vec2(1200.0, 800.0)).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, AppTheme::studio());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        if document {
            app.run("file.new", json!({"width": 200, "height": 160, "background": "white"})).unwrap();
        }
        app
    });
    h.run_steps(5);
    h
}

fn invoke(app: &mut PhotocraftApp, id: &str, params: Value) -> Result<Value, String> {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, params)
}

fn floating(app: &PhotocraftApp) -> bool {
    crate::workspace_ui::options_place(app).floating
}

fn grip(h: &H) -> Option<Rect> {
    h.query_by_role_and_label(Role::Button, "Move options bar").map(|node| node.rect())
}

/// The docked options bar's region.
fn options_region(h: &H) -> Rect {
    h.query_all_by_role_and_label(Role::Group, "Options").next().expect("the shell's options region").rect()
}

fn pointer(h: &mut H, at: Pos2, pressed: Option<bool>) {
    h.event(egui::Event::PointerMoved(at));
    if let Some(pressed) = pressed {
        h.event(egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
    }
    h.run_steps(1);
}

/// Presses the grip, drags it past the slop to `to` and releases there.
fn drag_grip(h: &mut H, to: Pos2) {
    let from = grip(h).expect("the options bar shows its grip").center();
    pointer(h, from, None);
    pointer(h, from, Some(true));
    pointer(h, from + vec2(0.0, 24.0), None);
    pointer(h, to, None);
    pointer(h, to, Some(false));
    h.run_steps(4);
}

#[test]
fn a_grip_drop_in_the_bottom_band_floats_the_bar_and_one_in_the_top_band_docks_it() {
    let mut h = harness(true);
    assert!(!floating(h.state()), "the bar starts docked");
    let bar = options_region(&h);
    let bottom = h.query_by_role_and_label(Role::Group, "Status").map_or(800.0, |status| status.rect().top());

    // Just above the window's bottom edge, inside the band where a bottom dock would take it.
    drag_grip(&mut h, Pos2::new(bar.center().x, bottom - 4.0));
    assert!(floating(h.state()), "a release in the bottom band floats the bar instead of docking it there");
    let inspected = crate::control::inspect(h.state(), &h.ctx.clone());
    assert_eq!(inspected["optionsBar"]["floating"], json!(true));

    // The band under the menu bar, where the docked bar was, docks it again.
    drag_grip(&mut h, Pos2::new(bar.center().x, bar.top() + 4.0));
    assert!(!floating(h.state()), "a release in the top band docks the bar");
}

#[test]
fn lock_workspace_keeps_a_docked_bar_docked() {
    let mut h = harness(true);
    invoke(h.state_mut(), "workspace.lock", json!({})).unwrap();
    assert!(h.state().workspaces.set.locked);
    h.run_steps(3);
    let bar = options_region(&h);
    drag_grip(&mut h, Pos2::new(bar.center().x, 400.0));
    assert!(!floating(h.state()), "under Lock Workspace the grip does not pull the bar out");
    assert!(invoke(h.state_mut(), "window.optionsBar.float", json!({"x": 100, "y": 100})).is_err(), "nor does the command");
    assert!(!floating(h.state()));
}

#[test]
fn reset_workspace_docks_a_floating_bar() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    invoke(&mut app, "window.optionsBar.float", json!({"x": 120, "y": 200})).unwrap();
    assert!(floating(&app));
    invoke(&mut app, "workspace.reset", json!({})).unwrap();
    assert!(!floating(&app), "Reset Workspace docks the bar");
}

#[test]
fn the_commands_float_and_dock_the_bar_per_workspace_without_a_window() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let ctx = app.ctx().clone();
    let state = |app: &PhotocraftApp| crate::control::inspect(app, &ctx)["optionsBar"].clone();
    assert_eq!(state(&app)["floating"], json!(false));

    let reply = invoke(&mut app, "window.optionsBar.float", json!({"x": 120, "y": 200})).unwrap();
    assert_eq!(reply["floating"], json!(true));
    assert_eq!(state(&app)["floating"], json!(true));
    assert_eq!(state(&app)["at"], json!([120.0, 200.0]), "inspect reports where the bar floats");

    // Another workspace has its own docked bar; going back finds the bar floating where it was.
    invoke(&mut app, "window.workspace.painting", json!({})).unwrap();
    assert_eq!(state(&app)["floating"], json!(false));
    invoke(&mut app, "window.workspace.essentials", json!({})).unwrap();
    assert_eq!(state(&app)["at"], json!([120.0, 200.0]));

    // Lock Workspace blocks only undocking: a floating bar still docks.
    invoke(&mut app, "workspace.lock", json!({})).unwrap();
    invoke(&mut app, "window.optionsBar.dock", json!({})).unwrap();
    assert_eq!(state(&app)["floating"], json!(false));
}

#[test]
fn a_floating_bar_stays_over_the_home_screen() {
    let mut h = harness(false);
    assert!(h.state_mut().home_screen_up());
    assert!(grip(&h).is_none(), "the docked bar hides behind Home");
    invoke(h.state_mut(), "window.optionsBar.float", json!({"x": 80, "y": 80})).unwrap();
    h.run_steps(4);
    assert!(grip(&h).is_some(), "a floating bar shows over Home");
}
