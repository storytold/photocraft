//! Tests that run paint commands, moved from the engine-core `actions_record` tests: 2 test(s).

use photocraft_doc::LayerId;

use serde_json::{Value, json};

use photocraft_engine::Session;

fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    s
}

fn new_layer(s: &mut Session, name: &str) -> u64 {
    s.execute("layer.new.layer", json!({"name": name})).unwrap()["layer"].as_u64().unwrap()
}

fn background(s: &Session) -> u64 {
    s.active().unwrap().doc.layers[0].id.0
}

#[test]
fn frame_action_keeps_the_layer_it_wraps() {
    let mut s = session();
    let picture = new_layer(&mut s, "Picture");
    s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    s.execute("actions.record", json!({"name": "Frame picture"})).unwrap();
    s.execute("layer.new.frame", json!({"x": 1, "y": 1, "width": 20, "height": 20, "layer": picture})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let steps = s.execute("actions.get", json!({"action": "Frame picture"})).unwrap()["steps"].clone();
    assert_eq!(steps[0][1]["layer"], "Picture", "the frame must wrap the recorded source layer");
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    new_layer(&mut s, "Spare");
    let target = new_layer(&mut s, "Picture");
    s.execute("edit.fill", json!({"color": "#0000ff"})).unwrap();
    assert_ne!(target, picture, "the replay target has a different document-local id");
    let played = s.execute("actions.play", json!({"action": "Frame picture"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert!(
        s.active().unwrap().doc.walk().iter().any(
            |(_, _, layer)| matches!(&layer.content, photocraft_doc::LayerContent::Group(group) if group.children.iter().any(|child| child.id.0 == target))
        ),
        "the replayed frame wraps Picture"
    );
}

#[test]
fn a_recording_replays_on_a_document_with_other_layer_ids() {
    let mut s = session();
    let bg = background(&s);
    s.execute("actions.record", json!({"name": "Shade"})).unwrap();
    let shade = new_layer(&mut s, "Shade");
    s.execute("layer.setProps", json!({"layer": shade, "opacity": 0.5})).unwrap();
    s.execute("layer.select", json!({"layer": bg})).unwrap();
    s.execute("edit.fill", json!({"layer": bg, "color": "#ff0000"})).unwrap();
    let id = s.execute("type.create", json!({"x": 2, "y": 20, "text": "", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    for (i, ch) in "Hi".chars().enumerate() {
        s.execute("type.edit", json!({"layer": id, "replace": {"start": i, "end": i, "text": ch.to_string()}, "coalesce": "t5"})).unwrap();
    }
    s.execute("actions.stop", json!({})).unwrap();
    let steps = s.execute("actions.get", json!({"action": "Shade"})).unwrap()["steps"].clone();
    let ids: Vec<&str> = steps.as_array().unwrap().iter().map(|st| st[0].as_str().unwrap()).collect();
    assert_eq!(ids, ["layer.new.layer", "layer.setProps", "layer.select", "edit.fill", "type.create"], "{steps}");
    assert!(steps.as_array().unwrap().iter().all(|st| st[1].get("layer").is_none_or(Value::is_string)), "no layer ids: {steps}");

    // A second document whose layers have other ids and a layer stacked over the background.
    s.execute("file.new", json!({"width": 40, "height": 40, "background": "black"})).unwrap();
    new_layer(&mut s, "Top");
    assert_ne!(background(&s), bg);
    let played = s.execute("actions.play", json!({"action": "Shade"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    let d = &s.active().unwrap().doc;
    let shade = d.walk().into_iter().find(|(_, _, l)| l.name == "Shade").map(|(_, _, l)| l).unwrap();
    assert_eq!(shade.opacity, 0.5, "the new layer, not the one of the first document, got the opacity");
    let text = d.walk().into_iter().find_map(|(_, _, l)| match &l.content {
        photocraft_doc::LayerContent::Text(t) => Some(t.text.clone()),
        _ => None,
    });
    assert_eq!(text.as_deref(), Some("Hi"), "the typed text replayed as one step");
    assert!(s.documents()[0].doc.layer(LayerId(bg)).is_some());
}

/// Paints `n` pen strokes of 300 samples each.
fn pen_strokes(s: &mut Session, n: usize) {
    let points: Vec<Value> = (0..300).map(|i| json!([4.0 + f64::from(i % 20), 8.0, 0.5, 10.0, -5.0, 0.0, f64::from(i) * 7.5, 1.0, 1.0, 0.0])).collect();
    for _ in 0..n {
        s.execute("paint.stroke", json!({"points": points, "color": "#ff0000", "size": 2})).unwrap();
    }
}

/// How many points each stroke of the journal still has.
fn journaled_points(s: &Session) -> Vec<usize> {
    s.journal.iter().filter(|(id, _)| id == "paint.stroke").map(|(_, p)| p["points"].as_array().map_or(0, Vec::len)).collect()
}

/// A long painting session keeps the samples of its newest strokes only, whatever else is read
/// from the journal stays: the entries, their order and their other settings.
#[test]
fn the_journal_drops_the_points_of_old_strokes() {
    let mut s = session();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    // A recording without Allow Tool Recording leaves strokes out, and keeps its other steps.
    s.execute("actions.record", json!({"name": "Around strokes"})).unwrap();
    new_layer(&mut s, "Before");
    let start = s.journal.len();
    pen_strokes(&mut s, 200);
    assert_eq!(s.journal.len(), start + 200, "every stroke keeps its entry");
    let points = journaled_points(&s);
    assert!(points.iter().sum::<usize>() <= 50_000, "{points:?}");
    assert!(points[..30].iter().all(|n| *n == 0) && points[40..].iter().all(|n| *n == 300), "the newest stay whole: {points:?}");
    assert_eq!((&s.journal[start].1["color"], &s.journal[start].1["size"]), (&json!("#ff0000"), &json!(2)));
    assert_eq!(photocraft_engine::filters::last_filter(&s).unwrap().0, "filter.blur.gaussianBlur");
    new_layer(&mut s, "After");
    s.execute("actions.stop", json!({})).unwrap();
    let steps = s.execute("actions.get", json!({"action": "Around strokes"})).unwrap()["steps"].clone();
    let names: Vec<&Value> = steps.as_array().unwrap().iter().map(|step| &step[1]["name"]).collect();
    assert_eq!(names, ["Before", "After"], "{steps}");
}

/// What still reads old points keeps them: a recording with Allow Tool Recording on, and the
/// Detailed History Log. Turning them off releases them with the next stroke.
#[test]
fn the_journal_keeps_every_point_that_is_recorded_or_logged() {
    let mut s = session();
    s.execute("actions.allowToolRecording", json!({"enabled": true})).unwrap();
    s.execute("actions.record", json!({"name": "Strokes"})).unwrap();
    pen_strokes(&mut s, 200);
    assert_eq!(journaled_points(&s), [300; 200]);
    s.execute("actions.stop", json!({})).unwrap();
    let steps = s.execute("actions.get", json!({"action": "Strokes"})).unwrap()["steps"].clone();
    assert!(steps.as_array().is_some_and(|steps| steps.len() == 200 && steps.iter().all(|step| step[1]["points"].as_array().is_some_and(|p| p.len() == 300))));
    s.execute("actions.allowToolRecording", json!({"enabled": false})).unwrap();

    for (path, value) in [("historyLog.enabled", json!(true)), ("historyLog.detail", json!("detailed"))] {
        s.execute("prefs.set", json!({"path": path, "value": value})).unwrap();
    }
    pen_strokes(&mut s, 1);
    assert_eq!(journaled_points(&s), [300; 201]);
    s.execute("prefs.set", json!({"path": "historyLog.enabled", "value": false})).unwrap();
    pen_strokes(&mut s, 1);
    assert!(journaled_points(&s).iter().sum::<usize>() <= 50_000);
}

/// `n` samples at one place.
fn samples(n: usize) -> Vec<Value> {
    vec![json!([8.0, 8.0, 0.5]); n]
}

/// Remove after each stroke off sends its strokes together, as point lists or with their own brush.
#[test]
fn the_journal_drops_the_points_of_old_queued_removals() {
    let mut s = session();
    let start = s.journal.len();
    for _ in 0..3 {
        let own = json!({"points": samples(10_000), "size": 3, "subtract": false});
        s.execute("paint.remove", json!({"strokes": [samples(10_000), own], "size": 4})).unwrap();
    }
    let strokes: Vec<&Value> = s.journal[start..].iter().map(|(_, p)| &p["strokes"]).collect();
    assert_eq!(strokes[0], &json!([null, {"points": null, "size": 3, "subtract": false}]), "the settings stay");
    assert_eq!(s.journal[start].1["size"], 4);
    for kept in &strokes[1..] {
        assert_eq!((kept[0].as_array().map(Vec::len), kept[1]["points"].as_array().map(Vec::len)), (Some(10_000), Some(10_000)));
    }
}

/// A Conditional journals as one step instead of the strokes of the action it played, which may
/// have moved the mark of what was compacted. The strokes that take their places are still
/// compacted later.
#[test]
fn strokes_after_a_conditional_lose_their_old_points_too() {
    let mut s = session();
    let stroke = |s: &mut Session| s.execute("paint.stroke", json!({"points": samples(30_000), "size": 2})).unwrap();
    s.execute("actions.allowToolRecording", json!({"enabled": true})).unwrap();
    s.execute("actions.record", json!({"name": "Strokes"})).unwrap();
    for _ in 0..4 {
        stroke(&mut s);
    }
    s.execute("actions.stop", json!({})).unwrap();
    s.execute("actions.allowToolRecording", json!({"enabled": false})).unwrap();
    let before = s.journal.len();
    let played = s.execute("actions.conditional", json!({"if": "always", "then": "Strokes"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(played["ran"], 4, "every stroke played: {played}");
    assert_eq!(s.journal.len(), before + 1, "one step: {played}");
    let start = s.journal.len();
    // Allow Tool Recording keeps every point, so the journal grows past the mark uncompacted.
    s.execute("actions.allowToolRecording", json!({"enabled": true})).unwrap();
    for _ in 0..3 {
        stroke(&mut s);
    }
    s.execute("actions.allowToolRecording", json!({"enabled": false})).unwrap();
    stroke(&mut s);
    let points: Vec<usize> =
        s.journal[start..].iter().filter(|(id, _)| id == "paint.stroke").map(|(_, p)| p["points"].as_array().map_or(0, Vec::len)).collect();
    assert_eq!(points, [0, 0, 0, 30_000]);
}

/// Undo while typing takes the typed change's own entry out of the journal, from below strokes made
/// in another document since. The strokes that move down are still compacted later.
#[test]
fn strokes_after_an_undone_typing_step_lose_their_old_points_too() {
    let mut s = session();
    let stroke = |s: &mut Session| s.execute("paint.stroke", json!({"points": samples(30_000), "size": 2})).unwrap();
    let text = s.execute("type.create", json!({"x": 2, "y": 20, "text": "Hi", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    new_layer(&mut s, "Spare");
    for (at, typed) in [(2, "!"), (3, "?")] {
        s.execute("type.edit", json!({"layer": text, "replace": {"start": at, "end": at, "text": typed}, "coalesce": "type-1"})).unwrap();
    }
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    stroke(&mut s);
    stroke(&mut s);
    // A click on the document's tab journals nothing.
    assert!(s.set_active(0));
    let before = s.journal.len();
    assert_eq!(s.execute("type.editStep", json!({"session": "type-1", "direction": "back"})).unwrap()["stepped"], true);
    assert_eq!(s.journal.len(), before - 1, "the change's entry went");
    assert!(s.set_active(1));
    stroke(&mut s);
    let points: Vec<usize> = s.journal.iter().filter(|(id, _)| id == "paint.stroke").map(|(_, p)| p["points"].as_array().map_or(0, Vec::len)).collect();
    assert_eq!(points, [0, 0, 30_000]);
}
