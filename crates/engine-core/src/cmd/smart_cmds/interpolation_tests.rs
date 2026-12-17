//! #12802: a placed smart object's interpolation changes after the fact, through `layer.smartObjects.setInterpolation`,
//! and the object re-renders from its source with it in one undo step.

use serde_json::json;

use crate::Session;
use photocraft_doc::{LayerContent, SmartObject};
use photocraft_geom::Interpolation;

const SET: &str = "layer.smartObjects.setInterpolation";
/// Columns across the scaled edge of the test image (black left half, white right half, 8 px wide, scaled 400 %
/// about the canvas centre x = 32).
const XS: [i32; 8] = [26, 29, 30, 31, 32, 33, 34, 37];
/// What a Nearest Neighbor placement shows there: no grey step between black and white.
const HARD: [f64; 8] = [0., 0., 0., 0., 1., 1., 1., 1.];

/// An 8 x 8 PNG, black left half and white right half, written to `dir`.
fn edge_png(dir: &std::path::Path) -> std::path::PathBuf {
    let pixels: Vec<u8> = (0..8).flat_map(|_| (0..8).flat_map(|x| [if x < 4 { 0 } else { 255 }; 3])).collect();
    let image = photocraft_codecs::Image::from_u8(8, 8, photocraft_codecs::ChannelLayout::Rgb, pixels).unwrap();
    let png = photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap();
    let path = dir.join("edge.png");
    std::fs::write(&path, &png).unwrap();
    path
}

/// A 64 x 48 document with `path` placed by `command` as a smart object and scaled to 400 % with no interpolation
/// named, so it renders with the default (Bicubic) sampler.
fn scaled_smart_object(command: &str, path: &std::path::Path) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48, "mode": "rgb", "depth": 8})).unwrap();
    let mut place = json!({"path": path, "scale": 100, "center": [32, 24]});
    if command == "file.placeEmbedded" {
        place["smartObject"] = json!(true);
    }
    let placed = s.execute(command, place).unwrap();
    assert_eq!(placed["smartObject"], true, "{command}: a smart object");
    s.execute("edit.transform", json!({"scaleX": 400, "scaleY": 400})).unwrap();
    s
}

fn row(s: &mut Session) -> [f64; 8] {
    XS.map(|x| s.execute("document.pixel", json!({"x": x, "y": 24})).unwrap()[0].as_f64().unwrap())
}

fn active_smart(s: &Session) -> &SmartObject {
    let st = s.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        LayerContent::Smart(sm) => sm,
        other => panic!("not a smart object: {}", other.kind_name()),
    }
}

fn history(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

/// Smoothed: a grey step between the black and the white half.
fn soft(row: &[f64; 8]) -> bool {
    row.iter().any(|v| *v > 0.0 && *v < 1.0)
}

/// Done when: Nearest Neighbor chosen after the transform re-renders the placed object with hard edges, from its
/// source, as one undo step; Undo brings the smoothed rendering back; Bicubic again smooths it.
#[test]
fn nearest_after_placing_rerenders_hard_edges_in_one_undo_step() {
    let temp = tempfile::tempdir().unwrap();
    let path = edge_png(temp.path());
    let mut s = scaled_smart_object("file.placeEmbedded", &path);
    let smooth = row(&mut s);
    assert!(soft(&smooth), "the default sampler smooths the scaled edge: {smooth:?}");
    let states = history(&s);

    let out = s.execute(SET, json!({"interpolation": "nearest"})).unwrap();
    assert_eq!(out["interpolation"], "nearest", "{out}");
    assert_eq!(row(&mut s), HARD, "Nearest Neighbor leaves no grey step");
    assert_eq!(active_smart(&s).interpolation, Some(Interpolation::Nearest));
    assert_eq!(history(&s), states + 1, "one History state");
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Smart Object Interpolation"));

    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(row(&mut s), smooth, "Undo restores the smoothed rendering");
    assert_eq!(active_smart(&s).interpolation, None, "and the unset sampler");

    s.execute("edit.redo", json!({})).unwrap();
    s.execute(SET, json!({"interpolation": "bicubic"})).unwrap();
    assert!(soft(&row(&mut s)), "Bicubic smooths the edge again");
    assert_eq!(active_smart(&s).interpolation, Some(Interpolation::Bicubic));
}

/// Done when: the chosen sampler is the one later re-renders use: transforms that name no interpolation keep
/// Nearest Neighbor's hard edge, and so does a copy saved to .pcraft, reopened and re-rendered.
#[test]
fn the_chosen_interpolation_survives_later_transforms_and_a_reopen() {
    let temp = tempfile::tempdir().unwrap();
    let path = edge_png(temp.path());
    let mut s = scaled_smart_object("file.placeEmbedded", &path);
    s.execute(SET, json!({"interpolation": "nearestNeighbor"})).unwrap();
    // Down and back up again, naming no sampler: both re-render from the source.
    s.execute("edit.transform", json!({"scaleX": 50, "scaleY": 50})).unwrap();
    s.execute("edit.transform", json!({"scaleX": 200, "scaleY": 200})).unwrap();
    let after = row(&mut s);
    assert!(!soft(&after) && after.contains(&0.0) && after.contains(&1.0), "transforms keep Nearest Neighbor: {after:?}");
    assert_eq!(active_smart(&s).interpolation, Some(Interpolation::Nearest));

    let st = s.active().unwrap();
    let id = st.active_layer.unwrap();
    let saved = photocraft_format::save_to_bytes(&st.doc, &Default::default()).unwrap();
    let mut reopened = photocraft_format::load_from_bytes(&saved).unwrap();
    assert!(super::super::refresh(&mut reopened, id).unwrap(), "re-render from the source");
    let layer = reopened.layer(id).unwrap().surface().unwrap();
    assert_eq!(XS.map(|x| layer.rgba(x, 24)[0]), after.map(|v| v as f32), "reopened and re-rendered");
}

/// Done when: a bad request, a layer that isn't a smart object, a locked one, or one whose linked contents are gone
/// changes nothing and records no History state; the sampler it already has adds no History state either.
#[test]
fn refusals_and_the_same_value_change_nothing() {
    let temp = tempfile::tempdir().unwrap();
    let path = edge_png(temp.path());
    let mut s = scaled_smart_object("file.placeEmbedded", &path);
    s.execute(SET, json!({"interpolation": "bilinear"})).unwrap();
    let before = s.active().unwrap().doc.clone();
    let states = history(&s);
    let unchanged = |s: &Session, what: &str| {
        assert_eq!(s.active().unwrap().doc, before, "{what}: document unchanged");
        assert_eq!(history(s), states, "{what}: no History state");
    };

    for bad in [json!({}), json!({"interpolation": "sharper"}), json!({"interpolation": 2})] {
        assert!(matches!(s.execute(SET, bad.clone()), Err(crate::EngineError::BadParams { .. })), "{bad}");
        unchanged(&s, &bad.to_string());
    }
    let out = s.execute(SET, json!({"interpolation": "bilinear"})).unwrap();
    assert_eq!(out["interpolation"], "bilinear");
    unchanged(&s, "the same value");

    let smart = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    let locked_doc = s.active().unwrap().doc.clone();
    let locked_states = history(&s);
    assert!(s.execute(SET, json!({"interpolation": "nearest"})).is_err(), "Lock All refuses");
    assert_eq!(s.active().unwrap().doc, locked_doc, "locked: unchanged");
    assert_eq!(history(&s), locked_states, "locked: no History state");
    s.execute("layer.lockLayers", json!({"all": false})).unwrap();

    s.execute("layer.new.layer", json!({})).unwrap();
    assert!(!s.is_enabled(SET), "greyed for a pixel layer");
    assert!(s.execute(SET, json!({"interpolation": "nearest"})).is_err(), "a pixel layer refuses");
    assert!(s.execute(SET, json!({"layer": smart.0, "interpolation": "nearest"})).is_ok(), "the smart object by id");
    assert_eq!(active_smart_by(&s, smart).interpolation, Some(Interpolation::Nearest));

    // Linked contents that are gone: refused, as Reset Transform is, rather than recording the old pixels.
    let dir = temp.path().join("linked");
    std::fs::create_dir_all(&dir).unwrap();
    let linked = edge_png(&dir);
    let mut s = scaled_smart_object("file.placeLinked", &linked);
    std::fs::remove_file(&linked).unwrap();
    let before = s.active().unwrap().doc.clone();
    let states = history(&s);
    assert!(s.execute(SET, json!({"interpolation": "nearest"})).is_err(), "missing linked file refuses");
    assert_eq!(s.active().unwrap().doc, before, "missing link: unchanged");
    assert_eq!(history(&s), states, "missing link: no History state");
}

/// Done when: a smart object inside a Lock All group, or under a visible smart filter this build can't apply, refuses
/// with nothing changed (a render without that filter would drop its effect from the pixels), and the Properties menu
/// that runs the command is greyed there.
#[test]
fn a_locked_group_and_an_unsupported_filter_refuse_with_nothing_changed() {
    let temp = tempfile::tempdir().unwrap();
    let path = edge_png(temp.path());
    let mut s = scaled_smart_object("file.placeEmbedded", &path);
    let smart = s.active().unwrap().active_layer.unwrap();
    assert!(s.is_enabled(SET), "an unlocked smart object with no filters can change its interpolation");
    let unchanged_after = |s: &mut Session, what: &str| {
        assert!(!s.is_enabled(SET), "{what}: the Properties menu is greyed");
        let before = s.active().unwrap().doc.clone();
        let states = history(s);
        assert!(s.execute(SET, json!({"layer": smart.0, "interpolation": "nearest"})).is_err(), "{what}: refused");
        assert_eq!(s.active().unwrap().doc, before, "{what}: document unchanged");
        assert_eq!(history(s), states, "{what}: no History state");
    };

    s.edit("unsupported filter", |doc, _| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(smart).unwrap().content else { panic!("a smart object") };
        sm.smart_filters.push(photocraft_doc::SmartFilter {
            command: photocraft_io::smart_map::UNSUPPORTED_FILTER.into(),
            params: json!({"name": "Camera Raw Filter"}),
            blend: photocraft_color::BlendMode::Normal,
            opacity: 1.0,
            visible: true,
        });
        Ok(())
    })
    .unwrap();
    unchanged_after(&mut s, "unsupported filter");
    s.execute("layer.smartFilter.clearSmartFilters", json!({"layer": smart.0})).unwrap();

    let group = s.execute("layer.groupLayers", json!({"layer": smart.0})).unwrap()["layer"].as_u64().unwrap();
    s.edit("lock group", |doc, _| {
        doc.layer_mut(photocraft_doc::LayerId(group)).unwrap().locks.all = true;
        Ok(())
    })
    .unwrap();
    s.select_layer(smart).unwrap();
    unchanged_after(&mut s, "Lock All group");
}

fn active_smart_by(s: &Session, id: photocraft_doc::LayerId) -> &SmartObject {
    match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Smart(sm) => sm,
        other => panic!("not a smart object: {}", other.kind_name()),
    }
}
