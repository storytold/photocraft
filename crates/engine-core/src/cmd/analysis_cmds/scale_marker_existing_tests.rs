//! #16519: Place Scale Marker's `existing` param. `remove` replaces the markers already placed in the same History
//! step; `keep` (and no param, as before) appends. The fixture is the issue's: 160 × 120, 20 px = 5 mm.

use super::*;

const PLACE: &str = "image.analysis.placeScaleMarker";

fn fixture() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 160, "height": 120, "background": "white"})).unwrap();
    s.execute("image.analysis.setMeasurementScale", json!({"preset": "custom", "pixelLength": 20, "logicalLength": 5, "units": "mm"})).unwrap();
    s
}

fn marker() -> Value {
    json!({"length": 5, "displayText": true, "fontSize": 4})
}

fn doc(s: &Session) -> Arc<Document> {
    s.active().unwrap().doc.clone()
}

/// The marker groups, each with the width of its bar in px.
fn groups(s: &Session) -> Vec<(u64, u32)> {
    let d = doc(s);
    scale_marker_groups(&d)
        .into_iter()
        .map(|id| {
            let g = d.layer(id).unwrap();
            let bar = g.children().unwrap().iter().find(|l| l.name == "Marker Graphic").unwrap();
            (id.0, bar.surface().unwrap().content_bounds().width())
        })
        .collect()
}

#[test]
fn remove_replaces_the_marker_and_one_undo_brings_the_original_back() {
    let mut s = fixture();
    let first = s.execute(PLACE, marker()).unwrap();
    let original = groups(&s);
    assert_eq!(original.len(), 1);
    let before = s.active().unwrap().history.past_len();

    let mut p = marker();
    p["existing"] = json!("remove");
    let r = s.execute(PLACE, p).unwrap();
    assert_eq!(r["pixels"], 20.0);
    assert_eq!(r["removed"], json!([first["group"]]), "{r}");
    let after = groups(&s);
    assert_eq!(after.len(), 1, "one group after Remove: {after:?}");
    assert_eq!(after[0].1, 20, "the new 20 px bar");
    assert_ne!(after[0].0, original[0].0, "the new group, not the original");
    assert_eq!(s.active().unwrap().history.past_len(), before + 1, "one History step");
    // The Background stays.
    assert_eq!(doc(&s).layers.len(), 2);

    assert!(s.undo());
    assert_eq!(groups(&s), original, "one Undo brings the original back");
}

#[test]
fn keep_and_no_choice_append_and_one_undo_leaves_the_original() {
    for existing in [Some("keep"), None] {
        let mut s = fixture();
        s.execute(PLACE, marker()).unwrap();
        let original = groups(&s);
        let mut p = marker();
        if let Some(v) = existing {
            p["existing"] = json!(v);
        }
        let r = s.execute(PLACE, p).unwrap();
        assert_eq!(r["removed"], json!([]), "{existing:?}: {r}");
        let after = groups(&s);
        assert_eq!(after.len(), 2, "{existing:?}: two groups after Keep");
        assert!(after.iter().all(|(_, w)| *w == 20), "{existing:?}: each with its 20 px bar: {after:?}");
        assert!(s.undo());
        assert_eq!(groups(&s), original, "{existing:?}: the original remains after one Undo");
    }
}

#[test]
fn remove_leaves_unrelated_layers_and_groups_and_takes_every_marker() {
    let mut s = fixture();
    s.execute(PLACE, marker()).unwrap();
    s.execute(PLACE, marker()).unwrap();
    // An unrelated layer and group at the top level (a new layer would land in the active marker group).
    let notes = s
        .edit("Unrelated", |doc, _| {
            let notes = Layer::raster("Notes", doc.pixel_format());
            let id = notes.id;
            doc.layers.push(notes);
            doc.layers.push(Layer::group("Figure", vec![Layer::raster("Inside", doc.pixel_format())]));
            Ok(id)
        })
        .unwrap();
    assert_eq!(groups(&s).len(), 2);

    let r = s.execute(PLACE, json!({"existing": "remove", "displayText": false})).unwrap();
    assert_eq!(r["removed"].as_array().map(Vec::len), Some(2), "{r}");
    let d = doc(&s);
    assert_eq!(scale_marker_groups(&d).len(), 1);
    assert!(d.layer(notes).is_some(), "the unrelated layer stays");
    assert!(d.layers.iter().any(|l| l.name == "Figure" && l.children().is_some_and(|c| c.len() == 1)), "the unrelated group stays");
    assert!(d.layers.first().is_some_and(|l| l.name == "Background"));
}

#[test]
fn remove_without_a_marker_places_one() {
    let mut s = fixture();
    let r = s.execute(PLACE, json!({"existing": "remove"})).unwrap();
    assert_eq!(r["removed"], json!([]));
    assert_eq!(groups(&s).len(), 1);
}

#[test]
fn a_bad_existing_choice_is_an_error_and_changes_nothing() {
    let mut s = fixture();
    s.execute(PLACE, marker()).unwrap();
    let before = s.active().unwrap().history.past_len();
    for bad in [json!("replace"), json!(""), json!(true), json!(1), json!(["remove"]), json!({"remove": true})] {
        let mut p = marker();
        p["existing"] = bad.clone();
        let e = s.execute(PLACE, p.clone()).unwrap_err().to_string();
        assert!(e.contains("keep|remove"), "{bad}: {e}");
        assert!(place_scale_marker(&mut s, &p).is_err(), "{bad}");
        assert_eq!(s.active().unwrap().history.past_len(), before, "{bad}: nothing added");
        assert_eq!(groups(&s).len(), 1, "{bad}: the marker stays");
    }
}

#[test]
fn remove_reports_a_marker_nested_in_another_marker() {
    let mut s = fixture();
    let outer = s.execute(PLACE, marker()).unwrap()["group"].as_u64().unwrap();
    let inner = s.execute(PLACE, marker()).unwrap()["group"].as_u64().unwrap();
    s.edit("Nest", |doc, _| {
        let layer = doc.remove(LayerId(inner)).unwrap();
        doc.layer_mut(LayerId(outer)).unwrap().children_mut().unwrap().push(layer);
        Ok(())
    })
    .unwrap();
    assert_eq!(groups(&s).iter().map(|g| g.0).collect::<Vec<_>>(), [outer, inner]);

    let mut p = marker();
    p["existing"] = json!("remove");
    let r = s.execute(PLACE, p).unwrap();
    assert_eq!(r["removed"], json!([outer, inner]), "both removed groups are reported: {r}");
    assert_eq!(groups(&s).len(), 1);
}

#[test]
fn remove_releases_a_layer_clipped_to_the_removed_marker() {
    let mut s = fixture();
    let marker_id = s.execute(PLACE, marker()).unwrap()["group"].as_u64().unwrap();
    let mut clipped = LayerId(0);
    s.edit("Clip", |doc, _| {
        let mut l = Layer::raster("Clipped", doc.pixel_format());
        l.clipped = true;
        clipped = l.id;
        doc.layers.push(l);
        Ok(())
    })
    .unwrap();
    assert!(doc(&s).layer(clipped).unwrap().clipped);
    assert_eq!(doc(&s).layer(clipped).map(|_| crate::clip_group::base_of(&doc(&s), clipped)).unwrap(), Some(LayerId(marker_id)));
    let before = s.active().unwrap().history.past_len();

    let mut p = marker();
    p["existing"] = json!("remove");
    s.execute(PLACE, p).unwrap();
    assert!(!doc(&s).layer(clipped).unwrap().clipped, "the layer clipped to the removed marker is released");
    assert_eq!(s.active().unwrap().history.past_len(), before + 1, "one History step");

    assert!(s.undo());
    assert!(doc(&s).layer(clipped).unwrap().clipped, "one Undo restores the clip");
    assert!(doc(&s).layer(LayerId(marker_id)).is_some());
}
