use super::*;
use crate::i18n::Lang;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::{Layer, LayerId};

fn frame_layer(app: &PhotocraftApp, id: LayerId) -> Layer {
    let st = app.session.active().unwrap();
    st.doc.walk().into_iter().find_map(|(_, _, l)| (l.id == id).then(|| l.clone())).expect("the frame")
}

#[test]
fn linked_dimensions_stay_inside_the_field_limits_after_rounding() {
    use super::properties::linked_size;
    assert_eq!(linked_size(49.0, 49.0, 1.0 / 49.0), [1.0, 1.0]);
    let [w, h] = linked_size(2.0, 145.0, 300_000.0 / 2.0);
    assert_eq!(h, 300_000.0);
    assert!((w * 145.0 - 2.0 * h).abs() < 1e-8);
}

#[test]
fn linked_dimensions_scale_about_the_top_left() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 600, "height": 400, "resolution": 72})).unwrap();
    let r = app.run("layer.new.frame", json!({"x": 50, "y": 50, "width": 100, "height": 50})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    app.sync_views();

    let mut h =
        Harness::builder().with_size(egui::vec2(400.0, 600.0)).with_context_setup(|ctx| PhotocraftApp::setup_context(ctx, Default::default())).build_ui_state(
            move |ui, app: &mut Box<PhotocraftApp>| {
                let _language = crate::i18n::language_scope(Lang::EN);
                let l = frame_layer(app, id);
                super::properties(app, ui, &l);
            },
            app,
        );
    h.run_steps(4);

    let before = h.state().session.active().unwrap().history.past_len();
    h.get_by_label("Constrain proportions").click();
    h.run_steps(4);
    assert_eq!(h.state().session.active().unwrap().history.past_len(), before);
    for (index, text, expected) in [(0, "160", [160., 80., 50., 50.]), (1, "60", [120., 60., 50., 50.])] {
        let count = h.state().session.active().unwrap().history.entries().len();
        h.query_all_by_role(Role::SpinButton).nth(index).expect("frame field").click();
        h.run_steps(2);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.event(egui::Event::Text(text.into()));
        h.run_steps(1);
        h.key_press(egui::Key::Enter);
        h.run_steps(4);

        let [a, b, c, d, x, y] = frame_layer(h.state(), id).frame.unwrap().transform.m;
        assert_eq!([a.hypot(b), c.hypot(d), x, y], expected, "{index} = {text}");
        assert_eq!(h.state().session.active().unwrap().history.entries().len(), count + 1);
    }
}
