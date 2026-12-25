//! #24857: Calculations' Source 2 section ends after its own Invert row. Blending, Opacity,
//! Scale and Offset, the Mask group and Result stay outside both source groups.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{set, top};

/// Image ▸ Calculations as its menu item opens it on a small red document, drawn on the app's own
/// context, with `fields` written as their controls would.
fn calculations(fields: &[(&str, Value)]) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 4, "height": 3})).expect("a document");
    app.run("edit.fill", json!({"color": "#ff0000"})).expect("fill the layer solid red");
    app.sync_views();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "image.calculations", json!({})).expect("the command opens its dialog");
    let id = top(&app);
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(900.0, 1200.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    for (key, value) in fields {
        set(h.state_mut(), id, key, value.clone()).unwrap_or_else(|e| panic!("the Calculations form takes {key}: {e}"));
        h.run_steps(3);
    }
    h
}

/// How many nodes inside the group captioned `group` carry the caption `label`.
fn inside(h: &Harness<'_, Box<PhotocraftApp>>, group: &str, label: &str) -> usize {
    h.get_by_role_and_label(Role::Group, group).query_all_by_label(label).count()
}

#[test]
fn each_source_group_holds_its_own_selectors_and_invert_row() {
    let h = calculations(&[]);
    for group in ["Source 1", "Source 2"] {
        let section = h.get_by_role_and_label(Role::Group, group);
        assert_eq!(section.query_all_by_role_and_label(Role::ComboBox, group).count(), 1, "{group} holds its document selector");
        let layer = format!("{group} Layer");
        assert_eq!(section.query_all_by_role_and_label(Role::ComboBox, &layer).count(), 1, "{group} holds its layer selector");
        assert_eq!(inside(&h, group, "Channel"), 1, "{group} holds its Channel row");
        assert_eq!(inside(&h, group, "Invert"), 1, "{group} holds its Invert row");
    }
    for label in ["Blending", "Opacity", "Result"] {
        assert_eq!(inside(&h, "Source 2", label), 0, "{label} is drawn outside the Source 2 group");
        assert!(h.query_all_by_label(label).count() > 0, "{label} is still drawn");
    }
}

/// With Add blending and the Mask group on, Scale, Offset and every row of the Mask group show, and
/// none of them is part of Source 2.
#[test]
fn scale_offset_and_the_mask_group_stand_outside_source_2() {
    let h = calculations(&[("blending", json!("add")), ("__mask", json!(true))]);
    for label in ["Scale", "Offset", "Source", "Layer"] {
        assert!(h.query_all_by_label(label).count() > 0, "{label} shows");
        assert_eq!(inside(&h, "Source 2", label), 0, "{label} is drawn outside the Source 2 group");
    }
    // The Mask group's own Channel and Invert rows are drawn too, but outside Source 2.
    assert_eq!(h.query_all_by_label("Channel").count(), 3, "Source 1, Source 2 and Mask each draw a Channel row");
    assert_eq!(inside(&h, "Source 2", "Channel"), 1, "only Source 2's own Channel row is in its group");
    assert_eq!(inside(&h, "Source 2", "Invert"), 1, "only Source 2's own Invert row is in its group");
}

#[test]
fn the_rows_keep_their_order() {
    let h = calculations(&[("blending", json!("add")), ("__mask", json!(true))]);
    let top = |label: &str| h.query_all_by_label(label).map(|n| n.rect().top()).fold(f32::INFINITY, f32::min);
    let order = ["Source 1", "Source 2", "Blending", "Opacity", "Scale", "Offset", "Layer", "Result"].map(top);
    assert!(order.iter().all(|t| t.is_finite()), "every row is drawn: {order:?}");
    assert!(order.windows(2).all(|w| w[0] < w[1]), "Source 1, Source 2, Blending, Opacity, Scale, Offset, the Mask group, Result from the top: {order:?}");
}
