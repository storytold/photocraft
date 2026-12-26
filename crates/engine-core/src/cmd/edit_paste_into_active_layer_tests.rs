//! #29687: Paste Into and Paste Outside need an active layer that is shown.

use super::*;

const COMMANDS: [&str; 2] = ["edit.pasteSpecial.pasteInto", "edit.pasteSpecial.pasteOutside"];
const IN_PLACE: &str = "edit.pasteSpecial.pasteInPlace";

/// A pixel layer over the Background, copied pixels and a selection.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 40, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, a| {
        doc.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(5, 5, 25, 25), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 10, "height": 10})).unwrap();
    s.execute("edit.copy", json!({})).unwrap();
    s
}

fn set_visible(s: &mut Session, visible: bool) {
    s.execute("layer.setProps", json!({"visible": visible})).unwrap();
}

fn counts(s: &Session) -> (usize, usize) {
    let st = s.active().unwrap();
    (st.doc.walk().len(), st.history.past_len())
}

/// `command` is greyed and refused: no layer, no history step.
fn refused(s: &mut Session, command: &str, params: Value, case: &str) {
    let before = counts(s);
    assert!(!s.is_enabled_with(command, &params), "{case}: {command} is greyed");
    assert!(s.execute(command, params).is_err(), "{case}: {command} is refused");
    assert_eq!(counts(s), before, "{case}: {command} changed nothing");
}

#[test]
fn a_hidden_or_missing_active_layer_refuses_both() {
    for command in COMMANDS {
        let mut s = session();
        set_visible(&mut s, false);
        refused(&mut s, command, json!({}), "hidden layer");
        assert!(s.is_enabled(IN_PLACE), "Paste in Place stays available");
        set_visible(&mut s, true);
        let (layers, _) = counts(&s);
        s.execute(command, json!({})).unwrap();
        assert_eq!(counts(&s).0, layers + 1, "{command} works again on the shown layer");

        let mut s = session();
        s.active_mut().unwrap().set_active_layer(None);
        refused(&mut s, command, json!({}), "no active layer");
    }
    let mut s = session();
    set_visible(&mut s, false);
    let (layers, _) = counts(&s);
    s.execute(IN_PLACE, json!({})).unwrap();
    assert_eq!(counts(&s).0, layers + 1);
}

#[test]
fn shown_layers_of_any_kind_and_lock_take_both() {
    type Setup = fn(&mut Session);
    let cases: [(&str, Setup); 5] = [
        ("Lock All", |s| drop(s.execute("layer.setProps", json!({"locks": {"all": true}})).unwrap())),
        ("pixels locked", |s| drop(s.execute("layer.setProps", json!({"locks": {"pixels": true}})).unwrap())),
        ("Background", |s| {
            let id = s.active().unwrap().doc.layers[0].id;
            s.execute("layer.select", json!({"layer": id.0})).unwrap();
        }),
        ("group", |s| drop(s.execute("layer.new.group", json!({})).unwrap())),
        ("type layer", |s| {
            let selection = s.active().unwrap().doc.selection.clone();
            s.execute("type.create", json!({"text": "Type", "x": 5, "y": 20})).unwrap();
            s.edit("select", |doc, _| {
                doc.selection = selection;
                Ok(())
            })
            .unwrap();
        }),
    ];
    for command in COMMANDS {
        for (case, setup) in cases {
            let mut s = session();
            setup(&mut s);
            assert!(s.is_enabled(command), "{case}: {command}");
            let (layers, _) = counts(&s);
            s.execute(command, json!({})).unwrap();
            assert_eq!(counts(&s).0, layers + 1, "{case}: {command}");
        }
    }
}

#[test]
fn a_targeted_channel_needs_no_shown_layer_and_named_pixels_do() {
    for command in COMMANDS {
        let mut s = session();
        s.execute("channel.new", json!({})).unwrap();
        set_visible(&mut s, false);
        assert!(s.is_enabled(command), "{command}: the Channels panel targets the channel");
        refused(&mut s, command, json!({"target": "pixels"}), "pixels named");
        // Named by the call, with the panel back on the layers.
        s.execute("channel.target", json!({"target": "composite"})).unwrap();
        refused(&mut s, command, json!({}), "layers targeted");
        let (layers, steps) = counts(&s);
        s.execute(command, json!({"target": {"channel": 0}})).unwrap();
        assert_eq!(counts(&s), (layers, steps + 1), "{command} into the named channel");
    }
}
