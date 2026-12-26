//! The two-pixel gutter threshold applies after unit conversion, before fitting the cells (#31265).

use serde_json::json;

#[test]
fn sub_two_pixel_gutters_do_not_consume_space_or_split_guides() {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 800, "height": 600, "resolution": 300})).unwrap();
    for layout in [
        json!({"columns": 4, "gutter": 1.9, "clearExisting": true}),
        json!({"columns": 4, "width": 200, "gutter": 1, "clearExisting": true}),
        json!({"columns": 4, "gutter": "0.005 in", "clearExisting": true}),
    ] {
        session.execute("view.newGuideLayout", layout).unwrap();
        assert_eq!(session.active().unwrap().doc.guides.vertical, [0.0, 200.0, 400.0, 600.0, 800.0]);
    }

    let layout = json!({"columns": 4, "gutter": 2, "rows": 2, "rowGutter": 1.9, "clearExisting": true});
    session.execute("view.newGuideLayout", layout).unwrap();
    let guides = &session.active().unwrap().doc.guides;
    assert_eq!(guides.vertical.len(), 8);
    assert_eq!(guides.vertical[2] - guides.vertical[1], 2.0);
    assert_eq!(guides.horizontal, [0.0, 300.0, 600.0]);
}
