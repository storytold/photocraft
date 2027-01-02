//! #29914: Field Blur on a pixel layer adds a History state named "Blur Gallery", as in the reference. On a smart
//! object and on an alpha channel the state keeps the filter's own name, as the other Blur Gallery filters do there.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::Session;
use crate::jobs::{JobOutcome, Started};

const PINS: &str = r#"{"pins": [{"x": 0.5, "y": 0.5, "blur": 6.0}]}"#;

/// A 40 × 30 RGB document with a pixel layer holding a painted square, active.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Paint"})).unwrap();
    s.edit("paint", |doc, a| {
        doc.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(5, 5, 30, 25), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

/// `command` with `params` adds one state, and returns its name.
fn step(s: &mut Session, command: &str, params: Value) -> String {
    let past = s.active().unwrap().history.past_len();
    s.execute(command, params.clone()).unwrap_or_else(|e| panic!("{command} {params}: {e}"));
    let history = &s.active().unwrap().history;
    assert_eq!(history.past_len(), past + 1, "{command}: one state");
    history.entries().last().map(|e| e.to_string()).unwrap_or_default()
}

fn pins() -> Value {
    serde_json::from_str(PINS).unwrap()
}

#[test]
fn field_blur_on_a_pixel_layer_is_blur_gallery() {
    let mut s = session();
    assert_eq!(step(&mut s, "filter.blurGallery.fieldBlur", pins()), "Blur Gallery");
}

#[test]
fn a_background_field_blur_job_keeps_the_filter_name() {
    let mut s = session();
    let id = match s.start("filter.blurGallery.fieldBlur", pins()).unwrap() {
        Started::Job(id) => id,
        Started::Done(v) => panic!("expected a background job, ran inline: {v}"),
    };
    let start = Instant::now();
    let event = loop {
        if let Some(e) = s.poll_jobs().into_iter().find(|e| e.id == id) {
            break e;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "the job did not finish");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert!(matches!(event.outcome, JobOutcome::Done(_)), "{event:?}");
    assert_eq!(event.label, "Field Blur");
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Blur Gallery"));
}

#[test]
fn field_blur_on_a_smart_object_stays_field_blur() {
    let mut s = session();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    assert_eq!(step(&mut s, "filter.blurGallery.fieldBlur", pins()), "Field Blur");
}

#[test]
fn field_blur_on_an_alpha_channel_stays_field_blur() {
    let mut s = session();
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    assert_eq!(step(&mut s, "filter.blurGallery.fieldBlur", pins()), "Field Blur");
}

#[test]
fn the_other_blur_gallery_filters_keep_their_names() {
    // On a layer's own pixels main names Iris Blur's state Blur Gallery too (#30460, measured); on a smart object
    // it keeps its own name, like Field Blur.
    let mut s = session();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    assert_eq!(step(&mut s, "filter.blurGallery.irisBlur", json!({})), "Iris Blur");
}
