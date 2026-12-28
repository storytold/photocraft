use super::*;
use crate::i18n::Lang;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Layer, LayerId};

fn frame_layer(app: &PhotocraftApp, id: LayerId) -> Layer {
    let st = app.session.active().unwrap();
    st.doc.walk().into_iter().find_map(|(_, _, l)| (l.id == id).then(|| l.clone())).expect("the frame")
}

#[test]
fn frame_fields_read_lengths_and_canvas_percentages() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 600, "height": 400, "resolution": 72})).unwrap();
    let r = app.run("layer.new.frame", json!({"x": 50, "y": 50, "width": 100, "height": 100})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    app.run("layer.frame.set", json!({"layer":id.0, "transform":[100.375, 0, 0, 100, 50, 50]})).unwrap();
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

    // A fractional transform still displays whole pixels. Opening the panel must not round the model.
    let width = h.query_all_by_role(Role::SpinButton).next().expect("width");
    assert_eq!(width.accesskit_node().value().unwrap().trim().trim_end_matches("px").trim(), "100");
    assert_eq!(frame_layer(h.state(), id).frame.unwrap().transform.m[0], 100.375);

    for (index, text, expected) in
        [(2, "2 in", 144.0), (0, "2 in", 144.0), (0, "50%", 300.0), (1, "50%", 200.0), (2, "25%", 150.0), (3, "25%", 100.0), (0, "123", 123.0)]
    {
        let count = h.state().session.active().unwrap().history.entries().len();
        h.query_all_by_role(Role::SpinButton).nth(index).expect("frame field").click();
        h.run_steps(2);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.event(egui::Event::Text(text.into()));
        h.run_steps(1);
        h.key_press(egui::Key::Enter);
        h.run_steps(4);

        let [a, b, c, d, x, y] = frame_layer(h.state(), id).frame.unwrap().transform.m;
        assert_eq!([a.hypot(b), c.hypot(d), x, y][index], expected, "{index} = {text}");
        assert_eq!(h.state().session.active().unwrap().history.entries().len(), count + 1);
    }
}
