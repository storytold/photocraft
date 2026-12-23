//! #25745: Alt+P toggles Preview in the Levels dialog, also while a field has focus, announced as in the Exposure
//! dialog; with Preview off the canvas shows the unadjusted image and OK still applies the settings.

use craft::ui::runtime::frame::take_output;
use egui::accesskit::{Role, Toggled};
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_geom::Rect;
use serde_json::json;

use crate::{PhotocraftApp, adjust_dialog, dialogs};

const LEVELS: &str = "image.adjustments.levels";

fn open() -> Harness<'static, Box<PhotocraftApp>> {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 24, "height": 24, "mode": "rgb"})).unwrap();
    session.execute("edit.fill", json!({"color": "#606060"})).unwrap();
    let mut app = PhotocraftApp::new(session, Default::default());
    app.use_en_us_number_region_in_raw_ui();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1000.0, 800.0)).build_ui_state(|ui, app| dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    adjust_dialog::open(h.state_mut(), LEVELS).unwrap();
    h.run_steps(5);
    h
}

/// Alt+P, pressed and released: the announcements it made.
fn alt_p(h: &mut Harness<'static, Box<PhotocraftApp>>) -> Vec<String> {
    let _ = take_output(&h.ctx);
    let mut said = Vec::new();
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    for pressed in [true, false] {
        h.event(Event::Key { key: Key::P, physical_key: Some(Key::P), pressed, repeat: false, modifiers: Modifiers::ALT });
        h.run_steps(1);
        said.extend(take_output(&h.ctx).announcements);
    }
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    for _ in 0..3 {
        h.run_steps(1);
        said.extend(take_output(&h.ctx).announcements);
    }
    said
}

fn previewing(h: &Harness<'static, Box<PhotocraftApp>>) -> bool {
    adjust_dialog::hosted(h.state(), adjust_dialog::open_value(h.state()).unwrap().id).unwrap().is_previewing()
}

fn preview_box(h: &Harness<'static, Box<PhotocraftApp>>) -> Option<Toggled> {
    h.query_all_by_role(Role::CheckBox)
        .find(|node| node.accesskit_node().label().is_some_and(|label| label.starts_with("Preview")))
        .expect("a Preview check box")
        .accesskit_node()
        .toggled()
}

fn pixel(app: &PhotocraftApp) -> f32 {
    photocraft_compose::render(&app.session.active().unwrap().doc, Rect::new(0, 0, 1, 1)).px[0][0]
}

#[test]
fn alt_p_toggles_preview_and_announces_it() {
    let mut h = open();
    assert!(previewing(&h), "Preview is on when the dialog opens");
    assert_eq!(preview_box(&h), Some(Toggled::True));
    assert_eq!(alt_p(&mut h), ["Preview off"]);
    assert!(!previewing(&h));
    assert_eq!(preview_box(&h), Some(Toggled::False), "the check box follows");
    assert_eq!(alt_p(&mut h), ["Preview on"]);
    assert!(previewing(&h));
    assert_eq!(preview_box(&h), Some(Toggled::True));
}

#[test]
fn alt_p_works_while_a_field_has_focus() {
    let mut h = open();
    let field = h.query_all_by_role(Role::SpinButton).next().expect("a numeric field").rect().center();
    h.event(Event::PointerMoved(field));
    h.event(Event::PointerButton { pos: field, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.event(Event::PointerButton { pos: field, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert!(h.ctx.memory(|m| m.focused()).is_some(), "a field has focus");
    alt_p(&mut h);
    assert!(!previewing(&h), "Alt+P reached the dialog past the focused field");
}

#[test]
fn ok_applies_the_settings_with_preview_off() {
    let mut h = open();
    let before = pixel(h.state());
    alt_p(&mut h);
    assert!(!previewing(&h));
    let id = adjust_dialog::open_value(h.state()).unwrap().id;
    assert!(adjust_dialog::apply_params(h.state_mut(), id, &json!({"inWhite": 128})));
    h.run_steps(3);
    let ok = h.get_by_role_and_label(Role::Button, "OK").rect().center();
    h.event(Event::PointerMoved(ok));
    h.event(Event::PointerButton { pos: ok, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.event(Event::PointerButton { pos: ok, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(5);
    assert!(adjust_dialog::open_value(h.state()).is_none(), "OK closed the dialog");
    assert!(pixel(h.state()) > before + 0.1, "OK applied the Levels with Preview off");
}
