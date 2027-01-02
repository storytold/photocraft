//! Mezzotint opens on Type so arrows change the effect before the user clicks anything (#30874).

use craft::ui::dialog::DialogId;
use egui::{Key, accesskit::Role};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::new_doc_remember_tests::{AppHarness, app, harness};
use crate::new_layer_ui::testing::fields;

fn open() -> (AppHarness, DialogId) {
    let mut app = app();
    app.background_jobs = false;
    app.run("file.new", json!({"width":64, "height":48, "background":"#808080"})).unwrap();
    let mut h = harness(app);
    crate::PhotocraftApp::setup_context(&h.ctx, Default::default());
    let id = crate::filter_dialog::open(h.state_mut(), "filter.pixelate.mezzotint").unwrap();
    h.run_steps(4);
    (h, id)
}

fn preview(h: &mut AppHarness) -> Vec<[f32; 4]> {
    let ctx = h.ctx.clone();
    crate::canvas::ensure_filter_preview(h.state_mut(), 0, &ctx).unwrap();
    let result = h.state().filter_preview.as_ref().unwrap().result.as_ref().unwrap();
    photocraft_compose::flatten(result).into_px()
}

#[test]
fn mezzotint_opens_on_type_and_arrows_change_the_preview() {
    let (mut h, id) = open();
    let kind = h.get_by_role_and_label(Role::ComboBox, "Type");
    assert!(kind.is_focused());
    assert_eq!(kind.accesskit_node().value().as_deref(), Some("Fine Dots"));
    let first = preview(&mut h);
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    assert_eq!(fields(h.state(), id).text("type"), Some("mediumDots"));
    assert!(first != preview(&mut h));
    for _ in 0..2 {
        h.key_press(Key::ArrowUp);
        h.run_steps(2);
    }
    assert_eq!(fields(h.state(), id).text("type"), Some("fineDots"));
    for _ in 0..10 {
        h.key_press(Key::ArrowDown);
        h.run_steps(2);
    }
    assert_eq!(fields(h.state(), id).text("type"), Some("longStrokes"));
    h.key_press(Key::Tab);
    h.run_steps(3);
    assert!(h.get_by_role_and_label(Role::SpinButton, "Seed").is_focused());
}

#[test]
fn mezzotint_enter_applies_and_escape_cancels_immediately() {
    for key in [Key::Enter, Key::Escape] {
        let (mut h, _) = open();
        let before = h.state().session.active().unwrap().history.past_len();
        h.key_press(key);
        h.run_steps(5);
        assert!(h.query_by_role(Role::Dialog).is_none(), "{key:?}");
        assert_eq!(h.state().session.active().unwrap().history.past_len(), before + usize::from(key == Key::Enter));
    }
}
