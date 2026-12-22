//! The artboard size presets (#25790): after Custom, the reference application's groups in order with a separator
//! before each, the measured sizes, and boards and calls that name a preset of the earlier list.

use super::*;

/// The measured entries, with the sizes the issue measured in the reference application.
const MEASURED: [(&str, u32, u32); 3] = [("iPhone 8/7/6", 750, 1334), ("Watch 38 mm", 272, 340), ("Settings Icon (iOS 7)", 58, 58)];

/// The names of the earlier list, with their sizes; only iPhone 8/7/6 is still listed.
const EARLIER: [(&str, u32, u32); 10] = [
    ("iPhone 14", 390, 844),
    ("iPhone 14 Pro Max", 430, 932),
    ("Android 1080p", 360, 640),
    ("iPad Pro 12.9", 1024, 1366),
    ("Web 1280", 1280, 800),
    ("Web 1366", 1366, 768),
    ("Web 1920", 1920, 1080),
    ("Instagram Post", 1080, 1080),
    ("Letter", 612, 792),
    ("A4", 595, 842),
];

/// 800 x 600 with a pixel layer holding a square at 100,100 to 300,250, selected.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    s.edit("Square", |doc, active| {
        let fmt = doc.pixel_format();
        let mut l = Layer::raster("Square", fmt);
        l.surface_mut().unwrap().fill_rect(Rect::new(100, 100, 300, 250), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
        let id = doc.insert_above(None, l);
        *active = Some(id);
        Ok(id)
    })
    .unwrap();
    s
}

fn board(s: &Session, out: &Value) -> Artboard {
    let id = LayerId(out["layer"].as_u64().unwrap());
    s.active().unwrap().doc.layer(id).and_then(Layer::artboard).cloned().unwrap()
}

#[test]
fn the_presets_come_in_the_reference_groups_with_a_separator_before_each() {
    assert!(PRESETS.first().is_some_and(|p| p.starts_group), "a separator follows Custom");
    let mut groups: Vec<Vec<&str>> = Vec::new();
    for p in PRESETS {
        if p.starts_group || groups.is_empty() {
            groups.push(Vec::new());
        }
        groups.last_mut().unwrap().push(p.name);
    }
    assert_eq!(
        groups,
        [vec!["iPhone 8/7/6", "Watch 38 mm"], vec!["Settings Icon (iOS 7)"]],
        "phones, tablets and watches, then app icons; the web and desktop group has no measured entry yet"
    );
}

#[test]
fn each_measured_preset_gives_its_measured_size_and_its_name_is_stored() {
    for (name, w, h) in MEASURED {
        let size = [i64::from(w), i64::from(h)];
        let mut s = session();
        let out = s.execute("layer.new.artboard", json!({"preset": name, "x": 0, "y": 0})).unwrap();
        let a = board(&s, &out);
        assert_eq!(([a.rect.width(), a.rect.height()].map(i64::from), a.preset.as_str()), (size, name), "New Artboard {name}");

        let other = s.execute("layer.new.artboard", json!({"rect": [2000, 0, 10, 10]})).unwrap();
        s.execute("layer.artboard.set", json!({"layer": other["layer"], "preset": name})).unwrap();
        let a = board(&s, &other);
        assert_eq!(([a.rect.width(), a.rect.height()].map(i64::from), a.preset.as_str()), (size, name), "Properties and the Artboard tool {name}");

        let mut s = session();
        let out = s.execute("layer.new.artboardFromLayers", json!({"preset": name})).unwrap();
        let a = board(&s, &out);
        assert_eq!(([a.rect.width(), a.rect.height()].map(i64::from), a.preset.as_str()), (size, name), "Artboard from Layers {name}");
    }
}

#[test]
fn a_board_naming_an_earlier_preset_keeps_its_size_and_calls_naming_one_are_refused() {
    for (name, w, h) in EARLIER {
        assert!(PRESETS.iter().all(|p| (p.width, p.height) != (w, h)), "no listed preset has {name}'s size, so the lists show Custom");

        // A board stored with the name (a document saved before the list changed) still edits, keeping its size.
        let mut s = session();
        let out = s.execute("layer.new.artboard", json!({"rect": [0, 0, w, h]})).unwrap();
        let id = LayerId(out["layer"].as_u64().unwrap());
        s.edit("Tag", |doc, _| {
            doc.layer_mut(id).and_then(Layer::artboard_mut).ok_or(EngineError::NoLayer(id))?.preset = name.to_string();
            Ok(())
        })
        .unwrap();
        s.execute("layer.artboard.set", json!({"layer": id.0, "x": 40, "moveContents": false})).unwrap();
        let a = board(&s, &out);
        assert_eq!((a.rect.x0, a.rect.width(), a.rect.height()), (40, w, h), "{name}");

        // A call naming it is an error, never a panic, and changes nothing.
        let before = s.active().unwrap().doc.clone();
        assert!(s.execute("layer.new.artboard", json!({"preset": name})).is_err(), "{name}");
        assert!(s.execute("layer.artboard.set", json!({"layer": id.0, "preset": name})).is_err(), "{name}");
        assert_eq!(s.active().unwrap().doc, before, "{name}");
        let mut s = session();
        assert!(s.execute("layer.new.artboardFromLayers", json!({"preset": name})).is_err(), "{name}");
        assert!(s.active().unwrap().doc.artboards().is_empty(), "{name}");
    }
}
