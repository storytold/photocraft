//! #29168: a channel loaded as a selection from the Channels panel warns when no pixel ends up more than half
//! selected, as the channel keys do, and the selection stays.

use egui::{Event, Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The panel of a 60 x 40 px document whose targeted `Alpha 1` is filled with `gray`, with no selection.
fn harness(gray: &str, background_jobs: bool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 60, "height": 40, "background": "white"})).unwrap();
    app.run("channel.new", json!({})).unwrap();
    app.run("channel.target", json!({"channel": 0})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": gray})).unwrap();
    app.background_jobs = background_jobs;
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(320.0, 480.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| super::show(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn click(h: &mut H, pos: Pos2, modifiers: Modifiers) {
    h.event(Event::ModifiersChanged(modifiers));
    h.event(Event::PointerMoved(pos));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers });
        h.run_steps(1);
    }
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(2);
    let ctx = h.ctx.clone();
    while h.state().session.has_jobs() {
        crate::jobs_ui::tick(h.state_mut(), &ctx);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// Ctrl+click on the thumbnail of `Alpha 1`: right of the eye, left of the name.
fn ctrl_click_thumbnail(h: &mut H) {
    let nodes = h.query_all_by_label("Alpha 1").map(|node| node.rect());
    let row = nodes.min_by(|a, b| a.left().total_cmp(&b.left())).unwrap();
    click(h, pos2(row.left() + 46.0, row.center().y), Modifiers::COMMAND | Modifiers::CTRL);
}

fn click_load_button(h: &mut H) {
    let button = h.get_by_label("Load channel as selection").rect().center();
    click(h, button, Modifiers::NONE);
}

/// How much of the corner pixel is selected, and how many alerts are open.
fn outcome(h: &H) -> (f32, usize) {
    let st = h.state().session.active().unwrap();
    assert_eq!(st.history.undo_label(), Some("Load Selection"));
    (st.doc.selection.as_ref().map_or(0.0, |s| s.sample_channel(0, 0, 0)), crate::dialogs::alerts::alerts(h.state()).len())
}

#[test]
fn loading_a_dark_channel_in_the_panel_warns_and_keeps_the_selection() {
    for load in [ctrl_click_thumbnail, click_load_button] {
        for background_jobs in [false, true] {
            let mut h = harness("#3c3c3c", background_jobs);
            load(&mut h);
            let (selected, alerts) = outcome(&h);
            assert!(selected > 0.0 && selected < 0.5, "the weak selection stays: {selected}");
            assert_eq!(alerts, 1, "background {background_jobs}");
        }
    }
}

#[test]
fn a_black_channel_warns_and_a_light_one_does_not() {
    for (gray, alerts) in [("#000000", 1), ("#c8c8c8", 0)] {
        let mut h = harness(gray, false);
        ctrl_click_thumbnail(&mut h);
        assert_eq!(outcome(&h).1, alerts, "{gray}");
    }
}

/// A script gets the answer in the result, not a dialog.
#[test]
fn the_command_alone_reports_it_without_a_dialog() {
    let mut h = harness("#3c3c3c", false);
    let reply = h.state_mut().run("select.loadSelection", json!({"channel": 0})).unwrap();
    assert_eq!(reply, json!({"selected": true, "noPixelsAbove50Percent": true}));
    assert_eq!(outcome(&h).1, 0);
}
