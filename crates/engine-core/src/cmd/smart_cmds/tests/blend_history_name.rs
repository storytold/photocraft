use photocraft_geom::Rect;
use serde_json::json;

fn smart_layer() -> crate::Session {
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
    s
}

#[test]
fn blending_names_the_edited_filter_and_leaves_scripted_visibility_alone() {
    let mut s = smart_layer();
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

#[test]
fn blending_uses_the_filter_row_name_and_names_dialogs_without_a_menu_ellipsis() {
    for (command, params, expected) in [
        ("image.adjustments.vibrance", json!({"vibrance": 35}), "Edit Filter Blending Options( Color and vibrance )"),
        ("filter.blurGallery.pathBlur", json!({"paths": []}), "Edit Filter Blending Options( Blur Gallery )"),
        ("filter.render.clouds", json!({"seed": 5}), "Edit Filter Blending Options( Clouds )"),
        ("filter.render.differenceClouds", json!({"seed": 9}), "Edit Filter Blending Options( Difference Clouds )"),
    ] {
        let mut s = smart_layer();
        s.execute(command, params).unwrap();
        let state = s.active().unwrap();
        assert_eq!(super::smart(&state.doc, state.active_layer.unwrap()).unwrap().smart_filters[0].command, command);
        let before = state.history.past_len();
        s.execute("layer.smartFilter.blendingOptions", json!({"opacity": 0.5})).unwrap();
        assert_eq!(s.active().unwrap().history.past_len(), before + 1, "{command}");
        assert_eq!(s.active().unwrap().history.undo_label(), Some(expected), "{command}");
        assert!(s.undo(), "{command}");
        assert_eq!(s.active().unwrap().history.redo_label(), Some(expected), "{command}");
    }
}
