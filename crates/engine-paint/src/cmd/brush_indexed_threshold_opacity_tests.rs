//! #17602: Indexed and Bitmap Brush paints fully at opacity ≥ 50 % and nothing below; flow and softness ignored.

use serde_json::json;

use crate::Session;

fn indexed() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 80, "background": "white"})).unwrap();
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "forced": "none"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s
}

fn bitmap() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 80, "mode": "grayscale", "background": "white"})).unwrap();
    s.execute("image.mode.bitmap", json!({})).unwrap();
    s
}

fn paint(s: &mut Session, opacity: f32, flow: f32, hardness: f32, size: f32) {
    s.execute(
        "paint.stroke",
        json!({
            "points": [[40, 40]],
            "size": size,
            "hardness": hardness,
            "opacity": opacity,
            "flow": flow,
            "color": "#ff0000",
            "spacing": 1.0,
            "spacingEnabled": false,
        }),
    )
    .unwrap();
}

fn changed_pixels(s: &Session) -> usize {
    let st = s.active().unwrap();
    let id = st.active_layer.unwrap();
    let layer = st.doc.layer(id).unwrap();
    let surf = layer.surface().unwrap();
    let b = surf.content_bounds();
    let mut n = 0;
    for y in b.y0..b.y1 {
        for x in b.x0..b.x1 {
            let c = surf.rgba(x, y);
            // Count pixels that are not the white background.
            if (c[0] + c[1] + c[2]) < 2.9 {
                n += 1;
            }
        }
    }
    n
}

#[test]
fn indexed_opacity_threshold_at_fifty_percent() {
    for (opacity, expect_paint) in [(1.0, true), (0.75, true), (0.51, true), (0.50, true), (0.49, false), (0.25, false), (0.01, false)] {
        let mut s = indexed();
        paint(&mut s, opacity, 1.0, 1.0, 21.0);
        let n = changed_pixels(&s);
        assert_eq!(n > 0, expect_paint, "opacity {opacity}: changed={n}");
    }
}

#[test]
fn indexed_flow_is_ignored_at_full_opacity() {
    for flow in [0.5, 0.49, 0.01] {
        let mut s = indexed();
        paint(&mut s, 1.0, flow, 1.0, 21.0);
        assert!(changed_pixels(&s) > 0, "flow {flow} at opacity 100% still paints");
    }
}

#[test]
fn soft_tip_becomes_a_full_hard_disc() {
    let mut soft = indexed();
    paint(&mut soft, 1.0, 1.0, 0.0, 21.0);
    let soft_n = changed_pixels(&soft);
    let mut hard = indexed();
    paint(&mut hard, 1.0, 1.0, 1.0, 21.0);
    let hard_n = changed_pixels(&hard);
    assert_eq!(soft_n, hard_n, "hardness 0 and 100 paint the same disc width");
    assert!(soft_n > 100, "a 21 px tip covers a disc of that size: {soft_n}");
}

#[test]
fn live_preview_matches_indexed_threshold_commit() {
    for opacity in [0.6, 0.49] {
        let mut s = indexed();
        let params = json!({
            "points": [[20, 40], [60, 40]],
            "size": 7.0,
            "hardness": 0.0,
            "opacity": opacity,
            "color": "#ff0000",
            "smoothing": 0.0,
            "seed": 1,
        });
        let preview = super::LiveStroke::begin(&s, &params).unwrap();
        s.execute("paint.stroke", params).unwrap();
        let id = s.active().unwrap().active_layer.unwrap();
        let live = preview.doc.layer(id).unwrap().surface().unwrap();
        let committed = s.active().unwrap().doc.layer(id).unwrap().surface().unwrap();
        for y in 30..50 {
            for x in 12..68 {
                assert_eq!(live.rgba(x, y), committed.rgba(x, y), "opacity {opacity} at ({x},{y})");
            }
        }
    }
}

#[test]
fn bitmap_opacity_threshold() {
    for (opacity, expect_paint) in [(0.51, true), (0.50, true), (0.49, false)] {
        let mut s = bitmap();
        s.execute(
            "paint.stroke",
            json!({
                "points": [[40, 40]],
                "size": 21.0,
                "hardness": 1.0,
                "opacity": opacity,
                "flow": 1.0,
                "color": "#000000",
                "spacing": 1.0,
                "spacingEnabled": false,
            }),
        )
        .unwrap();
        let n = changed_pixels(&s);
        assert_eq!(n > 0, expect_paint, "bitmap opacity {opacity}: changed={n}");
    }
}

#[test]
fn rgb_keeps_partial_opacity() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 80, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint(&mut s, 0.25, 1.0, 1.0, 21.0);
    assert!(changed_pixels(&s) > 0, "RGB still paints at 25% opacity");
}
