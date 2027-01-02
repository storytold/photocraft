//! #30740: Select › Load Selection greys Add to, Subtract from and Intersect with Selection while the document has no
//! selection, and keeps New Selection chosen; with a selection all four can be chosen.

use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const COMBINING: [&str; 3] = ["Add to Selection", "Subtract from Selection", "Intersect with Selection"];

/// Load Selection open over a document with a saved channel, with or without a live selection.
fn dialog(selected: bool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.run("select.rect", json!({"x": 2, "y": 2, "width": 10, "height": 10})).unwrap();
    app.run("select.saveSelection", json!({"name": "Saved"})).unwrap();
    if !selected {
        app.run("select.deselect", json!({})).unwrap();
    }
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

fn disabled(h: &H, label: &str) -> bool {
    h.get_by_role_and_label(Role::RadioButton, label).accesskit_node().is_disabled()
}

fn operation(h: &H) -> Option<String> {
    h.state().framework.dialogs.open_dialogs().iter().find_map(|d| d.fields.as_ref()?.get("operation")?.as_str().map(str::to_owned))
}

#[test]
fn without_a_selection_only_new_selection_can_be_chosen() {
    let mut h = dialog(false);
    assert!(!disabled(&h, "New Selection"));
    assert!(checked(&h, "New Selection"));
    for label in COMBINING {
        assert!(disabled(&h, label), "{label} is greyed without a selection");
    }
    h.get_by_role_and_label(Role::RadioButton, "Subtract from Selection").click();
    h.run_steps(3);
    assert_eq!(operation(&h).as_deref(), Some("new"), "a click on a greyed choice changes nothing");
    assert!(checked(&h, "New Selection"));
}

#[test]
fn with_a_selection_all_four_can_be_chosen() {
    let mut h = dialog(true);
    assert!(!disabled(&h, "New Selection"));
    for label in COMBINING {
        assert!(!disabled(&h, label), "{label} is available with a selection");
    }
    h.get_by_role_and_label(Role::RadioButton, "Intersect with Selection").click();
    h.run_steps(3);
    assert_eq!(operation(&h).as_deref(), Some("intersect"));
}
