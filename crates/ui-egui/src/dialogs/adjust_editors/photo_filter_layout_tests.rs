//! #25855: the Photo Filter dialog in two columns, as the reference application lays it out: the radios, Density and
//! Preserve luminosity on the left; OK, Cancel and "Preview (Alt+P)" on the right, with Alt+P toggling Preview.

use egui::accesskit::{Role, Toggled};
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::{PhotocraftApp, adjust_dialog, dialogs};

const PHOTO_FILTER: &str = "image.adjustments.photoFilter";
const PREVIEW: &str = "Preview (Alt+P)";

fn open() -> Harness<'static, Box<PhotocraftApp>> {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 24, "height": 24, "mode": "rgb"})).unwrap();
    session.execute("edit.fill", json!({"color": "#404040"})).unwrap();
    let app = PhotocraftApp::new(session, Default::default());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1000.0, 800.0)).build_ui_state(|ui, app| dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    adjust_dialog::open(h.state_mut(), PHOTO_FILTER).unwrap();
    h.run_steps(5);
    h
}

fn toggle_preview(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    let mut first = None;
    for (pressed, repeat) in [(true, false), (true, true), (true, true), (false, false)] {
        h.event(Event::Key { key: Key::P, physical_key: Some(Key::P), pressed, repeat, modifiers: Modifiers::ALT });
        h.run_steps(1);
        let preview = adjust_dialog::hosted(h.state(), adjust_dialog::open_value(h.state()).unwrap().id).unwrap().is_previewing();
        assert_eq!(preview, *first.get_or_insert(preview), "holding Alt+P must only toggle Preview once");
    }
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(3);
}

fn history_len(h: &Harness<'static, Box<PhotocraftApp>>) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

#[test]
fn controls_sit_left_of_a_column_of_ok_cancel_and_preview_with_bare_labels() {
    let h = open();
    let filter = h.get_by_role_and_label(Role::RadioButton, "Filter").rect();
    let color = h.get_by_role_and_label(Role::RadioButton, "Color").rect();
    let density = h.get_by_role_and_label(Role::SpinButton, "Density").rect();
    let preserve = h.get_by_role_and_label(Role::CheckBox, "Preserve luminosity").rect();
    assert!(h.query_by_label("Preserve Luminosity").is_none(), "the dialog writes Preserve luminosity in sentence case");
    assert!(h.query_by_label("Filter:").is_none() && h.query_by_label("Color:").is_none(), "the radios take no colon");

    let ok = h.get_by_role_and_label(Role::Button, "OK").rect();
    let cancel = h.get_by_role_and_label(Role::Button, "Cancel").rect();
    let preview = h.get_by_role_and_label(Role::CheckBox, PREVIEW).rect();
    let left = [filter, color, density, preserve].into_iter().map(|rect| rect.max.x).fold(f32::MIN, f32::max);
    for (name, rect) in [("OK", ok), ("Cancel", cancel), ("Preview", preview)] {
        assert!(rect.min.x >= left, "{name} sits right of the controls: {rect:?} vs {left}");
    }
    assert!(ok.max.y <= cancel.min.y && cancel.max.y <= preview.min.y, "OK, Cancel, then Preview, top to bottom");
    assert!(filter.max.y <= color.min.y && color.max.y <= density.min.y && density.max.y <= preserve.min.y, "Filter, Color, Density, then Preserve luminosity");
}

#[test]
fn alt_p_toggles_preview_and_the_host_follows() {
    let mut h = open();
    for (index, toggled) in [Toggled::True, Toggled::False, Toggled::True].into_iter().enumerate() {
        if index != 0 {
            toggle_preview(&mut h);
        }
        assert_eq!(h.get_by_role_and_label(Role::CheckBox, PREVIEW).accesskit_node().toggled(), Some(toggled));
        assert_eq!(adjust_dialog::hosted(h.state(), adjust_dialog::open_value(h.state()).unwrap().id).unwrap().is_previewing(), toggled == Toggled::True);
    }
}

#[test]
fn enter_applies_one_step_and_escape_cancels_without_one() {
    let mut h = open();
    let before = history_len(&h);
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(adjust_dialog::open_value(h.state()).is_none(), "Esc closes the dialog");
    assert_eq!(history_len(&h), before, "Cancel adds no step");

    adjust_dialog::open(h.state_mut(), PHOTO_FILTER).unwrap();
    h.run_steps(5);
    h.key_press(Key::Enter);
    h.run_steps(5);
    assert!(adjust_dialog::open_value(h.state()).is_none(), "Enter confirms");
    assert_eq!(history_len(&h), before + 1, "OK is one step");
}
