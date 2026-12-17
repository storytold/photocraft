//! #14232: a 32-bit Assign Profile dialog must not offer an actionable untagged choice.

use craft::ui::patterns::form_dialogs::{HostedParamDialog, Param, ParamKind};
use craft::ui::runtime::memory::set_saved_value;
use egui::accesskit::Role;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use serde_json::json;

use crate::PhotocraftApp;

#[test]
fn assign_profile_disables_untagged_only_at_32_bit() {
    const COMMAND: &str = "edit.assignProfile";
    let spec = photocraft_engine::commands::find(COMMAND).unwrap();
    let row = Param::parse_list(spec.params).into_iter().find(|param| param.key == "profile").unwrap();
    let ParamKind::Choice { options, .. } = row.kind else { panic!("the profile row is a select") };
    let none_label = options.iter().find(|(id, _)| id == "none").unwrap().1.as_str();

    for depth in [8, 16, 32] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 8, "height": 8, "depth": depth})).unwrap();
        app.sync_views();
        let key = super::assign_profile_memory_key(&app).unwrap();
        set_saved_value(app.ctx(), &key, Some("none".to_owned()));
        let id = super::open(&mut app, COMMAND).unwrap();
        let mut h = Harness::builder()
            .with_context(app.ctx().clone())
            .with_size(egui::vec2(1200.0, 900.0))
            .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
        PhotocraftApp::setup_context(&h.ctx, Default::default());
        h.run_steps(4);
        let profile = |app: &PhotocraftApp| app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().text("profile").unwrap().to_owned();
        assert_eq!(profile(h.state()) == "none", depth != 32, "reopening at {depth} bits");
        let ctx = h.ctx.clone();
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, "profile", json!("working")).unwrap();
        h.run_steps(3);
        h.get_by_role(Role::ComboBox).click();
        h.run_steps(3);
        let none = h.get_by_role_and_label(Role::ListBoxOption, none_label);
        assert_eq!(none.accesskit_node().is_disabled(), depth == 32, "the menu offers the same option at {depth} bits");
        none.click();
        h.run_steps(3);
        assert_eq!(profile(h.state()), if depth == 32 { "working" } else { "none" }, "clicking at {depth} bits");
        let direct = h.state_mut().framework.dialogs.set_json_field(&ctx, id, "profile", json!("none"));
        assert_eq!(direct.is_err(), depth == 32, "the dialog control path agrees at {depth} bits");
    }
}
