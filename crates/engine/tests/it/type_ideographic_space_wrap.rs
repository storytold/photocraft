//! Ideographic spaces at a soft wrap start the next line or column, as full-width characters:
//! the character before them stays on the line it fits on (#11111).

use photocraft_engine::Session;
use serde_json::{Value, json};

const TEXT: &str = "一二三四五\u{3000}\u{3000}\u{3000}六七";

/// The `[start, end)` character ranges of the lines of a 20 px Type layer in a box five and a
/// half ems long, so five full-width characters fit on a line and a sixth does not.
fn lines(orientation: &str) -> Vec<(u64, u64)> {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 400, "resolution": 72, "background": "white"})).unwrap();
    let rect = if orientation == "vertical" { [100, 50, 200, 110] } else { [50, 50, 110, 200] };
    let id = s.execute("type.create", json!({"box": rect, "text": TEXT, "font": "BIZ UDMincho", "size": 20, "orientation": orientation})).unwrap()["layer"]
        .as_u64()
        .unwrap();
    let info = s.execute("type.info", json!({"layer": id})).unwrap();
    info["lines"].as_array().unwrap().iter().map(|l: &Value| (l["start"].as_u64().unwrap(), l["end"].as_u64().unwrap())).collect()
}

#[test]
fn ideographic_spaces_at_a_wrap_start_the_next_column_and_leave_the_last_character_behind() {
    for orientation in ["vertical", "horizontal"] {
        let lines = lines(orientation);
        assert!(lines.len() >= 2, "{orientation}: {lines:?}");
        assert_eq!(lines[0], (0, 5), "{orientation}: the first line keeps all five characters that fit: {lines:?}");
        assert_eq!(lines[1].0, 5, "{orientation}: the next line starts with the ideographic spaces: {lines:?}");
    }
}
