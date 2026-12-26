//! #31558: a paragraph style clicked during a text edit is part of the edit's one state, Edit Type Layer, as in the
//! reference application.

use crate::app::framework::BuildApp;
use crate::{PhotocraftApp, Services};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

#[test]
fn a_style_clicked_first_leaves_one_edit_type_layer_after_the_commit() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    app.run("type.paragraphStyle.new", json!({"name": "Centered", "attrs": {"align": "center"}, "fromSelection": false})).unwrap();
    app.run("type.create", json!({"x": 20, "y": 80, "text": "Hello world", "size": 12})).unwrap();
    app.ui.tool = crate::state::Tool::Type;
    app.sync_views();
    let ctx = crate::canvas::testing::ctx(&app);
    crate::type_tool::edit_active(&mut app, &ctx).unwrap();
    let entries = |app: &PhotocraftApp| app.session.active().unwrap().history.entries();
    let before = entries(&app).len();
    let mut h =
        Harness::builder().with_size(egui::vec2(400.0, 500.0)).with_max_steps(64).build_app(|ui, app: &mut PhotocraftApp| super::panel(app, ui, true), app);
    h.run_steps(4);
    h.get_by_label("Centered").click();
    h.run_steps(4);
    crate::type_tool::commit(h.state_mut());
    assert_eq!(entries(h.state())[before..], ["Edit Type Layer"]);
}
