//! #31349: the W, H, X and Y fields of the Frame section of Properties each carry a tooltip that says what they set.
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
fn width_height_x_and_y_carry_their_tooltips() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 600, "height": 400, "background": "white"})).unwrap();
    let r = app.run("layer.new.frame", json!({"x": 50, "y": 50, "width": 100, "height": 100})).unwrap();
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

    let described: Vec<(String, Option<String>)> = h
        .query_all_by_role(Role::SpinButton)
        .map(|n| (n.accesskit_node().label().unwrap_or_default().trim_end_matches(':').to_owned(), n.accesskit_node().description().map(|d| d.to_string())))
        .collect();
    for (label, tip) in [
        ("Width", "Set the width of the frame"),
        ("Height", "Set the height of the frame"),
        ("X", "Set the horizontal position of the frame"),
        ("Y", "Set the vertical position of the frame"),
    ] {
        let field = described.iter().find(|(l, _)| l == label);
        assert_eq!(field.map(|(_, t)| t.as_deref()), Some(Some(tip)), "{label}: {described:?}");
    }
}
