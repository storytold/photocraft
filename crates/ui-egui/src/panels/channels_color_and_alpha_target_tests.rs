//! #28560: on the Background a Shift-click targets an alpha channel together with the composite, in either order, and
//! both rows are highlighted. On a pixel layer the last click wins.

use egui::{Event, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::Row;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

fn click(h: &mut H, label: &str, modifiers: Modifiers) {
    // The row and its name both carry the label.
    let pos = h.get_all_by_label(label).next().unwrap().rect().center();
    h.event_modifiers(Event::PointerMoved(pos), modifiers);
    for pressed in [true, false] {
        h.event_modifiers(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers }, modifiers);
        h.run_steps(1);
    }
    h.run_steps(3);
}

/// The highlighted rows after clicking `first` and Shift-clicking `second`.
fn targeted(h: &mut H, first: &str, second: &str) -> Vec<Row> {
    click(h, first, Modifiers::NONE);
    click(h, second, Modifiers::SHIFT);
    super::rows(h.state()).into_iter().filter(|row| row.targeted).map(|row| row.key).collect()
}

#[test]
fn shift_click_targets_the_composite_and_an_alpha_channel_on_the_background() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 24})).unwrap();
    app.run("channel.new", json!({"name": "Alpha 1"})).unwrap();
    let mut h: H = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(320.0, 480.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| super::show(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);

    let both = [Row::Composite, Row::Color(0), Row::Color(1), Row::Color(2), Row::Alpha(0)];
    assert_eq!(targeted(&mut h, "RGB", "Alpha 1"), both);
    assert_eq!(targeted(&mut h, "Alpha 1", "RGB"), both);

    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.run_steps(2);
    assert_eq!(targeted(&mut h, "RGB", "Alpha 1"), [Row::Alpha(0)]);
    assert_eq!(targeted(&mut h, "Alpha 1", "RGB"), both[..4]);

    // #28470: a spot channel joins an alpha channel on any layer, colour channels only in a flat document.
    h.state_mut().run("channel.newSpot", json!({"name": "Ink"})).unwrap();
    h.run_steps(2);
    assert_eq!(targeted(&mut h, "Alpha 1", "Ink"), [Row::Alpha(0), Row::Alpha(1)]);
    assert_eq!(targeted(&mut h, "RGB", "Ink"), [Row::Alpha(1)]);
}
