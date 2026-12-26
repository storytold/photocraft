//! #30741: Select › Load Selection shows its Operation as four radio buttons with the full names, New Selection first
//! and chosen, as in the reference application; the field still sends `operation` as new, add, subtract or intersect.

use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const OPERATIONS: [&str; 4] = ["New Selection", "Add to Selection", "Subtract from Selection", "Intersect with Selection"];

/// Load Selection open over a document with a saved selection.
fn dialog() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.run("select.rect", json!({"x": 2, "y": 2, "width": 10, "height": 10})).unwrap();
    app.run("select.saveSelection", json!({"name": "Saved"})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 700.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "select.loadSelection", json!({})).unwrap();
    h.run_steps(4);
    h
}

fn checked(h: &H, label: &str) -> bool {
    h.get_by_role_and_label(Role::RadioButton, label).accesskit_node().toggled() == Some(Toggled::True)
}

/// The open dialog's `operation` value.
fn operation(h: &H) -> Option<String> {
    h.state().framework.dialogs.open_dialogs().iter().find_map(|d| d.fields.as_ref()?.get("operation")?.as_str().map(str::to_owned))
}

#[test]
fn the_operation_is_four_radio_buttons_with_new_selection_chosen() {
    let mut h = dialog();
    let tops: Vec<f32> = OPERATIONS.iter().map(|label| h.get_by_role_and_label(Role::RadioButton, label).rect().top()).collect();
    assert!(tops.windows(2).all(|w| w[0] < w[1]), "one below the other, in the reference order: {tops:?}");
    assert!(checked(&h, "New Selection"));
    assert!(OPERATIONS[1..].iter().all(|label| !checked(&h, label)));
    assert_eq!(operation(&h).as_deref(), Some("new"));

    h.get_by_role_and_label(Role::RadioButton, "Subtract from Selection").click();
    h.run_steps(3);
    assert!(checked(&h, "Subtract from Selection"));
    assert_eq!(operation(&h).as_deref(), Some("subtract"), "the values stay for automation");
}
