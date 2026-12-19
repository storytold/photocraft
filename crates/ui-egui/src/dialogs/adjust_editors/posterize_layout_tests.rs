use egui::accesskit::{Role, Toggled};
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::{PhotocraftApp, adjust_dialog, dialogs};

const PREVIEW: &str = "Preview (Alt+P)";

fn open() -> Harness<'static, Box<PhotocraftApp>> {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 24, "height": 24, "mode": "rgb"})).unwrap();
    session.execute("edit.fill", json!({"color": "#404040"})).unwrap();
    let app = PhotocraftApp::new(session, Default::default());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1000.0, 800.0)).build_ui_state(|ui, app| dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    adjust_dialog::open(h.state_mut(), "image.adjustments.posterize").unwrap();
    h.run_steps(5);
    h
}

fn toggle_preview(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    for pressed in [true, false] {
        h.event(Event::Key { key: Key::P, physical_key: Some(Key::P), pressed, repeat: false, modifiers: Modifiers::ALT });
        h.run_steps(1);
    }
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(3);
}

#[test]
fn buttons_and_preview_sit_in_a_right_hand_column_and_alt_p_toggles_preview() {
    let mut h = open();
    let field = h.get_by_role_and_label(Role::SpinButton, "Levels").rect();
    let ok = h.get_by_role_and_label(Role::Button, "OK").rect();
    let cancel = h.get_by_role_and_label(Role::Button, "Cancel").rect();
    let preview = h.get_by_role_and_label(Role::CheckBox, PREVIEW).rect();
    assert!(ok.min.x >= field.max.x && cancel.min.x >= field.max.x && preview.min.x >= field.max.x);
    assert!(ok.max.y <= cancel.min.y && cancel.max.y <= preview.min.y);

    for (index, toggled) in [Toggled::True, Toggled::False, Toggled::True].into_iter().enumerate() {
        if index != 0 {
            toggle_preview(&mut h);
        }
        assert_eq!(h.get_by_role_and_label(Role::CheckBox, PREVIEW).accesskit_node().toggled(), Some(toggled));
        assert_eq!(adjust_dialog::hosted(h.state(), adjust_dialog::open_value(h.state()).unwrap().id).unwrap().is_previewing(), toggled == Toggled::True);
    }
}

#[test]
fn enter_confirms_and_the_levels_default_stays_four() {
    let mut h = open();
    assert_eq!(adjust_dialog::open_params(h.state()).unwrap()["levels"].as_f64(), Some(4.0));
    h.key_press(Key::Enter);
    h.run_steps(5);
    assert!(adjust_dialog::open_value(h.state()).is_none());
}
