//! A Shapes drop carries the same stroke as the Custom Shape tool (#31957).
use super::shape_place;
use crate::PhotocraftApp;
use serde_json::json;

#[test]
fn dropping_a_shape_keeps_the_tool_stroke_independent_of_fill() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.ui.tool_options.shape_fill = false;
    app.ui.tool_options.stroke_width = 4.0;
    app.ui.tool_options.shape_stroke_color = [1.0, 0.0, 0.0, 1.0];
    let at = Some(egui::Pos2::ZERO);
    let params = shape_place(&app, "Heart", at);
    assert_eq!(params["stroke"], crate::tools::vector_ui::shapes::stroke_param(&app));
    assert_eq!(params["stroke"]["color"], json!([1.0, 0.0, 0.0, 1.0]));
    assert_eq!(params["stroke"]["width"], 4.0);
    assert!(params["fill"].is_null());
    assert!(shape_place(&app, "Heart", None).get("stroke").is_none());
    app.run("shape.presets.place", params).unwrap();

    app.ui.tool_options.stroke_width = 0.0;
    app.ui.tool_options.shape_fill = true;
    let params = shape_place(&app, "Heart", at);
    assert!(params.get("stroke").is_none());
    assert!(!params["fill"].is_null());
}

#[test]
fn a_stored_stroke_does_not_apply_to_path_or_pixels_drops() {
    use craft::draw::ui::shape::VectorMode;

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.ui.tool_options.stroke_width = 6.0;
    let at = Some(egui::Pos2::ZERO);
    for mode in [VectorMode::Path, VectorMode::Pixels] {
        app.ui.tool_options.shape_mode = mode;
        assert!(shape_place(&app, "Heart", at).get("stroke").is_none());
    }
    app.ui.tool_options.shape_mode = VectorMode::Shape;
    assert_eq!(shape_place(&app, "Heart", at)["stroke"]["width"], 6.0);
}
