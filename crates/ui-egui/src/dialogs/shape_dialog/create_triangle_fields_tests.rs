use serde_json::{Value, json};

use super::tests::{app, click, confirm_by_id, layers, live, only_dialog, set};
use super::*;
use crate::state::Tool;
use photocraft_doc::LayerContent;
use photocraft_doc::vector::LiveShape;

fn fields(app: &PhotocraftApp) -> Value {
    app.framework.dialogs.get::<CreateShapeDialog>().and_then(CreateShapeDialog::json_fields).expect("Create Triangle fields")
}

#[test]
fn create_triangle_uses_the_active_outline_and_the_tool_radius() {
    let mut app = app();
    // The shape's contextual task bar (#29033) would take presses meant for the canvas.
    app.ui.panels.context_task_bar = false;
    app.ui.tool_options.corner_radius = 7.0;
    app.ui.tool_options.triangle_corner_radius = 5.0;
    click(&mut app, Tool::Triangle, [200.0, 150.0]);
    let id = only_dialog(&app);
    assert_eq!(fields(&app)["cornerRadius"], 5.0);
    set(&mut app, id, json!({"width": 150, "height": 80, "cornerRadius": 10, "fromCenter": true}));
    confirm_by_id(&mut app, id);

    let state = app.session.active().unwrap();
    let LayerContent::Shape(shape) = &state.doc.layer(state.active_layer.unwrap()).unwrap().content else { panic!("triangle shape layer") };
    let outline = crate::vector_ui::outline_bounds(&shape.path).expect("rounded outline");
    assert!(outline.width() < 150.0 && outline.height() < 80.0);
    assert_eq!(app.ui.tool_options.triangle_corner_radius, 10.0);
    assert_eq!(app.ui.tool_options.corner_radius, 7.0);

    click(&mut app, Tool::Triangle, [300.0, 230.0]);
    let id = only_dialog(&app);
    let shown = fields(&app);
    assert!((shown["width"].as_f64().unwrap() - outline.width()).abs() < 0.001);
    assert!((shown["height"].as_f64().unwrap() - outline.height()).abs() < 0.001);
    assert_eq!(shown["cornerRadius"], 10.0);
    set(&mut app, id, json!({"cornerRadius": 5000}));
    crate::dialogs::testing::cancel(&mut app, id).unwrap();
    assert_eq!(app.ui.tool_options.triangle_corner_radius, 10.0, "Cancel keeps the tool radius");
}

#[test]
fn create_triangle_starts_at_the_standard_size_on_a_pixel_layer() {
    let mut app = app();
    click(&mut app, Tool::Triangle, [50.0, 60.0]);
    let id = only_dialog(&app);
    set(&mut app, id, json!({"width": 150, "height": 80, "fromCenter": true}));
    confirm_by_id(&mut app, id);
    app.run("layer.new.layer", json!({})).unwrap();

    click(&mut app, Tool::Triangle, [300.0, 230.0]);
    only_dialog(&app);
    let shown = fields(&app);
    assert_eq!([shown["width"].clone(), shown["height"].clone()], [json!(100.0), json!(100.0)]);
    assert_eq!(shown["fromCenter"], false);
}

#[test]
fn create_triangle_keeps_the_dialog_memory_for_other_shape_kinds_and_accepts_a_large_radius() {
    let mut app = app();
    click(&mut app, Tool::Triangle, [50.0, 60.0]);
    let id = only_dialog(&app);
    set(&mut app, id, json!({"width": 150, "height": 80, "fromCenter": true}));
    confirm_by_id(&mut app, id);

    click(&mut app, Tool::Rectangle, [300.0, 230.0]);
    let id = only_dialog(&app);
    confirm_by_id(&mut app, id);

    click(&mut app, Tool::Triangle, [200.0, 160.0]);
    let id = only_dialog(&app);
    let shown = fields(&app);
    assert_eq!([shown["width"].clone(), shown["height"].clone()], [json!(150.0), json!(80.0)]);
    assert_eq!(shown["fromCenter"], true);

    set(&mut app, id, json!({"cornerRadius": 5000}));
    let before = layers(&app);
    confirm_by_id(&mut app, id);
    assert_eq!(layers(&app), before + 1);
    assert!(matches!(live(&app), LiveShape::Triangle { corner_radius: 5000.0, .. }));
    assert_eq!(app.ui.tool_options.triangle_corner_radius, 5000.0);
}
