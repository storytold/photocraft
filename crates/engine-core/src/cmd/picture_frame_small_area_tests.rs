//! #31608: Picture Frame refuses a canvas or selection with a side under 32 px instead of covering it with ornaments.

use serde_json::json;

use crate::Session;
use crate::render_cmds::{PICTURE_FRAME, PICTURE_FRAME_TOO_SMALL, picture_frame_refusal};

fn session(width: i32, height: i32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": width, "height": height, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s
}

fn select(s: &mut Session, width: i32, height: i32) {
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": width, "height": height})).unwrap();
}

/// Refused with the limit named, also on a new layer, and nothing changes.
fn refused(s: &mut Session) {
    let state = |s: &Session| (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
    let before = state(s);
    assert!(picture_frame_refusal(s).is_some_and(|why| why.contains("32 x 32")));
    for params in [json!({}), json!({"newLayer": true})] {
        assert_eq!(s.execute(PICTURE_FRAME, params).unwrap_err().to_string(), PICTURE_FRAME_TOO_SMALL);
    }
    assert!(state(s) == before);
}

fn draws(s: &mut Session) {
    assert_eq!(picture_frame_refusal(s), None);
    assert!(!s.execute(PICTURE_FRAME, json!({"frame": 13})).unwrap()["bounds"].is_null());
}

#[test]
fn a_side_under_the_limit_is_refused_and_the_selections_bounds_count() {
    refused(&mut session(40, 30));
    refused(&mut session(8, 8));
    draws(&mut session(32, 32));

    let mut s = session(120, 100);
    select(&mut s, 40, 31);
    refused(&mut s);
    select(&mut s, 32, 32);
    draws(&mut s);
    // Flame and Tree have no such limit here.
    for id in ["filter.render.flame", "filter.render.tree"] {
        session(8, 8).execute(id, json!({})).unwrap();
    }
}

#[test]
fn a_refused_call_leaves_a_floating_selection_floating() {
    let mut s = session(120, 100);
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 60, 60), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    select(&mut s, 20, 20);
    s.execute("select.float", json!({"dx": 5, "dy": 0})).unwrap();
    assert!(crate::float_cmds::drops_for(&s, PICTURE_FRAME));
    refused(&mut s);
    assert!(crate::float_cmds::drops_for(&s, PICTURE_FRAME));
}

#[test]
fn a_floating_selection_dropped_partly_off_the_canvas_is_refused_before_the_drop() {
    let mut s = session(120, 100);
    // Only a layer's own pixels float (#27188).
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 60, 60), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    select(&mut s, 40, 40);
    // Only 20 px of the piece stay on the canvas once it has dropped.
    s.execute("select.float", json!({"dx": 90, "dy": 0})).unwrap();
    assert!(crate::float_cmds::drops_for(&s, PICTURE_FRAME));
    refused(&mut s);
    assert!(crate::float_cmds::drops_for(&s, PICTURE_FRAME));
}
