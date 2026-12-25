//! #28319: Transform Again after a scale given in percent repeats it about the same point.

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const AGAIN: &str = "edit.transform.again";
const HALVED_TWICE: Rect = Rect { x0: 175, y0: 175, x1: 225, y1: 225 };

/// A 1000 x 700 document with A at 100,100-300,300 (selected) and B at 500,300-800,500.
fn two_layers() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1000, "height": 700, "background": "white"})).unwrap();
    let b = painted(&mut s, "B", Rect::new(500, 300, 800, 500));
    let a = painted(&mut s, "A", Rect::new(100, 100, 300, 300));
    (s, a, b)
}

fn painted(s: &mut Session, name: &str, rect: Rect) -> LayerId {
    let id = LayerId(s.execute("layer.new.layer", json!({"name": name})).unwrap()["layer"].as_u64().unwrap());
    s.edit("paint", |doc, _| {
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(rect, &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    id
}

fn half() -> Value {
    json!({"scaleX": 50, "scaleY": 50, "interpolation": "nearest"})
}

fn bounds(s: &Session, id: LayerId) -> Rect {
    s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().content_bounds()
}

fn select(s: &mut Session, id: LayerId) {
    s.execute("layer.select", json!({"layer": id.0})).unwrap();
}

#[test]
fn again_repeats_a_percent_scale_in_one_named_step() {
    let mut smooth = half();
    smooth.as_object_mut().unwrap().remove("interpolation");
    // As an imported action writes it.
    let imported = json!({"scaleX": 50, "scaleY": 50, "dx": 0, "dy": 0, "rotate": 0});
    for params in [half(), smooth, imported] {
        let (mut s, a, _) = two_layers();
        s.execute("edit.transform", params.clone()).unwrap();
        let steps = s.active().unwrap().history.past_len();
        s.execute(AGAIN, json!({})).unwrap_or_else(|e| panic!("{params}: {e}"));
        assert_eq!(bounds(&s, a), HALVED_TWICE, "{params}");
        let history = &s.active().unwrap().history;
        assert_eq!((history.past_len(), history.undo_label()), (steps + 1, Some("Transform Again")), "{params}");
    }
}

#[test]
fn a_scale_applied_as_a_background_job_repeats_too() {
    let (mut s, a, _) = two_layers();
    if let crate::jobs::Started::Job(job) = s.start("edit.transform", half()).unwrap() {
        s.wait_job(job).unwrap();
    }
    s.execute(AGAIN, json!({})).unwrap();
    assert_eq!(bounds(&s, a), HALVED_TWICE);
}

#[test]
fn again_on_another_layer_scales_about_the_first_centre() {
    let (mut s, a, b) = two_layers();
    s.execute("edit.transform", half()).unwrap();
    select(&mut s, b);
    s.execute(AGAIN, json!({})).unwrap();
    assert_eq!(bounds(&s, b), Rect::new(350, 250, 500, 350));
    assert_eq!(bounds(&s, a), Rect::new(150, 150, 250, 250));

    // On a copy, which repeats the same matrix.
    select(&mut s, a);
    s.execute("edit.transform.againCopy", json!({})).unwrap();
    let copy = s.active().unwrap().active_layer.unwrap();
    assert_ne!(copy, a);
    assert_eq!(bounds(&s, copy), HALVED_TWICE);
}

#[test]
fn the_newest_transform_is_the_one_repeated() {
    let (mut s, a, b) = two_layers();
    s.execute("edit.transform", half()).unwrap();
    select(&mut s, b);
    // About its own centre 650,400.
    s.execute("edit.transform", half()).unwrap();
    select(&mut s, a);
    s.execute(AGAIN, json!({})).unwrap();
    assert_eq!(bounds(&s, a), Rect::new(400, 275, 450, 325), "about B's centre");

    s.execute("edit.transform", json!({"matrix": [1, 0, 0, 1, 10, 0]})).unwrap();
    s.execute(AGAIN, json!({})).unwrap();
    assert_eq!(bounds(&s, a), Rect::new(420, 275, 470, 325), "the move, not the older scale");
}

#[test]
fn a_transform_the_journal_dropped_is_not_repeated() {
    let (mut s, a, b) = two_layers();
    s.execute("edit.transform", half()).unwrap();
    let checkpoint = crate::analysis_cmds::Checkpoint::of(&s).unwrap();
    select(&mut s, b);
    s.execute("edit.transform", half()).unwrap();
    checkpoint.restore(&mut s).unwrap();
    s.execute(AGAIN, json!({})).unwrap();
    assert_eq!(bounds(&s, a), HALVED_TWICE);
}

#[test]
fn a_dropped_scale_is_not_repeated_for_the_transform_after_it() {
    for params in [json!({"rotate": 90}), json!({"dx": 10}), json!({"scaleX": 100, "scaleY": 100})] {
        let (mut s, _, _) = two_layers();
        let checkpoint = crate::analysis_cmds::Checkpoint::of(&s).unwrap();
        s.execute("edit.transform", half()).unwrap();
        checkpoint.restore(&mut s).unwrap();
        s.execute("edit.transform", params.clone()).unwrap();
        let before = s.active().unwrap().doc.clone();
        let error = s.execute(AGAIN, json!({})).unwrap_err().to_string();
        assert!(error.contains("can't be repeated"), "{params}: {error}");
        assert!(s.active().unwrap().doc == before, "{params}");
    }
}

#[test]
fn a_rotation_or_move_given_as_numbers_is_refused_as_before() {
    for params in [json!({"rotate": 90}), json!({"dx": 10}), json!({"scaleX": 50, "scaleY": 50, "dy": 10})] {
        let (mut s, _, _) = two_layers();
        // An older scale must not be repeated in its place.
        s.execute("edit.transform", half()).unwrap();
        s.execute("edit.transform", params.clone()).unwrap();
        let before = s.active().unwrap().doc.clone();
        let error = s.execute(AGAIN, json!({})).unwrap_err().to_string();
        assert!(error.contains("can't be repeated"), "{params}: {error}");
        assert!(s.active().unwrap().doc == before, "{params}");
    }
}
