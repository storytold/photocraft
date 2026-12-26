//! The Move tool's compact options remain named, stateful controls and leave more room for alignment.

use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

#[test]
fn narrow_move_options_keep_their_state_and_make_room_for_alignment() {
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 200, "height": 160})).unwrap();
        app.ui.tool = Tool::Move;
        app.ui.tool_options.move_auto_select = true;
        app.ui.tool_options.move_show_transform = false;
        app
    });
    h.run_steps(5);
    let align_left = |h: &Harness<'_, Box<PhotocraftApp>>| {
        h.query_all_by_label("Align left edges").min_by(|a, b| a.rect().top().total_cmp(&b.rect().top())).expect("the options bar's align strip").rect().left()
    };
    for (label, state) in [("Auto-Select:", Toggled::True), ("Show Transform Controls", Toggled::False)] {
        assert_eq!(h.get_by_role_and_label(Role::CheckBox, label).accesskit_node().toggled(), Some(state));
    }
    let wide = align_left(&h);

    h.state_mut().run("prefs.set", json!({"path": "workspace.enableNarrowOptionsBar", "value": true})).unwrap();
    h.run_steps(5);
    assert!(align_left(&h) < wide, "the align strip moves left");
    for (label, state) in [("Auto-Select:", Toggled::True), ("Show Transform Controls", Toggled::False)] {
        assert_eq!(h.get_by_role_and_label(Role::Button, label).accesskit_node().toggled(), Some(state));
    }
    h.get_by_role_and_label(Role::Button, "Auto-Select:").click();
    h.run_steps(4);
    assert!(!h.state().ui.tool_options.move_auto_select);
    h.get_by_role_and_label(Role::Button, "Show Transform Controls").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Space);
    h.run_steps(4);
    assert!(h.state().ui.tool_options.move_show_transform);

    h.state_mut().run("prefs.set", json!({"path": "workspace.enableNarrowOptionsBar", "value": false})).unwrap();
    h.run_steps(5);
    assert_eq!(align_left(&h), wide, "the regular-width strip returns");
    assert_eq!(h.get_by_role_and_label(Role::CheckBox, "Auto-Select:").accesskit_node().toggled(), Some(Toggled::False));
    assert_eq!(h.get_by_role_and_label(Role::CheckBox, "Show Transform Controls").accesskit_node().toggled(), Some(Toggled::True));
}
