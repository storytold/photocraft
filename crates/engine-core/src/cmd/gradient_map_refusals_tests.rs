//! #14696: `image.adjustments.gradientMap` availability and refusals.

use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::LayerContent;
use serde_json::{Value, json};

use crate::Session;

fn gradient_params() -> Value {
    json!({ "stops": [[0.0, "#ff0000"], [1.0, "#0000ff"]] })
}

fn new_doc(depth: u64, mode: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "depth": depth, "mode": mode, "background": "white"})).unwrap();
    paint(&mut s, [0.25, 0.5, 0.25]);
    s
}

/// Paints a `rgb` square at 4,4 to 12,12 on the active layer, directly, since the paint
/// commands live in photocraft-engine-paint.
fn paint(s: &mut Session, rgb: [f32; 3]) {
    s.edit("paint", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let px = photocraft_raster::from_rgba(&surf.format(), [rgb[0], rgb[1], rgb[2], 1.0]);
        surf.fill_rect(photocraft_geom::Rect::new(4, 4, 12, 12), &px);
        Ok(())
    })
    .unwrap();
}

fn active_rgba(s: &Session, x: i32, y: i32) -> [f32; 4] {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)
}

fn layer_rgba(s: &Session, id: u64, x: i32, y: i32) -> [f32; 4] {
    let d = s.active().unwrap();
    d.doc.layer(photocraft_doc::LayerId(id)).unwrap().surface().unwrap().rgba(x, y)
}

#[test]
fn gradient_map_disabled_and_refused_in_32bit_documents() {
    for mode in ["rgb", "gray"] {
        let mut s = new_doc(32, mode);
        assert_eq!(s.active().unwrap().doc.depth, SampleType::F32);
        let steps = s.active().unwrap().history.past_len();
        let before = active_rgba(&s, 8, 8);

        assert!(!s.is_enabled("image.adjustments.gradientMap"), "{mode} 32-bit must grey out Gradient Map");
        let err = s.execute("image.adjustments.gradientMap", gradient_params()).unwrap_err();
        assert!(err.to_string().contains("32-bit"), "{mode} 32-bit error: {err}");
        assert_eq!(s.active().unwrap().history.past_len(), steps, "{mode} 32-bit must not add history");
        assert_eq!(active_rgba(&s, 8, 8), before, "{mode} 32-bit must not change pixels");
    }
}

#[test]
fn gradient_map_disabled_and_refused_on_layer_mask_in_32bit_documents() {
    let mut s = new_doc(32, "rgb");
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    let mask_target = json!({"target": "mask"});

    assert!(!s.is_enabled_with("image.adjustments.gradientMap", &mask_target), "32-bit layer mask must grey out Gradient Map");
    let mut params = gradient_params();
    params.as_object_mut().unwrap().insert("target".into(), "mask".into());
    let err = s.execute("image.adjustments.gradientMap", params).unwrap_err();
    assert!(err.to_string().contains("32-bit"), "32-bit layer mask error: {err}");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "32-bit layer mask must not add history");
}

#[test]
fn gradient_map_disabled_and_refused_on_hidden_pixel_layer() {
    let mut s = new_doc(8, "rgb");
    let id = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    paint(&mut s, [0.5, 0.5, 0.5]);
    s.execute("layer.setProps", json!({"layer": id, "visible": false})).unwrap();

    let steps = s.active().unwrap().history.past_len();
    let before = active_rgba(&s, 8, 8);

    assert!(!s.is_enabled("image.adjustments.gradientMap"), "hidden pixel layer must grey out Gradient Map");
    let err = s.execute("image.adjustments.gradientMap", gradient_params()).unwrap_err();
    assert!(err.to_string().contains("hidden"), "hidden pixel layer error: {err}");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "hidden pixel layer must not add history");
    assert_eq!(active_rgba(&s, 8, 8), before, "hidden pixel layer must not change pixels");
}

#[test]
fn gradient_map_refusal_follows_the_addressed_layer() {
    // A `"layer"` param names the layer the edit reaches: a hidden one is refused while the
    // active layer is visible, and a visible one is edited while the active layer is hidden.
    let mut s = new_doc(8, "rgb");
    let bg = s.active().unwrap().active_layer.unwrap().0;
    let hidden = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    paint(&mut s, [0.5, 0.5, 0.5]);
    s.execute("layer.setProps", json!({"layer": hidden, "visible": false})).unwrap();
    s.execute("layer.select", json!({"layer": bg})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    let before = layer_rgba(&s, hidden, 8, 8);

    let mut params = gradient_params();
    params["layer"] = json!(hidden);
    let err = s.execute("image.adjustments.gradientMap", params).unwrap_err();
    assert!(err.to_string().contains("hidden"), "hidden addressed layer error: {err}");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "a hidden addressed layer must not add history");
    assert_eq!(layer_rgba(&s, hidden, 8, 8), before, "a hidden addressed layer must not change pixels");

    let mut s = new_doc(8, "rgb");
    let bg = s.active().unwrap().active_layer.unwrap().0;
    let shown = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    paint(&mut s, [0.5, 0.5, 0.5]);
    s.execute("layer.setProps", json!({"layer": bg, "visible": false})).unwrap();
    s.execute("layer.select", json!({"layer": bg})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    let before = layer_rgba(&s, shown, 8, 8);
    assert!(!s.is_enabled("image.adjustments.gradientMap"), "the hidden active layer greys Gradient Map out");

    let mut params = gradient_params();
    params["layer"] = json!(shown);
    s.execute("image.adjustments.gradientMap", params).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "the visible addressed layer is edited");
    assert_ne!(layer_rgba(&s, shown, 8, 8), before, "the visible addressed layer changes");
}

#[test]
fn gradient_map_on_a_named_hidden_layer_follows_the_channels_panel_mask_target() {
    // The Channels panel targets the hidden layer's mask: naming the layer edits the mask, as the
    // same call without `"layer"` does, instead of refusing the hidden pixel layer.
    let mut s = new_doc(8, "rgb");
    let id = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    paint(&mut s, [0.5, 0.5, 0.5]);
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    s.active_mut().unwrap().channel_view.target = crate::channel_cmds::ChannelTarget::LayerMask;
    assert!(s.is_enabled("image.adjustments.gradientMap"), "the targeted mask of a hidden layer enables Gradient Map");

    let steps = s.active().unwrap().history.past_len();
    let mut params = gradient_params();
    params["layer"] = json!(id);
    s.execute("image.adjustments.gradientMap", params).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "the named layer's mask is edited");
}

#[test]
fn gradient_map_disabled_and_refused_on_filter_mask_in_32bit_documents() {
    let mut s = new_doc(32, "rgb");
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    let mut params = gradient_params();
    params["target"] = json!("filterMask");

    assert!(!s.is_enabled_with("image.adjustments.gradientMap", &params), "a 32-bit filter mask must grey out Gradient Map");
    let err = s.execute("image.adjustments.gradientMap", params).unwrap_err();
    assert!(err.to_string().contains("32-bit"), "32-bit filter mask error: {err}");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "a 32-bit filter mask must not add history");
}

#[test]
fn gradient_map_refuses_empty_pixel_layer() {
    let mut s = new_doc(8, "rgb");
    s.execute("layer.new.layer", json!({})).unwrap();
    let steps = s.active().unwrap().history.past_len();

    let err = s.execute("image.adjustments.gradientMap", gradient_params()).unwrap_err();
    assert_eq!(err.to_string(), "Could not complete the Gradient Map command because the active layer is empty.");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "empty pixel layer must not add history");
}

#[test]
fn gradient_map_disabled_and_refused_in_indexed_and_bitmap_documents() {
    // Indexed Color
    let mut s = new_doc(8, "rgb");
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "forced": "none"})).unwrap();
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Indexed);
    let steps = s.active().unwrap().history.past_len();
    let before = active_rgba(&s, 8, 8);
    assert!(!s.is_enabled("image.adjustments.gradientMap"), "Indexed must grey out Gradient Map");
    assert!(s.execute("image.adjustments.gradientMap", gradient_params()).is_err(), "Indexed must refuse Gradient Map");
    assert_eq!(s.active().unwrap().history.past_len(), steps);
    assert_eq!(active_rgba(&s, 8, 8), before);

    // Bitmap
    let mut s = new_doc(8, "gray");
    s.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Bitmap);
    let steps = s.active().unwrap().history.past_len();
    let before = active_rgba(&s, 8, 8);
    assert!(!s.is_enabled("image.adjustments.gradientMap"), "Bitmap must grey out Gradient Map");
    assert!(s.execute("image.adjustments.gradientMap", gradient_params()).is_err(), "Bitmap must refuse Gradient Map");
    assert_eq!(s.active().unwrap().history.past_len(), steps);
    assert_eq!(active_rgba(&s, 8, 8), before);
}

#[test]
fn gradient_map_works_on_supported_modes_depths_locks_and_smart_objects() {
    for (depth, mode) in [(8, "rgb"), (16, "rgb"), (8, "gray"), (8, "cmyk"), (8, "lab")] {
        let mut s = new_doc(depth, mode);
        let steps = s.active().unwrap().history.past_len();
        let before = active_rgba(&s, 8, 8);
        assert!(s.is_enabled("image.adjustments.gradientMap"), "{mode} {depth}-bit must enable Gradient Map");
        s.execute("image.adjustments.gradientMap", gradient_params()).unwrap();
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{mode} {depth}-bit must add one history step");
        assert_ne!(active_rgba(&s, 8, 8), before, "{mode} {depth}-bit must update pixels");
    }

    // Lock Transparent Pixels
    let mut s = new_doc(8, "rgb");
    let id = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    paint(&mut s, [0.25, 0.5, 0.25]);
    s.execute("layer.setProps", json!({"layer": id, "locks": {"transparency": true}})).unwrap();
    assert!(s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().locks.transparency, "Lock Transparent Pixels must be enabled");
    let steps = s.active().unwrap().history.past_len();
    assert!(s.is_enabled("image.adjustments.gradientMap"), "Lock Transparent Pixels must enable Gradient Map");
    s.execute("image.adjustments.gradientMap", gradient_params()).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);

    // Lock Position
    let mut s = new_doc(8, "rgb");
    let id = s.active().unwrap().active_layer.unwrap().0;
    s.execute("layer.setProps", json!({"layer": id, "locks": {"position": true}})).unwrap();
    assert!(s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().locks.position, "Lock Position must be enabled");
    let steps = s.active().unwrap().history.past_len();
    assert!(s.is_enabled("image.adjustments.gradientMap"), "Lock Position must enable Gradient Map");
    s.execute("image.adjustments.gradientMap", gradient_params()).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);

    // Smart Object (recorded as a smart filter)
    let mut s = new_doc(8, "rgb");
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    assert!(s.is_enabled("image.adjustments.gradientMap"), "Smart Object must enable Gradient Map");
    s.execute("image.adjustments.gradientMap", gradient_params()).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
    let d = s.active().unwrap();
    let l = d.doc.layer(d.active_layer.unwrap()).unwrap();
    match &l.content {
        LayerContent::Smart(sm) => assert_eq!(sm.smart_filters.len(), 1, "smart object must record one smart filter"),
        other => panic!("expected smart object, got {}", other.kind_name()),
    }
}

#[test]
fn gradient_map_adjustment_layer_and_other_adjustments_still_work_in_32bit() {
    // The adjustment layer keeps its own rule, which greys it in 32-bit RGB (#25658): the
    // destructive command's refusal of a hidden pixel layer leaves it available.
    let mut s = new_doc(8, "rgb");
    let id = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    paint(&mut s, [0.5, 0.5, 0.5]);
    s.execute("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    assert!(!s.is_enabled("image.adjustments.gradientMap"));
    assert!(s.is_enabled("layer.newAdjustmentLayer.gradientMap"), "a hidden pixel layer must still enable the Gradient Map adjustment layer");
    s.execute("layer.newAdjustmentLayer.gradientMap", gradient_params()).unwrap();

    let mut s = new_doc(32, "rgb");
    let before = active_rgba(&s, 8, 8);
    assert!(s.is_enabled("image.adjustments.invert"), "32-bit must still enable Invert");
    s.execute("image.adjustments.invert", json!({})).unwrap();
    assert_ne!(active_rgba(&s, 8, 8), before);
}

#[test]
fn gradient_map_availability_follows_the_requested_target_not_the_channels_panel() {
    // Composite in the Channels panel, a hidden active pixel layer: an explicit alpha channel
    // target edits the channel, as it did before #14696.
    let mut s = new_doc(8, "rgb");
    s.execute("channel.new", json!({"fill": "white"})).unwrap();
    let id = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    paint(&mut s, [0.5, 0.5, 0.5]);
    s.execute("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    s.active_mut().unwrap().channel_view.target = crate::channel_cmds::ChannelTarget::Composite;
    let mut params = gradient_params();
    params["target"] = json!({"channel": 0});
    assert!(s.is_enabled_with("image.adjustments.gradientMap", &params), "{:?}", s.disabled_reason_with("image.adjustments.gradientMap", &params));
    let steps = s.active().unwrap().history.past_len();
    s.execute("image.adjustments.gradientMap", params).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "the alpha channel is edited");

    // An alpha channel in the Channels panel, an explicit pixel target: the hidden layer refuses.
    s.active_mut().unwrap().channel_view.target = crate::channel_cmds::ChannelTarget::Alpha(0);
    let mut params = gradient_params();
    params["target"] = json!("pixels");
    assert!(!s.is_enabled_with("image.adjustments.gradientMap", &params), "an explicit pixel target on a hidden layer greys Gradient Map out");
    let steps = s.active().unwrap().history.past_len();
    let before = layer_rgba(&s, id, 8, 8);
    let err = s.execute("image.adjustments.gradientMap", params).unwrap_err();
    assert!(err.to_string().contains("hidden"), "explicit pixel target error: {err}");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "no history");
    assert_eq!(layer_rgba(&s, id, 8, 8), before, "the hidden layer's pixels are unchanged");
}

#[test]
fn gradient_map_counts_a_layer_by_alpha_not_by_its_colour_bytes() {
    // Pixels with colour under alpha 0 (an imported PNG keeps them) are an empty layer; any alpha
    // above 0 is content.
    for (alpha, empty) in [(0.0, true), (0.5, false)] {
        let mut s = new_doc(8, "rgb");
        s.execute("layer.new.layer", json!({})).unwrap();
        s.edit("paint", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            let px = photocraft_raster::from_rgba(&surf.format(), [1.0, 0.0, 0.0, alpha]);
            surf.fill_rect(photocraft_geom::Rect::new(4, 4, 12, 12), &px);
            Ok(())
        })
        .unwrap();
        let steps = s.active().unwrap().history.past_len();
        let r = s.execute("image.adjustments.gradientMap", gradient_params());
        if empty {
            let err = r.unwrap_err();
            assert_eq!(err.to_string(), "Could not complete the Gradient Map command because the active layer is empty.");
            assert_eq!(s.active().unwrap().history.past_len(), steps, "alpha {alpha}: no history");
        } else {
            r.unwrap();
            assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "alpha {alpha}: edited");
        }
    }
}

#[test]
fn gradient_map_on_an_empty_layer_leaves_a_floating_piece_floating() {
    let mut s = new_doc(8, "rgb");
    let bg = s.active().unwrap().active_layer.unwrap().0;
    let empty = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.select", json!({"layer": bg})).unwrap();
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 8, "height": 8})).unwrap();
    s.execute("select.float", json!({"dx": 2, "dy": 0})).unwrap();
    assert!(s.is_enabled("image.adjustments.gradientMap"), "the menu item stays enabled");
    let steps = s.active().unwrap().history.past_len();

    let mut params = gradient_params();
    params["layer"] = json!(empty);
    let err = s.execute("image.adjustments.gradientMap", params).unwrap_err();
    assert_eq!(err.to_string(), "Could not complete the Gradient Map command because the active layer is empty.");
    assert!(s.active().unwrap().floating.is_some(), "the piece still floats");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "no Move step");
}

#[test]
fn gradient_map_on_a_named_layer_is_enabled_by_that_layer_not_the_active_group() {
    // The query and the call agree: a visible painted layer named by `"layer"` enables Gradient
    // Map while a group is active.
    let mut s = new_doc(8, "rgb");
    let raster = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    paint(&mut s, [0.5, 0.5, 0.5]);
    s.execute("layer.new.group", json!({})).unwrap();
    let d = s.active().unwrap();
    assert!(matches!(d.doc.layer(d.active_layer.unwrap()).unwrap().content, LayerContent::Group(_)), "a group is active");
    assert!(!s.is_enabled("image.adjustments.gradientMap"), "the active group greys the menu item");

    let mut params = gradient_params();
    params["layer"] = json!(raster);
    assert!(s.is_enabled_with("image.adjustments.gradientMap", &params), "the named raster enables the call");
    let before = layer_rgba(&s, raster, 8, 8);
    s.execute("image.adjustments.gradientMap", params).unwrap();
    assert_ne!(layer_rgba(&s, raster, 8, 8), before, "the named raster is edited");
}

#[test]
fn gradient_map_refuses_a_layer_left_empty_by_its_own_floating_piece_before_it_drops() {
    // An empty piece floats on its own empty layer, which is still empty once it drops.
    let mut s = new_doc(8, "rgb");
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 8, "height": 8})).unwrap();
    s.execute("select.float", json!({"dx": 2, "dy": 0})).unwrap();
    let steps = s.active().unwrap().history.past_len();

    let err = s.execute("image.adjustments.gradientMap", gradient_params()).unwrap_err();
    assert_eq!(err.to_string(), "Could not complete the Gradient Map command because the active layer is empty.");
    assert!(s.active().unwrap().floating.is_some(), "the piece still floats");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "no Move step");

    // A piece cut from all of its layer's pixels fills the layer again once it drops, so the
    // command runs.
    let mut s = new_doc(8, "rgb");
    s.execute("layer.new.layer", json!({})).unwrap();
    paint(&mut s, [0.5, 0.5, 0.5]);
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 8, "height": 8})).unwrap();
    s.execute("select.float", json!({"dx": 2, "dy": 0})).unwrap();
    s.execute("image.adjustments.gradientMap", gradient_params()).unwrap();
}

#[test]
fn a_named_layer_copy_with_a_mask_targeted_still_copies_the_active_mask() {
    // Every command checks its named layer against the Channels panel target (#10469); Gradient
    // Map's own rules leave Copy of a targeted mask alone.
    let mut s = new_doc(8, "rgb");
    let mut layers = Vec::new();
    for _ in 0..2 {
        s.execute("layer.new.layer", json!({})).unwrap();
        paint(&mut s, [0.5, 0.5, 0.5]);
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        layers.push(s.active().unwrap().active_layer.unwrap().0);
    }
    s.execute("channel.target", json!({"channel": "mask"})).unwrap();
    let copied = s.execute("edit.copy", json!({"layer": layers[0]})).unwrap();
    assert_eq!(copied["target"], "mask", "{copied}");
    assert_eq!(s.active().unwrap().active_layer.unwrap().0, layers[1]);
}

#[test]
fn gradient_map_on_an_alpha_channel_ignores_a_named_group() {
    let mut s = new_doc(8, "rgb");
    let background = s.active().unwrap().doc.layers[0].id.0;
    s.execute("channel.new", json!({"name": "A"})).unwrap();
    let group = s.execute("layer.new.group", json!({"name": "G"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.select", json!({"layer": background})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    let mut params = gradient_params();
    params["target"] = json!({"channel": 0});
    params["layer"] = json!(group);
    s.execute("image.adjustments.gradientMap", params).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "the alpha channel is edited");
}

#[test]
fn gradient_map_disabled_and_refused_on_a_layer_mask_in_indexed_documents() {
    let mut s = new_doc(8, "rgb");
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "mask"})).unwrap();
    // No command makes a mask in an Indexed document: the mode is set directly.
    s.edit("mode", |doc, _| {
        doc.mode = ColorMode::Indexed;
        Ok(())
    })
    .unwrap();
    let steps = s.active().unwrap().history.past_len();
    assert!(!s.is_enabled("image.adjustments.gradientMap"), "Indexed layer mask must grey out Gradient Map");
    let err = s.execute("image.adjustments.gradientMap", gradient_params()).unwrap_err();
    assert!(err.to_string().contains("Indexed"), "Indexed layer mask error: {err}");
    assert_eq!(s.active().unwrap().history.past_len(), steps);
}

#[test]
fn the_command_list_greys_gradient_map_in_bitmap_documents() {
    let mut s = new_doc(8, "gray");
    s.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    let listed = crate::commands::find("image.adjustments.gradientMap").map(|c| (c.enabled)(&s));
    assert!(listed.as_ref().is_some_and(|r| r.as_ref().is_err_and(|why| why.contains("Bitmap"))), "{listed:?}");
}

#[test]
fn the_command_list_greys_gradient_map_on_a_32bit_mask_target() {
    let mut s = new_doc(32, "rgb");
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "mask"})).unwrap();
    let listed = crate::commands::find("image.adjustments.gradientMap").map(|c| (c.enabled)(&s));
    assert!(listed.as_ref().is_some_and(|r| r.as_ref().is_err_and(|why| why.contains("32-bit"))), "{listed:?}");
}

#[test]
fn gradient_map_disabled_and_refused_on_alpha_and_quick_mask_targets_in_32bit_and_indexed_documents() {
    for (label, depth) in [("32-bit", 32), ("Indexed", 8)] {
        for target in ["alpha", "quickMask"] {
            let mut s = new_doc(depth, "rgb");
            s.execute("channel.new", json!({"name": "A"})).unwrap();
            if target == "alpha" {
                s.execute("channel.target", json!({"channel": 0})).unwrap();
            } else {
                s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
            }
            if label == "Indexed" {
                // No command makes a channel in an Indexed document: the mode is set directly.
                s.edit("mode", |doc, _| {
                    doc.mode = ColorMode::Indexed;
                    Ok(())
                })
                .unwrap();
            }
            let steps = s.active().unwrap().history.past_len();
            let name = format!("{label} {target}");

            assert!(!s.is_enabled("image.adjustments.gradientMap"), "{name} must grey out Gradient Map");
            let listed = crate::commands::find("image.adjustments.gradientMap").map(|c| (c.enabled)(&s));
            assert!(listed.as_ref().is_some_and(|r| r.is_err()), "{name} command list: {listed:?}");
            let err = s.execute("image.adjustments.gradientMap", gradient_params()).unwrap_err();
            assert!(err.to_string().contains(label), "{name} error: {err}");
            assert_eq!(s.active().unwrap().history.past_len(), steps, "{name} must not add history");
        }
    }
}
