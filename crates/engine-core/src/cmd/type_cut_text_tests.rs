use serde_json::{Value, json};

use crate::Session;

const HEADLINE: &str = "Enormous headline that cannot fit";

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 640, "height": 480, "resolution": 72})).unwrap();
    s
}

fn boxed(s: &mut Session, size: u32, height: f64) -> Value {
    s.execute("type.create", json!({"text": HEADLINE, "name": "Head", "box": [20, 20, 200, height], "size": size})).unwrap()
}

fn assert_silent(result: &Value) {
    assert!(result.get("textCut").is_none(), "{result}");
    assert!(result.get("warnings").is_none(), "{result}");
}

/// The reported height is the real one: a box that high shows everything, one a little lower does not.
fn assert_height_is_exact(s: &mut Session, needed: f64) {
    let taller = s.execute("type.edit", json!({"box": [20, 20, 200, needed]})).unwrap();
    assert_silent(&taller);
    assert_eq!(taller["lines"].as_array().unwrap().last().unwrap()["end"], HEADLINE.chars().count());
    let lower = s.execute("type.edit", json!({"box": [20, 20, 200, needed - 2.0]})).unwrap();
    assert!(lower["textCut"]["drawn"].as_u64().unwrap() < HEADLINE.chars().count() as u64, "{lower}");
}

#[test]
fn partly_cut_text_reports_the_lines_the_box_keeps() {
    let mut s = session();
    let created = boxed(&mut s, 70, 80.0);
    let cut = created["textCut"].clone();
    let info = s.execute("type.info", json!({})).unwrap();
    assert_eq!(info["textCut"], cut);
    assert_eq!(cut["drawn"], info["lines"].as_array().unwrap().last().unwrap()["end"]);
    assert!(cut["drawn"].as_u64().unwrap() > 0, "{cut}");
    assert_eq!(cut["characters"], HEADLINE.chars().count());
    let warning = created["warnings"][0].as_str().unwrap();
    assert!(warning.contains("\"Head\""), "{warning}");
    assert_height_is_exact(&mut s, cut["heightNeeded"].as_f64().unwrap());
}

#[test]
fn text_with_nothing_drawn_reports_zero() {
    let mut s = session();
    let cut = boxed(&mut s, 120, 80.0)["textCut"].clone();
    assert_eq!(cut["drawn"], 0);
    assert_height_is_exact(&mut s, cut["heightNeeded"].as_f64().unwrap());
}

#[test]
fn text_that_fits_and_point_text_report_nothing() {
    let mut s = session();
    assert_silent(&boxed(&mut s, 12, 80.0));
    assert_silent(&s.execute("type.info", json!({})).unwrap());
    // Only blank lines or an invisible character are left over: no letter is missing.
    for text in ["Hi\n\n\n\n", "Hi\n\u{200D}"] {
        let created = s.execute("type.create", json!({"text": text, "box": [20, 20, 200, 30], "size": 20})).unwrap();
        assert_silent(&created);
        let lines = s.execute("type.info", json!({})).unwrap()["lines"].clone();
        assert!(lines.as_array().unwrap().last().unwrap()["end"].as_u64().unwrap() < text.chars().count() as u64, "nothing left over: {lines}");
    }
    assert_silent(&s.execute("type.create", json!({"text": HEADLINE, "x": 20, "y": 200, "size": 120})).unwrap());
}

/// Negative paragraph spacing moves the last line back over earlier ones; the box still has to reach the furthest.
#[test]
fn the_needed_size_covers_the_furthest_line_not_the_last() {
    let mut s = session();
    for (orientation, small, key) in [("vertical", [0.0, 0.0, 10.0, 200.0], "widthNeeded"), ("horizontal", [0.0, 0.0, 200.0, 10.0], "heightNeeded")] {
        let text = json!({"text": "A\nB", "orientation": orientation, "box": small, "size": 40, "leading": 40, "spaceAfter": -60});
        let cut = s.execute("type.create", text).unwrap()["textCut"].clone();
        let mut enough = small;
        enough[if orientation == "vertical" { 2 } else { 3 }] = cut[key].as_f64().unwrap();
        assert_silent(&s.execute("type.edit", json!({"box": enough})).unwrap());
    }
}

#[test]
fn a_style_change_names_every_layer_it_cuts() {
    let mut s = session();
    let first = boxed(&mut s, 12, 80.0)["layer"].clone();
    let second = boxed(&mut s, 12, 80.0)["layer"].clone();
    let styled = s.execute("type.setStyle", json!({"layers": [first, second], "size": 70})).unwrap();
    assert_eq!(styled["textCut"]["characters"], HEADLINE.chars().count());
    let warnings = styled["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    for (warning, id) in warnings.iter().zip([&first, &second]) {
        assert!(warning.as_str().unwrap().contains(&format!("(layer {id})")), "{warning}");
    }
}

#[test]
fn vertical_type_reports_the_width_it_needs() {
    let mut s = session();
    let cut = s.execute("type.create", json!({"text": HEADLINE, "orientation": "vertical", "box": [20, 20, 80, 200], "size": 40})).unwrap()["textCut"].clone();
    assert!(cut.get("heightNeeded").is_none(), "{cut}");
    let needed = cut["widthNeeded"].as_f64().unwrap();
    assert_silent(&s.execute("type.edit", json!({"box": [20, 20, needed, 200]})).unwrap());
    assert!(s.execute("type.edit", json!({"box": [20, 20, needed - 2.0, 200]})).unwrap().get("textCut").is_some());
}
