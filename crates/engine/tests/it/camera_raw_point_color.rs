//! Camera Raw's Point Color: `filter.cameraRaw` reads up to eight samples with the shared develop model's fields, each
//! value held to its documented range, and the develop changes the colours near a sample.

use serde_json::json;

#[test]
fn camera_raw_point_colors_are_read_and_held_to_their_ranges() {
    let samples: Vec<serde_json::Value> = (0..10).map(|_| json!({"lum": 0.6, "chroma": 0.15, "hue": 30.0, "hue_shift": 40.0})).collect();
    let p = photocraft_engine::lens_cmds::raw_params("filter.cameraRaw", &json!({"pointColors": samples})).expect("params parse");
    assert_eq!(p.point_colors.len(), 8, "at most eight samples");
    assert_eq!(p.point_colors[0].hue_shift, 40.0);
    assert_eq!(p.point_colors[0].range, 50.0, "an omitted range is the shared default");
    let wild = photocraft_engine::lens_cmds::raw_params(
        "filter.cameraRaw",
        &json!({"pointColors": [{"lum": 7.0, "chroma": -1.0, "hue_shift": 1e9, "variance": -1e9, "range": 500.0}]}),
    )
    .expect("params parse");
    let s = wild.point_colors[0];
    assert_eq!((s.lum, s.chroma, s.hue_shift, s.variance, s.range), (1.0, 0.0, 100.0, -100.0, 100.0));
}

#[test]
fn camera_raw_point_color_changes_the_colour_near_its_sample() {
    let pixel = |s: &photocraft_engine::Session| {
        let st = s.active().unwrap();
        let layer = st.active_layer.and_then(|id| st.doc.layer(id)).unwrap();
        layer.surface().unwrap().rgba(4, 4)
    };
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#cc1a1a"})).unwrap();
    let before = pixel(&s);
    // About the red's own OkLCh (linear light on sRGB's primaries), so the sample's range reaches it.
    s.execute("filter.cameraRaw", json!({"pointColors": [{"lum": 0.56, "chroma": 0.2, "hue": 27.0, "hue_shift": 100.0, "lum_shift": -60.0}]})).unwrap();
    let after = pixel(&s);
    assert!(before.iter().zip(after).any(|(a, b)| (a - b).abs() > 0.02), "the red changes: {before:?} -> {after:?}");
}

/// The levels measured in the reference application for a sampled red 204, 26, 26 (#22624), through the command.
#[test]
fn camera_raw_point_color_matches_the_measured_reds() {
    // The red's OkLCh, in linear light on sRGB's primaries.
    let sample = json!({"lum": 0.5401, "chroma": 0.2085, "hue": 27.96});
    for (change, want) in
        [(("hue_shift", 100.0), [183.0, 132.0, 0.0]), (("sat_shift", -100.0), [183.0, 111.0, 111.0]), (("lum_shift", 100.0), [255.0, 43.0, 43.0])]
    {
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": "#cc1a1a"})).unwrap();
        let mut point = sample.clone();
        point[change.0] = json!(change.1);
        s.execute("filter.cameraRaw", json!({"pointColors": [point]})).unwrap();
        let st = s.active().unwrap();
        let layer = st.active_layer.and_then(|id| st.doc.layer(id)).unwrap();
        let got = layer.surface().unwrap().rgba(4, 4).map(|v| v * 255.0);
        assert!(got.iter().zip(want).all(|(g, w): (&f32, f32)| (g - w).abs() <= 3.0), "{change:?}: {got:?}, measured {want:?}");
    }
}
