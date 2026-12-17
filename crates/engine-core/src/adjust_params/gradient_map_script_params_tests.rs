use super::*;

#[test]
fn gradient_map_script_unknown_method_uses_classic() {
    let mut params = json!({"source": {"stops": [[-2, "#102030"], [2, "#ffcc33"]], "midpoints": [0.3], "smoothness": 0.8, "method": "classic"}});
    let classic = from_params("gradientMap", &params, None, ColorMode::Rgb).unwrap();
    params["source"].as_object_mut().unwrap().remove("method");
    assert_eq!(from_params("gradientMap", &params, None, ColorMode::Rgb).unwrap(), classic);
    for method in [json!("bogus"), json!(""), json!(42), Value::Null] {
        params["source"]["method"] = method;
        assert_eq!(from_params("gradientMap", &params, None, ColorMode::Rgb).unwrap(), classic);
    }
    params["source"]["method"] = json!("LINEAR");
    let linear = from_params("gradientMap", &params, None, ColorMode::Rgb).unwrap();
    assert_ne!(linear, classic);
    assert_eq!(to_params(&linear)["source"]["method"], "linear");
}

#[test]
fn gradient_map_source_midpoints_follow_their_stops_through_the_sort() {
    // Midpoints belong to the stop whose segment they bend, as the editor holds them: the black
    // stop's 0.8 stays on the black-to-red segment once the stops are sorted, and the segment
    // after red (the params' last stop, which held no midpoint) starts halfway.
    let midpoints = |params: &Value| {
        let actual = from_params("gradientMap", params, None, ColorMode::Rgb).unwrap();
        let source = &to_params(&actual)["source"];
        let stops = source["stops"].clone();
        let midpoints = source["midpoints"].as_array().unwrap().iter().map(|m| m.as_f64().unwrap()).collect::<Vec<_>>();
        (stops, midpoints)
    };
    let assert_midpoints = |actual: &[f64], expected: &[f64]| {
        assert_eq!(actual.len(), expected.len());
        for (actual, expected) in actual.iter().zip(expected) {
            assert!((actual - expected).abs() < 1e-6, "{actual} != {expected}");
        }
    };
    let params = json!({"source": {"stops": [[1, "#ffffff"], [0, "#000000"], [0.5, "#ff0000"]], "midpoints": [0.2, 0.8]}});
    let (stops, actual) = midpoints(&params);
    assert_eq!(stops, json!([[0.0, "#000000"], [0.5, "#ff0000"], [1.0, "#ffffff"]]));
    assert_midpoints(&actual, &[0.8, 0.5]);
    // Already-sorted stops keep their midpoints as given.
    let params = json!({"source": {"stops": [[0, "#000000"], [0.5, "#ff0000"], [1, "#ffffff"]], "midpoints": [0.2, 0.8]}});
    let (stops, actual) = midpoints(&params);
    assert_eq!(stops, json!([[0.0, "#000000"], [0.5, "#ff0000"], [1.0, "#ffffff"]]));
    assert_midpoints(&actual, &[0.2, 0.8]);
    // Equal-position stops keep their input order (stable sort), midpoints following each stop.
    let params = json!({"source": {"stops": [[0.5, "#ff0000"], [0, "#000000"], [0.5, "#00ff00"], [1, "#ffffff"]], "midpoints": [0.2, 0.8, 0.3]}});
    let (stops, actual) = midpoints(&params);
    assert_eq!(stops, json!([[0.0, "#000000"], [0.5, "#ff0000"], [0.5, "#00ff00"], [1.0, "#ffffff"]]));
    assert_midpoints(&actual, &[0.8, 0.2, 0.3]);
}

#[test]
fn gradient_map_script_accepts_the_existing_maximum_stop_count() {
    let stops = (0..64).map(|i| json!([f64::from(i) / 63.0, "#00ff00"])).collect::<Vec<_>>();
    for params in [json!({"stops": stops}), json!({"source": {"stops": stops}})] {
        let actual = from_params("gradientMap", &params, None, ColorMode::Rgb).unwrap();
        assert_eq!(to_params(&actual)["stops"].as_array().unwrap().len(), 64);
    }
}
