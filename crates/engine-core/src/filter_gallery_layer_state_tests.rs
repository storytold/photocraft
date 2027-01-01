//! #30212: Filter Gallery needs pixels on the layer the call targets.

use std::sync::Arc;

use photocraft_algo::GalleryFilter;
use photocraft_doc::LayerId;
use serde_json::{Value, json};

use crate::{Session, filters};

const GALLERY: &str = "filter.filterGallery";

fn session() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    let painted = s.active().unwrap().active_layer.unwrap();
    s.execute("filter.pixelate.mosaic", json!({"cellSize": 5})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Empty"})).unwrap();
    let empty = s.active().unwrap().active_layer.unwrap();
    (s, painted, empty)
}

fn stack() -> Value {
    json!({"effects": [{"filter": "cutout"}]})
}

fn refused(s: &mut Session, id: &str, params: Value) {
    let st = s.active().unwrap();
    let (doc, steps) = (st.doc.clone(), st.history.past_len());
    let journal = s.journal.clone();
    let err = s.execute(id, params).expect_err(id).to_string();
    assert!(err.ends_with(filters::SELECTED_AREA_EMPTY), "{id}: {err}");
    let st = s.active().unwrap();
    assert!(Arc::ptr_eq(&doc, &st.doc), "{id}");
    assert_eq!(st.history.past_len(), steps, "{id}");
    assert_eq!(s.journal, journal, "{id}");
}

#[test]
fn a_refused_stack_and_each_single_effect_leave_last_filter_alone() {
    let (mut s, painted, _) = session();
    refused(&mut s, GALLERY, stack());
    for effect in GalleryFilter::ALL {
        refused(&mut s, effect.command_id(), json!({}));
    }
    assert_eq!(filters::last_filter(&s).unwrap().0, "filter.pixelate.mosaic");
    s.execute("layer.select", json!({"layer": painted.0})).unwrap();
    s.execute("filter.lastFilter", json!({})).unwrap();
}

#[test]
fn the_named_target_decides_and_the_catalogue_needs_no_pixels() {
    let (mut s, painted, empty) = session();
    let list = s.execute(GALLERY, json!({"list": true})).unwrap();
    assert_eq!(list["filters"].as_array().unwrap().len(), GalleryFilter::ALL.len());
    let mut params = stack();
    params["layer"] = json!(painted.0);
    s.execute(GALLERY, params.clone()).unwrap();
    s.execute("filter.gallery.cutout", json!({"layer": painted.0})).unwrap();
    s.execute("layer.select", json!({"layer": painted.0})).unwrap();
    params["layer"] = json!(empty.0);
    refused(&mut s, GALLERY, params);
    refused(&mut s, "filter.gallery.cutout", json!({"layer": empty.0}));
}

#[test]
fn the_catalogue_answers_for_a_named_empty_layer_while_a_piece_floats() {
    let (mut s, painted, empty) = session();
    s.execute("layer.select", json!({"layer": painted.0})).unwrap();
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 8, "height": 8})).unwrap();
    s.execute("select.float", json!({"dx": 2, "dy": 0})).unwrap();
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some());
    // An edit of the empty layer is still refused before the piece drops.
    let mut params = stack();
    params["layer"] = json!(empty.0);
    refused(&mut s, GALLERY, params);
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "a refused edit leaves the piece floating");
    let list = s.execute(GALLERY, json!({"list": true, "layer": empty.0})).unwrap();
    assert_eq!(list["filters"].as_array().unwrap().len(), GalleryFilter::ALL.len());
}

#[test]
fn masks_channels_and_smart_filters_still_run() {
    let (mut s, ..) = session();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.target.layerMask", json!({})).unwrap();
    s.execute(GALLERY, stack()).unwrap();

    let (mut s, ..) = session();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 9, "height": 9})).unwrap();
    s.execute("select.saveSelection", json!({"name": "Alpha 1"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": {"alpha": 0}})).unwrap();
    s.execute("filter.gallery.cutout", json!({})).unwrap();

    let (mut s, ..) = session();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute(GALLERY, stack()).unwrap();

    let (mut s, painted, _) = session();
    s.execute("layer.select", json!({"layer": painted.0})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute(GALLERY, stack()).unwrap();
}
