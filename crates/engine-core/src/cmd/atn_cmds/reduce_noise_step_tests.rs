//! In-memory action files built from the measurements in #31790.
use super::*;
use crate::actions_cmds::{ActionStep, ActionsExt};

const COMMAND: &str = "filter.noise.reduceNoise";

fn entry(channel: &str, amount: i32) -> Descriptor {
    let source = ReferenceItem::Enumerated { class: class("Chnl"), type_id: code("Chnl"), value: code(channel) };
    desc("channelDenoiseParams").with("Chnl", D::Reference(vec![source])).with("Amnt", D::Integer(amount))
}

fn with_id(mut d: Descriptor, key: Id, value: D) -> Descriptor {
    d.items.push((key, value));
    d
}

fn string_id(s: &str) -> Id {
    Id::Str(s.as_bytes().to_vec())
}

fn channel_of(class: Id, kind: Id, value: Id) -> D {
    D::Reference(vec![ReferenceItem::Enumerated { class: Class { name: UnicodeString::new_nul(""), class_id: class }, type_id: kind, value }])
}

fn load(d: Descriptor) -> Imported {
    let item = AtnItem { event: AtnEvent::name("denoise"), dictionary: b"Reduce Noise".to_vec(), descriptor: Some(d), ..Default::default() };
    let action = AtnAction { name: UnicodeString::new_nul("Clean"), items: vec![item], ..Default::default() };
    let bytes = atn::write(&AtnFile { name: UnicodeString::new_nul("Filters"), actions: vec![action], ..Default::default() }).unwrap();
    import(&bytes).unwrap()
}

fn noisy() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":32,"height":32,"background":"white"})).unwrap();
    s.execute("filter.noise.addNoise", json!({"amount":18,"seed":97})).unwrap();
    s
}

#[test]
fn composite_and_zero_channel_amounts_play_like_the_native_filter() {
    let channels = vec![
        D::Descriptor(entry("Rd  ", 0)),
        D::Descriptor(entry("Cmps", 99).with("EdgF", D::Integer(300))),
        D::Descriptor(entry("Grn ", 0)),
        D::Descriptor(entry("Bl  ", 0)),
    ];
    let d = desc("null")
        .with("channelDenoise", D::List(channels))
        .with("preset", text("Unlisted"))
        .with("ClNs", pct(-20.0))
        .with("Shrp", pct(36.5))
        .with("removeJPEGArtifact", D::Boolean(true));
    let mut loaded = load(d);
    assert!(loaded.unsupported.is_empty());
    let action = loaded.actions.remove(0);
    let params = json!({"strength":10,"preserveDetails":100,"reduceColorNoise":0,"sharpenDetails":36.5,"removeJpegArtifact":true});
    assert_eq!(action.steps[0].command, COMMAND);
    assert_eq!(action.steps[0].params, params);
    let pixels = |s: &Session| {
        let doc = &s.active().unwrap().doc;
        photocraft_compose::render(doc, doc.bounds()).into_px()
    };
    let mut played = noisy();
    let before = pixels(&played);
    played.actions_mut().list.push(action).unwrap();
    let result = played.execute("actions.play", json!({"action":"Clean"})).unwrap();
    assert_eq!(result["ran"], 1, "{result}");
    let mut direct = noisy();
    direct.execute(COMMAND, params).unwrap();
    assert_ne!(pixels(&played), before);
    assert_eq!(pixels(&played), pixels(&direct));
}

#[test]
fn missing_settings_use_the_recorded_defaults_and_a_negative_strength_runs_as_zero() {
    let d = desc("null").with("colorNoise", pct(37.25));
    let mut expected = json!({"strength":6,"preserveDetails":60,"reduceColorNoise":37.25,"sharpenDetails":25,"removeJpegArtifact":false});
    assert_eq!(load(d.clone()).actions[0].steps[0].params, expected);
    let d = d.with("channelDenoise", D::List(vec![D::Descriptor(entry("composite", -5)), D::Descriptor(entry("grain", 0))]));
    expected["strength"] = json!(0);
    assert_eq!(load(d).actions[0].steps[0].params, expected);
}

#[test]
fn unsupported_settings_stay_complete_and_are_reported() {
    let color = || desc("null").with("ClNs", pct(12.0));
    let channel = |d| color().with("channelDenoise", D::List(vec![D::Descriptor(d)]));
    for d in [
        desc("null").with("Shrp", pct(13.0)),
        desc("null").with("ClNs", pct(300.0)),
        desc("null").with("ClNs", px(20.0)),
        color().with("Shrp", pct(-1.0)),
        color().with("Shrp", pct(300.0)),
        color().with("removeJPEGArtifact", D::Integer(1)),
        color().with("preset", D::Boolean(false)),
        color().with("colorNoise", pct(30.0)),
        color().with("extra", D::Boolean(true)),
        color().with("channelDenoise", D::List(vec![D::Integer(0)])),
        channel(entry("Rd  ", 1)),
        channel(entry("Cmps", 9).with("EdgF", D::Integer(-1))),
        channel(entry("Cmps", 4).with("EdgF", pct(55.0))),
        channel(entry("Cmps", 3).with("extra", D::Boolean(true))),
        channel(entry("Msk ", 0)),
        channel(desc("channelDenoiseParams").with("Chnl", channel_ref(None)).with("Amnt", D::Double(3.0))),
        color().with("channelDenoise", D::List(vec![D::Descriptor(entry("composite", 5)), D::Descriptor(entry("Cmps", 3))])),
        // A string ID is not the four-character code of the same bytes, and the reverse.
        with_id(desc("null"), string_id("ClNs"), pct(12.0)),
        with_id(color(), string_id("Shrp"), pct(13.0)),
        with_id(color(), Id::Code(*b"ClNs"), pct(12.0)),
        channel(with_id(desc("channelDenoiseParams"), string_id("Chnl"), channel_ref(None)).with("Amnt", D::Integer(0))),
        channel(desc("channelDenoiseParams").with("Chnl", channel_ref(None)).with("Amnt", D::Integer(0)).with("Amnt", D::Integer(0))),
        channel(with_id(desc("channelDenoiseParams").with("Chnl", channel_ref(None)), string_id("Amnt"), D::Integer(0))),
        channel(Descriptor { class_id: Id::Code(*b"cdPr"), ..entry("Cmps", 0) }),
        channel(desc("channelDenoiseParams").with("Chnl", channel_of(string_id("Chnl"), Id::Code(*b"Chnl"), Id::Code(*b"Cmps"))).with("Amnt", D::Integer(0))),
        channel(desc("channelDenoiseParams").with("Chnl", channel_of(Id::Code(*b"Chnl"), string_id("Chnl"), Id::Code(*b"Cmps"))).with("Amnt", D::Integer(0))),
        channel(desc("channelDenoiseParams").with("Chnl", channel_of(Id::Code(*b"Chnl"), Id::Code(*b"Chnl"), string_id("Cmps"))).with("Amnt", D::Integer(0))),
        channel(desc("channelDenoiseParams").with("Chnl", channel_of(Id::Code(*b"Chnl"), Id::Code(*b"Chnl"), Id::Code(*b"blue"))).with("Amnt", D::Integer(0))),
        color().with("preset", D::Text(UnicodeString(vec![u16::from(b'P'), 0xD800, 0]))),
    ] {
        let loaded = load(d.clone());
        assert_eq!(loaded.unsupported.len(), 1, "{d:?}");
        let bytes = export("Filters", &[&loaded.actions[0]], &[], false).unwrap().0;
        assert_eq!(atn::parse(&bytes).unwrap().actions[0].items[0].descriptor, Some(d));
    }
}

#[test]
fn string_id_spellings_and_well_formed_presets_are_accepted() {
    let blue = desc("channelDenoiseParams").with("Chnl", channel_of(string_id("channel"), string_id("channel"), string_id("blue"))).with("Amnt", D::Integer(0));
    let d = with_id(desc("null"), string_id("colorNoise"), pct(12.0))
        .with("channelDenoise", D::List(vec![D::Descriptor(blue)]))
        .with("preset", D::Text(UnicodeString::new("Ünï \u{1F600}")));
    let loaded = load(d);
    assert!(loaded.unsupported.is_empty());
    assert_eq!(loaded.actions[0].steps[0].command, COMMAND);
}

#[test]
fn recording_exports_a_denoise_event_and_imports_with_the_same_values() {
    let mut s = noisy();
    s.execute("actions.record", json!({"name":"Clean"})).unwrap();
    let params = json!({"strength":0,"preserveDetails":37,"reduceColorNoise":2.5,"sharpenDetails":75,"removeJpegArtifact":true});
    s.execute(COMMAND, params.clone()).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let saved = s.execute("actions.save", json!({"action":"Clean"})).unwrap();
    let bytes = photocraft_paint::tile::b64_decode(saved["data"].as_str().unwrap()).unwrap();
    let parsed = atn::parse(&bytes).unwrap();
    let item = &parsed.actions[0].items[0];
    assert_eq!(item.event, AtnEvent::name("denoise"));
    let d = item.descriptor.as_ref().unwrap();
    assert_eq!(d.get("ClNs"), Some(&pct(2.5)));
    assert_eq!(get_list(d, "channelDenoise").unwrap(), &[D::Descriptor(entry("Cmps", 0).with("EdgF", D::Integer(37)))]);
    let back = import(&bytes).unwrap();
    assert_eq!(back.actions[0].steps[0].params, params);
}

#[test]
fn lossy_export_is_refused_or_explicitly_skipped() {
    for p in [
        json!({"strength":1.5}),
        json!({"preserveDetails":76.5}),
        json!({"sharpenDetails":101}),
        json!({"target":"mask"}),
        json!({"target":"pixels"}),
        json!({"removeJpegArtifact":"yes"}),
        json!({"channelStrength":5}),
    ] {
        let action = Action { name: "Clean".into(), steps: vec![ActionStep::new(COMMAND, p.clone())], ..Default::default() };
        assert!(export("Filters", &[&action], &[], false).is_err(), "{p}");
        assert_eq!(export("Filters", &[&action], &[], true).unwrap().1.len(), 1);
    }
}

#[test]
fn a_recording_with_null_parameters_exports_the_defaults_and_imports_again() {
    let action = Action { name: "Clean".into(), steps: vec![ActionStep::new(COMMAND, Value::Null)], ..Default::default() };
    let (bytes, skipped) = export("Filters", &[&action], &[], false).unwrap();
    assert!(skipped.is_empty());
    let back = import(&bytes).unwrap();
    assert!(back.unsupported.is_empty());
    assert_eq!(
        back.actions[0].steps[0].params,
        json!({"strength":6,"preserveDetails":60,"reduceColorNoise":45,"sharpenDetails":25,"removeJpegArtifact":false})
    );
    for p in [json!(5), json!("x"), json!([])] {
        let action = Action { name: "Clean".into(), steps: vec![ActionStep::new(COMMAND, p.clone())], ..Default::default() };
        assert!(export("Filters", &[&action], &[], false).is_err(), "{p}");
    }
}
