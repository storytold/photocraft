//! #30922: every Content-Aware Scale session starts with the W/H link on, whatever the last session or Free
//! Transform left, and the link of the session is not Free Transform's remembered one.

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The app with the link Free Transform remembers set to `stored`, and a Content-Aware Scale box open.
fn scale_box(stored: bool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#c03020"})).unwrap();
    app.sync_views();
    app.ui.tool_options.transform.aspect_linked = stored;
    let mut h =
        Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1400.0, 900.0)).with_max_steps(64).with_step_dt(1.0 / 60.0).build_eframe(
            move |cc| {
                PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
                app
            },
        );
    h.run_steps(4);
    open(&mut h);
    h
}

fn open(h: &mut H) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.contentAwareScale", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.transform.as_ref().is_some_and(|t| t.content_aware.is_some()));
}

/// The session's link, as the box reads it.
fn session_link(h: &H) -> bool {
    crate::transform_tool::settings(h.state()).aspect_linked
}

fn remembered(h: &H) -> bool {
    h.state().ui.tool_options.transform.aspect_linked
}

/// Clicks the options bar's link (the Properties panel has one of its own, lower down).
fn click_link(h: &mut H) {
    let links = h.query_all_by_label("Maintain aspect ratio");
    links.min_by(|a, b| a.rect().min.y.total_cmp(&b.rect().min.y)).expect("the bar's link").click();
    h.run_steps(3);
}

/// The width and height of the box, in document pixels.
fn size(h: &H) -> [f64; 2] {
    let q = h.state().ui.transform.as_ref().unwrap().quad_array();
    [(q[1][0] - q[0][0]).hypot(q[1][1] - q[0][1]), (q[3][0] - q[0][0]).hypot(q[3][1] - q[0][1])]
}

#[test]
fn a_session_starts_linked_after_free_transform_left_the_link_off() {
    let h = scale_box(false);
    assert!(session_link(&h), "the session starts with the link on");
    assert!(!remembered(&h), "Free Transform's remembered link is as it was");
}

#[test]
fn a_session_starts_linked_after_the_last_one_turned_it_off_and_was_cancelled() {
    let mut h = scale_box(true);
    click_link(&mut h);
    assert!(!session_link(&h), "turning the link off works for the open session");
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(h.state().ui.transform.is_none());
    open(&mut h);
    assert!(session_link(&h), "the next session is linked again");
}

#[test]
fn turning_the_link_off_in_a_session_does_not_change_the_remembered_link() {
    for stored in [true, false] {
        let mut h = scale_box(stored);
        click_link(&mut h);
        assert!(!session_link(&h));
        assert_eq!(remembered(&h), stored, "stored {stored}");
        click_link(&mut h);
        assert!(session_link(&h));
        assert_eq!(remembered(&h), stored, "stored {stored}");
    }
}

/// Types `text` into the bar's W field and commits it.
fn type_width(h: &mut H, text: &str) {
    use egui::accesskit::Role;
    let field = h
        .query_all_by_role(Role::SpinButton)
        .filter(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Width"))
        .min_by(|a, b| a.rect().min.y.total_cmp(&b.rect().min.y))
        .expect("the bar's W field");
    field.click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

#[test]
fn typing_a_width_scales_both_sides_while_the_link_is_on_and_only_the_width_when_it_is_off() {
    for (stored, turn_off) in [(false, false), (true, false), (true, true)] {
        let mut h = scale_box(stored);
        let start = size(&h);
        if turn_off {
            click_link(&mut h);
        }
        type_width(&mut h, "50");
        let now = size(&h);
        assert!((now[0] - start[0] / 2.0).abs() < 0.5, "the width halves: {start:?} -> {now:?}");
        let height = if turn_off { start[1] } else { start[1] / 2.0 };
        assert!((now[1] - height).abs() < 0.5, "stored {stored}, turned off {turn_off}: {start:?} -> {now:?}");
    }
}
