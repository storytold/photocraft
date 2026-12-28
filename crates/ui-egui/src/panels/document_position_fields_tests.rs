//! #30118: the Canvas section's X and Y are greyed in a document without artboards: they show 0, are reported as
//! unavailable and Tab passes them. W and H stay editable where they were.

use egui::accesskit::Role;
use egui::{Key, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::json;

use super::properties;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The Document page of an 800 × 600 px document, with its Background layer active or no layer selected.
fn harness(selected: bool, artboard: bool) -> H {
    harness_in(selected, artboard, photocraft_engine::prefs::Unit::Pixels)
}

fn harness_in(selected: bool, artboard: bool, ruler: photocraft_engine::prefs::Unit) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.prefs.edit(|p| p.units_and_rulers.rulers = ruler);
    app.run("file.new", json!({"width": 800, "height": 600, "resolution": 72, "background": "white"})).unwrap();
    if artboard {
        app.run("layer.new.artboard", json!({"rect": [0, 0, 400, 300], "name": "Board"})).unwrap();
    }
    if !selected {
        app.run("select.deselectLayers", json!({})).unwrap();
    }
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(300.0, 700.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| properties(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn disabled(h: &H, name: &str) -> bool {
    h.get_by_role_and_label(Role::SpinButton, name).accesskit_node().is_disabled()
}

fn rect(h: &H, name: &str) -> Rect {
    h.get_by_role_and_label(Role::SpinButton, name).rect()
}

#[test]
fn position_is_greyed_and_size_is_not() {
    let h = harness_in(true, false, photocraft_engine::prefs::Unit::Inches);
    for name in ["X", "Y"] {
        assert!(disabled(&h, name), "{name} is unavailable");
        let shown = h.get_by_role_and_label(Role::SpinButton, name).accesskit_node().value();
        assert_eq!(shown.as_deref(), Some("0 in"), "{name} still shows 0 in the ruler unit");
    }
    for name in ["W", "H"] {
        assert!(!disabled(&h, name), "{name} stays editable");
    }
}

/// The names of the controls Tab reaches from W, in order, up to the rows below the section.
fn tab_stops(h: &mut H) -> Vec<String> {
    h.get_by_role_and_label(Role::SpinButton, "W").focus();
    h.run_steps(3);
    assert!(h.get_by_role_and_label(Role::SpinButton, "W").is_focused());
    let mut stops = Vec::new();
    for _ in 0..12 {
        h.key_press(Key::Tab);
        h.run_steps(3);
        let name = h.query_all_by(|node| node.is_focused()).next().and_then(|node| node.accesskit_node().label()).unwrap_or_default();
        stops.push(name);
        if stops.last().is_some_and(|name| name == "Color Mode") {
            return stops;
        }
    }
    panic!("Tab never reached the rows below: {stops:?}");
}

#[test]
fn tab_passes_the_position() {
    let stops = tab_stops(&mut harness(true, false));
    assert!(stops.iter().any(|name| name == "H"), "Tab goes on to H: {stops:?}");
    assert!(!stops.iter().any(|name| name == "X" || name == "Y"), "Tab stopped at the position: {stops:?}");
}

#[test]
fn artboards_keep_the_read_only_look_and_the_same_layout() {
    let (plain, boards) = (harness(false, false), harness(false, true));
    for name in ["W", "H", "X", "Y"] {
        assert!(!disabled(&boards, name), "{name} is as before with artboards");
        let read_only = boards.get_by_role_and_label(Role::SpinButton, name).accesskit_node().is_read_only();
        assert_eq!(read_only, name == "X" || name == "Y", "{name} read-only with artboards");
        let (a, b) = (rect(&plain, name), rect(&boards, name));
        assert!(a.min.distance(b.min) < 0.5 && a.max.distance(b.max) < 0.5, "{name} moved: {a:?} and {b:?}");
    }
}
