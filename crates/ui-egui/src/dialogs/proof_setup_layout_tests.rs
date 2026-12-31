//! #27935: the custom proof dialog has its full title, its two groups, complete captions, a button column and Alt+D.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::ParamKind;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> (H, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    let id = super::open(h.state_mut(), "view.proofSetup").unwrap();
    h.run_steps(4);
    (h, id)
}

#[test]
fn the_dialog_has_the_reference_title_groups_and_captions_in_order() {
    let (h, _) = harness();
    assert!(h.query_by_role_and_label(Role::Dialog, "Customize Proof Condition").is_some(), "the title");
    let rows = [
        h.get_all_by_label("Proof Conditions").next().unwrap().rect(),
        h.get_by_role_and_label(Role::ComboBox, "Device to Simulate").rect(),
        h.get_by_role_and_label(Role::ComboBox, "Rendering Intent").rect(),
        h.get_by_role_and_label(Role::CheckBox, "Black Point Compensation").rect(),
        h.get_all_by_label("Display Options (On-Screen)").next().unwrap().rect(),
        h.get_by_role_and_label(Role::CheckBox, "Simulate Paper Color").rect(),
    ];
    for pair in rows.windows(2) {
        assert!(pair[0].top() < pair[1].top(), "{rows:?}");
    }
}

#[test]
fn the_buttons_stand_in_a_column_at_the_right() {
    let (h, _) = harness();
    let buttons = ["OK", "Cancel", "Load…"].map(|label| h.get_by_role_and_label(Role::Button, label).rect());
    let device = h.get_by_role_and_label(Role::ComboBox, "Device to Simulate").rect();
    for pair in buttons.windows(2) {
        assert!(pair[0].bottom() <= pair[1].top(), "{buttons:?}");
    }
    assert!(buttons.iter().all(|b| b.left() >= device.right()), "{buttons:?} right of {device:?}");
}

#[test]
fn the_intents_have_full_names_and_keep_their_ids() {
    let (h, id) = harness();
    let rows = super::params(&mut PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default()), "view.proofSetup", {
        photocraft_engine::commands::find("view.proofSetup").unwrap().params
    });
    let ParamKind::Choice { options, default, .. } = &rows.iter().find(|p| p.key == "intent").unwrap().kind else { panic!("a menu") };
    let shown: Vec<_> = options.iter().map(|(id, label)| (id.as_str(), label.as_str())).collect();
    let want = [("perceptual", "Perceptual"), ("saturation", "Saturation"), ("relative", "Relative Colorimetric"), ("absolute", "Absolute Colorimetric")];
    assert_eq!(shown, want);
    assert_eq!(default.as_deref(), Some("relative"));
    assert_eq!(h.state().framework.dialogs.get_by_id::<super::HostedParamDialog>(id).unwrap().fields().text("intent"), Some("relative"));
}

// On macOS Option types characters, so the rows have no access keys there.
#[cfg(not(target_os = "macos"))]
#[test]
fn alt_d_focuses_the_device_menu() {
    let (mut h, _) = harness();
    let focused = |h: &H| h.get_by_role_and_label(Role::ComboBox, "Device to Simulate").accesskit_node().is_focused();
    h.get_by_role_and_label(Role::CheckBox, "Simulate Paper Color").focus();
    h.run_steps(2);
    assert!(!focused(&h));
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    for pressed in [true, false] {
        h.event(Event::Key { key: Key::D, physical_key: Some(Key::D), pressed, repeat: false, modifiers: Modifiers::ALT });
        h.run_steps(1);
    }
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(2);
    assert!(focused(&h));
}
