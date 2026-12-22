use photocraft_geom::Rect;
use serde_json::json;

#[test]
fn blending_names_the_edited_filter_and_leaves_scripted_visibility_alone() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("setup", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(0, 0, 32, 24), &[0.2, 0.3, 0.5, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    s.execute("filter.other.offset", json!({"horizontal": 4, "undefinedAreas": "transparent"})).unwrap();
    s.execute("layer.smartFilter.setVisible", json!({"index": 0, "visible": false})).unwrap();

    let command = "layer.smartFilter.blendingOptions";
    s.execute(command, json!({"index": 0, "opacity": 0.5})).unwrap();
    let state = s.active().unwrap();
    assert_eq!(state.history.undo_label(), Some("Edit Filter Blending Options( Gaussian Blur )"));
    let blur = &super::smart(&state.doc, state.active_layer.unwrap()).unwrap().smart_filters[0];
    assert!(!blur.visible);
    assert!((blur.opacity - 0.5).abs() < f32::EPSILON);

    // The dialog opts in through the same checked command as a script.
    s.execute(command, json!({"index": 0, "opacity": 0.5, "showFilter": true})).unwrap();
    let state = s.active().unwrap();
    assert!(super::smart(&state.doc, state.active_layer.unwrap()).unwrap().smart_filters[0].visible);

    // Without an index the command targets the top filter.
    s.execute(command, json!({"opacity": 0.75})).unwrap();
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Edit Filter Blending Options( Offset )"));
    s.execute("filter.stylize.findEdges", json!({})).unwrap();
    s.execute(command, json!({"opacity": 0.25})).unwrap();
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Smart Filter Blending Options"));
}
