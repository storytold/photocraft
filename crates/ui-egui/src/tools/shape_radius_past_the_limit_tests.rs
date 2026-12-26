//! #31383: a shape's radius is limited to what fits, but only once its field is left. Until then the text can go on.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{LayerContent, LayerId, LiveShape};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::state::Tool;

type App = Harness<'static, Box<PhotocraftApp>>;

/// The options bar of the Path Selection tool, or the Properties of the shape, for an active shape made with `params`.
fn harness(params: &Value, properties: bool) -> (App, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    app.run("shape.create", params.clone()).unwrap();
    app.sync_views();
    app.ui.tool = Tool::PathSelection;
    let id = app.session.active().unwrap().active_layer.unwrap();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1800.0, 900.0)).build_ui_state(
        move |ui, app| {
            if properties {
                crate::vector_ui::shape_properties(app, ui, id);
            } else {
                crate::panels::options_bar(app, ui);
            }
        },
        app,
    );
    h.run_steps(4);
    (h, id)
}

fn radius(h: &App, id: LayerId) -> f64 {
    let LayerContent::Shape(shape) = &h.state().session.active().unwrap().doc.layer(id).unwrap().content else { panic!("a shape layer") };
    match shape.live {
        Some(LiveShape::Rect { radii, .. }) => radii[0],
        Some(LiveShape::Triangle { corner_radius, .. }) => corner_radius,
        ref other => panic!("{other:?}"),
    }
}

/// Types `text` into the first field with this name, a frame for each character, and leaves the field.
fn type_slowly(h: &mut App, name: &str, text: &str) {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().as_deref() == Some(name)).unwrap_or_else(|| panic!("no {name}")).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    for character in text.chars() {
        h.event(egui::Event::Text(character.into()));
        h.run_steps(2);
    }
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
}

#[test]
fn a_radius_typed_digit_by_digit_is_limited_at_the_end() {
    let rect = json!({"kind": "roundedRect", "rect": [10, 10, 80, 60], "radii": [20, 20, 20, 20], "fill": "#ff0000"});
    let triangle = json!({"kind": "triangle", "rect": [10, 10, 120, 100], "cornerRadius": 5, "fill": "#ff0000"});
    for (params, properties, name) in [(&rect, false, "Radius"), (&triangle, true, "Corner radius")] {
        // The digits before the last ones are past the limit already.
        let (mut h, id) = harness(params, properties);
        type_slowly(&mut h, name, "200000");
        assert_eq!(crate::dialogs::alerts::alerts(h.state()).len(), 1, "{name}: past 150000 px");
        let limit = radius(&h, id);
        assert!((20.0..60.0).contains(&limit), "{name}: {limit}");

        let (mut h, id) = harness(params, properties);
        type_slowly(&mut h, name, "95");
        assert_eq!(
            (radius(&h, id), crate::dialogs::alerts::alerts(h.state()).len()),
            (limit, 0),
            "{name}: in the range of the field, but too large for the shape"
        );
        type_slowly(&mut h, name, "12");
        assert_eq!(radius(&h, id), 12.0, "{name}: one that fits");
    }
}
