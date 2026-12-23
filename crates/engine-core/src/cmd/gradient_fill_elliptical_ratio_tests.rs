//! Synthetic geometry and command regressions; no external renderer or PSD interoperability claim.

use photocraft_compose::gradient_fill;
use photocraft_doc::{Fill, LayerContent};
use photocraft_geom::Rect;
use serde_json::json;

use super::{CREATE, GET, SET};

fn session(style: &str, depth: u32) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":800,"height":600,"depth":depth,"background":"white"})).unwrap();
    s.execute(CREATE, json!({"from":[400,300],"to":[600,300],"style":style,"dither":false,"stops":[[0,"#000000"],[1,"#ffffff"]]})).unwrap();
    s
}

fn fill(s: &crate::Session) -> Fill {
    let d = s.active().unwrap();
    let LayerContent::Fill(f) = &d.doc.layer(d.active_layer.unwrap()).unwrap().content else { panic!("gradient fill") };
    f.clone()
}

#[test]
fn ratio_defaults_to_one_and_each_edit_or_unchanged_drag_has_one_undo() {
    for style in ["radial", "diamond"] {
        let mut s = session(style, 8);
        assert_eq!(s.execute(GET, json!({})).unwrap()["aspectRatio"], 1.0);
        let original = fill(&s);
        for ratio in [200.0 / 151.0, 20.0, 1.0] {
            let history = s.active().unwrap().history.past_len();
            s.execute(SET, json!({"aspectRatio":ratio,"gesture":"changeEllipticalRatio"})).unwrap();
            let d = s.active().unwrap();
            assert_eq!(d.history.past_len(), history + 1);
            assert_eq!(d.history.undo_label(), Some("Change elliptical ratio"));
            let got = s.execute(GET, json!({})).unwrap();
            assert!((got["aspectRatio"].as_f64().unwrap() - ratio).abs() < 1e-6);
            assert_eq!(got["from"], json!([400.0, 300.0]));
            assert_eq!(got["to"], json!([600.0, 300.0]));
            s.execute("edit.undo", json!({})).unwrap();
            assert_eq!(fill(&s), original);
        }
    }
}

#[test]
fn malformed_ratio_is_refused_without_changing_fill_or_history() {
    let mut s = session("radial", 8);
    let original = fill(&s);
    let history = s.active().unwrap().history.past_len();
    for ratio in [
        json!(0),
        json!(0.999),
        json!(20.001),
        json!(f64::from_bits(1.0f64.to_bits() - 1)),
        json!(f64::from_bits(20.0f64.to_bits() + 1)),
        json!(1e100),
        json!("2"),
        json!(null),
        json!(false),
        json!([]),
    ] {
        assert!(s.execute(SET, json!({"aspectRatio":ratio})).is_err());
        assert_eq!(fill(&s), original);
        assert_eq!(s.active().unwrap().history.past_len(), history);
    }
}

#[test]
fn elliptical_profile_and_vector_samples_agree_at_each_depth() {
    for style in ["radial", "diamond"] {
        for depth in [8, 16, 32] {
            let mut s = session(style, depth);
            s.execute(SET, json!({"aspectRatio":200.0/151.0})).unwrap();
            let f = fill(&s);
            let frame = s.active().unwrap().doc.bounds();
            let vector = photocraft_vector::Paint::from_fill(&f, (0.0, 0.0, 800.0, 600.0), (0.0, 0.0, 800.0, 600.0));
            let sample = |x, y| gradient_fill::render(&f, Rect::new(x, y, x + 1, y + 1), frame)[0];
            let horizontal = sample(599, 300);
            let vertical = sample(400, 450);
            assert!((horizontal[0] - vertical[0]).abs() < 0.02, "equal normalized reaches: {horizontal:?} {vertical:?}");
            assert!(vertical[0] > 0.98, "perpendicular radius reaches the end colour near 151 pixels");
            assert!(sample(400, 375)[0] < vertical[0], "inner sample stays inside the ramp");
            for (x, y) in [(500, 300), (400, 375), (400, 450)] {
                let cpu = sample(x, y);
                let v = vector.at(f64::from(x) + 0.5, f64::from(y) + 0.5);
                assert!(cpu.iter().zip(v).all(|(a, b)| (*a - b).abs() < 1e-4), "CPU/vector agree: {cpu:?} {v:?}");
            }
        }
    }
}

#[test]
fn other_gradient_styles_ignore_ratio_and_endpoint_edits_preserve_it() {
    for style in ["linear", "angle", "reflected"] {
        let mut s = session(style, 8);
        let before = fill(&s);
        s.execute(SET, json!({"aspectRatio":2})).unwrap();
        let frame = s.active().unwrap().doc.bounds();
        assert_eq!(
            gradient_fill::render(&before, Rect::new(400, 300, 410, 310), frame),
            gradient_fill::render(&fill(&s), Rect::new(400, 300, 410, 310), frame)
        );
        s.execute(SET, json!({"to":[550,350]})).unwrap();
        assert_eq!(s.execute(GET, json!({})).unwrap()["aspectRatio"], 2.0);
    }
}

#[test]
fn native_cmyk_uses_the_same_perpendicular_geometry() {
    use photocraft_color::{ColorMode, SampleType};
    for depth in SampleType::ALL {
        let mut f = Fill::gradient(
            vec![(0.0, photocraft_doc::Color::BLACK), (1.0, photocraft_doc::Color::WHITE)],
            0.0,
            0.5,
            photocraft_doc::GradientStyle::Radial,
            false,
        )
        .in_mode(ColorMode::Cmyk);
        if let Fill::Gradient { aspect_ratio, .. } = &mut f {
            *aspect_ratio = 2.0;
        }
        let frame = Rect::new(0, 0, 800, 600);
        let horizontal = gradient_fill::render_cmyk_fill(&f, Rect::new(499, 300, 500, 301), frame, depth).unwrap();
        let vertical = gradient_fill::render_cmyk_fill(&f, Rect::new(400, 349, 401, 350), frame, depth).unwrap();
        for channel in 0..5 {
            assert!(
                (horizontal.sample_channel(499, 300, channel) - vertical.sample_channel(400, 349, channel)).abs() < 0.01,
                "native ink channel {channel}, {depth:?}"
            );
        }
    }
}

#[test]
fn create_sets_a_vertical_ellipse_in_one_step_and_refuses_invalid_ratios() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":800,"height":600,"depth":8,"background":"white"})).unwrap();
    let before = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.past_len();
    let mut params = json!({
        "from":[400,300], "to":[400,500], "style":"radial", "dither":false,
        "stops":[[0,"#000000"],[1,"#ffffff"]]
    });
    for ratio in [json!(0), json!(f64::from_bits(20.0f64.to_bits() + 1)), json!("2"), json!(null)] {
        params["aspectRatio"] = ratio;
        let error = s.execute(CREATE, params.clone()).unwrap_err().to_string();
        assert!(error.contains(CREATE) && error.contains("aspectRatio"), "{error}");
        assert_eq!(s.active().unwrap().doc.as_ref(), before.as_ref());
        assert_eq!(s.active().unwrap().history.past_len(), history);
    }
    params["aspectRatio"] = json!(2);
    let created = s.execute(CREATE, params).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), history + 1);
    assert_eq!(s.execute(GET, json!({"layer":created["layer"]})).unwrap()["aspectRatio"], 2.0);

    // The handles lie on the vertical axis. It reaches white at 200px, whereas the horizontal
    // radius reaches white at 100px. This absolute check does not compare implementations.
    let f = fill(&s);
    let frame = s.active().unwrap().doc.bounds();
    let sample = |x, y| gradient_fill::render(&f, Rect::new(x, y, x + 1, y + 1), frame)[0][0];
    assert!(sample(500, 300) > 0.98, "short horizontal radius reaches the end");
    assert!(sample(400, 400) < 0.8, "the same distance on the long axis remains inside the ramp");
    assert!(sample(400, 500) > 0.98, "long vertical radius reaches the end");
}

#[test]
fn shape_gradient_presets_preserve_ratio_through_direct_apply_and_32_bit_selection() {
    for (depth, command) in [(8, "gradient.presets.apply"), (32, "gradient.presets.select")] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width":64,"height":48,"depth":depth})).unwrap();
        let id = s
            .execute(
                "shape.create",
                json!({
                    "rect":[8,8,40,30], "fill":{"gradient":{
                        "stops":[[0,"#cc3311"],[1,"#4422bb"]], "style":"radial", "aspectRatio":2
                    }}
                }),
            )
            .unwrap()["layer"]
            .as_u64()
            .unwrap();
        let info = |s: &mut crate::Session| s.execute("shape.info", json!({"layer":id})).unwrap();
        let before = info(&mut s);
        assert_eq!(before["fill"]["gradient"]["aspectRatio"], 2.0);
        let history = s.active().unwrap().history.past_len();
        let params = if depth == 32 { json!({"preset":"Green_01"}) } else { json!({"preset":"Black, White","layer":id}) };
        s.execute(command, params).unwrap();
        let after = info(&mut s);
        assert_eq!(after["fill"]["gradient"]["aspectRatio"], 2.0);
        assert_eq!(after["fill"]["gradient"]["style"], "radial");
        assert_ne!(after["fill"]["gradient"]["stops"], before["fill"]["gradient"]["stops"]);
        assert_eq!(s.active().unwrap().history.past_len(), history + 1);
    }
}
