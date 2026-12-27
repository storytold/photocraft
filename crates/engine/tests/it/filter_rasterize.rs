//! A filter's `"rasterize": true` rasterizes a shape, type or fill layer first, then filters it
//! (#8490): an MCP client scripting a document blurs a shape in one call.

use photocraft_doc::LayerContent;
use photocraft_engine::Session;
use photocraft_engine::actions_cmds::{Action, ActionsExt};
use serde_json::json;

/// The issue's document: a 600×300 white canvas with an ellipse shape layer, active.
fn blob() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 600, "height": 300, "background": "white"})).unwrap();
    s.execute("shape.create", json!({"kind": "ellipse", "rect": [-60, 150, 260, 210], "fill": "#ffb98a", "name": "Blob"})).unwrap();
    s
}

fn active_is_shape(s: &Session) -> bool {
    let st = s.active().unwrap();
    st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(|l| matches!(l.content, LayerContent::Shape(_)))
}

/// Alpha of the active layer at (x, y): a raster layer's pixels.
fn alpha(s: &Session, x: i32, y: i32) -> f32 {
    let st = s.active().unwrap();
    let layer = st.active_layer.and_then(|id| st.doc.layer(id)).unwrap();
    layer.surface().expect("the layer has pixels").rgba(x, y)[3]
}

#[test]
fn rasterize_true_blurs_a_shape_layer() {
    let mut s = blob();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 20, "rasterize": true})).unwrap();
    // Rasterized and blurred: a pixel just above the ellipse's top edge (y = 150) picks up colour.
    let mut plain = blob();
    plain.execute("layer.rasterize.shape", json!({})).unwrap();
    assert_eq!(alpha(&plain, 100, 145), 0.0, "the unblurred ellipse has no pixels above its edge");
    assert!(alpha(&s, 100, 145) > 0.0, "the blur did not soften the rasterized shape");
}

#[test]
fn rasterizing_and_filtering_are_two_steps() {
    let mut s = blob();
    let before = s.journal.len();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 20, "rasterize": true})).unwrap();
    let ids: Vec<&str> = s.journal[before..].iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, ["layer.rasterize.shape", "filter.blur.gaussianBlur"]);
    assert!(s.journal.last().is_some_and(|(_, p)| p.get("rasterize").is_none()), "the journaled filter kept the request flag");
    // Undoing the blur leaves the rasterized layer; undoing again brings the shape back.
    s.execute("edit.undo", json!({})).unwrap();
    assert!(!active_is_shape(&s));
    s.execute("edit.undo", json!({})).unwrap();
    assert!(active_is_shape(&s));
}

#[test]
fn without_rasterize_a_shape_layer_is_still_refused() {
    for params in [json!({"radius": 20}), json!({"radius": 20, "rasterize": false})] {
        let mut s = blob();
        let r = s.execute("filter.blur.gaussianBlur", params.clone());
        assert!(r.is_err_and(|e| e.to_string().contains("pixel layer")), "{params}");
        assert!(active_is_shape(&s), "{params} rasterized the shape");
    }
}

#[test]
fn a_type_layer_is_rasterized_and_filtered() {
    let mut s = blob();
    s.execute("type.create", json!({"x": 300, "y": 100, "text": "Hi", "size": 60})).unwrap();
    let text = s.active().unwrap().active_layer.unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 4, "rasterize": true})).unwrap();
    let st = s.active().unwrap();
    assert!(matches!(st.doc.layer(text).unwrap().content, LayerContent::Raster(_)), "the type layer was not rasterized");
    assert_eq!(s.journal[s.journal.len() - 2].0, "layer.rasterize.type");
}

#[test]
fn a_filter_that_fails_after_rasterizing_leaves_the_shape() {
    let mut s = blob();
    let before = s.journal.len();
    let id = s.active().unwrap().doc.id;
    let source = s.tracked(id).unwrap().source();
    // Last Filter with no filter run yet: the layer could be rasterized, but there is nothing to repeat.
    let r = s.execute("filter.lastFilter", json!({"rasterize": true}));
    assert!(r.is_err());
    assert!(active_is_shape(&s), "a failed filter left the shape rasterized");
    assert_eq!(s.journal.len(), before);
    // The rollback restores the document in place: it stays the same open document, so the window's state keyed by
    // it (View > Show > Pattern Preview Tile Bounds, remembered type sizes) is kept.
    assert_eq!(s.tracked(id).unwrap().source(), source, "the rolled-back document is still the same instance");
}

#[test]
fn a_bad_rasterize_value_is_refused() {
    let mut s = blob();
    assert!(s.execute("filter.blur.gaussianBlur", json!({"radius": 20, "rasterize": "yes"})).is_err());
    assert!(active_is_shape(&s));
}

#[test]
fn last_filter_on_a_shapes_mask_leaves_the_shape() {
    let mut s = blob();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 4, "target": "mask"})).unwrap();
    s.execute("filter.lastFilter", json!({"target": "mask", "rasterize": true})).unwrap();
    assert!(active_is_shape(&s), "repeating a mask filter rasterized the shape");
}

#[test]
fn a_relative_selector_is_checked_on_the_layer_it_names() {
    // Bottom to top: the background (active), the shape with a mask, a pixel layer without one.
    // `Frwr` from the background names the shape; resolved again from the shape it would name the
    // top layer, which has no mask to filter.
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 600, "height": 300, "background": "white"})).unwrap();
    let background = s.active().unwrap().active_layer.unwrap();
    s.execute("shape.create", json!({"kind": "ellipse", "rect": [-60, 150, 260, 210], "fill": "#ffb98a"})).unwrap();
    let shape = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.select", json!({"layer": background.0})).unwrap();
    let before = s.journal.len();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 4, "target": "mask", "rasterize": true, "layer": {"ordinal": "Frwr"}})).unwrap();
    let st = s.active().unwrap();
    assert!(matches!(st.doc.layer(shape).unwrap().content, LayerContent::Shape(_)), "filtering the shape's mask rasterized it");
    assert!(s.journal[before..].iter().all(|(id, _)| !id.starts_with("layer.rasterize")));
}

fn allow_all(_: &str, _: &serde_json::Value) -> photocraft_engine::Result<()> {
    Ok(())
}

#[test]
fn a_rolled_back_rasterize_leaves_the_recording_the_users() {
    let mut s = blob();
    s.actions_mut().list.push(Action::new("A", vec![])).unwrap();
    s.execute("actions.record", json!({"action": "A"})).unwrap();
    // An automation request during the user's recording; its filter fails after rasterizing.
    s.authorize = Some(allow_all);
    assert!(s.execute("filter.lastFilter", json!({"rasterize": true})).is_err());
    s.authorize = None;
    let a = s.actions().list.actions().iter().find(|a| a.name == "A").unwrap();
    assert!(!a.automation, "the rolled-back rasterize marked the recording as automation's");
}

#[test]
fn a_named_shape_layer_is_rasterized_while_a_pixel_layer_is_active() {
    let mut s = blob();
    let shape = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 5, "rasterize": true, "layer": shape.0})).unwrap();
    let st = s.active().unwrap();
    assert!(matches!(st.doc.layer(shape).unwrap().content, LayerContent::Raster(_)), "the named shape was not rasterized");
}

#[test]
fn a_locked_layer_is_refused_before_it_is_rasterized() {
    for lock in [json!({"pixels": true}), json!({"all": true})] {
        let mut s = blob();
        s.execute("layer.lockLayers", lock.clone()).unwrap();
        let before = s.journal.len();
        let r = s.execute("filter.blur.gaussianBlur", json!({"radius": 5, "rasterize": true}));
        assert!(r.is_err_and(|e| e.to_string().contains("locked")), "{lock}");
        assert!(active_is_shape(&s), "{lock} rasterized the locked shape");
        assert_eq!(s.journal.len(), before, "{lock}");
    }
}

/// A document the Filter Gallery refuses is judged before anything is rasterized, and a locked
/// layer there gets the document's reason, not the lock's.
#[test]
fn the_gallery_in_an_unsupported_document_rasterizes_nothing() {
    for lock in [None, Some(json!({"pixels": true}))] {
        let mut s = blob();
        s.execute("image.mode.bits16", json!({})).unwrap();
        if let Some(lock) = &lock {
            s.execute("layer.lockLayers", lock.clone()).unwrap();
        }
        let before = s.journal.len();
        let r = s.execute("filter.filterGallery", json!({"effects": [{"filter": "cutout"}], "rasterize": true}));
        assert!(r.is_err_and(|e| e.to_string().contains("16-bit")), "{lock:?}");
        assert!(active_is_shape(&s), "{lock:?} rasterized the shape");
        assert_eq!(s.journal.len(), before, "{lock:?}");
    }
}

#[test]
fn a_catalogue_query_does_not_rasterize() {
    let mut s = blob();
    let before = s.journal.len();
    let _ = s.execute("filter.filterGallery", json!({"list": true, "rasterize": true}));
    assert!(active_is_shape(&s), "a read-only query rasterized the shape");
    assert_eq!(s.journal.len(), before);
}

#[test]
fn a_rolled_back_rasterize_keeps_the_typing_fold() {
    let mut s = blob();
    s.execute("type.create", json!({"x": 300, "y": 100, "text": "H", "size": 60})).unwrap();
    s.execute("type.edit", json!({"replace": "Hi", "coalesce": "k1"})).unwrap();
    let before = s.journal.len();
    assert!(s.execute("filter.lastFilter", json!({"rasterize": true})).is_err());
    s.execute("type.edit", json!({"replace": "Hii", "coalesce": "k1"})).unwrap();
    assert_eq!(s.journal.len(), before, "the next keystroke no longer folded into the typing");
}

/// Last Filter on a type layer is one step named after the filter. Cancelled while it runs as a job, it leaves the type
/// layer, the later states and the journal as they were (#30213).
#[test]
fn last_filter_on_a_type_layer_is_one_step_or_none() {
    use photocraft_engine::jobs::Started;
    let mut s = blob();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.fill", json!({"color": "#00ff00"})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 4})).unwrap();
    s.execute("type.create", json!({"x": 300, "y": 100, "text": "Hi", "size": 60})).unwrap();
    let text = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.setProps", json!({"layer": text.0, "opacity": 0.5})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    let is_type = |s: &Session| matches!(s.active().unwrap().doc.layer(text).unwrap().content, LayerContent::Text(_));
    let states = |s: &Session| {
        let history = &s.active().unwrap().history;
        (history.entries(), history.redo_labels().map(String::from).collect::<Vec<_>>())
    };
    let (before, journal) = (states(&s), s.journal.clone());
    assert!(!before.1.is_empty(), "the undone step can be redone");

    let Started::Job(job) = s.start("filter.lastFilter", json!({"rasterize": true})).unwrap() else { panic!("the filter runs as a job") };
    assert!(!is_type(&s), "the job filters the rasterized layer");
    let shown = s.active().unwrap().revision;
    assert!(s.cancel_job(job));
    assert!(is_type(&s), "cancelling brings the type layer back");
    assert_eq!((states(&s), &s.journal), (before.clone(), &journal));
    assert!(s.active().unwrap().revision > shown, "the canvas draws the type layer again");

    // An edit made while the job runs is not lost with it.
    let mut edited = blob();
    edited.execute("filter.blur.gaussianBlur", json!({"radius": 4, "rasterize": true})).unwrap();
    edited.execute("type.create", json!({"x": 300, "y": 100, "text": "Hi", "size": 60})).unwrap();
    let Started::Job(job) = edited.start("filter.lastFilter", json!({"rasterize": true})).unwrap() else { panic!("the filter runs as a job") };
    edited
        .edit("Rename", |doc, _| {
            doc.name = "Edited".into();
            Ok(())
        })
        .unwrap();
    let (kept, commands) = (states(&edited), edited.journal.clone());
    assert!(edited.cancel_job(job));
    assert_eq!(edited.journal, commands);
    assert_eq!((edited.active().unwrap().doc.name.as_str(), states(&edited)), ("Edited", kept));

    // Saved while the job ran, the file has the rasterized layer: the type layer brought back is not saved.
    let saved = |s: &mut Session| {
        let state = s.active_mut().unwrap();
        state.saved_revision = state.revision;
    };
    let mut written = blob();
    written.execute("filter.blur.gaussianBlur", json!({"radius": 4, "rasterize": true})).unwrap();
    written.execute("type.create", json!({"x": 300, "y": 100, "text": "Hi", "size": 60})).unwrap();
    saved(&mut written);
    let Started::Job(job) = written.start("filter.lastFilter", json!({"rasterize": true})).unwrap() else { panic!("the filter runs as a job") };
    saved(&mut written);
    assert!(written.cancel_job(job));
    assert!(written.active().unwrap().is_dirty());

    let Started::Job(job) = s.start("filter.lastFilter", json!({"rasterize": true})).unwrap() else { panic!("the filter runs as a job") };
    s.wait_job(job).unwrap();
    let mut entries = before.0;
    entries.push("Gaussian Blur".into());
    assert_eq!(states(&s).0, entries);
    assert_eq!(s.journal.len(), journal.len() + 2, "an action replays both commands");
    let pixels = |s: &Session| s.active().unwrap().doc.layer(text).unwrap().surface().cloned();
    let repeated = pixels(&s);
    s.execute("edit.undo", json!({})).unwrap();
    assert!(is_type(&s), "one undo brings the editable text back");
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(pixels(&s), repeated);
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 4, "rasterize": true})).unwrap();
    assert!(repeated.is_some() && repeated == pixels(&s), "the same pixels as the filter itself");
}

/// An action that took the rasterizing in as a step can't give it back: a cancelled job then leaves the layer rasterized,
/// so the document, the journal and the action agree (#30213).
#[test]
fn a_cancelled_last_filter_leaves_a_step_the_action_took_in() {
    use photocraft_engine::jobs::Started;
    for stop in [false, true] {
        let mut s = blob();
        s.execute("filter.blur.gaussianBlur", json!({"radius": 4, "rasterize": true})).unwrap();
        s.execute("type.create", json!({"x": 300, "y": 100, "text": "Hi", "size": 60})).unwrap();
        let text = s.active().unwrap().active_layer.unwrap();
        s.actions_mut().list.push(Action::new("A", vec![])).unwrap();
        s.execute("actions.record", json!({"action": "A"})).unwrap();
        let Started::Job(job) = s.start("filter.lastFilter", json!({"rasterize": true})).unwrap() else { panic!("the filter runs as a job") };
        // Stop, or an edit of the action's steps, takes the pending rasterizing into the action.
        if stop {
            s.execute("actions.stop", json!({})).unwrap();
        } else {
            s.execute("actions.dialog", json!({"action": "A", "step": 0})).unwrap();
        }
        assert!(s.cancel_job(job));
        let in_action = s.actions().list.actions().iter().find(|a| a.name == "A").unwrap().steps.iter().any(|step| step.command == "layer.rasterize.type");
        assert!(in_action, "stop {stop}: the action did not take the rasterizing in");
        let rasterized = !matches!(s.active().unwrap().doc.layer(text).unwrap().content, LayerContent::Text(_));
        let journaled = s.journal.iter().any(|(id, _)| id == "layer.rasterize.type");
        assert_eq!((rasterized, journaled), (true, true), "stop {stop}: the document and the journal went back, the action did not");
    }
}

/// A Color Sampler placed while the job runs records a history step on the same document: cancelling the job keeps it,
/// with the rasterized layer, instead of dropping it with the history taken back (#30213).
#[test]
fn a_cancelled_last_filter_keeps_a_color_sampler_placed_meanwhile() {
    use photocraft_engine::jobs::Started;
    let mut s = blob();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 4, "rasterize": true})).unwrap();
    s.execute("type.create", json!({"x": 300, "y": 100, "text": "Hi", "size": 60})).unwrap();
    let text = s.active().unwrap().active_layer.unwrap();
    let Started::Job(job) = s.start("filter.lastFilter", json!({"rasterize": true})).unwrap() else { panic!("the filter runs as a job") };
    s.execute("view.colorSamplers.add", json!({"x": 15, "y": 15})).unwrap();
    let (samplers, states) = (s.active().unwrap().color_samplers.clone(), s.active().unwrap().history.entries());
    assert!(s.cancel_job(job));
    let st = s.active().unwrap();
    assert_eq!((&st.color_samplers, st.history.entries()), (&samplers, states), "the sampler's history step went with the cancelled job");
    assert!(!matches!(st.doc.layer(text).unwrap().content, LayerContent::Text(_)), "the layer stays rasterized with the step kept");
}

/// Opens a second document, purges all histories from it and makes the first one (the session's only one) active again.
fn purge_from_another_document(s: &mut Session) {
    s.execute("file.new", json!({"width": 20, "height": 20, "background": "white"})).unwrap();
    s.execute("edit.purge.histories", json!({})).unwrap();
    assert!(s.set_active(0));
}

/// Purge Histories from another document while the job runs, then a Color Sampler: the step's snapshot holds the
/// rasterized layer, so the cancelled job leaves the layer rasterized (#30213).
#[test]
fn a_cancelled_last_filter_keeps_a_color_sampler_placed_after_a_purge() {
    use photocraft_engine::jobs::Started;
    let mut s = blob();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 4, "rasterize": true})).unwrap();
    s.execute("type.create", json!({"x": 300, "y": 100, "text": "Hi", "size": 60})).unwrap();
    let text = s.active().unwrap().active_layer.unwrap();
    let Started::Job(job) = s.start("filter.lastFilter", json!({"rasterize": true})).unwrap() else { panic!("the filter runs as a job") };
    purge_from_another_document(&mut s);
    s.execute("view.colorSamplers.add", json!({"x": 15, "y": 15})).unwrap();
    assert!(s.cancel_job(job));
    assert!(!matches!(s.active().unwrap().doc.layer(text).unwrap().content, LayerContent::Text(_)), "the layer stays rasterized");

    // A purge alone takes the rasterizing back as before.
    let mut s = blob();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 4, "rasterize": true})).unwrap();
    s.execute("type.create", json!({"x": 300, "y": 100, "text": "Hi", "size": 60})).unwrap();
    let text = s.active().unwrap().active_layer.unwrap();
    let Started::Job(job) = s.start("filter.lastFilter", json!({"rasterize": true})).unwrap() else { panic!("the filter runs as a job") };
    purge_from_another_document(&mut s);
    assert!(s.cancel_job(job));
    assert!(matches!(s.active().unwrap().doc.layer(text).unwrap().content, LayerContent::Text(_)), "a purge alone brings the type layer back");
}

/// Fade after Last Filter on a type layer blends towards the layer as the step started, also without a cached rendering.
#[test]
fn fade_after_last_filter_on_a_type_layer_without_a_cached_rendering() {
    let mut s = blob();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 4, "rasterize": true})).unwrap();
    s.execute("type.create", json!({"x": 300, "y": 100, "text": "Hi", "size": 60})).unwrap();
    let text = s.active().unwrap().active_layer.unwrap();
    s.edit("Drop rendering", |doc, _| {
        if let LayerContent::Text(t) = &mut doc.layer_mut(text).unwrap().content {
            t.cache = None;
        }
        Ok(())
    })
    .unwrap();
    s.execute("filter.lastFilter", json!({"rasterize": true})).unwrap();
    let filtered = pixels(&s, text);
    let r = s.execute("edit.fade", json!({"opacity": 50}));
    assert!(r.is_ok(), "{r:?}");
    let faded = pixels(&s, text);
    assert_ne!(faded, filtered, "Fade changed nothing");

    // The same Fade where the text layer keeps its rendering blends towards the same pixels.
    let mut cached = blob();
    cached.execute("filter.blur.gaussianBlur", json!({"radius": 4, "rasterize": true})).unwrap();
    cached.execute("type.create", json!({"x": 300, "y": 100, "text": "Hi", "size": 60})).unwrap();
    let kept = cached.active().unwrap().active_layer.unwrap();
    cached.execute("filter.lastFilter", json!({"rasterize": true})).unwrap();
    cached.execute("edit.fade", json!({"opacity": 50})).unwrap();
    assert!(faded.is_some() && faded == pixels(&cached, kept), "the cache-free Fade blends towards other pixels");
}

fn pixels(s: &Session, layer: photocraft_doc::LayerId) -> Option<photocraft_raster::Surface> {
    s.active().unwrap().doc.layer(layer).unwrap().surface().cloned()
}
