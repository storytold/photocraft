//! #27463: the Brush's Smoothing field in the options bar is greyed while the Smoothing row of Brush Settings is off.

use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type Bar = Harness<'static, Box<PhotocraftApp>>;

fn bar(tool: Tool) -> Bar {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    app.ui.tool = tool;
    crate::paint_mouse::sync_tool_brush(&mut app);
    let mut h = Harness::builder().with_size(vec2(2400.0, 400.0)).build_ui_state(|ui, app| crate::panels::options_bar(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h
}

fn switch(h: &mut Bar, on: bool) {
    h.state_mut().run("tools.setBrush", json!({"brush": {"smoothing": {"enabled": on}}})).unwrap();
    h.run_steps(3);
}

fn greyed(h: &Bar) -> bool {
    h.get_by_role_and_label(Role::SpinButton, "Smoothing").accesskit_node().is_disabled()
}

fn type_amount(h: &mut Bar, text: &str) {
    let at = h.get_by_role_and_label(Role::SpinButton, "Smoothing").rect().center();
    h.hover_at(at);
    h.drag_at(at);
    h.drop_at(at);
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
}

#[test]
fn the_brushs_smoothing_field_is_greyed_while_the_row_is_off() {
    let mut h = bar(Tool::Brush);
    assert!(!greyed(&h), "usable while the row is on");
    let amount = h.state().session.tools.brush.smoothing.amount;

    switch(&mut h, false);
    assert!(greyed(&h), "greyed while the row is off");
    type_amount(&mut h, "60");
    let off = &h.state().session.tools.brush.smoothing;
    assert_eq!((off.enabled, off.amount), (false, amount), "it takes no input, and the row stays off");

    switch(&mut h, true);
    assert!(!greyed(&h), "usable again");
    assert_eq!(h.state().session.tools.brush.smoothing.amount, amount, "with the same amount");
    type_amount(&mut h, "60");
    assert!(h.state().session.tools.brush.smoothing.amount > amount, "and it takes input");
}

/// Only the Brush was measured: the other bars keep a usable field, and typing in it switches smoothing on.
#[test]
fn the_other_bars_keep_a_usable_field_while_smoothing_is_off() {
    for tool in [Tool::Pencil, Tool::Eraser, Tool::MixerBrush] {
        let mut h = bar(tool);
        switch(&mut h, false);
        assert!(!greyed(&h), "{tool:?}");
        type_amount(&mut h, "60");
        assert!(h.state().session.tools.brush.smoothing.enabled, "{tool:?}: typing an amount switches smoothing on");
    }
}
