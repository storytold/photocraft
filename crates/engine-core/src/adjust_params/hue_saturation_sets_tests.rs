//! Hue/Saturation keeps its master and Colorize values apart (#14747).

use super::*;
use photocraft_doc::{LayerContent, LayerId};

fn hs(p: Value, base: Option<&Adjustment>) -> Adjustment {
    from_params("hueSaturation", &p, base, ColorMode::Rgb).unwrap()
}

fn active(a: &Adjustment) -> ([f32; 3], bool, Option<[f32; 3]>) {
    match a {
        Adjustment::HueSaturation { hue, saturation, lightness, colorize, inactive, .. } => ([*hue, *saturation, *lightness], *colorize, *inactive),
        other => panic!("{other:?}"),
    }
}

#[test]
fn switching_colorize_shows_each_sets_own_values() {
    // Master 20/10/-5, Colorize on, edit to 100/50/0, Colorize off: 20/10/-5 again; on again: 100/50/0.
    let master = hs(json!({"hue": 20, "saturation": 10, "lightness": -5}), None);
    assert_eq!(active(&master), ([20.0, 10.0, -5.0], false, None));
    let on = hs(json!({"colorize": true, "hue": 100, "saturation": 50, "lightness": 0}), Some(&master));
    assert_eq!(active(&on), ([100.0, 50.0, 0.0], true, Some([20.0, 10.0, -5.0])));
    let off = hs(json!({"colorize": false}), Some(&on));
    assert_eq!(active(&off), ([20.0, 10.0, -5.0], false, Some([100.0, 50.0, 0.0])));
    let again = hs(json!({"colorize": true}), Some(&off));
    assert_eq!(active(&again), ([100.0, 50.0, 0.0], true, Some([20.0, 10.0, -5.0])));
    // The ranges are shared and untouched by the switch.
    let ranged = hs(json!({"reds": {"saturation": -30}}), Some(&again));
    let flipped = hs(json!({"colorize": false}), Some(&ranged));
    assert!(matches!(&flipped, Adjustment::HueSaturation { ranges, .. } if ranges[0].saturation == -30.0));
}

#[test]
fn a_colorize_set_at_its_defaults_comes_back_after_a_switch() {
    // #23565: master 20/10/-5, Colorize set to 30/25/0 (its defaults), off, on again: 30/25/0, not the master carried over.
    let master = hs(json!({"hue": 20, "saturation": 10, "lightness": -5}), None);
    let on = hs(json!({"colorize": true, "hue": 30, "saturation": 25, "lightness": 0}), Some(&master));
    let off = hs(json!({"colorize": false}), Some(&on));
    assert_eq!(active(&off).0, [20.0, 10.0, -5.0]);
    let again = hs(json!({"colorize": true}), Some(&off));
    assert_eq!(active(&again).0, active(&on).0, "the Colorize set the user left comes back");
    // The same through an adjustment layer's properties.
    let mut s = session_with_pixels();
    let r = s.execute("layer.newAdjustmentLayer.hueSaturation", json!({"hue": 20, "saturation": 10, "lightness": -5})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    s.execute("layer.setAdjustment", json!({"layer": id.0, "colorize": true, "hue": 30, "saturation": 25, "lightness": 0})).unwrap();
    let set = active(&layer_adj(&s, id)).0;
    s.execute("layer.setAdjustment", json!({"layer": id.0, "colorize": false})).unwrap();
    s.execute("layer.setAdjustment", json!({"layer": id.0, "colorize": true})).unwrap();
    assert_eq!(active(&layer_adj(&s, id)).0, set);
}

#[test]
fn a_colorize_set_never_given_starts_as_before() {
    // Not measured for the command: with no stored Colorize set the hue carries over and the
    // saturation starts at 25 %, as on main.
    let master = hs(json!({"hue": -30, "saturation": 10, "lightness": 5}), None);
    let on = hs(json!({"colorize": true}), Some(&master));
    assert_eq!(active(&on), ([330.0, 25.0, 5.0], true, Some([-30.0, 10.0, 5.0])));
    // Turning it on from nothing keeps no master set: at its defaults it is the same as none.
    let fresh = hs(json!({"colorize": true, "hue": 30}), None);
    assert_eq!(active(&fresh), ([30.0, 25.0, 0.0], true, None));
    // A stored set at 0 % saturation stays at 0 % (#2326).
    let grey = hs(json!({"colorize": true, "saturation": 0}), None);
    let back = hs(json!({"colorize": true}), Some(&hs(json!({"colorize": false}), Some(&grey))));
    assert_eq!(active(&back).0[1], 0.0);
}

#[test]
fn named_sets_set_either_one_and_the_top_level_wins_for_the_active_one() {
    let p = json!({"masterValues": {"hue": 20, "saturation": 10, "lightness": -5}, "colorizeValues": {"hue": 200, "saturation": 40}});
    assert_eq!(active(&hs(p.clone(), None)), ([20.0, 10.0, -5.0], false, Some([200.0, 40.0, 0.0])));
    let mut on = p.clone();
    on["colorize"] = json!(true);
    assert_eq!(active(&hs(on.clone(), None)), ([200.0, 40.0, 0.0], true, Some([20.0, 10.0, -5.0])));
    on["hue"] = json!(10);
    assert_eq!(active(&hs(on, None)).0, [10.0, 40.0, 0.0]);
    // Colorize values use the Colorize bounds: hue 0..360 (wrapping from the base), saturation 0..100.
    let clamped = hs(json!({"colorizeValues": {"hue": 999, "saturation": -50, "lightness": -300}}), None);
    assert_eq!(active(&clamped).2, Some([360.0, 0.0, -100.0]));
    let clamped = hs(json!({"colorize": true, "masterValues": {"hue": 999, "saturation": -500}}), None);
    assert_eq!(active(&clamped).2, Some([180.0, -100.0, 0.0]));
}

#[test]
fn params_report_both_sets_and_read_back() {
    let a = hs(json!({"colorize": true, "masterValues": {"hue": 20, "saturation": 10, "lightness": -5}, "hue": 100, "saturation": 50}), None);
    let p = to_params(&a);
    assert_eq!(p["colorize"], json!(true));
    assert_eq!(p["hue"], json!(100.0));
    assert_eq!(p["colorizeValues"], json!({"hue": 100.0, "saturation": 50.0, "lightness": 0.0}));
    assert_eq!(p["masterValues"], json!({"hue": 20.0, "saturation": 10.0, "lightness": -5.0}));
    assert_eq!(hs(p, None), a);
    // No hidden set: only the active one is named.
    let plain = hs(json!({"hue": 15}), None);
    let p = to_params(&plain);
    assert_eq!(p["masterValues"], json!({"hue": 15.0, "saturation": 0.0, "lightness": 0.0}));
    assert!(p.get("colorizeValues").is_none());
    assert_eq!(hs(p, None), plain);
}

#[test]
fn bad_named_sets_are_errors() {
    for p in [
        json!({"masterValues": 3}),
        json!({"colorizeValues": [1, 2, 3]}),
        json!({"colorizeValues": "red"}),
        json!({"masterValues": {"hue": "x"}}),
        json!({"colorize": true, "colorizeValues": {"lightness": true}}),
    ] {
        assert!(from_params("hueSaturation", &p, None, ColorMode::Rgb).is_err(), "{p}");
    }
}

fn session_with_pixels() -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "backgroundColor", "backgroundColor": [0.8, 0.3, 0.15]})).unwrap();
    s
}

fn layer_adj(s: &crate::Session, id: LayerId) -> Adjustment {
    let st = s.active().unwrap();
    match &st.doc.layer(id).unwrap().content {
        LayerContent::Adjustment(a) => a.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn adjustment_layer_keeps_both_sets_through_its_properties() {
    let mut s = session_with_pixels();
    let r = s.execute("layer.newAdjustmentLayer.hueSaturation", json!({"hue": 20, "saturation": 10, "lightness": -5})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    s.execute("layer.setAdjustment", json!({"layer": id.0, "colorize": true, "hue": 100, "saturation": 50, "lightness": 0})).unwrap();
    assert_eq!(active(&layer_adj(&s, id)), ([100.0, 50.0, 0.0], true, Some([20.0, 10.0, -5.0])));
    s.execute("layer.setAdjustment", json!({"layer": id.0, "colorize": false})).unwrap();
    assert_eq!(active(&layer_adj(&s, id)), ([20.0, 10.0, -5.0], false, Some([100.0, 50.0, 0.0])));
    s.execute("layer.setAdjustment", json!({"layer": id.0, "colorize": true})).unwrap();
    assert_eq!(active(&layer_adj(&s, id)), ([100.0, 50.0, 0.0], true, Some([20.0, 10.0, -5.0])));
}

#[test]
fn the_command_applies_only_the_active_set() {
    let pixel = |s: &crate::Session| {
        let st = s.active().unwrap();
        st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(photocraft_geom::Rect::new(2, 2, 3, 3))
    };
    let mut plain = session_with_pixels();
    plain.execute("image.adjustments.hueSaturation", json!({"hue": 40, "saturation": -20})).unwrap();
    let mut named = session_with_pixels();
    named
        .execute("image.adjustments.hueSaturation", json!({"hue": 40, "saturation": -20, "colorizeValues": {"hue": 200, "saturation": 80, "lightness": 30}}))
        .unwrap();
    assert_eq!(pixel(&named), pixel(&plain));
    // Unknown keys inside the schema's closed set still fail, and a bad set changes nothing.
    let mut s = session_with_pixels();
    let before = pixel(&s);
    assert!(s.execute("image.adjustments.hueSaturation", json!({"masterValues": 5})).is_err());
    assert!(s.execute("image.adjustments.hueSaturation", json!({"masterSet": {"hue": 5}})).is_err());
    assert_eq!(pixel(&s), before);
}

#[test]
fn a_master_set_at_its_defaults_comes_back_as_zero() {
    // Master 0/0/0 is stored as "at its defaults"; switching back shows 0/0/0, not the Colorize values.
    let on = hs(json!({"colorize": true, "hue": 100, "saturation": 50, "masterValues": {"hue": 0, "saturation": 0, "lightness": 0}}), None);
    assert_eq!(active(&on), ([100.0, 50.0, 0.0], true, None));
    let off = hs(json!({"colorize": false}), Some(&on));
    assert_eq!(active(&off), ([0.0, 0.0, 0.0], false, Some([100.0, 50.0, 0.0])));
    // A partial named Colorize set starts from the Colorize defaults, and a `null` component is omitted.
    assert_eq!(active(&hs(json!({"colorize": true, "colorizeValues": {"saturation": 50}}), None)).0, [30.0, 50.0, 0.0]);
    assert_eq!(active(&hs(json!({"masterValues": {"hue": null, "saturation": 10}}), None)).0, [0.0, 10.0, 0.0]);
}
