use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{fields, set, top};
use egui::{Event, Key, Modifiers, PointerButton, accesskit::Role};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

type Panel = Harness<'static, Box<PhotocraftApp>>;

fn panel() -> Panel {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 24, "height": 16, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Base"})).unwrap();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(740.0, 560.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                app.frame += 1;
                super::properties::adjustments::panel(app, ui);
                crate::dialogs::run(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn alt_click(h: &mut Panel, label: &str) {
    let pos = h.get_by_role_and_label(Role::Button, label).rect().center();
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    h.event(Event::PointerMoved(pos));
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::ALT });
        h.run_steps(1);
    }
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(4);
}

fn counts(h: &Panel) -> (usize, usize) {
    let st = h.state().session.active().unwrap();
    (st.doc.layers.len(), st.history.past_len())
}

#[test]
fn alt_click_waits_for_confirmation_and_cancel_or_escape_changes_nothing() {
    let mut h = panel();
    let (layers, history) = counts(&h);
    alt_click(&mut h, "Levels");
    assert_eq!(counts(&h), (layers, history));
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(4);
    assert!(h.state().framework.dialogs.stack().top().is_none());
    alt_click(&mut h, "Curves");
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(h.state().framework.dialogs.stack().top().is_none());
    assert_eq!(counts(&h), (layers, history));

    h.get_by_role_and_label(Role::Button, "Curves").click();
    h.run_steps(4);
    assert_eq!(counts(&h), (layers + 1, history + 1));
    alt_click(&mut h, "Curves");
    let id = top(h.state());
    let f = fields(h.state(), id);
    assert_eq!(f.text("name"), Some("Curves 2"));
    assert_eq!(f.bool("clipToPrevious"), Some(false));
    // The suggested name is selected, so typing replaces it without an extra click or Select All.
    h.event(Event::Text("Midtones".into()));
    h.run_steps(2);
    assert_eq!(fields(h.state(), id).text("name"), Some("Midtones"));
    set(h.state_mut(), id, "opacity", json!(50)).unwrap();
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    assert_eq!(counts(&h), (layers + 2, history + 2));
    let st = h.state().session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert_eq!(layer.name, "Midtones");
    assert!((layer.opacity - 0.5).abs() < 1e-6);
}

#[test]
fn alt_click_can_release_just_outside_the_grid() {
    let mut h = panel();
    let before = counts(&h);
    let levels = h.get_by_role_and_label(Role::Button, "Levels").rect();
    let edge = levels.center_top();
    let down = edge + egui::vec2(0.0, 0.5);
    let up = edge - egui::vec2(0.0, 0.5);
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    h.event(Event::PointerMoved(down));
    h.event(Event::PointerButton { pos: down, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::ALT });
    h.run_steps(1);
    h.event(Event::PointerButton { pos: up, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::ALT });
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(4);

    assert_eq!(counts(&h), before);
    assert!(fields(h.state(), top(h.state())).text("name").is_some_and(|name| name.starts_with("Levels")));
}

#[test]
fn keyboard_activation_with_alt_still_creates_the_layer_directly() {
    let mut h = panel();
    let (layers, history) = counts(&h);
    h.get_by_role_and_label(Role::Button, "Levels").focus();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::ALT, Key::Enter);
    h.run_steps(4);
    assert_eq!(counts(&h), (layers + 1, history + 1));
    assert!(h.state().framework.dialogs.stack().top().is_none());
}

#[test]
fn keyboard_and_accesskit_picks_ignore_an_unrelated_alt_release_in_the_grid() {
    for accesskit in [false, true] {
        let mut h = panel();
        let (layers, history) = counts(&h);
        h.get_by_role_and_label(Role::Button, "Levels").focus();
        h.run_steps(2);
        let pos = h.get_by_role_and_label(Role::Button, "Curves").rect().center();
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::ALT });
        if accesskit {
            h.get_by_role_and_label(Role::Button, "Levels").click_accesskit();
        } else {
            h.key_press_modifiers(Modifiers::ALT, Key::Enter);
        }
        h.run_steps(4);

        assert_eq!(counts(&h), (layers + 1, history + 1));
        assert!(h.state().framework.dialogs.stack().top().is_none());
    }
}
