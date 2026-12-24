//! #27345: Filter › Pixelate › Color Halftone on a pixel layer with nothing on it stops with "Could
//! not complete the command because the selected area is empty.", as the reference application
//! does, instead of adding a step that changes nothing and replacing the filter Last Filter
//! repeats. A layer with pixels, an opaque default, one targeted colour channel and a targeted mask,
//! alpha channel or Quick Mask keep working.

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::filters::{SELECTED_AREA_EMPTY, last_filter};

const HALFTONE: &str = "filter.pixelate.colorHalftone";
const BLUR: &str = "filter.blur.gaussianBlur";

/// A 16 x 16 document with the white Background, a layer "Paint" with a grey square from 4,4 to
/// 12,12 and alpha channel 0 saved from a selection over 2,2 to 8,8, then an empty layer "Empty",
/// which is active.
fn session() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.saveSelection", json!({"name": "Alpha 1"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Paint"})).unwrap();
    let paint = s.active().unwrap().active_layer.unwrap();
    s.edit("grey square", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(4, 4, 12, 12), &[0.5, 0.5, 0.5, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.new.layer", json!({"name": "Empty"})).unwrap();
    let empty = s.active().unwrap().active_layer.unwrap();
    (s, paint, empty)
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

/// `id` with `params` stops with the empty-area error, leaves the document as it was and adds no
/// history state.
fn refused(s: &mut Session, id: &str, params: Value) {
    let (doc, before) = (s.active().unwrap().doc.clone(), steps(s));
    let error = s.execute(id, params.clone()).unwrap_err().to_string();
    assert!(error.ends_with(SELECTED_AREA_EMPTY), "{id} {params}: {error}");
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc), "{id} {params} changed the document");
    assert_eq!(steps(s), before, "{id} {params} added a history state");
}

/// `HALFTONE` with `params` runs and adds a history state.
fn runs(s: &mut Session, params: Value) {
    let before = steps(s);
    s.execute(HALFTONE, params.clone()).unwrap_or_else(|e| panic!("{params}: {e}"));
    assert!(steps(s) > before, "{params} added no history state");
}

#[test]
fn an_empty_layer_is_refused_and_last_filter_keeps_repeating_the_filter_before() {
    let (mut s, paint, empty) = session();
    s.execute("layer.select", json!({"layer": paint.0})).unwrap();
    s.execute(BLUR, json!({"radius": 2})).unwrap();
    s.execute("layer.select", json!({"layer": empty.0})).unwrap();
    refused(&mut s, HALFTONE, json!({}));
    assert_eq!(last_filter(&s).map(|(id, _)| id).as_deref(), Some(BLUR), "the refused run replaced the filter Last Filter repeats");
}

#[test]
fn last_filter_repeating_color_halftone_on_an_empty_layer_is_refused() {
    let (mut s, paint, empty) = session();
    s.execute("layer.select", json!({"layer": paint.0})).unwrap();
    s.execute(HALFTONE, json!({})).unwrap();
    s.execute("layer.select", json!({"layer": empty.0})).unwrap();
    refused(&mut s, "filter.lastFilter", json!({}));
}

#[test]
fn the_layer_a_call_names_decides_not_the_active_one() {
    let (mut s, paint, empty) = session();
    s.execute("layer.select", json!({"layer": paint.0})).unwrap();
    refused(&mut s, HALFTONE, json!({"layer": empty.0}));
    s.execute("layer.select", json!({"layer": empty.0})).unwrap();
    runs(&mut s, json!({"layer": paint.0}));
}

#[test]
fn a_mask_alpha_channel_or_quick_mask_target_on_an_empty_layer_keeps_working() {
    let (mut s, _, _) = session();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.target.layerMask", json!({})).unwrap();
    runs(&mut s, json!({}));
    s.execute("channel.target", json!({"channel": {"alpha": 0}})).unwrap();
    runs(&mut s, json!({}));
    s.execute("channel.target.composite", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    runs(&mut s, json!({}));
}

#[test]
fn a_floating_selection_on_an_empty_layer_stays_floating() {
    let (mut s, _, _) = session();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    refused(&mut s, HALFTONE, json!({}));
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "the refusal dropped the floating selection");
}

#[test]
fn one_targeted_colour_channel_on_an_empty_layer_keeps_working() {
    let (mut s, _, _) = session();
    runs(&mut s, json!({"target": {"color": 0}}));
    s.execute("channel.target", json!({"channel": {"color": 1}})).unwrap();
    runs(&mut s, json!({}));
}

#[test]
fn an_opaque_default_with_no_stored_tiles_is_not_empty() {
    let (mut s, _, _) = session();
    s.edit("default pixels", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        *surface = photocraft_raster::Surface::with_default(surface.format(), &[0.8, 0.2, 0.2, 1.0]);
        Ok(())
    })
    .unwrap();
    runs(&mut s, json!({}));
}
