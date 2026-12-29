//! #27244: Box Blur, and every other command of the Filter menu, is not available in an Indexed
//! Color document, as in the reference application.

use std::sync::Arc;

use photocraft_color::ColorMode;
use photocraft_geom::Rect;
use serde_json::json;

use crate::{EngineError, Session};

const BOX_BLUR: &str = "filter.blur.boxBlur";
const REFUSAL: &str = "not available in Indexed Color mode";

/// A flat document, black on the left and white on the right, in `mode`.
fn session(mode: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 8, "mode": mode, "background": "white"})).unwrap();
    s.edit("edge", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let mut black = vec![0.0; surface.channels()];
        *black.last_mut().unwrap() = 1.0;
        surface.fill_rect(Rect::new(0, 0, 12, 8), &black);
        Ok(())
    })
    .unwrap();
    s
}

fn to_indexed(s: &mut Session) {
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Indexed);
}

#[test]
fn box_blur_is_refused_in_indexed_color_and_the_document_stays_as_it_was() {
    let mut s = session("rgb");
    to_indexed(&mut s);
    let doc = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.entries();
    assert!(!s.is_enabled(BOX_BLUR), "the menu item is greyed");
    let refused = EngineError::Disabled(BOX_BLUR.into(), REFUSAL.into());
    assert_eq!(s.execute(BOX_BLUR, json!({"radius": 3})).unwrap_err(), refused);
    assert_eq!(s.start(BOX_BLUR, json!({"radius": 3})).unwrap_err(), refused, "nor as a background job");
    assert!(Arc::ptr_eq(&s.active().unwrap().doc, &doc));
    assert_eq!(s.active().unwrap().history.entries(), history);
}

#[test]
fn every_filter_command_is_refused_in_indexed_color_but_the_gallery_catalogue_answers() {
    let mut s = session("rgb");
    // Something for Last Filter to repeat.
    s.execute(BOX_BLUR, json!({"radius": 1})).unwrap();
    assert!(s.is_enabled("filter.lastFilter"));
    to_indexed(&mut s);
    let filters: Vec<&str> =
        crate::commands::command_specs().iter().map(|spec| spec.id).filter(|id| id.starts_with("filter.") && !id.ends_with(".list")).collect();
    assert!(filters.contains(&"filter.lastFilter") && filters.contains(&"filter.distort.displace"), "{filters:?}");
    for id in filters {
        assert_eq!(s.disabled_reason(id).as_deref(), Some(REFUSAL), "{id}");
    }
    let steps = s.active().unwrap().history.past_len();
    assert!(s.execute("filter.lastFilter", json!({})).unwrap_err().to_string().contains(REFUSAL));
    assert_eq!(s.active().unwrap().history.past_len(), steps, "no step");
    assert!(s.execute("filter.filterGallery", json!({"list": true})).unwrap()["filters"].is_array());
}

#[test]
fn box_blur_is_back_after_the_conversion_to_rgb() {
    let mut s = session("rgb");
    to_indexed(&mut s);
    s.execute("image.mode.rgb", json!({})).unwrap();
    assert!(s.is_enabled(BOX_BLUR));
    s.execute(BOX_BLUR, json!({"radius": 3})).unwrap();
}

#[test]
fn the_other_colour_modes_and_the_adjustments_in_indexed_color_are_not_refused() {
    for mode in ["rgb", "grayscale", "cmyk", "lab"] {
        assert_eq!(session(mode).execute(BOX_BLUR, json!({"radius": 3})).map(|_| ()), Ok(()), "{mode}");
    }
    let mut s = session("rgb");
    to_indexed(&mut s);
    s.execute("image.adjustments.invert", json!({})).unwrap();
}

/// Not measured in the reference application, so it keeps working as before.
#[test]
fn an_alpha_channel_or_the_quick_mask_is_still_blurred_in_indexed_color() {
    let mut s = session("rgb");
    to_indexed(&mut s);
    s.execute("channel.new", json!({"name": "Alpha", "fill": "black"})).unwrap();
    s.edit("edge", |doc, _| {
        doc.channels[0].surface.fill_rect(Rect::new(0, 0, 12, 8), &[1.0]);
        Ok(())
    })
    .unwrap();
    let alpha = |s: &Session| s.active().unwrap().doc.channels[0].surface.read_region(Rect::new(0, 0, 24, 8));
    // Targeted in the Channels panel, then named in the call while the image is the target.
    s.execute("channel.target", json!({"channel": 0})).unwrap();
    assert!(s.is_enabled(BOX_BLUR));
    let sharp = alpha(&s);
    s.execute(BOX_BLUR, json!({"radius": 3})).unwrap();
    let once = alpha(&s);
    assert_ne!(once, sharp);
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    assert!(!s.is_enabled(BOX_BLUR));
    s.execute(BOX_BLUR, json!({"radius": 3, "target": {"channel": 0}})).unwrap();
    assert_ne!(alpha(&s), once);

    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 12, "height": 8})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert!(s.is_enabled(BOX_BLUR));
    s.execute(BOX_BLUR, json!({"radius": 3})).unwrap();
}

/// Flame, Picture Frame, Tree, Convert for Smart Filters and Vanishing Point act on the image layer
/// whatever is targeted, so a targeted channel does not let them through.
#[test]
fn the_render_filters_that_draw_on_a_layer_are_refused_with_a_channel_targeted_in_indexed_color() {
    let mut s = session("rgb");
    to_indexed(&mut s);
    s.execute("channel.new", json!({"name": "Alpha", "fill": "black"})).unwrap();
    s.execute("channel.target", json!({"channel": 0})).unwrap();
    let doc = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    for id in ["filter.render.flame", "filter.render.pictureFrame", "filter.render.tree", "filter.convertForSmartFilters", "filter.vanishingPoint"] {
        assert!(!s.is_enabled(id), "{id}: greyed with the channel targeted");
        assert!(s.execute(id, json!({})).unwrap_err().to_string().contains(REFUSAL), "{id}");
        assert!(s.execute(id, json!({"target": {"channel": 0}})).unwrap_err().to_string().contains(REFUSAL), "{id}: named in the call");
    }
    assert!(Arc::ptr_eq(&s.active().unwrap().doc, &doc));
    assert_eq!(s.active().unwrap().history.past_len(), steps);
}
