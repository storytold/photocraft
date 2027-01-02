//! #31599: Picture Frame field defaults, ranges, margin scaling, and `margin: 0` compatibility.

use photocraft_algo::render2::{FRAME_STYLES, FrameSpec};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::render_cmds::PICTURE_FRAME;

fn run_frame(width: u32, height: u32, params: Value) -> (Value, Vec<f32>) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": width, "height": height})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let res = s.execute(PICTURE_FRAME, params).unwrap();
    let st = s.active().unwrap();
    let surf = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    let px = surf.read_region(Rect::new(0, 0, width as i32, height as i32));
    (res, px)
}

fn edge_distance(width: u32, height: u32, px: &[f32]) -> (u32, u32, u32, u32) {
    let w = width as usize;
    let h = height as usize;
    let mut min_x = w;
    let mut max_x = 0;
    let mut min_y = h;
    let mut max_y = 0;
    for (i, chunk) in px.as_chunks::<4>().0.iter().enumerate() {
        if chunk[3] > 0.05 {
            let x = i % w;
            let y = i / w;
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
    }
    assert!(min_x <= max_x && min_y <= max_y, "frame drew no visible pixels");
    (min_x as u32, min_y as u32, (w - 1 - max_x) as u32, (h - 1 - max_y) as u32)
}

fn run_err(params: Value) -> String {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 160, "height": 120})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute(PICTURE_FRAME, params).unwrap_err().to_string()
}

#[test]
fn schema_and_command_defaults_match_reference() {
    crate::install().unwrap();
    let spec = crate::commands::find(PICTURE_FRAME).expect("command registered");
    let schema = crate::param_schema::of(spec).expect("parameter schema");
    for (key, min, max, default) in
        [("margin", 1.0, 100.0, 14.0), ("size", 1.0, 100.0, 20.0), ("arrangement", 1.0, 200.0, 1.0), ("lines", 1.0, 30.0, 15.0), ("thickness", 1.0, 200.0, 5.0)]
    {
        let p = schema.param(key).unwrap_or_else(|| panic!("missing param {key}"));
        assert_eq!(p.range(), Some((min, max)), "{key} range");
        assert!(p.accepts(&json!(min)), "{key} accepts min {min}");
        assert!(p.accepts(&json!(max)), "{key} accepts max {max}");
        assert!(!p.accepts(&json!(min - 1.0)), "{key} rejects below min");
        assert!(!p.accepts(&json!(max + 1.0)), "{key} rejects above max");
        assert_eq!(p.default(), Some(&crate::param_schema::DefaultValue::Num(default)), "{key} default");
    }

    let d = FrameSpec::default();
    assert_eq!(d.margin, 14.0);
    assert_eq!(d.size, 20.0);
    assert_eq!(d.arrangement, 1.0);
    assert_eq!(d.lines, 15);
    assert_eq!(d.thickness, 5.0);

    let (_, implicit) = run_frame(200, 150, json!({}));
    let (_, explicit) = run_frame(200, 150, json!({"margin": 14, "size": 20, "arrangement": 1, "lines": 15, "thickness": 5}));
    assert_eq!(implicit, explicit, "default command call matches explicit reference defaults");

    for bad in [
        json!({"size": 0}),
        json!({"size": 101}),
        json!({"arrangement": 0}),
        json!({"arrangement": 201}),
        json!({"lines": 0}),
        json!({"lines": 31}),
        json!({"thickness": 0}),
        json!({"thickness": 201}),
    ] {
        let err = run_err(bad.clone());
        assert!(!err.is_empty(), "{bad} rejected");
    }
}

#[test]
fn margin_distance_matches_reference_and_grows_with_margin_and_short_side() {
    let (_, px_400) = run_frame(400, 300, json!({"margin": 14}));
    let (l, t, r, b) = edge_distance(400, 300, &px_400);
    let min_edge_400 = l.min(t).min(r).min(b);
    assert!((14..=20).contains(&min_edge_400), "400x300 margin 14 outer distance was {min_edge_400} px ({l}, {t}, {r}, {b})");

    let (_, px_200) = run_frame(200, 150, json!({"margin": 14}));
    let (l2, t2, r2, b2) = edge_distance(200, 150, &px_200);
    let min_edge_200 = l2.min(t2).min(r2).min(b2);

    let (_, px_100) = run_frame(100, 300, json!({"margin": 14}));
    let (l1, t1, r1, b1) = edge_distance(100, 300, &px_100);
    let min_edge_100 = l1.min(t1).min(r1).min(b1);

    assert!(
        min_edge_100 < min_edge_200 && min_edge_200 < min_edge_400,
        "grows with shorter side: 100->{min_edge_100}, 150->{min_edge_200}, 300->{min_edge_400}"
    );

    let mut prev = 0;
    for m in [1, 14, 30, 60, 100] {
        let (_, px) = run_frame(400, 300, json!({"margin": m}));
        let (ml, mt, mr, mb) = edge_distance(400, 300, &px);
        let d = ml.min(mt).min(mr).min(mb);
        assert!(d > prev, "margin {m} distance {d} should exceed previous {prev}");
        prev = d;
    }
}

#[test]
fn raising_each_field_to_its_upper_limit_changes_the_result() {
    let (_, m50) = run_frame(400, 300, json!({"margin": 50}));
    let (res100, m100) = run_frame(400, 300, json!({"margin": 100}));
    assert_ne!(m50, m100, "margin 100 differs from 50");
    let bounds = res100["bounds"].as_array().expect("margin 100 draws inside the document");
    let (x0, y0, x1, y1) = (bounds[0].as_i64().unwrap(), bounds[1].as_i64().unwrap(), bounds[2].as_i64().unwrap(), bounds[3].as_i64().unwrap());
    assert!(x0 > 0 && y0 > 0 && x1 < 400 && y1 < 300 && x1 - x0 > 40 && y1 - y0 > 40, "margin 100 still draws a frame inside the document: {bounds:?}");

    let (_, arr100) = run_frame(400, 300, json!({"arrangement": 100}));
    let (_, arr200) = run_frame(400, 300, json!({"arrangement": 200}));
    assert_ne!(arr100, arr200, "arrangement 200 differs from 100");

    let (_, lines5) = run_frame(400, 300, json!({"frame": "waves", "lines": 5}));
    let (_, lines15) = run_frame(400, 300, json!({"frame": "waves", "lines": 15}));
    let (_, lines30) = run_frame(400, 300, json!({"frame": "waves", "lines": 30}));
    assert_ne!(lines5, lines15, "lines 15 differs from 5");
    assert_ne!(lines15, lines30, "lines 30 differs from 15");

    let (_, thick100) = run_frame(400, 300, json!({"thickness": 100}));
    let (_, thick200) = run_frame(400, 300, json!({"thickness": 200}));
    assert_ne!(thick100, thick200, "thickness 200 differs from 100");
}

#[test]
fn every_design_draws_on_all_four_sides_with_the_new_defaults() {
    let (w, h) = (400usize, 300usize);
    for (idx, name) in FRAME_STYLES.iter().enumerate() {
        let (_, px) = run_frame(w as u32, h as u32, json!({"frame": idx + 1}));
        let mut top = false;
        let mut bottom = false;
        let mut left = false;
        let mut right = false;
        for (i, chunk) in px.as_chunks::<4>().0.iter().enumerate() {
            if chunk[3] > 0.05 {
                let x = i % w;
                let y = i / w;
                if y < h / 4 && x > w / 4 && x < 3 * w / 4 {
                    top = true;
                }
                if y > 3 * h / 4 && x > w / 4 && x < 3 * w / 4 {
                    bottom = true;
                }
                if x < w / 4 && y > h / 4 && y < 3 * h / 4 {
                    left = true;
                }
                if x > 3 * w / 4 && y > h / 4 && y < 3 * h / 4 {
                    right = true;
                }
            }
        }
        assert!(top && bottom && left && right, "design {name} missing a side: top={top} bottom={bottom} left={left} right={right}");
    }
}

#[test]
fn recorded_margin_zero_plays_using_closest_allowed_value() {
    let (_, m0) = run_frame(200, 150, json!({"margin": 0}));
    let (_, m_neg) = run_frame(200, 150, json!({"margin": -5}));
    let (_, m1) = run_frame(200, 150, json!({"margin": 1}));
    assert_eq!(m0, m1, "margin 0 plays with the closest allowed value (1)");
    assert_eq!(m_neg, m1, "margin -5 plays with the closest allowed value (1)");

    let (_, m500) = run_frame(200, 150, json!({"margin": 500}));
    let (_, m100) = run_frame(200, 150, json!({"margin": 100}));
    assert_eq!(m500, m100, "margin 500 plays with the closest allowed value (100)");
}

#[test]
fn low_thickness_values_produce_distinct_strokes_on_small_and_medium_canvases() {
    for (w, h) in [(200u32, 150u32), (400, 300)] {
        let (_, t1) = run_frame(w, h, json!({"frame": "doubleLine", "thickness": 1}));
        let (_, t5) = run_frame(w, h, json!({"frame": "doubleLine", "thickness": 5}));
        let (_, t10) = run_frame(w, h, json!({"frame": "doubleLine", "thickness": 10}));
        assert_ne!(t1, t5, "{w}x{h}: thickness 1 and 5 should differ");
        assert_ne!(t5, t10, "{w}x{h}: thickness 5 and 10 should differ");
    }
}

#[test]
fn double_line_with_many_wide_lines_stays_inside_the_frame_band() {
    let double_line = FRAME_STYLES.iter().position(|n| *n == "doubleLine").expect("doubleLine design") + 1;
    // The last value is the smallest distance the lines may come to the canvas edge.
    for (w, h, params, min_edge) in [
        (400u32, 300u32, json!({"frame": double_line, "lines": 30, "thickness": 200}), 1),
        (400, 300, json!({"frame": double_line, "lines": 15, "thickness": 200}), 1),
        (200, 150, json!({"frame": double_line}), 1),
        (32, 32, json!({"frame": double_line}), 0),
        (32, 32, json!({"frame": double_line, "lines": 30, "thickness": 200}), 0),
    ] {
        let (_, px) = run_frame(w, h, params.clone());
        let (l, t, r, b) = edge_distance(w, h, &px);
        assert!(l.min(t).min(r).min(b) >= min_edge, "{w}x{h} {params}: lines reach the canvas edge ({l}, {t}, {r}, {b})");
        let (cx0, cx1, cy0, cy1) = (w as usize / 4, 3 * w as usize / 4, h as usize / 4, 3 * h as usize / 4);
        for (i, chunk) in px.as_chunks::<4>().0.iter().enumerate() {
            let (x, y) = (i % w as usize, i / w as usize);
            assert!(!(chunk[3] > 0.05 && x >= cx0 && x < cx1 && y >= cy0 && y < cy1), "{w}x{h} {params}: stray stroke at ({x}, {y})");
        }
    }
}

#[test]
fn double_line_stack_keeps_its_opening_and_moves_with_the_margin() {
    let double_line = FRAME_STYLES.iter().position(|n| *n == "doubleLine").expect("doubleLine design") + 1;
    // A wide margin leaves a small picture opening: opposite sides of the stack must not meet in it.
    let (w, h) = (400usize, 300usize);
    let (_, px) = run_frame(w as u32, h as u32, json!({"frame": double_line, "margin": 100, "lines": 30, "thickness": 200}));
    for y in [h / 2 - 1, h / 2] {
        let a = px[(y * w + w / 2) * 4 + 3];
        assert!(a <= 0.05, "the picture opening is filled at row {y} (alpha {a})");
    }

    // When the line spacing is limited by the room, a larger margin still moves the outer line inwards.
    let mut prev = 0.0f32;
    for m in [8, 16, 24, 40] {
        let (_, px) = run_frame(400, 300, json!({"frame": double_line, "margin": m, "size": 100, "lines": 5, "thickness": 100}));
        let top = (0..300usize).find(|y| px[(y * 400 + 200) * 4 + 3] > 0.05).expect("top line drawn") as f32;
        assert!(top > prev, "margin {m}: outer line at {top} should be further in than {prev}");
        prev = top;
    }
}

#[test]
fn waves_keep_their_displacement_off_the_canvas_edge() {
    for (w, h) in [(200u32, 150u32), (400, 300)] {
        let (_, px) = run_frame(w, h, json!({"frame": "waves", "lines": 30, "thickness": 200}));
        let (l, t, r, b) = edge_distance(w, h, &px);
        assert!(l.min(t).min(r).min(b) >= 1, "{w}x{h}: waves reach the canvas edge ({l}, {t}, {r}, {b})");
    }
}
