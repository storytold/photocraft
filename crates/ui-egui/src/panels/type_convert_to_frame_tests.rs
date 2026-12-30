use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{fields, top};
use egui::{Key, accesskit::Role};
use egui_kittest::kittest::Queryable;
use serde_json::json;

#[test]
fn the_first_quick_action_opens_convert_to_frame_for_both_kinds_of_type() {
    for paragraph in [false, true] {
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
            app.background_jobs = false;
            app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
            app.run("type.create", json!({"x": 100, "y": 150, "text": "Hello World", "size": 48})).unwrap();
            if paragraph {
                app.run("type.convertToParagraphText", json!({})).unwrap();
            }
            app.run("layer.setProps", json!({"name": "Headline"})).unwrap();
            app
        });
        h.run_steps(4);
        let st = h.state().session.active().unwrap();
        let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
        let actions = super::visible_quick_actions(h.state(), &layer.content);
        assert_eq!(actions[0], ("Convert to Frame", "layer.frame.convert"));
        let id = layer.id;
        let before = st.history.past_len();
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, actions[0].1, json!({})).unwrap();
        h.run_steps(4);
        h.get_by_role_and_label(Role::Dialog, "Add Frame to Layer");
        assert_eq!(fields(h.state(), top(h.state())).text("name"), Some("Headline"));
        h.key_press(Key::Escape);
        h.run_steps(4);
        assert!(h.query_by_role(Role::Dialog).is_none());
        let st = h.state().session.active().unwrap();
        assert_eq!(st.active_layer, Some(id));
        assert!(matches!(st.doc.layer(id).unwrap().content, photocraft_doc::LayerContent::Text(_)));
        assert_eq!(st.history.past_len(), before);
    }
}
