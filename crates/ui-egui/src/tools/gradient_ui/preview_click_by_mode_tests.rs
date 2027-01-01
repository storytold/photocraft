//! #28938: in Gradient mode a click on the options bar's gradient preview opens and closes the preset picker, not the
//! Gradient Editor. With a modifier held it opens the editor; with a gradient fill layer selected, the Properties panel.

use egui::{Event, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

fn bar() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 300, "height": 200})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Gradient;
    app.ui.tool_options.gradient_classic = false;
    let ctx = app.ctx().clone();
    let mut h = Harness::builder()
        .with_size(vec2(1600.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .with_context(ctx)
        .build_ui_state(|ui, app| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

/// A pointer click on the preview with `modifiers` held: a move, a press and a release, each in its own frame.
fn click_preview(h: &mut H, modifiers: Modifiers) {
    let at = h.get_by_label("Gradient picker").rect().center();
    h.event_modifiers(Event::PointerMoved(at), modifiers);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event_modifiers(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers }, modifiers);
        h.run_steps(1);
    }
    h.run_steps(3);
}

fn presets_shown(h: &H) -> bool {
    h.query_by_label("Black, White").is_some()
}

/// The Gradient Editor dialog is open (#28934).
fn editor_shown(h: &H) -> bool {
    crate::gradient_ui::editor::open_dialog(h.state()).is_some()
}

#[test]
fn a_click_on_the_preview_toggles_the_presets_in_gradient_mode() {
    let mut h = bar();
    for open in [true, false, true] {
        click_preview(&mut h, Modifiers::NONE);
        assert_eq!(presets_shown(&h), open, "the presets are open: {open}");
        assert!(!editor_shown(&h), "the editor stays closed");
    }
}

#[test]
fn a_press_and_release_in_one_frame_closes_the_open_presets() {
    let mut h = bar();
    click_preview(&mut h, Modifiers::NONE);
    assert!(presets_shown(&h), "the presets are open");
    let at = h.get_by_label("Gradient picker").rect().center();
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    // Both in one frame's raw input (`event` would give each a frame of its own). The app's runtime takes one press a
    // pass, so it hands egui the release later.
    h.input_mut().events.extend([true, false].map(|pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }));
    h.run_steps(4);
    assert!(!presets_shown(&h), "the presets closed and stay closed");
    assert!(!editor_shown(&h), "the editor stays closed");
}

#[test]
fn a_click_with_a_modifier_opens_the_editor() {
    let mut h = bar();
    click_preview(&mut h, Modifiers::SHIFT);
    assert!(editor_shown(&h), "the editor opened");
    assert!(!presets_shown(&h), "the presets stay closed");
}

#[test]
fn enter_on_the_arrow_opens_the_presets_after_a_release_opened_the_editor() {
    let mut h = bar();
    click_preview(&mut h, Modifiers::NONE);
    assert!(presets_shown(&h), "the presets are open");
    // The press closes the picker; Shift, held by the time of the release, sends the click to the editor.
    let at = h.get_by_label("Gradient picker").rect().center();
    for (pressed, modifiers) in [(true, Modifiers::NONE), (false, Modifiers::SHIFT)] {
        h.event_modifiers(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers }, modifiers);
        h.run_steps(1);
    }
    h.run_steps(3);
    assert!(editor_shown(&h), "the editor opened");
    assert!(!presets_shown(&h), "the presets closed");
    // The modal editor shows the Eyedropper's bar while its first colour stop is selected (#28959); the Gradient tool's
    // bar is back once it closes.
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, crate::gradient_ui::editor::dialog()).unwrap();
    h.run_steps(3);
    assert!(!editor_shown(&h), "Cancel closed the editor");
    h.get_by_label("Gradient presets").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert!(presets_shown(&h), "the first Enter opens the presets");
}

#[test]
fn a_click_with_a_gradient_fill_layer_selected_shows_its_properties() {
    let mut h = bar();
    h.state_mut().run("layer.newFillLayer.gradient", json!({})).unwrap();
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(false)).unwrap();
    h.run_steps(3);
    click_preview(&mut h, Modifiers::NONE);
    assert!(crate::panel_docking::is_shown(h.state(), "properties"), "the layer's rows are in the Properties panel (#28934)");
    assert!(!editor_shown(&h), "no Gradient Editor dialog");
    assert!(!presets_shown(&h), "the presets stay closed");
}
