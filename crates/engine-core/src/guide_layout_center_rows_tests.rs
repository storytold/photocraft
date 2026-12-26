//! Center Columns does not center fixed-height rows (#31264).

use serde_json::json;

#[test]
fn columns_center_while_rows_start_at_the_top() {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 800, "height": 600})).unwrap();
    let layout = json!({"columns": 4, "width": 100, "rows": 2, "height": 100, "centerColumns": true});
    session.execute("view.newGuideLayout", layout).unwrap();
    let guides = &session.active().unwrap().doc.guides;
    assert_eq!(guides.vertical, [200.0, 300.0, 400.0, 500.0, 600.0]);
    assert_eq!(guides.horizontal, [0.0, 100.0, 200.0]);
}
