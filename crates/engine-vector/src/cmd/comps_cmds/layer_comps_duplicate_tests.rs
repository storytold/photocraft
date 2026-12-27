use photocraft_doc::comps::capture_states;
use photocraft_doc::{CompLayerState, Layer};
use photocraft_geom::Rect;
use serde_json::json;

#[test]
fn duplicating_a_copy_numbers_it_and_undo_restores_the_marker() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("layerComp.new", json!({"name":"A", "comment":"draft", "position":false})).unwrap();
    s.execute("layerComp.new", json!({"name":"B"})).unwrap();
    let first = s.execute("layerComp.duplicate", json!({"comp":"A"})).unwrap()["comp"].as_u64().unwrap() as u32;
    let second = s.execute("layerComp.duplicate", json!({"comp":first})).unwrap()["comp"].as_u64().unwrap() as u32;
    let doc = &s.active().unwrap().doc;
    let names: Vec<_> = doc.layer_comps.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["A", "A copy", "A copy 2", "B"]);
    assert_eq!(doc.last_applied_comp, Some(second));
    let copy = doc.comp(second).unwrap();
    assert_eq!(copy.comment, doc.layer_comps[0].comment);
    assert!(!copy.apply_position);
    assert!(s.undo());
    let doc = &s.active().unwrap().doc;
    assert!(doc.comp(second).is_none());
    assert_eq!(doc.last_applied_comp, Some(first));
}

/// Comps "One" and "Two" at different places, "One" applied over an edited layout. Returns the
/// session, the layer and that edited layout, which is now the Last Document State backup.
fn applied_over_an_edit() -> (crate::Session, u64, Vec<CompLayerState>) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    let layer = s
        .edit("setup", |doc, _| {
            let fmt = doc.pixel_format();
            let mut l = Layer::raster("L", fmt);
            l.surface_mut().unwrap().fill_rect(Rect::new(2, 2, 6, 6), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
            let id = l.id;
            doc.layers.push(l);
            Ok(id.0)
        })
        .unwrap();
    s.execute("layerComp.new", json!({"name": "One"})).unwrap();
    s.execute("layer.translate", json!({"layer": layer, "dx": 5, "dy": 0})).unwrap();
    s.execute("layerComp.new", json!({"name": "Two"})).unwrap();
    s.execute("layer.translate", json!({"layer": layer, "dx": 0, "dy": 7})).unwrap();
    let edited = layout(&s);
    s.execute("layerComp.apply", json!({"comp": "One"})).unwrap();
    (s, layer, edited)
}

fn layout(s: &crate::Session) -> Vec<CompLayerState> {
    capture_states(&s.active().unwrap().doc)
}

fn restored(s: &mut crate::Session) -> Vec<CompLayerState> {
    s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
    layout(s)
}

#[test]
fn duplicating_a_comp_that_is_not_applied_keeps_the_last_document_state() {
    for next in ["One", "Two", "Two copy"] {
        let (mut s, _, edited) = applied_over_an_edit();
        let before = layout(&s);
        let copy = s.execute("layerComp.duplicate", json!({"comp": "Two"})).unwrap()["comp"].as_u64().unwrap() as u32;
        assert_eq!(s.active().unwrap().doc.last_applied_comp, Some(copy), "the copy has the marker");
        assert_eq!(layout(&s), before, "duplicating applies nothing");
        s.execute("layerComp.apply", json!({"comp": next})).unwrap();
        assert_eq!(restored(&mut s), edited, "{next}");
    }
}

#[test]
fn an_edit_after_duplicating_a_comp_becomes_the_last_document_state() {
    // The copy restores only visibility, so the moved layer still matches it: only the comp the
    // layout came from shows the edit.
    let (mut s, layer, _) = applied_over_an_edit();
    s.execute("layerComp.setOptions", json!({"comp": "Two", "position": false, "appearance": false})).unwrap();
    s.execute("layerComp.duplicate", json!({"comp": "Two"})).unwrap();
    s.execute("layer.translate", json!({"layer": layer, "dx": 1, "dy": 1})).unwrap();
    let edited = layout(&s);
    s.execute("layerComp.apply", json!({"comp": "One"})).unwrap();
    assert_eq!(restored(&mut s), edited);
}

#[test]
fn deleting_or_updating_a_marked_copy_keeps_the_right_last_document_state() {
    // Deleting either of two equal comps leaves the layout saved in the other.
    for deleted in ["One", "One copy"] {
        let (mut s, _, edited) = applied_over_an_edit();
        s.execute("layerComp.duplicate", json!({"comp": "One"})).unwrap();
        s.execute("layerComp.delete", json!({"comp": deleted})).unwrap();
        let doc = &s.active().unwrap().doc;
        assert_eq!(doc.last_applied_comp, Some(doc.layer_comps[0].id), "the comp left holds the marker: {deleted}");
        s.execute("layerComp.apply", json!({"comp": "Two"})).unwrap();
        assert_eq!(restored(&mut s), edited, "{deleted}");
    }
    // Deleting a copy of another comp gives the marker back to the comp the layers came from.
    let (mut s, _, edited) = applied_over_an_edit();
    let one = s.active().unwrap().doc.last_applied_comp;
    s.execute("layerComp.duplicate", json!({"comp": "Two"})).unwrap();
    s.execute("layerComp.delete", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.last_applied_comp, one);
    assert_eq!(restored(&mut s), edited);
    // An edit saved into the marked copy is not an unsaved layout.
    let (mut s, layer, edited) = applied_over_an_edit();
    s.execute("layerComp.duplicate", json!({"comp": "Two"})).unwrap();
    s.execute("layer.translate", json!({"layer": layer, "dx": 1, "dy": 1})).unwrap();
    s.execute("layerComp.update", json!({})).unwrap();
    s.execute("layerComp.apply", json!({"comp": "One"})).unwrap();
    assert_eq!(restored(&mut s), edited);
}

#[test]
fn a_psd_saved_after_duplicating_keeps_the_last_document_state() {
    // PSD gives layers new ids: compare what they show, not which they are.
    let shown = |states: Vec<CompLayerState>| states.into_iter().map(|st| (st.visible, st.position)).collect::<Vec<_>>();
    let (mut s, _, edited) = applied_over_an_edit();
    s.execute("layerComp.duplicate", json!({"comp": "Two"})).unwrap();
    let psd = photocraft_io::export(&s.active().unwrap().doc, "psd", &Default::default()).unwrap().bytes;
    s.add_document(photocraft_io::import("comps.psd", &psd).unwrap().document, None);
    s.execute("layerComp.apply", json!({"comp": "Two"})).unwrap();
    assert_eq!(shown(restored(&mut s)), shown(edited));
}

#[test]
fn a_psd_saved_after_updating_the_marked_copy_keeps_the_last_document_state() {
    // PSD gives layers new ids: compare what they show, not which they are.
    let shown = |states: Vec<CompLayerState>| states.into_iter().map(|st| (st.visible, st.position)).collect::<Vec<_>>();
    // The copy holds the moved layout, which "One" does not: the file marks the copy, as apply takes it.
    let (mut s, layer, edited) = applied_over_an_edit();
    s.execute("layerComp.duplicate", json!({"comp": "Two"})).unwrap();
    s.execute("layer.translate", json!({"layer": layer, "dx": 1, "dy": 1})).unwrap();
    s.execute("layerComp.update", json!({})).unwrap();
    let copy = s.active().unwrap().doc.last_applied_comp;
    let psd = photocraft_io::export(&s.active().unwrap().doc, "psd", &Default::default()).unwrap().bytes;
    let doc = photocraft_io::import("comps.psd", &psd).unwrap().document;
    assert_eq!(doc.last_applied_comp, copy);
    s.add_document(doc, None);
    s.execute("layerComp.apply", json!({"comp": "Two"})).unwrap();
    assert_eq!(shown(restored(&mut s)), shown(edited));
    // A copy that records less than "One" does not take its place, in the file as in the app.
    let (mut s, layer, _) = applied_over_an_edit();
    s.execute("layerComp.setOptions", json!({"comp": "Two", "position": false, "appearance": false})).unwrap();
    let one = s.active().unwrap().doc.last_applied_comp;
    s.execute("layerComp.duplicate", json!({"comp": "Two"})).unwrap();
    s.execute("layer.translate", json!({"layer": layer, "dx": 1, "dy": 1})).unwrap();
    s.execute("layerComp.update", json!({"what": "visibility"})).unwrap();
    let psd = photocraft_io::export(&s.active().unwrap().doc, "psd", &Default::default()).unwrap().bytes;
    assert_eq!(photocraft_io::import("comps.psd", &psd).unwrap().document.last_applied_comp, one);
}

#[test]
fn updating_the_marked_copy_for_the_properties_it_restores_keeps_the_last_document_state() {
    // "One" does not restore the position, which then differs from what it records. Hiding the layer
    // and updating the copy's visibility makes the copy match the layout for what it restores.
    let (mut s, layer, edited) = applied_over_an_edit();
    s.execute("layerComp.setOptions", json!({"comp": "One", "position": false})).unwrap();
    s.execute("layer.translate", json!({"layer": layer, "dx": 3, "dy": 0})).unwrap();
    s.execute("layerComp.duplicate", json!({"comp": "One"})).unwrap();
    s.execute("layer.hideLayers", json!({"layer": layer})).unwrap();
    s.execute("layerComp.update", json!({"what": "visibility"})).unwrap();
    s.execute("layerComp.apply", json!({"comp": "Two"})).unwrap();
    assert_eq!(restored(&mut s), edited);
}

#[test]
fn a_marked_copy_that_records_less_than_the_source_does_not_take_its_place() {
    // "One" restores the position; the copy restores only the visibility, so an update of its
    // visibility cannot make it stand for a layout in which the layer was moved.
    let (mut s, layer, _) = applied_over_an_edit();
    s.execute("layerComp.setOptions", json!({"comp": "Two", "position": false, "appearance": false})).unwrap();
    s.execute("layerComp.duplicate", json!({"comp": "Two"})).unwrap();
    s.execute("layer.translate", json!({"layer": layer, "dx": 1, "dy": 1})).unwrap();
    s.execute("layerComp.update", json!({"what": "visibility"})).unwrap();
    let edited = layout(&s);
    s.execute("layerComp.apply", json!({"comp": "One"})).unwrap();
    assert_eq!(restored(&mut s), edited);
    // The same when the copy restores the appearance but records none, as an imported comp may.
    let (mut s, layer, _) = applied_over_an_edit();
    let copy = s.execute("layerComp.duplicate", json!({"comp": "Two"})).unwrap()["comp"].as_u64().unwrap() as u32;
    s.edit("setup", |doc, _| {
        doc.layer_comps.iter_mut().find(|c| c.id == copy).unwrap().states.iter_mut().for_each(|st| st.appearance = None);
        doc.layer_mut(photocraft_doc::LayerId(layer)).unwrap().opacity = 0.4;
        Ok(())
    })
    .unwrap();
    s.execute("layerComp.update", json!({"what": "visibility"})).unwrap();
    let edited = layout(&s);
    s.execute("layerComp.apply", json!({"comp": "One"})).unwrap();
    assert_eq!(restored(&mut s), edited);
}

#[test]
fn with_no_source_left_only_a_marked_copy_that_records_everything_stands_for_the_layout() {
    // The comp the layers came from is deleted, or they are the document's own state after a
    // restore. A copy that leaves out the position or the appearance does not show an edit to it.
    for lost in ["deleted", "restored"] {
        for left_out in ["options", "appearance", "nothing"] {
            let (mut s, layer, backup) = applied_over_an_edit();
            if lost == "restored" {
                s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
            }
            let copy = s.execute("layerComp.duplicate", json!({"comp": "Two"})).unwrap()["comp"].as_u64().unwrap() as u32;
            if lost == "deleted" {
                s.execute("layerComp.delete", json!({"comp": "One"})).unwrap();
            }
            if left_out == "options" {
                s.execute("layerComp.setOptions", json!({"comp": copy, "position": false, "appearance": false})).unwrap();
            }
            s.edit("setup", |doc, _| {
                if left_out == "appearance" {
                    doc.layer_comps.iter_mut().find(|c| c.id == copy).unwrap().states.iter_mut().for_each(|st| st.appearance = None);
                }
                doc.layer_mut(photocraft_doc::LayerId(layer)).unwrap().opacity = 0.4;
                Ok(())
            })
            .unwrap();
            if left_out == "nothing" {
                s.execute("layerComp.update", json!({})).unwrap();
            } else {
                s.execute("layerComp.update", json!({"what": "position"})).unwrap();
                s.execute("layerComp.update", json!({"what": "visibility"})).unwrap();
            }
            let edited = layout(&s);
            s.execute("layerComp.apply", json!({"comp": "Two"})).unwrap();
            // A copy that holds the whole layout saves it, so the older backup stays.
            let kept = if left_out == "nothing" { backup } else { edited };
            assert_eq!(restored(&mut s), kept, "{lost} {left_out}");
        }
    }
}

#[test]
fn a_marked_copy_updated_to_an_edited_layout_gives_the_marker_back_when_deleted() {
    let (mut s, layer, _) = applied_over_an_edit();
    let one = s.active().unwrap().doc.last_applied_comp;
    s.execute("layerComp.duplicate", json!({"comp": "Two"})).unwrap();
    s.execute("layer.translate", json!({"layer": layer, "dx": 1, "dy": 1})).unwrap();
    s.execute("layerComp.update", json!({})).unwrap();
    let edited = layout(&s);
    s.execute("layerComp.delete", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.last_applied_comp, one);
    s.execute("layerComp.apply", json!({"comp": "Two"})).unwrap();
    assert_eq!(restored(&mut s), edited);
}

#[test]
fn updating_the_marked_copy_to_a_layout_the_source_still_holds_keeps_the_marker_recoverable() {
    // The copy is updated from the unchanged layout, which "One" records too. Deleting the copy gives
    // the marker back to "One", and the next apply keeps the backup.
    let (mut s, _, edited) = applied_over_an_edit();
    let one = s.active().unwrap().doc.last_applied_comp;
    s.execute("layerComp.duplicate", json!({"comp": "Two"})).unwrap();
    s.execute("layerComp.update", json!({})).unwrap();
    s.execute("layerComp.delete", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.last_applied_comp, one);
    s.execute("layerComp.apply", json!({"comp": "Two"})).unwrap();
    assert_eq!(restored(&mut s), edited);
}
