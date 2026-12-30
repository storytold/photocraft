//! Hand-built Lens Blur steps based on the measurements in #30728.

use super::*;
use crate::actions_cmds::{ActionStep, ActionsExt};

const COMMAND: &str = "filter.blur.lensBlur";

fn load(descriptor: Option<Descriptor>) -> Imported {
    let item = AtnItem { event: AtnEvent::Code(*b"Bokh"), dictionary: b"Lens Blur".to_vec(), descriptor, ..Default::default() };
    let action = AtnAction { name: UnicodeString::new_nul("Focus"), items: vec![item], ..Default::default() };
    let bytes = atn::write(&AtnFile { name: UnicodeString::new_nul("Filters"), actions: vec![action], ..Default::default() }).unwrap();
    import(&bytes).unwrap()
}

fn depth(source: &str, map: Option<D>) -> Descriptor {
    let d = desc("null").with("BkDi", enm("BtDi", source));
    if let Some(map) = map { d.with("BkDc", map) } else { d }
}

fn scene(source: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":24,"height":24,"background":"white"})).unwrap();
    s.execute("filter.noise.addNoise", json!({"amount":25,"seed":97})).unwrap();
    if source == "channel" {
        s.execute("channel.new", json!({"name":"Depth","fill":"white"})).unwrap();
        s.execute("channel.target", json!({"channel":"composite"})).unwrap();
    } else if source == "layerMask" {
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    }
    s
}

fn check_playback(d: Option<Descriptor>, expected: Value) {
    let mut loaded = load(d);
    assert!(loaded.unsupported.is_empty());
    let action = loaded.actions.remove(0);
    assert_eq!(action.steps[0].command, COMMAND);
    let source = expected["depthMap"].as_str().unwrap_or("none");
    let pixels = |s: &Session| {
        let doc = &s.active().unwrap().doc;
        photocraft_compose::render(doc, doc.bounds()).into_px()
    };
    let mut played = scene(source);
    let before = pixels(&played);
    played.actions_mut().list.push(action).unwrap();
    assert_eq!(played.execute("actions.play", json!({"action":"Focus"})).unwrap()["ran"], 1);
    let mut direct = scene(source);
    direct.execute(COMMAND, expected.clone()).unwrap();
    assert!(pixels(&played) != before, "{expected}");
    assert!(pixels(&played) == pixels(&direct), "{expected}");
}

#[test]
fn lens_blur_sources_and_shapes_play_and_save_in_recorded_order() {
    for (source, shape, code, d) in [
        ("none", "triangle", "BeS3", depth("BeIn", None)),
        ("transparency", "square", "BeS4", depth("BeIt", Some(enm("BtDc", "BeCt")))),
        ("layerMask", "pentagon", "BeS5", depth("BeIt", Some(enm("BtDc", "BeCm")))),
        ("channel", "hexagon", "BeS6", depth("BeIa", Some(D::Integer(0)))),
        ("none", "heptagon", "BeS7", depth("BeIn", None)),
        ("none", "octagon", "BeS8", depth("BeIn", None)),
    ] {
        let d = d
            .with("BkDp", D::Integer(132))
            .with("BkDs", D::Boolean(true))
            .with("BkIs", enm("BtIs", code))
            .with("BkIb", D::Double(7.5))
            .with("BkIc", D::Integer(20))
            .with("BkIr", D::Integer(30))
            .with("BkSb", D::Double(4.5))
            .with("BkSt", D::Integer(182))
            .with("BkNa", D::Integer(5))
            .with("BkNt", enm("BtNt", "BeNg"))
            .with("BkNm", D::Boolean(true));
        let mut params = json!({"depthMap":source,"focalDistance":132,"invert":true,"shape":shape,"radius":7.5,"bladeCurvature":20,"rotation":30,
            "brightness":4.5,"threshold":182,"noise":5,"distribution":"gaussian","monochromatic":true});
        if source == "channel" {
            params["depthChannel"] = json!(0);
        }
        let loaded = load(Some(d.clone()));
        assert!(loaded.unsupported.is_empty());
        assert_eq!(loaded.actions[0].steps[0].params, params);
        let bytes = export("Filters", &[&loaded.actions[0]], &[], false).unwrap().0;
        let file = atn::parse(&bytes).unwrap();
        let item = &file.actions[0].items[0];
        assert_eq!(item.event, AtnEvent::Code(*b"Bokh"));
        assert_eq!(item.descriptor.as_ref(), Some(&d));
        check_playback(item.descriptor.clone(), params);
    }
}

#[test]
fn defaults_and_radius_limits_follow_the_command() {
    check_playback(None, json!({}));
    check_playback(Some(desc("null")), json!({}));
    for (radius, limit) in [(-1.0, 0), (150.0, 100)] {
        let loaded = load(Some(desc("null").with("BkIb", D::Double(radius)).with("BkNt", enm("BtNt", "BeNu"))));
        let step = &loaded.actions[0].steps[0];
        assert_eq!(step.params["radius"], limit);
        assert_eq!(step.params["distribution"], "uniform");
    }
}

#[test]
fn missing_depth_channel_reports_its_index_at_playback() {
    for index in [-1, 2] {
        let mut s = scene("none");
        let mut loaded = load(Some(depth("BeIa", Some(D::Integer(index)))));
        s.actions_mut().list.push(loaded.actions.remove(0)).unwrap();
        let result = s.execute("actions.play", json!({"action":"Focus"})).unwrap();
        let err = result["failed"]["error"].as_str().unwrap();
        assert!(err.contains("alpha channel") && err.contains(&index.to_string()), "{err}");
    }
}

#[test]
fn malformed_lens_blur_steps_round_trip_without_guessing() {
    for d in [
        depth("BeIa", None),
        depth("BeIa", Some(D::Double(2.0))),
        depth("BeIn", Some(D::Integer(2))),
        depth("BeIt", Some(enm("BtDc", "Oops"))),
        desc("null").with("BkIc", D::Double(50.0)),
        desc("null").with("BkIb", D::Integer(5)),
        desc("null").with("BkDs", D::Integer(0)),
        desc("null").with("BkIs", enm("BtIs", "BeS9")),
        desc("null").with("BkNt", enm("Oops", "BeNu")),
        desc("null").with("BkDp", D::Integer(9)).with("BkDp", D::Integer(10)),
        desc("null").with("More", D::Boolean(true)),
    ] {
        let loaded = load(Some(d.clone()));
        assert_eq!(loaded.unsupported.len(), 1, "{d:?}");
        let bytes = export("Filters", &[&loaded.actions[0]], &[], false).unwrap().0;
        assert_eq!(atn::parse(&bytes).unwrap().actions[0].items[0].descriptor, Some(d));
    }
}

#[test]
fn out_of_range_settings_import_as_their_limits_and_play() {
    let d = desc("null")
        .with("BkDp", D::Integer(300))
        .with("BkIc", D::Integer(150))
        .with("BkSb", D::Double(200.0))
        .with("BkSt", D::Integer(300))
        .with("BkNa", D::Integer(-5))
        .with("BkIb", D::Double(150.0));
    let loaded = load(Some(d.clone()));
    assert!(loaded.unsupported.is_empty());
    let params = json!({"focalDistance":255,"bladeCurvature":100,"brightness":100,"threshold":255,"noise":0,"radius":100});
    assert_eq!(loaded.actions[0].steps[0].params, params);
    check_playback(Some(d), params);
}

#[test]
fn lossy_lens_blur_exports_are_reported() {
    // Saving a PhotoCraft-only event needs the command registry to tell a known command from a future one.
    crate::install().unwrap();
    for p in [
        json!({"depthMap":"channel","depthChannel":"Depth"}),
        json!({"depthMap":"channel","depthChannel":2147483648_u64}),
        json!({"depthChannel":0}),
        json!({"rotation":1.5}),
        json!({"focalDistance":12.5}),
        json!({"seed":7}),
        json!({"target":"mask"}),
        json!({"radius":15,"shape":"hexagon","bladeCurvature":0,"rotation":0,"depthMap":"none","focalDistance":0,"invert":false,
            "brightness":0,"threshold":255,"noise":0,"distribution":"uniform","monochromatic":false,"seed":12345}),
    ] {
        let action = Action { name: "Focus".into(), steps: vec![ActionStep::new(COMMAND, p.clone())], ..Default::default() };
        let bytes = export("Filters", &[&action], &[], false).unwrap().0;
        let file = atn::parse(&bytes).unwrap();
        assert_ne!(file.actions[0].items[0].event, AtnEvent::Code(*b"Bokh"), "{p}");
        let back = import(&bytes).unwrap();
        assert!(back.unsupported.is_empty(), "{p}");
        assert_eq!(back.actions[0].steps[0].command, COMMAND);
        assert_eq!(back.actions[0].steps[0].params, p);
        assert_eq!(export("Filters", &[&action], &[], true).unwrap().1.len(), 1);
    }
}
