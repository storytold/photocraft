//! #30936: the contextual task bar also hangs under the Content-Aware Scale box, with the rotate and flip icons
//! greyed (Rotate and Flip do nothing in this session). Cancel and Done do what the options bar's buttons do.

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::control::{ControlRequest, Reply, handle};

type H = Harness<'static, Box<PhotocraftApp>>;

const PRESETS: [&str; 4] = ["Rotate 90° Counter Clockwise", "Rotate 90° Clockwise", "Flip Horizontal", "Flip Vertical"];

fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 60})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.sync_views();
    app.ui.extras.rulers = false;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1000.0, 700.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    h
}

fn scale_box() -> H {
    let mut h = harness();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.contentAwareScale", json!({})).unwrap();
    h.run_steps(6);
    assert!(h.state().ui.transform.as_ref().is_some_and(|t| t.content_aware.is_some()), "a Content-Aware Scale session is open");
    h
}

/// Halves the box's width, as a handle drag would, and waits for the live preview.
fn halve_width(h: &mut H) {
    h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| {
        let half = (b.quad[1].x - b.quad[0].x) / 2.0;
        b.quad[1].x -= half;
        b.quad[2].x -= half;
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        h.run_steps(1);
        let shown = h.state().transform_preview.as_ref().and_then(|pv| pv.content_aware.as_ref()).is_some_and(|l| l.shown_serial().is_some());
        if shown {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "no live preview");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn control(h: &mut H, method: &str, params: Value) -> Value {
    let ctx = h.ctx.clone();
    let (request, _reply) = ControlRequest::new(method, params);
    let Reply::Done(reply) = handle(h.state_mut(), &ctx, &request) else { panic!("{method} should reply immediately") };
    assert_eq!(reply["ok"], true, "{method}: {reply}");
    reply["result"].clone()
}

fn bar_visible(h: &mut H) -> bool {
    control(h, "ui.inspect", json!({}))["taskBar"]["visible"] == true
}

fn history(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn disabled(h: &H, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().is_disabled()
}

#[test]
fn the_bar_shows_under_the_scale_box_with_the_icons_greyed() {
    let mut h = scale_box();
    assert!(bar_visible(&mut h));
    for label in PRESETS {
        assert!(disabled(&h, label), "{label} is greyed");
    }
    for label in ["Cancel", "Done"] {
        assert!(!disabled(&h, label), "{label} is usable");
    }
}

#[test]
fn a_greyed_icon_leaves_the_box_alone() {
    let mut h = scale_box();
    let quad = h.state().ui.transform.as_ref().unwrap().quad_array();
    for label in PRESETS {
        h.get_by_label(label).click();
        h.run_steps(3);
    }
    assert_eq!(h.state().ui.transform.as_ref().unwrap().quad_array(), quad);
}

#[test]
fn cancel_and_done_match_escape_and_enter() {
    for (label, key, edits) in [("Done", egui::Key::Enter, 1), ("Cancel", egui::Key::Escape, 0)] {
        let mut bar = scale_box();
        let mut keys = scale_box();
        halve_width(&mut bar);
        halve_width(&mut keys);
        let (bar_history, key_history) = (history(&bar), history(&keys));
        bar.get_by_label(label).click();
        keys.key_press(key);
        for h in [&mut bar, &mut keys] {
            for _ in 0..40 {
                h.run_steps(2);
                if h.state().ui.transform.is_none() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
        }
        assert!(bar.state().ui.transform.is_none(), "{label} closes the session");
        assert!(keys.state().ui.transform.is_none(), "the key closes the session");
        assert_eq!(history(&bar), bar_history + edits, "{label}");
        assert_eq!(history(&keys), key_history + edits, "{label} by key");
    }
}

#[test]
fn the_window_toggle_hides_and_returns_the_bar() {
    let mut h = scale_box();
    assert!(bar_visible(&mut h));
    control(&mut h, "ui.menu.invoke", json!({"id": "window.panel.contextualTaskBar"}));
    h.run_steps(4);
    assert!(!bar_visible(&mut h));
    assert!(h.state().ui.transform.is_some());
    control(&mut h, "ui.menu.invoke", json!({"id": "window.panel.contextualTaskBar"}));
    h.run_steps(4);
    assert!(bar_visible(&mut h));
}
