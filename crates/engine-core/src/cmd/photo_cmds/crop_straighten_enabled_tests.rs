//! #29951: which documents and layers Crop and Straighten Photos is available for.

use super::*;

const ID: &str = "file.automate.cropAndStraightenPhotos";

/// A white document with a dark photo on its Background, after these commands.
fn session(mode: &str, commands: &[(&str, Value)]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 160, "mode": mode, "background": "white"})).unwrap();
    crate::tests::fill_active(&mut s, Some(Rect::new(50, 40, 150, 110)), "#303030");
    for (id, params) in commands {
        s.execute(id, params.clone()).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    s
}

#[test]
fn it_is_greyed_with_a_reason_where_it_cannot_work() {
    let new = |id: &'static str| (id, json!({}));
    for (mode, commands, reason) in [
        ("rgb", vec![new("image.mode.bits32")], "32 bits"),
        ("grayscale", vec![("image.mode.bitmap", json!({"method": "threshold"}))], "Bitmap"),
        ("rgb", vec![new("image.mode.multichannel")], "Multichannel"),
        ("rgb", vec![("image.mode.indexedColor", json!({"palette": "web"}))], "Indexed Color"),
        ("rgb", vec![new("layer.new.layer"), new("layer.groupLayers")], "a group"),
        ("rgb", vec![new("layer.newAdjustmentLayer.invert")], "an adjustment layer"),
        ("rgb", vec![new("layer.new.layer"), ("layer.setProps", json!({"visible": false}))], "hidden"),
    ] {
        let mut s = session(mode, &commands);
        let doc = s.active().unwrap().doc.clone();
        assert!(!s.is_enabled(ID), "{reason}");
        let error = s.execute(ID, json!({})).unwrap_err().to_string();
        assert!(error.contains(reason), "{reason}: {error}");
        assert!(s.documents().len() == 1 && s.active().unwrap().doc == doc, "{reason}");
    }
    assert!(!crate::session().is_enabled(ID), "no document");
}

#[test]
fn it_stays_available_for_the_other_documents_and_layers() {
    for mode in ["rgb", "grayscale", "cmyk", "lab"] {
        for commands in [vec![], vec![("image.mode.bits16", json!({}))]] {
            assert!(session(mode, &commands).is_enabled(ID), "{mode}, {commands:?}");
        }
    }
    for (mode, commands) in [
        ("rgb", vec![("layer.new.artboard", json!({"name": "Board", "rect": [0, 0, 100, 80]}))]),
        ("rgb", vec![("layer.new.frameFromLayers", json!({}))]),
        ("rgb", vec![("type.create", json!({"x": 20, "y": 40, "text": "Hi", "size": 24}))]),
        ("rgb", vec![("layer.new.layerFromBackground", json!({})), ("layer.smartObjects.convertToSmartObject", json!({}))]),
    ] {
        assert!(session(mode, &commands).is_enabled(ID), "{mode}, {commands:?}");
    }
    let mut s = session("rgb", &[("layer.new.layerFromBackground", json!({}))]);
    let id = s.active().unwrap().active_layer.unwrap();
    for (lock, available) in [("transparency", true), ("position", true), ("pixels", false), ("all", false)] {
        s.edit("lock", |doc, _| {
            let locks = &mut doc.layer_mut(id).unwrap().locks;
            *locks = Default::default();
            match lock {
                "transparency" => locks.transparency = true,
                "position" => locks.position = true,
                "pixels" => locks.pixels = true,
                _ => locks.all = true,
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(s.is_enabled(ID), available, "Lock {lock}");
    }
}
