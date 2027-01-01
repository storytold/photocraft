//! The Filter menu with several layers selected (#30202): a filter would change the active layer
//! only, so all but Convert for Smart Filters are refused.

use serde_json::{Value, json};

const MOSAIC: &str = "filter.pixelate.mosaic";
const CONVERT: &str = "filter.convertForSmartFilters";

/// A Background with a black corner, filtered once, and an empty layer `Top`; both selected with
/// the Background active.
fn both_selected() -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 5, "height": 5})).unwrap();
    s.edit("paint", |doc, active| {
        let corner = photocraft_geom::Rect::new(0, 0, 5, 5);
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(corner, &[0.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.saveSelection", json!({"name": "Saved"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute(MOSAIC, json!({"cellSize": 4})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
    s.execute("layer.select", json!({"name": "Background", "mode": "add"})).unwrap();
    assert_eq!(s.active().unwrap().selected_layers().len(), 2);
    s
}

#[test]
fn several_selected_layers_refuse_every_filter_and_change_nothing() {
    let mut s = both_selected();
    let doc = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    let filters: Vec<&str> = crate::registry::command_specs().iter().map(|c| c.id).filter(|id| id.starts_with("filter.") && *id != CONVERT).collect();
    assert!(filters.contains(&"filter.lastFilter") && filters.contains(&MOSAIC));
    for id in filters.into_iter().chain(["plugin.run"]) {
        let menu = s.disabled_reason(id).unwrap_or_default();
        assert!(menu.contains("several layers"), "{id}: {menu}");
        let run = s.execute(id, Value::Null).unwrap_err().to_string();
        assert!(run.contains(&menu), "{id}: {run}");
    }
    assert!(s.active().unwrap().doc == doc);
    assert_eq!(s.active().unwrap().history.past_len(), steps);

    // One layer again: Last Filter runs.
    s.execute("layer.select", json!({"name": "Background"})).unwrap();
    s.execute("filter.blur.blurMore", json!({})).unwrap();
    let blurred = s.active().unwrap().doc.clone();
    s.execute("filter.lastFilter", json!({})).unwrap();
    assert!(s.active().unwrap().doc != blurred);
}

/// Calls that don't edit the pixels of one of the selected layers unasked keep running, on what
/// they name.
#[test]
fn a_named_layer_a_channel_and_a_new_layer_are_filtered() {
    let background = |s: &crate::Session| s.active().unwrap().doc.walk()[0].2.clone();

    // Named while the other selected layer is the active one.
    let mut s = both_selected();
    let top = s.active().unwrap().doc.walk().iter().find(|(_, _, l)| l.name == "Top").unwrap().2.id;
    s.set_active_layer(Some(top));
    assert_eq!(s.active().unwrap().selected_layers().len(), 2);
    let named = background(&s);
    s.execute(MOSAIC, json!({"layer": "Background", "cellSize": 7})).unwrap();
    assert!(background(&s) != named);

    let mut s = both_selected();
    let before = s.active().unwrap().doc.clone();
    s.execute(MOSAIC, json!({"target": {"channel": 0}, "cellSize": 4})).unwrap();
    assert!(s.active().unwrap().doc.channels != before.channels, "the saved channel is filtered");
    assert!(background(&s) == *before.walk()[0].2);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 5, "height": 5})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    let quick_mask = s.active().unwrap().doc.clone();
    s.execute(MOSAIC, json!({"cellSize": 4})).unwrap();
    assert!(s.active().unwrap().doc != quick_mask, "the Quick Mask is filtered");
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    s.execute("filter.filterGallery", json!({"list": true})).unwrap();

    // The Render filters and Vanishing Point draw on the active layer whatever target the call
    // carries: the channel lifts nothing for them, unless they write to a new layer.
    let on_channel = json!({"target": {"channel": 0}});
    let on_new_layer = json!({"target": {"channel": 0}, "newLayer": true});
    let drawn = s.active().unwrap().doc.clone();
    for id in ["filter.render.flame", "filter.render.pictureFrame", "filter.render.tree", "filter.vanishingPoint"] {
        let why = s.disabled_reason_with(id, &on_channel).unwrap_or_default();
        assert!(why.contains("several layers"), "{id}: {why}");
        // Vanishing Point is refused for a channel target by its own rule.
        if id != "filter.vanishingPoint" {
            assert_eq!(s.disabled_reason_with(id, &on_new_layer), None, "{id}");
        }
    }
    let run = s.execute("filter.render.flame", on_channel).unwrap_err().to_string();
    assert!(run.contains("several layers"), "{run}");
    assert!(s.active().unwrap().doc == drawn);

    let new_layer = json!({"newLayer": true});
    let why = s.disabled_reason_with(MOSAIC, &new_layer).unwrap_or_default();
    assert!(why.contains("several layers"), "a filter without the option: {why}");
    for id in ["filter.render.pictureFrame", "filter.render.tree", "filter.vanishingPoint"] {
        assert_eq!(s.disabled_reason_with(id, &new_layer), None, "{id}");
    }
    s.execute("filter.render.flame", new_layer).unwrap();
    assert_eq!(s.active().unwrap().doc.walk().len(), 3);
    assert!(background(&s) == *before.walk()[0].2, "the selected layer keeps its pixels");
}

/// A document mode or depth that rules the filter out is the reason shown, as without a second layer.
#[test]
fn the_document_mode_and_depth_reasons_come_before_the_layer_count() {
    let mut s = both_selected();
    s.execute("image.mode.cmyk", json!({})).unwrap();
    assert_eq!(s.active().unwrap().selected_layers().len(), 2);
    let raw = s.disabled_reason("filter.cameraRaw").unwrap_or_default();
    assert!(raw.contains("RGB or Grayscale"), "{raw}");
    assert!(s.execute("filter.cameraRaw", json!({})).unwrap_err().to_string().contains("RGB or Grayscale"));
    let alpha = s.disabled_reason(crate::color_to_alpha_cmds::ID).unwrap_or_default();
    assert!(alpha.contains("RGB or Grayscale"), "{alpha}");
    assert!(s.execute(crate::color_to_alpha_cmds::ID, json!({})).unwrap_err().to_string().contains("RGB or Grayscale"));
    let why = s.disabled_reason(MOSAIC).unwrap_or_default();
    assert!(why.contains("several layers"), "{why}");

    let mut s = both_selected();
    s.execute("image.mode.bits32", json!({})).unwrap();
    assert_eq!(s.active().unwrap().selected_layers().len(), 2);
    let wide = s.disabled_reason(crate::lens_cmds::WIDE).unwrap_or_default();
    assert!(wide.contains("32-bit"), "{wide}");
    assert!(s.execute(crate::lens_cmds::WIDE, json!({})).unwrap_err().to_string().contains("32-bit"));

    // Lens Correction and Vanishing Point keep their mode checks in their own `enabled` functions.
    let mut s = both_selected();
    s.execute("layer.select", json!({"name": "Background"})).unwrap();
    s.execute(crate::lens_cmds::LENS, json!({"profile": "none", "distortion": 10})).unwrap();
    s.execute("layer.select", json!({"name": "Top", "mode": "add"})).unwrap();
    s.execute("image.mode.cmyk", json!({})).unwrap();
    assert_eq!(s.active().unwrap().selected_layers().len(), 2);
    for id in [crate::lens_cmds::LENS, crate::vp_cmds::VP, "filter.lastFilter"] {
        let why = s.disabled_reason(id).unwrap_or_default();
        assert!(why.contains("CMYK"), "{id}: {why}");
        let run = s.execute(id, json!({})).unwrap_err().to_string();
        assert!(run.contains("CMYK"), "{id}: {run}");
    }
}

/// Last Filter is judged on the filter it repeats and the target that filter runs with: with a smart
/// object's filter mask shown it edits that mask, so the menu doesn't refuse it, as it doesn't
/// refuse the filter itself.
#[test]
fn last_filter_on_a_shown_filter_mask_is_not_refused() {
    let mut s = both_selected();
    s.execute("layer.select", json!({"name": "Background"})).unwrap();
    s.execute(CONVERT, json!({})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 3})).unwrap();
    let smart = s.active().unwrap().active_layer.unwrap();
    s.edit("filter mask", |doc, _| crate::smart_cmds::filter_mask_surface(doc, smart).map(drop)).unwrap();
    s.execute("layer.select", json!({"name": "Top", "mode": "add"})).unwrap();
    s.set_active_layer(Some(smart));
    assert_eq!(s.active().unwrap().selected_layers().len(), 2);

    let several = |s: &crate::Session, id: &str| s.disabled_reason(id).unwrap_or_default().contains("several layers");
    assert!(several(&s, "filter.lastFilter") && several(&s, MOSAIC), "the pixels of the smart object are refused");
    s.execute("view.layerMask", json!({"mode": "gray", "mask": "filter"})).unwrap();
    assert_eq!(s.disabled_reason(MOSAIC), None);
    assert_eq!(s.disabled_reason("filter.lastFilter"), None);
}

#[test]
fn convert_for_smart_filters_takes_all_selected_layers() {
    let mut s = both_selected();
    assert!(s.is_enabled(CONVERT));
    s.execute(CONVERT, json!({})).unwrap();
    let doc = &s.active().unwrap().doc;
    let layers: Vec<(&str, &str)> = doc.walk().into_iter().map(|(_, _, l)| (l.name.as_str(), l.content.kind_name())).collect();
    assert_eq!(layers, [("Top", "Smart Object")]);
}
