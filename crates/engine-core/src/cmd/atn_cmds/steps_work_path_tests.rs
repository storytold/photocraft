use super::*;
use crate::actions_cmds::ActionsExt;

const COMMAND: &str = "select.toWorkPath";

fn make_path() -> Descriptor {
    let source = D::Reference(vec![ReferenceItem::Property { class: class("Chnl"), key: code("fsel") }]);
    desc("null").with("null", class_ref("Path")).with("From", source)
}

fn load(d: Descriptor) -> Imported {
    let item = AtnItem { event: AtnEvent::Code(*b"Mk  "), dictionary: b"Make".to_vec(), descriptor: Some(d), ..Default::default() };
    let action = AtnAction { name: UnicodeString::new_nul("Trace"), items: vec![item], ..Default::default() };
    let bytes = atn::write(&AtnFile { name: UnicodeString::new_nul("Paths"), actions: vec![action], ..Default::default() }).unwrap();
    import(&bytes).unwrap()
}

fn selected() -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 60})).unwrap();
    s.execute("select.rect", json!({"x": 5, "y": 2, "width": 65, "height": 50, "ellipse": true})).unwrap();
    s
}

#[test]
fn make_path_from_selection_keeps_the_descriptor_and_plays_with_the_native_tolerance() {
    for tolerance in [None, Some(0.75), Some(15.0)] {
        let mut d = make_path();
        if let Some(t) = tolerance {
            d = d.with("Tlrn", px(t));
        }
        d.name = UnicodeString::new_nul("Trace selection");
        d.items.reverse();
        let mut s = selected();
        let mut loaded = load(d.clone());
        assert!(loaded.unsupported.is_empty());
        let action = loaded.actions.remove(0);
        let step = &action.steps[0];
        assert_eq!(step.command, COMMAND);
        assert_eq!(step.params.get("tolerance").map(|v| v.as_f64().unwrap()), tolerance);
        let bytes = export("Paths", &[&action], &[], false).unwrap().0;
        assert_eq!(atn::parse(&bytes).unwrap().actions[0].items[0].descriptor.as_ref().unwrap().to_bytes(), d.to_bytes());

        s.actions_mut().list.push(action).unwrap();
        let play = s.execute("actions.play", json!({"action": "Trace"})).unwrap();
        assert_eq!(play["ran"], 1, "{play}");
        let mut native = selected();
        native.execute(COMMAND, json!({"tolerance": tolerance.unwrap_or(2.0).clamp(0.5, 10.0)})).unwrap();
        let actual = s.active().unwrap().doc.work_path.as_ref().unwrap();
        assert!(!actual.subpaths.is_empty());
        assert_eq!(Some(actual), native.active().unwrap().doc.work_path.as_ref());
    }
}

#[test]
fn recorded_selection_to_path_exports_a_make_event_and_reloads() {
    let mut s = selected();
    s.execute("actions.record", json!({"name": "Trace"})).unwrap();
    s.execute(COMMAND, json!({"tolerance": 3.25})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let saved = s.execute("actions.save", json!({"action": "Trace"})).unwrap();
    let bytes = photocraft_paint::tile::b64_decode(saved["data"].as_str().unwrap()).unwrap();
    let parsed = atn::parse(&bytes).unwrap();
    let item = &parsed.actions[0].items[0];
    assert_eq!(item.event, AtnEvent::Code(*b"Mk  "));
    assert_eq!(item.descriptor, Some(make_path().with("Tlrn", px(3.25))));
    let back = import(&bytes).unwrap();
    let step = &back.actions[0].steps[0];
    assert_eq!(step.command, COMMAND);
    assert_eq!(step.params, json!({"tolerance": 3.25}));
}

#[test]
fn unrecognised_selection_path_settings_stay_complete_kept_steps() {
    for d in [
        make_path().with("Tlrn", pct(3.0)),
        make_path().with("Tlrn", long(2.0)),
        make_path().with("Tlrn", px(1.0)).with("Tlrn", px(2.0)),
        make_path().with("From", target_ref("TxLr")),
        make_path().with("extra", D::Boolean(true)),
    ] {
        let loaded = load(d.clone());
        assert_eq!(loaded.unsupported.len(), 1);
        let saved = export("Paths", &[&loaded.actions[0]], &[], false).unwrap().0;
        assert_eq!(atn::parse(&saved).unwrap().actions[0].items[0].descriptor, Some(d));
    }
}

#[test]
fn an_edited_tolerance_takes_precedence_over_the_original_descriptor() {
    let mut d = make_path().with("Tlrn", px(3.0));
    d.items.reverse();
    let mut action = load(d).actions.remove(0);
    action.steps[0].params["tolerance"] = json!(1.25);
    let bytes = export("Paths", &[&action], &[], false).unwrap().0;
    let back = import(&bytes).unwrap();
    assert_eq!(back.actions[0].steps[0].params["tolerance"], 1.25);
}
