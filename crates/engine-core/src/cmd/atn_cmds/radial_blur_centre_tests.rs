//! #30156: preserve a Radial Blur point in an action file. All descriptors are built in memory here.

use super::*;
use crate::actions_cmds::{ActionStep, ActionsExt};
use photocraft_geom::Rect;

const BLUR: &str = "filter.blur.radialBlur";

fn point(x: f64, y: f64) -> Descriptor {
    desc("Pnt ").with("Hrzn", D::Double(x)).with("Vrtc", D::Double(y))
}

fn file(item: AtnItem) -> Vec<u8> {
    let action = AtnAction { name: UnicodeString::new_nul("Blur"), items: vec![item], ..Default::default() };
    atn::write(&AtnFile { actions: vec![action], ..Default::default() }).unwrap()
}

fn radial(center: Descriptor) -> AtnItem {
    let descriptor =
        desc("null").with("Amnt", D::Integer(37)).with("BlrM", enm("BlrM", "Zm  ")).with("BlrQ", enm("BlrQ", "Bst ")).with("Cntr", D::Descriptor(center));
    AtnItem { event: AtnEvent::Code(*b"RdlB"), descriptor: Some(descriptor), enabled: true, ..Default::default() }
}

#[test]
fn the_saved_point_drives_playback_and_survives_export() {
    let item = radial(point(0.1015625, 0.0625));
    let loaded = import(&file(item.clone())).unwrap();
    let action = &loaded.actions[0];
    let params = json!({"amount": 37, "method":"zoom", "quality":"best", "centerX":0.1015625, "centerY":0.0625});
    assert_eq!(action.steps[0].params, params);
    let bytes = export("Set", &[action], &[], false).unwrap().0;
    let back = atn::parse(&bytes).unwrap();
    assert_eq!(back.actions[0].items[0].descriptor, item.descriptor);

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 32})).unwrap();
    crate::tests::fill_active(&mut s, Some(Rect::new(8, 8, 21, 22)), "#dd6600");
    let pixels = |s: &Session| {
        let st = s.active().unwrap();
        st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().clone()
    };
    s.actions_mut().list.push(action.clone()).unwrap();
    s.execute("actions.play", json!({"action": "Blur"})).unwrap();
    let played = pixels(&s);
    assert!(s.undo());
    s.execute(BLUR, params).unwrap();
    assert_eq!(pixels(&s), played);
    assert!(s.undo());
    s.execute(BLUR, json!({"amount": 37, "method":"zoom", "quality":"best"})).unwrap();
    assert_ne!(pixels(&s), played);
}

#[test]
fn omitted_axes_and_outside_points_follow_the_filter() {
    for (params, expected) in [(json!({}), None), (json!({"centerX":0.25}), Some(point(0.25, 0.5))), (json!({"centerY":0.75}), Some(point(0.5, 0.75)))] {
        let action = Action::new("Blur", vec![ActionStep::new(BLUR, params)]);
        let bytes = export("Set", &[&action], &[], false).unwrap().0;
        let parsed = atn::parse(&bytes).unwrap();
        let descriptor = parsed.actions[0].items[0].descriptor.as_ref().unwrap();
        assert_eq!(descriptor.get("Cntr"), expected.map(D::Descriptor).as_ref());
        if descriptor.get("Cntr").is_none() {
            let loaded = import(&bytes).unwrap();
            let p = &loaded.actions[0].steps[0].params;
            assert!(p.get("centerX").is_none() && p.get("centerY").is_none());
        }
    }
    let loaded = import(&file(radial(point(-0.2, 1.0078125)))).unwrap();
    let p = &loaded.actions[0].steps[0].params;
    assert_eq!(p["centerX"], 0.0);
    assert_eq!(p["centerY"], 1.0);
}

#[test]
fn an_off_centre_step_the_event_cannot_hold_is_refused_in_both_modes() {
    for params in [
        json!({"amount": 37.5, "centerX": 0.25}),
        json!({"amount": 10, "centerX": 1.5}),
        json!({"amount": 10, "centerY": -0.001}),
        json!({"amount": 10, "centerX": 1.0000001, "centerY": 0.5}),
        json!({"amount": 10, "centerX": 0.25, "layer": "Subject"}),
        json!({"amount": 10, "centerY": 0.25, "layer": 3}),
        json!({"amount": 10, "centerX": 0.25, "rasterize": true}),
        json!({"amount": 10, "centerX": 0.25, "rasterize": "yes"}),
    ] {
        let action = Action::new("Blur", vec![ActionStep::new(BLUR, params.clone())]);
        assert!(export("Set", &[&action], &[], false).is_err(), "{params}");
        let (_, skipped) = export("Set", &[&action], &[], true).unwrap();
        assert_eq!(skipped.len(), 1, "{params}");
    }
}

#[test]
fn off_centre_steps_at_the_range_limits_still_export() {
    for params in [
        json!({"amount": 10, "centerX": 0, "centerY": 1}),
        json!({"amount": 10, "centerX": 1.0, "layer": null, "rasterize": false}),
        json!({"amount": 37.0, "centerY": 0.0}),
    ] {
        let action = Action::new("Blur", vec![ActionStep::new(BLUR, params.clone())]);
        let (bytes, skipped) = export("Set", &[&action], &[], false).unwrap();
        assert!(skipped.is_empty(), "{params}");
        let loaded = import(&bytes).unwrap();
        assert_eq!(loaded.actions[0].steps[0].command, BLUR, "{params}");
    }
}

#[test]
fn malformed_points_stay_unsupported_and_save_verbatim() {
    for center in [
        desc("Pnt ").with("Hrzn", D::Double(0.4)),
        point(0.2, 0.4).with("Extr", D::Boolean(true)),
        desc("Pnt ").with("Hrzn", D::Integer(1)).with("Vrtc", D::Double(0.2)),
        desc("null").with("Hrzn", D::Double(0.2)).with("Vrtc", D::Double(0.4)),
        point(f64::NAN, 0.5),
        point(0.5, f64::INFINITY),
    ] {
        let original = file(radial(center));
        let loaded = import(&original).unwrap();
        assert_eq!(loaded.unsupported.len(), 1);
        assert_eq!(loaded.actions[0].steps[0].command, PHOTOSHOP_STEP);
        let bytes = export("Set", &[&loaded.actions[0]], &[], false).unwrap().0;
        let back = atn::parse(&bytes).unwrap();
        assert_eq!(file(back.actions[0].items[0].clone()), original);
    }
}
