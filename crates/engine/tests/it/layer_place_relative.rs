//! `layer.place` and `layer.stack` put layers inside or beside the canvas, a rectangle or another
//! layer in one step (#33210), measured by what each layer draws.

use photocraft_engine::Session;
use serde_json::{Value, json};

/// `[x0, y0, x1, y1]` of a reply's or a listing's `[x, y, w, h]`.
fn edges(v: &Value) -> [i64; 4] {
    let n = |i: usize| v[i].as_i64().unwrap_or_else(|| panic!("no bounds in {v}"));
    [n(0), n(1), n(0) + n(2), n(1) + n(3)]
}

fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s
}

/// A new layer with a red block at `[x, y, w, h]`.
fn block(s: &mut Session, name: &str, [x, y, w, h]: [i32; 4]) -> u64 {
    let id = s.execute("layer.new.layer", json!({"name": name})).unwrap()["layer"].as_u64().unwrap();
    s.execute("select.rect", json!({"x": x, "y": y, "width": w, "height": h})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    id
}

fn listed(s: &mut Session, id: u64) -> [i64; 4] {
    let list = s.execute("layer.list", json!({"flat": true})).unwrap();
    edges(&list["layers"].as_array().unwrap().iter().find(|l| l["id"] == id).unwrap()["bounds"])
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn place(s: &mut Session, params: Value) -> [i64; 4] {
    let r = s.execute("layer.place", params.clone()).unwrap_or_else(|e| panic!("{params}: {e}"));
    edges(&r["bounds"])
}

fn refused(s: &mut Session, command: &str, params: Value, why: &str) {
    let before = steps(s);
    let r = s.execute(command, params.clone());
    assert!(r.as_ref().is_err_and(|e| e.to_string().contains(why)), "{params}: {r:?}");
    assert_eq!(steps(s), before, "{params}: no History step");
}

#[test]
fn corners_keep_the_margin_in_one_undoable_step() {
    let mut s = session();
    let id = block(&mut s, "Logo", [5, 5, 60, 20]);
    let before = steps(&s);
    assert_eq!(place(&mut s, json!({"layer": "Logo", "at": "bottomRight", "margin": 40})), [300, 240, 360, 260]);
    assert_eq!(listed(&mut s, id), [300, 240, 360, 260], "the reply is where the layer is");
    assert_eq!(steps(&s), before + 1);
    place(&mut s, json!({"layer": id, "at": "bottom-right", "margin": 40}));
    assert_eq!(steps(&s), before + 1, "already there: no step");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(listed(&mut s, id), [5, 5, 65, 25]);

    assert_eq!(place(&mut s, json!({"layer": id, "at": "topLeft", "margin": [30, 10]})), [30, 10, 90, 30]);
    assert_eq!(place(&mut s, json!({"layer": id, "at": "top", "margin": 10})), [170, 10, 230, 30], "a centred axis has no margin");
    assert_eq!(place(&mut s, json!({"layer": id, "at": "center", "to": [100, 100, 100, 50]})), [120, 115, 180, 135]);
}

#[test]
fn beside_another_layer_with_each_alignment() {
    let mut s = session();
    block(&mut s, "Headline", [100, 100, 120, 40]);
    let id = block(&mut s, "Subtitle", [0, 0, 60, 20]);
    for (side, align, want) in [
        ("below", "start", [100, 164, 160, 184]),
        ("below", "center", [130, 164, 190, 184]),
        ("below", "end", [160, 164, 220, 184]),
        ("above", "start", [100, 56, 160, 76]),
        ("left", "center", [16, 110, 76, 130]),
        ("right", "end", [244, 120, 304, 140]),
    ] {
        assert_eq!(place(&mut s, json!({"layer": id, "to": "Headline", "side": side, "gap": 24, "align": align})), want, "{side} {align}");
    }
}

/// A text is measured by its letters, on both ends: not by its box, line height or shadow.
#[test]
fn text_is_placed_by_its_letters() {
    let mut s = session();
    let head = s.execute("type.create", json!({"x": 90, "y": 90, "text": "Morning", "size": 48})).unwrap()["layer"].as_u64().unwrap();
    let sub = s.execute("type.create", json!({"text": "fresh bread", "size": 20, "box": [10, 10, 300, 100]})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.layerStyle.dropShadow", json!({"layer": sub, "distance": 12, "size": 8})).unwrap();
    let headline = listed(&mut s, head);
    let r = place(&mut s, json!({"layer": sub, "to": head, "side": "below", "gap": 24, "align": "start"}));
    assert_eq!(r, listed(&mut s, sub));
    assert_eq!((r[0], r[1]), (headline[0], headline[3] + 24));
    let r = place(&mut s, json!({"layer": sub, "at": "bottomRight", "margin": 40}));
    assert_eq!((r[2], r[3]), (360, 260));
}

#[test]
fn a_group_counts_by_its_visible_children_and_a_rotated_layer_by_its_pixels() {
    let mut s = session();
    let a = block(&mut s, "A", [10, 10, 20, 20]);
    block(&mut s, "B", [50, 40, 10, 10]);
    let hidden = block(&mut s, "Hidden", [200, 200, 50, 50]);
    s.execute("layer.setProps", json!({"layer": hidden, "visible": false})).unwrap();
    for id in [json!("B"), json!(a)] {
        s.execute("layer.select", json!({"layer": id, "mode": "add"})).unwrap();
    }
    s.execute("layer.groupLayers", json!({})).unwrap();
    let group = s.active().unwrap().doc.layers.last().unwrap().id.0;
    assert_eq!(place(&mut s, json!({"layer": group, "at": "topLeft"})), [0, 0, 50, 40]);
    assert_eq!(listed(&mut s, a), [0, 0, 20, 20], "the children moved together");
    refused(&mut s, "layer.place", json!({"layer": a, "to": group, "at": "center"}), "inside the group");
    refused(&mut s, "layer.place", json!({"layer": group, "to": a, "side": "below"}), "moves together");

    let bar = block(&mut s, "Bar", [100, 100, 80, 20]);
    s.execute("edit.transform", json!({"layer": bar, "rotate": 30})).unwrap();
    let turned = listed(&mut s, bar);
    assert!(turned[3] - turned[1] > 40, "{turned:?}");
    let r = place(&mut s, json!({"layer": bar, "at": "bottomLeft", "margin": 15}));
    assert_eq!((r[0], r[3]), (15, 285));
    assert_eq!(r, listed(&mut s, bar));
}

/// A layer larger than its target keeps its size and hangs over: evenly when centred.
#[test]
fn a_layer_larger_than_its_target_keeps_its_size() {
    let mut s = session();
    let id = block(&mut s, "Wide", [0, 0, 200, 50]);
    assert_eq!(place(&mut s, json!({"layer": id, "to": [150, 100, 100, 100], "at": "center"})), [100, 125, 300, 175]);
    assert_eq!(place(&mut s, json!({"layer": id, "to": [150, 100, 100, 100], "at": "right"})), [50, 125, 250, 175]);
}

#[test]
fn fit_scales_pictures_and_smart_objects_to_contain_or_cover() {
    let area = json!([50, 40, 201, 101]);
    // A picture smaller and one larger than the area, as pixels and as a smart object.
    for (depth, smart, photo) in
        [8, 16].into_iter().flat_map(|d| [false, true].map(|s| (d, s))).flat_map(|(d, s)| [[10, 10, 90, 60], [0, 0, 390, 260]].map(|p| (d, s, p)))
    {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 400, "height": 300, "depth": depth})).unwrap();
        let mut id = block(&mut s, "Photo", photo);
        if smart {
            id = s.execute("layer.smartObjects.convertToSmartObject", json!({"layer": id})).unwrap()["layer"].as_u64().unwrap();
        }
        let before = steps(&s);
        let r = place(&mut s, json!({"layer": id, "to": area, "fit": "cover"}));
        assert_eq!(steps(&s), before + 1);
        assert_eq!(r, listed(&mut s, id));
        assert_eq!((r[0], r[2]), (50, 251), "{depth} bit, smart {smart}, {photo:?}: as wide as the area, {r:?}");
        assert!(r[1] < 40 && r[3] > 141, "{depth} bit, smart {smart}, {photo:?}: and higher, {r:?}");
        // The covered area is opaque up to its edges.
        for (x, y) in [(50, 40), (250, 40), (50, 140), (250, 140)] {
            let px = s.execute("document.pixel", json!({"x": x, "y": y})).unwrap();
            let green = px.as_array().or_else(|| px["rgba"].as_array()).and_then(|c| c[1].as_f64()).unwrap_or_else(|| panic!("{px}"));
            assert!(green < 0.01, "{depth} bit, smart {smart}, {photo:?} at {x},{y}: the white Background shows through, {px}");
        }
        let r = place(&mut s, json!({"layer": id, "to": area, "fit": "contain", "at": "left", "margin": 10}));
        assert_eq!((r[0], r[1], r[3]), (60, 50, 131), "{depth} bit, smart {smart}, {photo:?}: {r:?}");
        assert!((r[2] - r[0] - 122).abs() <= 1, "{depth} bit, smart {smart}, {photo:?}: in proportion, {r:?}");
    }
    let mut s = session();
    let text = s.execute("type.create", json!({"x": 90, "y": 90, "text": "Hi", "size": 30})).unwrap()["layer"].clone();
    refused(&mut s, "layer.place", json!({"layer": text, "fit": "cover"}), "neither");
}

/// A smart object keeps the sampler set for it, as Free Transform does, and covers the area with it.
#[test]
fn fit_keeps_a_smart_objects_own_sampler() {
    let mut s = session();
    let id = block(&mut s, "Pixel art", [10, 10, 90, 60]);
    let id = s.execute("layer.smartObjects.convertToSmartObject", json!({"layer": id})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.smartObjects.setInterpolation", json!({"layer": id, "interpolation": "nearest"})).unwrap();
    let sampler = |s: &Session| match &s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().content {
        photocraft_doc::LayerContent::Smart(sm) => sm.interpolation,
        _ => panic!("a smart object"),
    };
    let chosen = sampler(&s);
    assert!(chosen.is_some());
    let r = place(&mut s, json!({"layer": id, "to": [50, 40, 201, 101], "fit": "cover"}));
    assert_eq!((r[0], r[2]), (50, 251));
    assert_eq!(sampler(&s), chosen);
}

/// A layer mask cuts what counts, on a smart object too; one that hides everything leaves nothing to place.
#[test]
fn a_masked_layer_is_placed_by_the_part_its_mask_shows() {
    for smart in [false, true] {
        let mut s = session();
        let mut id = block(&mut s, "Portrait", [100, 100, 100, 100]);
        if smart {
            id = s.execute("layer.smartObjects.convertToSmartObject", json!({"layer": id})).unwrap()["layer"].as_u64().unwrap();
        }
        s.execute("select.rect", json!({"x": 120, "y": 120, "width": 60, "height": 60})).unwrap();
        s.execute("layer.layerMask.revealSelection", json!({"layer": id})).unwrap();
        assert_eq!(place(&mut s, json!({"layer": id, "at": "topLeft"})), [0, 0, 60, 60], "smart {smart}");
        assert_eq!(listed(&mut s, id), [-20, -20, 80, 80], "smart {smart}: the hidden rim hangs over");
        s.execute("layer.layerMask.edit", json!({"layer": id, "feather": 10})).unwrap();
        refused(&mut s, "layer.place", json!({"layer": id, "fit": "cover"}), "feather");
        s.execute("layer.layerMask.edit", json!({"layer": id, "feather": 0})).unwrap();
        let other = block(&mut s, "Caption", [200, 200, 30, 10]);
        assert_eq!(place(&mut s, json!({"layer": other, "to": id, "side": "below", "align": "start"})), [0, 60, 30, 70], "smart {smart}");
    }
    let mut s = session();
    let id = block(&mut s, "Gone", [100, 100, 100, 100]);
    s.execute("layer.layerMask.hideAll", json!({"layer": id})).unwrap();
    refused(&mut s, "layer.place", json!({"layer": id, "at": "topLeft"}), "draws nothing");
}

#[test]
fn an_artboard_is_the_default_target_and_a_target_itself() {
    let mut s = session();
    s.execute("layer.new.artboard", json!({"rect": [100, 50, 200, 150], "name": "Board"})).unwrap();
    let id = block(&mut s, "Badge", [150, 100, 20, 20]);
    assert!(s.active().unwrap().doc.artboard_of(photocraft_doc::LayerId(id)).is_some(), "the badge is on the board");
    let board = s.active().unwrap().doc.artboards()[0].2.rect;
    let right_bottom = (i64::from(board.x1) - 10, i64::from(board.y1) - 10);
    let r = place(&mut s, json!({"layer": id, "at": "bottomRight", "margin": 10}));
    assert_eq!((r[2], r[3]), right_bottom);
    place(&mut s, json!({"layer": id, "to": "canvas", "at": "center"}));
    let r = place(&mut s, json!({"layer": id, "to": "Board", "at": "bottomRight", "margin": 10}));
    assert_eq!((r[2], r[3]), right_bottom);
}

#[test]
fn refusals_say_why_and_change_nothing() {
    let mut s = session();
    let id = block(&mut s, "Logo", [5, 5, 20, 10]);
    block(&mut s, "Partner", [50, 50, 20, 10]);
    s.execute("layer.new.layer", json!({"name": "Empty"})).unwrap();
    for (params, why) in [
        (json!({"layer": id}), "say where"),
        (json!({"layer": id, "at": "middle"}), "`at` must be one of"),
        (json!({"layer": id, "side": "below"}), "needs `to`"),
        (json!({"layer": id, "to": "Partner", "side": "below", "margin": 4}), "`margin`"),
        (json!({"layer": id, "at": "top", "gap": 4}), "`gap`"),
        (json!({"layer": id, "at": "top", "margin": "4"}), "number of pixels"),
        (json!({"layer": id, "at": "top", "to": [0, 0, 0, 5]}), "[x, y, width, height]"),
        (json!({"layer": id, "at": "top", "to": "Nope"}), "no layer named"),
        (json!({"layer": id, "at": "top", "to": id}), "itself"),
        (json!({"layer": id, "at": "top", "to": "Empty"}), "draws nothing"),
        (json!({"layer": id, "fit": "cover", "margin": 200}), "no room"),
        (json!({"layer": "Background", "at": "top"}), "position-locked"),
        // The corner is within the 32-bit coordinates, the far edge is not.
        (json!({"layer": id, "at": "topLeft", "to": [i32::MAX - 7, 0, 20, 10]}), "32-bit"),
        (json!({"layer": id, "fit": "cover", "to": [i32::MAX - 7, 0, 40, 10]}), "32-bit"),
    ] {
        refused(&mut s, "layer.place", params, why);
    }
    s.execute("layer.select", json!({"layer": id})).unwrap();
    s.execute("layer.lockLayers", json!({"position": true})).unwrap();
    refused(&mut s, "layer.place", json!({"layer": id, "at": "top"}), "\"Logo\" is position-locked");
    refused(&mut s, "layer.place", json!({"layer": id, "fit": "cover"}), "\"Logo\" is position-locked");
    refused(&mut s, "layer.stack", json!({"layers": ["Partner", id]}), "\"Logo\" is position-locked");
    s.execute("layer.lockLayers", json!({"position": false})).unwrap();
    s.execute("layer.select", json!({"layer": "Partner", "mode": "add"})).unwrap();
    s.execute("layer.linkLayers", json!({"linked": true})).unwrap();
    refused(&mut s, "layer.place", json!({"layer": id, "to": "Partner", "side": "below"}), "linked");
    s.execute("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    refused(&mut s, "layer.place", json!({"layer": id, "at": "top"}), "hidden");
    assert_eq!(listed(&mut s, id), [5, 5, 25, 15]);
}

#[test]
fn a_stack_has_equal_gaps_and_is_placed_as_a_whole() {
    let mut s = session();
    let sizes = [("One", [30, 20, 100, 20]), ("Two", [0, 200, 40, 30]), ("Three", [300, 5, 60, 10])];
    let ids = sizes.map(|(name, r)| block(&mut s, name, r));
    let before = steps(&s);
    let r = s.execute("layer.stack", json!({"layers": ["One", ids[1], "Three"], "gap": 12, "align": "start"})).unwrap();
    assert_eq!(steps(&s), before + 1);
    assert_eq!(ids.map(|id| listed(&mut s, id)), [[30, 20, 130, 40], [30, 52, 70, 82], [30, 94, 90, 104]], "the first layer stays put");
    assert_eq!(edges(&r["bounds"]), [30, 20, 130, 104]);
    assert_eq!(edges(&r["layers"][2]["bounds"]), [30, 94, 90, 104]);

    // The order listed counts, not where the layers were; the whole row goes to the corner.
    let row = json!({"layers": ["Three", "One", "Two"], "direction": "row", "gap": 10, "align": "end", "at": "bottomRight", "margin": 20});
    let r = s.execute("layer.stack", row).unwrap();
    assert_eq!(edges(&r["bounds"]), [160, 250, 380, 280]);
    assert_eq!(ids.map(|id| listed(&mut s, id)), [[230, 260, 330, 280], [340, 250, 380, 280], [160, 270, 220, 280]]);

    // Linked to each other, each still takes its own place.
    s.execute("layer.select", json!({"layer": ids[0]})).unwrap();
    s.execute("layer.select", json!({"layer": ids[1], "mode": "add"})).unwrap();
    s.execute("layer.linkLayers", json!({"linked": true})).unwrap();
    s.execute("layer.stack", json!({"layers": ["One", "Two"], "gap": 5, "at": "topLeft"})).unwrap();
    assert_eq!([ids[0], ids[1]].map(|id| listed(&mut s, id)), [[0, 0, 100, 20], [30, 25, 70, 55]]);

    refused(&mut s, "layer.stack", json!({"layers": ["One"]}), "two or more");
    refused(&mut s, "layer.stack", json!({"layers": ["One", "Two", "One"]}), "listed twice");
    refused(&mut s, "layer.stack", json!({"layers": ["One", "Two"], "margin": 5}), "goes with `at`");
}

/// Recorded in one document and played in another, `to` still means the layer of that name, and of several
/// with one name the same one, counted from the bottom.
#[test]
fn a_recorded_placement_finds_its_target_by_name() {
    let mut s = session();
    let head = block(&mut s, "Headline", [100, 100, 120, 40]);
    block(&mut s, "Headline", [300, 10, 20, 20]);
    let sub = block(&mut s, "Subtitle", [0, 0, 60, 20]);
    s.execute("actions.record", json!({"name": "Under"})).unwrap();
    s.execute("layer.place", json!({"layer": sub, "to": head, "side": "below"})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    for i in 0..3 {
        block(&mut s, &format!("Other {i}"), [0, 0, 5, 5]);
    }
    block(&mut s, "Headline", [20, 30, 60, 40]);
    block(&mut s, "Headline", [300, 200, 60, 40]);
    let sub = block(&mut s, "Subtitle", [0, 0, 60, 20]);
    s.execute("actions.play", json!({"action": "Under"})).unwrap();
    assert_eq!(listed(&mut s, sub), [20, 70, 80, 90]);
}
