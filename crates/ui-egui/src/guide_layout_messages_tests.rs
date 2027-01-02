//! Regression tests for exact-fit guide-layout margins on an 800x600 canvas:
//! margins that meet exactly are accepted only on an axis with no tracks.

use photocraft_engine::{Session, guide_layout};
use serde_json::json;

fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 800, "height": 600})).unwrap();
    s
}

#[test]
fn exact_meeting_margins_on_both_axes_give_one_guide_each() {
    let mut s = session();
    let p = json!({"margin": [300, 400, 300, 400]});
    let layout = guide_layout::calculate(&s, &p).unwrap();
    assert_eq!(layout.added.vertical, vec![400.0]);
    assert_eq!(layout.added.horizontal, vec![300.0]);
    s.execute("view.newGuideLayout", p).unwrap();
    assert_eq!(s.active().unwrap().doc.guides.vertical, vec![400.0]);
    assert_eq!(s.active().unwrap().doc.guides.horizontal, vec![300.0]);
}

#[test]
fn exact_meeting_margin_is_orthogonal_to_tracks_on_the_other_axis() {
    let s = session();
    // Left/right meet at 400 while rows use the full height.
    let layout = guide_layout::calculate(&s, &json!({"rows": 2, "margin": [0, 400, 0, 400]})).unwrap();
    assert_eq!(layout.added.vertical, vec![400.0]);
    assert_eq!(layout.added.horizontal.len(), 3);
    assert!(layout.added.horizontal.contains(&0.0) && layout.added.horizontal.contains(&300.0) && layout.added.horizontal.contains(&600.0));
    // Top/bottom meet at 300 while columns use the full width.
    let layout = guide_layout::calculate(&s, &json!({"columns": 2, "margin": [300, 0, 300, 0]})).unwrap();
    assert_eq!(layout.added.horizontal, vec![300.0]);
    assert_eq!(layout.added.vertical.len(), 3);
    assert!(layout.added.vertical.contains(&0.0) && layout.added.vertical.contains(&400.0) && layout.added.vertical.contains(&800.0));
}

#[test]
fn exact_meeting_margin_with_tracks_on_that_axis_is_rejected() {
    let mut s = session();
    for p in [
        json!({"columns": 1, "margin": [0, 400, 0, 400]}),
        json!({"columns": 1, "width": 1, "margin": [0, 400, 0, 400]}),
        json!({"rows": 1, "margin": [300, 0, 300, 0]}),
        json!({"rows": 1, "height": 1, "margin": [300, 0, 300, 0]}),
    ] {
        assert!(guide_layout::calculate(&s, &p).is_err(), "accepted {p}");
        assert!(s.execute("view.newGuideLayout", p.clone()).is_err(), "accepted {p}");
    }
}

#[test]
fn strict_overlap_and_nearby_cases_keep_their_behaviour() {
    let mut s = session();
    for p in [
        json!({"margin": [0, 401, 0, 400]}),
        json!({"margin": [301, 0, 300, 0]}),
        json!({"margin": [0, 500, 0, 500]}),
        json!({"margin": [400, 0, 400, 0]}),
        json!({"margin": [-1, 0, 0, 0]}),
        json!({"columns": -1}),
    ] {
        assert!(s.execute("view.newGuideLayout", p.clone()).is_err(), "accepted {p}");
    }
    let layout = guide_layout::calculate(&s, &json!({"margin": [0, 399, 0, 399]})).unwrap();
    assert_eq!(layout.added.vertical, vec![399.0, 401.0]);
}

#[test]
fn single_full_span_margin_is_rejected_on_either_side_of_either_axis() {
    let mut s = session();
    for p in [
        json!({"margin": [0, 800, 0, 0]}),
        json!({"margin": [0, 0, 0, 800]}),
        json!({"margin": [600, 0, 0, 0]}),
        json!({"margin": [0, 0, 600, 0]}),
    ] {
        assert!(guide_layout::calculate(&s, &p).is_err(), "accepted {p}");
        assert!(s.execute("view.newGuideLayout", p.clone()).is_err(), "accepted {p}");
    }
}
