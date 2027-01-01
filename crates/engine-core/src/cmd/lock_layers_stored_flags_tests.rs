//! #30767: the Lock Layers dialog stores Image with the transparency lock and All with every lock, as a saved PSD shows.

use photocraft_doc::{LayerId, Locks};
use serde_json::{Value, json};

use crate::Session;

const NAMES: [&str; 5] = ["transparency", "pixels", "position", "artboard", "all"];

/// A document with a pixel layer, which is active.
fn session() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    let id = LayerId(s.execute("layer.new.layer", json!({"name": "Locked"})).unwrap()["layer"].as_u64().unwrap());
    (s, id)
}

/// OK in the dialog with the boxes `ticked`: it sends all five.
fn ok(s: &mut Session, ticked: &[&str]) {
    let boxes: serde_json::Map<String, Value> = NAMES.iter().map(|name| (name.to_string(), json!(ticked.contains(name)))).collect();
    s.execute("layer.lockLayers", Value::Object(boxes)).unwrap();
}

fn names(locks: Locks) -> Vec<&'static str> {
    let on = [locks.transparency, locks.pixels, locks.position, locks.artboard, locks.all];
    NAMES.into_iter().zip(on).filter(|(_, on)| *on).map(|(name, _)| name).collect()
}

/// The locks of the layer in the PSD saved from the document.
fn saved(s: &Session) -> Vec<&'static str> {
    let bytes = photocraft_io::export(&s.active().unwrap().doc, "locks.psd", &Default::default()).unwrap().bytes;
    let doc = photocraft_io::import("locks.psd", &bytes).unwrap().document;
    names(doc.layers.iter().find(|l| l.name == "Locked").unwrap().locks)
}

#[test]
fn a_saved_psd_has_the_measured_locks() {
    for (ticked, stored) in [
        (&["transparency"][..], &["transparency"][..]),
        (&["pixels"], &["transparency", "pixels"]),
        (&["position"], &["position"]),
        (&["transparency", "position"], &["transparency", "position"]),
        (&["pixels", "position", "artboard"], &["transparency", "pixels", "position", "artboard"]),
        (&["all"], &NAMES),
        (&[], &[]),
    ] {
        let (mut s, _) = session();
        ok(&mut s, ticked);
        assert_eq!(saved(&s), stored, "{ticked:?}");
        // The same after another choice: nothing of that one is left.
        for before in [&NAMES[..], &["pixels"], &["position"]] {
            ok(&mut s, before);
            ok(&mut s, ticked);
            assert_eq!(saved(&s), stored, "{ticked:?} after {before:?}");
        }
    }
}

/// Only the Background's own mark makes a layer the Background, so an ordinary bottom layer keeps every lock the dialog asks for,
/// Ctrl+/ unlocks it, and a saved PSD holds these locks.
#[test]
fn an_ordinary_bottom_layer_does_not_become_the_background() {
    for (ticked, stored) in
        [(&["all"][..], &NAMES[..]), (&["pixels", "position"], &["transparency", "pixels", "position"]), (&["pixels"], &["transparency", "pixels"])]
    {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8, "background": "transparent"})).unwrap();
        ok(&mut s, ticked);
        let layer = s.active().unwrap().doc.layers[0].clone();
        assert_eq!(names(layer.locks), stored, "{ticked:?}");
        assert!(s.active().unwrap().doc.background().is_none(), "{ticked:?}");
        let bytes = photocraft_io::export(&s.active().unwrap().doc, "locks.psd", &Default::default()).unwrap().bytes;
        let doc = photocraft_io::import("locks.psd", &bytes).unwrap().document;
        assert_eq!(names(doc.layers[0].locks), stored, "{ticked:?} saved");
        assert!(doc.background().is_none(), "{ticked:?} saved");
        s.execute("layer.lockLayers", json!({})).unwrap();
        assert_eq!(names(s.active().unwrap().doc.layers[0].locks), if ticked == ["all"] { vec![] } else { vec!["all"] }, "{ticked:?}");
    }
}

/// A layer locked in the dialog above the Background is an ordinary layer when the Background goes and it becomes the bottom one:
/// Ctrl+/ unlocks it and a saved PSD does not write it as a Background.
#[test]
fn a_locked_layer_does_not_become_the_background_when_it_is_the_bottom_one() {
    for ticked in [&["all"][..], &["pixels", "position"]] {
        let (mut s, id) = session();
        ok(&mut s, ticked);
        assert!(s.active().unwrap().doc.background().is_some_and(|background| background.id != id), "{ticked:?}");
        s.edit("Remove the Background", |doc, _| {
            let background = doc.background().unwrap().id;
            doc.remove(background);
            Ok(())
        })
        .unwrap();
        let doc = &s.active().unwrap().doc;
        assert_eq!(doc.layers[0].id, id);
        assert!(doc.background().is_none() && !doc.is_background(id), "{ticked:?}");
        let bytes = photocraft_io::export(doc, "locks.psd", &Default::default()).unwrap().bytes;
        let saved = photocraft_io::import("locks.psd", &bytes).unwrap().document;
        assert!(saved.background().is_none(), "{ticked:?} saved");
        s.execute("layer.lockLayers", json!({})).unwrap();
        assert_eq!(names(s.active().unwrap().doc.layer(id).unwrap().locks), if ticked == ["all"] { vec![] } else { vec!["all"] }, "{ticked:?}");
    }
}

/// A Background that loses its transparency or position lock is an ordinary layer: ticking All again does not make it the
/// Background again, and Ctrl+/ unlocks it. The dialog's explicit settings leave the Background alone (#30758), so only
/// the props path can unlock it.
#[test]
fn a_background_unlocked_in_the_dialog_or_by_props_stays_an_ordinary_layer() {
    for by_props in [false, true] {
        let (mut s, _) = session();
        let background = s.active().unwrap().doc.background().unwrap().id;
        s.execute("layer.select", json!({"layer": background.0})).unwrap();
        if by_props {
            s.execute("layer.setProps", json!({"locks": {"position": false}})).unwrap();
        } else {
            ok(&mut s, &[]);
        }
        let doc = &s.active().unwrap().doc;
        if !by_props {
            assert!(doc.background().is_some_and(|layer| layer.id == background), "the dialog leaves the Background alone");
            continue;
        }
        assert!(doc.background().is_none() && !doc.layer(background).unwrap().background);
        ok(&mut s, &["all"]);
        assert!(s.active().unwrap().doc.background().is_none(), "All again");
        s.execute("layer.lockLayers", json!({})).unwrap();
        assert!(!s.active().unwrap().doc.layer(background).unwrap().locks.any(), "Ctrl+/");
    }
}

#[test]
fn the_shortcut_still_stores_only_all() {
    let (mut s, _) = session();
    s.execute("layer.lockLayers", json!({})).unwrap();
    assert_eq!(saved(&s), ["all"]);
    ok(&mut s, &["all"]);
    s.execute("layer.lockLayers", json!({})).unwrap();
    assert!(saved(&s).is_empty(), "and unlocks a layer with every lock");
}

/// Lock All taken off in the panel after All in the dialog clears that lock only (not measured in the reference application):
/// the other four stay on until each is taken off (Ctrl+/ on the layer while All is on clears every lock, see below).
#[test]
fn the_panels_all_taken_off_leaves_the_other_locks_the_dialog_stored() {
    let (mut s, id) = session();
    ok(&mut s, &["all"]);
    s.execute("layer.setProps", json!({"locks": {"all": false}})).unwrap();
    assert_eq!(names(s.active().unwrap().doc.layer(id).unwrap().locks), ["transparency", "pixels", "position", "artboard"]);
    s.execute("layer.setProps", json!({"locks": {"transparency": false, "pixels": false, "position": false, "artboard": false}})).unwrap();
    assert!(!s.active().unwrap().doc.layer(id).unwrap().locks.any(), "each is then taken off on its own");
}

/// A call that names some of the locks only, as scripts do, sets these alone: the pixel lock holds the transparency lock off.
#[test]
fn a_call_with_some_of_the_locks_sets_only_these() {
    for (given, stored) in
        [(json!({"pixels": true}), &["pixels"][..]), (json!({"all": true}), &["all"]), (json!({"transparency": true, "pixels": true}), &["pixels"])]
    {
        let (mut s, _) = session();
        s.execute("layer.lockLayers", given.clone()).unwrap();
        assert_eq!(saved(&s), stored, "{given}");
    }
}

/// The panel shows only the pixel lock after Image in the dialog, so taking it off there leaves no lock behind. The Background
/// stays the Background.
#[test]
fn the_panels_pixel_lock_taken_off_leaves_no_lock_behind() {
    for command in ["layer.setProps", "layer.lockLayers"] {
        let off = if command == "layer.setProps" { json!({"locks": {"pixels": false}}) } else { json!({"pixels": false}) };
        let (mut s, id) = session();
        ok(&mut s, &["pixels"]);
        s.execute(command, off.clone()).unwrap();
        assert!(!s.active().unwrap().doc.layer(id).unwrap().locks.any(), "{command}");

        s.edit("Lock", |doc, _| {
            let background = doc.background().unwrap().id;
            doc.layer_mut(background).unwrap().locks.pixels = true;
            Ok(())
        })
        .unwrap();
        let background = s.active().unwrap().doc.background().unwrap().id;
        s.execute("layer.select", json!({"layer": background.0})).unwrap();
        s.execute(command, off).unwrap();
        // Explicit settings of Lock Layers leave the Background alone (#30758), so only the panel's call takes its pixel lock off.
        let taken_off = command == "layer.setProps";
        assert!(s.active().unwrap().doc.background().is_some_and(|layer| layer.locks.pixels != taken_off), "{command}");
    }
}

/// Image in the dialog still lets Apply Layer Mask through, as the panel's pixel lock does.
#[test]
fn a_mask_can_be_applied_with_the_dialogs_image_lock() {
    let (mut s, id) = session();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 8})).unwrap();
    s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    ok(&mut s, &["pixels"]);
    s.execute("layer.layerMask.apply", json!({})).unwrap();
    let layer = s.active().unwrap().doc.layer(id).unwrap().clone();
    assert!(layer.mask.is_none());
    assert_eq!(names(layer.locks), ["transparency", "pixels"]);
}
