use egui::accesskit::{Role, Toggled};
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::{PhotocraftApp, adjust_dialog, dialogs};

fn open() -> Harness<'static, Box<PhotocraftApp>> {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 24, "height": 24, "background": "#904535"})).unwrap();
    let app = PhotocraftApp::new(session, Default::default());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(920.0, 720.0)).build_ui_state(|ui, app| dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    adjust_dialog::open(h.state_mut(), "image.adjustments.vibrance").unwrap();
    h.run_steps(5);
    h
}

#[test]
fn preview_sits_below_the_buttons_and_alt_p_toggles_the_host() {
    let mut h = open();
    let ok = h.get_by_role_and_label(Role::Button, "OK").rect();
    let cancel = h.get_by_role_and_label(Role::Button, "Cancel").rect();
    let preview = h.get_by_role_and_label(Role::CheckBox, "Preview (Alt+P)").rect();
    assert!(ok.max.y <= cancel.min.y && cancel.max.y <= preview.min.y);
    for label in ["Temperature", "Tint", "Vibrance", "Saturation"] {
        for role in [Role::SpinButton, Role::Slider] {
            let row = h.get_by_role_and_label(role, label).rect();
            assert!(row.max.x <= ok.min.x.min(cancel.min.x).min(preview.min.x), "{label}");
        }
    }

    let id = adjust_dialog::open_value(h.state()).unwrap().id;
    for expected in [Toggled::False, Toggled::True] {
        h.event(Event::ModifiersChanged(Modifiers::ALT));
        for pressed in [true, false] {
            h.event(Event::Key { key: Key::P, physical_key: Some(Key::P), pressed, repeat: false, modifiers: Modifiers::ALT });
            h.run_steps(1);
        }
        h.event(Event::ModifiersChanged(Modifiers::NONE));
        h.run_steps(3);
        assert_eq!(h.get_by_role(Role::CheckBox).accesskit_node().toggled(), Some(expected));
        assert_eq!(adjust_dialog::hosted(h.state(), id).unwrap().is_previewing(), expected == Toggled::True);
    }
}

#[test]
fn alt_reset_keeps_vibrance_open_and_escape_cancels() {
    let mut h = open();
    let original = adjust_dialog::open_params(h.state()).unwrap();
    let id = adjust_dialog::open_value(h.state()).unwrap().id;
    assert!(adjust_dialog::apply_params(h.state_mut(), id, &json!({"vibrance": 42})));
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    h.run_steps(3);
    assert_ne!(adjust_dialog::open_params(h.state()).unwrap(), original);
    let pos = h.get_by_role_and_label(Role::Button, "Reset").rect().center();
    h.event(Event::PointerMoved(pos));
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::ALT });
        h.run_steps(1);
    }
    h.run_steps(3);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(3);
    assert_eq!(adjust_dialog::open_params(h.state()).unwrap(), original);
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(adjust_dialog::open_value(h.state()).is_none());
}

#[test]
fn enter_applies_the_edited_vibrance() {
    let mut h = open();
    let pixel = |app: &PhotocraftApp| photocraft_compose::render(&app.session.active().unwrap().doc, photocraft_geom::Rect::new(0, 0, 1, 1)).px[0];
    let before = pixel(h.state());
    let id = adjust_dialog::open_value(h.state()).unwrap().id;
    assert!(adjust_dialog::apply_params(h.state_mut(), id, &json!({"vibrance": -80})));
    h.run_steps(3);
    h.key_press(Key::Enter);
    h.run_steps(5);
    assert!(adjust_dialog::open_value(h.state()).is_none());
    assert_ne!(pixel(h.state()), before);
}
