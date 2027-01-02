use super::*;

const EQUALIZE: &str = "image.adjustments.equalize";

fn masked_adjustment() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 12, "height": 8})).unwrap();
    s.execute("layer.newAdjustmentLayer.hueSaturation", json!({"hue": 20, "saturation": 10})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.target", json!({"channel":"mask"})).unwrap();
    s
}

fn layer(s: &Session) -> &Layer {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap()
}

#[test]
fn equalize_stretches_the_adjustment_mask_without_changing_the_adjustment() {
    let mut s = masked_adjustment();
    s.edit("bands", |doc, active| {
        let surface = &mut doc.layer_mut(active.unwrap()).unwrap().mask.as_mut().unwrap().surface;
        surface.fill_rect(Rect::new(0, 0, 6, 8), &[0.25]);
        surface.fill_rect(Rect::new(6, 0, 12, 8), &[0.75]);
        Ok(())
    })
    .unwrap();
    let before = layer(&s).clone();
    assert!(s.is_enabled(EQUALIZE));
    assert!(!s.is_enabled("image.adjustments.desaturate"));
    s.execute(EQUALIZE, json!({})).unwrap();
    let after = layer(&s);
    assert_eq!(after.content, before.content);
    let mask = &after.mask.as_ref().unwrap().surface;
    assert_eq!(mask.pixel(2, 2)[0], 0.0);
    assert_eq!(mask.pixel(8, 2)[0], 1.0);
    assert!(s.undo());
    assert_eq!(layer(&s), &before);
}

#[test]
fn uniform_mask_refusal_keeps_a_floating_copy_floating() {
    let mut s = masked_adjustment();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 4, "height": 4})).unwrap();
    s.execute("select.float", json!({"target": "mask", "copy": true, "dx": 1})).unwrap();
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some());
    let doc = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    let err = s.execute(EQUALIZE, json!({})).unwrap_err();
    assert!(err.to_string().contains("one brightness value"));
    assert_eq!(s.active().unwrap().doc, doc);
    assert_eq!(s.active().unwrap().history.past_len(), steps);
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "the piece still floats");
}

#[test]
fn uniform_mask_refuses_equalize_but_still_accepts_invert() {
    let mut s = masked_adjustment();
    let before = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    let err = s.execute(EQUALIZE, json!({})).unwrap_err();
    assert!(err.to_string().contains("one brightness value"));
    assert_eq!(s.active().unwrap().doc, before);
    assert_eq!(s.active().unwrap().history.past_len(), steps);
    s.execute("image.adjustments.invert", json!({})).unwrap();
    assert_eq!(layer(&s).mask.as_ref().unwrap().surface.pixel(2, 2)[0], 0.0);
}
