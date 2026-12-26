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

#[test]
fn convert_for_smart_filters_takes_all_selected_layers() {
    let mut s = both_selected();
    assert!(s.is_enabled(CONVERT));
    s.execute(CONVERT, json!({})).unwrap();
    let doc = &s.active().unwrap().doc;
    let layers: Vec<(&str, &str)> = doc.walk().into_iter().map(|(_, _, l)| (l.name.as_str(), l.content.kind_name())).collect();
    assert_eq!(layers, [("Top", "Smart Object")]);
}
