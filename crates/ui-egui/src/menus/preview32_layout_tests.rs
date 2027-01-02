//! #27403: both methods of 32-bit Preview Options fit a narrow window.
use super::*;
use egui::accesskit::Role;
use egui_kittest::{Harness, kittest::Queryable};

const NOTE: &str = "There are no options for this HDR Toning method";
type Preview = Harness<'static, Box<PhotocraftApp>>;

fn check_layout(h: &Preview, compression: bool) {
    let ok = h.get_by_role_and_label(Role::Button, "OK").rect();
    let cancel = h.get_by_role_and_label(Role::Button, "Cancel").rect();
    let method = h.get_by_role_and_label(Role::ComboBox, "Method").rect();
    let window = h.ctx.layer_id_at(ok.center()).and_then(|layer| h.ctx.memory(|m| m.area_rect(layer.id))).unwrap();
    assert!(h.ctx.content_rect().contains_rect(window), "dialog {window:?}");
    assert!(window.contains_rect(ok) && window.contains_rect(cancel) && window.contains_rect(method));
    assert!(ok.bottom() <= cancel.top() && method.right() <= ok.left() && method.right() <= cancel.left());
    if compression {
        let note = h.get_by_label(NOTE).rect();
        assert!(window.contains_rect(note) && note.right() <= cancel.left(), "note {note:?}, buttons {cancel:?}");
    } else {
        assert!(h.query_by_label(NOTE).is_none());
    }
    for role in [Role::SpinButton, Role::Slider] {
        assert_eq!(h.query_all_by_role(role).count(), if compression { 0 } else { 2 }, "{role:?}");
    }
}

#[test]
fn changing_method_swaps_the_controls_and_keeps_the_edits() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 20, "height": 20, "depth": 32})).unwrap();
    let ctx = app.ctx().clone();
    PhotocraftApp::setup_context(&ctx, crate::theme::AppTheme::pro());
    open_preview32(&mut app).unwrap().unwrap();
    let id = app.framework.dialogs.open_dialogs().last().unwrap().id;
    let mut h = Harness::builder()
        .with_context(ctx.clone())
        .with_size(egui::vec2(420.0, 360.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    h.run_steps(4);
    check_layout(&h, false);
    let set = |h: &mut Preview, key, value| h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
    set(&mut h, "exposure", json!(1.5));
    set(&mut h, "gamma", json!(2.0));
    set(&mut h, "method", json!("highlightCompression"));
    h.run_steps(4);
    check_layout(&h, true);
    set(&mut h, "method", json!("exposureGamma"));
    h.run_steps(4);
    check_layout(&h, false);
    let fields = h.state().framework.dialogs.open_dialogs().last().unwrap().fields.clone().unwrap();
    assert_eq!(fields["exposure"], 1.5);
    assert_eq!(fields["gamma"], 2.0);

    set(&mut h, "method", json!("highlightCompression"));
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    open_preview32(h.state_mut()).unwrap().unwrap();
    h.run_steps(4);
    check_layout(&h, true);
}
