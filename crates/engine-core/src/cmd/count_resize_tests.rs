//! #11762: count points keep their document coordinates through Image Size, Canvas Size and Image
//! Rotation (right angles, flips and arbitrary), also off the new canvas; other marks still follow
//! the image. #33353: the same through Crop and Trim.

use serde_json::json;

#[test]
fn ruler_straighten_with_crop_asks_the_gate_for_its_rotation() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 600, "height": 400})).unwrap();
    // Straighten Layer is off for the Background (#12033).
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("image.analysis.rulerTool", json!({"start": [0, 0], "end": [100, 10]})).unwrap();
    let size = s.active().unwrap().doc.size;
    s.authorize = Some(|id, _| if id == "image.rotation.arbitrary" { Err(crate::EngineError::Other("denied".into())) } else { Ok(()) });
    assert!(s.execute("image.analysis.straightenLayer", json!({"crop": true})).is_err(), "the nested rotation is denied");
    s.authorize = None;
    assert_eq!(s.active().unwrap().doc.size, size, "nothing turned");
}

/// #33353: a selection crop, the Crop tool's frame (turned and resampled too) and Trim leave the
/// count points where they were, while the guides move with the image.
#[test]
fn crop_and_trim_keep_count_points() {
    for (id, params) in [
        ("image.crop", json!({})),
        ("image.crop", json!({"x": 10, "y": 5, "width": 40, "height": 30, "angle": 10, "targetWidth": 20, "targetHeight": 15})),
        ("image.trim", json!({})),
    ] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 60, "height": 40, "background": "transparent"})).unwrap();
        s.execute("view.newGuide", json!({"orientation": "vertical", "position": 20})).unwrap();
        s.execute("count.add", json!({"x": 4, "y": 6})).unwrap();
        s.execute("select.rect", json!({"x": 10, "y": 5, "width": 40, "height": 30})).unwrap();
        s.execute("edit.fill", json!({"color": "#000000"})).unwrap();
        let before = s.active().unwrap().doc.clone();

        s.execute(id, params.clone()).unwrap();
        let after = s.active().unwrap().doc.clone();
        assert_ne!(after.size, before.size, "{id} {params}");
        assert_ne!(after.guides, before.guides, "{id} {params}: guides follow the image");
        assert_eq!(after.measurement.count_groups, before.measurement.count_groups, "{id} {params}");

        assert!(s.undo());
        let undone = &s.active().unwrap().doc;
        assert_eq!((undone.size, &undone.guides, &undone.measurement), (before.size, &before.guides, &before.measurement), "{id} {params}: one undo");
    }
}
