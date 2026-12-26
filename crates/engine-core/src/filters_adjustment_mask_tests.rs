//! The Filter menu on an adjustment layer's targeted mask (#30210).

use serde_json::{Value, json};

use crate::Session;

const BLUR_GALLERY: [&str; 5] = ["tiltShift", "irisBlur", "fieldBlur", "spinBlur", "pathBlur"];

/// A pixel layer under an Invert layer whose mask is half black, with the mask targeted.
fn adjustment_mask() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 16, "background": "white"})).unwrap();
    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    s.execute("channel.target.layerMask", json!({})).unwrap();
    s.edit("Half black", |doc, layer| {
        let (surface, _) = crate::channel_cmds::target_surface(doc, *layer, &json!({"target": "mask"}))?;
        surface.write_region(photocraft_geom::Rect::from_xywh(0, 0, 16, 16), &[0.0; 16 * 16]);
        Ok(())
    })
    .unwrap();
    s
}

fn mask(s: &Session) -> Vec<f32> {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface.read_region(st.doc.bounds())
}

fn enabled(s: &Session, id: &str) -> bool {
    s.is_enabled_with(id, &json!({"target": "mask"}))
}

#[test]
fn last_filter_repeats_on_the_mask_what_can_run_there() {
    let mut s = adjustment_mask();
    assert!(!enabled(&s, "filter.lastFilter"), "no filter applied yet");
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    let (once, steps) = (mask(&s), s.active().unwrap().history.past_len());
    assert!(enabled(&s, "filter.lastFilter"));
    s.execute("filter.lastFilter", json!({})).unwrap();
    assert_ne!(mask(&s), once);
    let history = &s.active().unwrap().history;
    assert_eq!(history.past_len(), steps + 1);
    assert_eq!(history.undo_label(), Some("Gaussian Blur"));
}

#[test]
fn the_blur_gallery_is_refused_on_an_adjustment_layers_mask_only() {
    let mut s = adjustment_mask();
    let before = mask(&s);
    for name in BLUR_GALLERY {
        let id = format!("filter.blurGallery.{name}");
        assert!(!enabled(&s, &id), "{id}");
        assert!(s.execute(&id, json!({})).unwrap_err().to_string().contains("adjustment layer's mask"), "{id}");
    }
    assert_eq!(mask(&s), before);

    // On a pixel layer's mask they run, but Last Filter doesn't take one back to the adjustment layer.
    let adjustment = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.target.layerMask", json!({})).unwrap();
    s.execute("filter.blurGallery.fieldBlur", json!({"pins": [{"x": 0.5, "y": 0.5, "blur": 4.0}]})).unwrap();
    assert!(enabled(&s, "filter.lastFilter"));
    let named: Value = json!({"target": "mask", "layer": adjustment.0});
    let why = s.disabled_reason_with("filter.lastFilter", &named).unwrap();
    assert!(why.contains("adjustment layer's mask"), "{why}");
    assert!(s.execute("filter.lastFilter", named).is_err());
}
