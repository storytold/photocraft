//! #27257: RAW Develop refuses colour mixer, colour grading and calibration values outside their range, in the filter and
//! in the adjustment layer alike.

use serde_json::{Value, json};

use crate::Session;

const FILTER: &str = "filter.cameraRaw";
const NEW_LAYER: &str = "layer.newAdjustmentLayer.rawDevelop";
const LISTS: [(&str, usize); 5] = [("hslHue", 8), ("hslSat", 8), ("hslLum", 8), ("calibrationHue", 3), ("calibrationSat", 3)];
const WHEELS: [&str; 4] = ["gradeShadows", "gradeMidtones", "gradeHighlights", "gradeGlobal"];

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    s
}

/// A list of `len` zeros with `value` in its last place.
fn list(len: usize, value: f64) -> Value {
    let mut items = vec![0.0; len];
    items[len - 1] = value;
    json!(items)
}

/// Runs `id`, which must be refused with a message that has every text in `says`, and change nothing.
fn refused(s: &mut Session, id: &str, params: Value, says: [&str; 2]) {
    let (doc, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
    let error = s.execute(id, params.clone()).expect_err(&format!("{id} {params}")).to_string();
    assert!(says.iter().all(|text| error.contains(text)), "{id} {params}: {error}");
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc), "{id} {params}");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "{id} {params}");
}

#[test]
fn values_past_either_end_are_refused_by_the_filter_and_the_layer() {
    let mut s = session();
    for id in [FILTER, NEW_LAYER] {
        for (key, len) in LISTS {
            for value in [-100.5, 200.0] {
                refused(&mut s, id, json!({key: list(len, value)}), [&format!("`{key}[{}]`", len - 1), "-100..100"]);
            }
        }
        for key in WHEELS {
            for (part, value, range) in [("sat", -1.0, "0..100"), ("sat", 150.0, "0..100"), ("lum", -101.0, "-100..100"), ("lum", 101.0, "-100..100")] {
                refused(&mut s, id, json!({key: {part: value}}), [&format!("`{key}.{part}`"), range]);
            }
        }
    }
    s.execute(NEW_LAYER, json!({})).unwrap();
    refused(&mut s, "layer.setAdjustment", json!({"hslHue": list(8, 200.0)}), ["`hslHue[7]`", "-100..100"]);
}

#[test]
fn both_ends_of_each_range_and_a_wheel_given_in_part_still_run() {
    for id in [FILTER, NEW_LAYER] {
        for end in [-100.0, 100.0] {
            let mut params: serde_json::Map<String, Value> = LISTS.iter().map(|(key, len)| ((*key).to_string(), list(*len, end))).collect();
            params.extend(WHEELS.iter().map(|key| ((*key).to_string(), json!({"sat": end.max(0.0), "lum": end}))));
            session().execute(id, Value::Object(params)).unwrap_or_else(|e| panic!("{id} {end}: {e}"));
        }
        session().execute(id, json!({"gradeShadows": {"sat": 20}})).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
}
