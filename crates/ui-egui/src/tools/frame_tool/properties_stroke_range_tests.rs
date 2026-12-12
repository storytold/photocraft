//! #20782: the Properties section's frame stroke width takes the engine's range; a typed width past it lands on the
//! closest value with the out-of-range alert, as the frame task bar's width does.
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
fn a_width_typed_past_the_range_lands_on_the_maximum_with_the_alert() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 600, "height": 400, "background": "white"})).unwrap();
    let r = app.run("layer.new.frame", json!({"x": 50, "y": 50, "width": 100, "height": 100})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    app.run("layer.frame.set", json!({"layer": id.0, "stroke": {"width": 1.0}})).unwrap();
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

    let past = STROKE_WIDTH.end() + 100.0;
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().as_deref() == Some("Stroke:")).expect("the stroke width field").click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(past.to_string()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);

    let width = frame_layer(h.state(), id).frame.and_then(|f| f.stroke).map(|s| f64::from(s.width));
    assert_eq!(width, Some(*STROKE_WIDTH.end()), "the typed width lands on the closest value in range");
    assert_eq!(crate::dialogs::alerts::alerts(h.state()).len(), 1, "the clamp is announced with the range alert");
}
