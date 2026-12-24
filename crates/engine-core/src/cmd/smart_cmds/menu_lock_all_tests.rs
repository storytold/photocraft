//! Layer ▸ Smart Objects under Lock All (#18460). Measured in the reference application:
//! New Smart Object via Copy, Edit Contents, Convert to Layers and Rasterize grey out with
//! Lock All on the selected smart object, and automation refuses them with the reason and
//! changes nothing. Export Contents, Embed All Linked, Convert to Linked, Update All
//! Modified Content and Stack Mode keep their enabled state. The partial locks (pixels,
//! position, artboard) were not measured and keep today's behaviour. Convert to Smart Object,
//! Relink to File and Replace Contents grey out with Lock All as well (#26177).

use super::*;

const COPY: &str = "layer.smartObjects.newSmartObjectViaCopy";
const EDIT: &str = "layer.smartObjects.editContents";
const CONVERT: &str = "layer.smartObjects.convertToLayers";
const RASTERIZE: &str = "layer.smartObjects.rasterize";

/// The four items that grey out with Lock All.
const GREYED: [&str; 4] = [COPY, EDIT, CONVERT, RASTERIZE];

/// A document with one painted layer converted to a smart object; the smart object's id.
fn smart_session() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint_active(&mut s);
    let id = s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap();
    (s, LayerId(id))
}

fn paint_active(s: &mut Session) {
    s.edit("setup", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(8, 6, 40, 30), &[0.8, 0.3, 0.1, 1.0]);
        Ok(())
    })
    .unwrap();
}

fn state_count(s: &Session) -> usize {
    s.active().unwrap().history.entries().len()
}

fn layer(s: &Session, id: LayerId) -> Layer {
    s.active().unwrap().doc.layer(id).unwrap().clone()
}

/// Greyed with the reason, and the command run anyway (automation, a script) is refused with
/// that reason and leaves the document and its History as they were.
#[track_caller]
fn refused(s: &mut Session, cmd: &str, params: Value, why: &str) {
    assert!(!s.is_enabled(cmd), "{cmd} greyed");
    let reason = s.disabled_reason(cmd).unwrap_or_default();
    assert!(reason.contains(why), "{cmd}: the reason says why: {reason:?}");
    let (states, doc) = (state_count(s), s.active().unwrap().doc.clone());
    let err = s.execute(cmd, params).unwrap_err().to_string();
    assert!(err.contains(why), "{cmd}: the error says why: {err}");
    assert_eq!(state_count(s), states, "{cmd}: no history state");
    assert!(s.active().unwrap().doc == doc, "{cmd}: nothing changed");
}

#[test]
fn greyed_and_refused_when_the_smart_object_has_lock_all() {
    let (mut s, id) = smart_session();
    for cmd in GREYED {
        assert!(s.is_enabled(cmd), "{cmd} enabled for a single unlocked smart object");
    }
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    assert!(layer(&s, id).locks.all, "the fixture is fully locked");
    for cmd in GREYED {
        refused(&mut s, cmd, json!({}), "locked");
        refused(&mut s, cmd, json!({"layer": id.0}), "locked");
    }
    s.execute("layer.lockLayers", json!({"all": false})).unwrap();
    for cmd in GREYED {
        assert!(s.is_enabled(cmd), "{cmd} enabled again once unlocked");
    }
}

/// Selects `ids`, the last one clicked last (active).
fn select(s: &mut Session, ids: &[LayerId]) {
    for (i, id) in ids.iter().enumerate() {
        s.execute("layer.select", if i == 0 { json!({"layer": id.0}) } else { json!({"layer": id.0, "mode": "add"}) }).unwrap();
    }
    assert_eq!(s.active().unwrap().selected_layers().len(), ids.len(), "the fixture selects {ids:?}");
}

/// The lock that counts is on the smart object the item runs on, not on the active layer: with
/// two smart objects selected and only the inactive, top-most one locked, Edit Contents (which
/// opens the top-most one), Convert to Layers and Rasterize (which take every selected smart
/// object) are greyed and refused.
#[test]
fn the_lock_on_the_targeted_smart_object_counts_not_the_active_layer() {
    let (mut s, low) = smart_session();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint_active(&mut s);
    let high = LayerId(s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap());
    select(&mut s, &[high]);
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    select(&mut s, &[high, low]);
    assert!(!layer(&s, low).locks.all && layer(&s, high).locks.all, "only the inactive one is locked");
    for cmd in [EDIT, CONVERT, RASTERIZE] {
        refused(&mut s, cmd, json!({}), "locked");
    }
}

/// The items that stay enabled in the reference application: the lock leaves their enabled
/// state as it is.
#[test]
fn export_embed_convert_update_and_stack_mode_keep_their_enabled_state() {
    let (mut s, id) = smart_session();
    // Export Contents wants an embedded smart object (#27007).
    for locked in [true, false] {
        s.execute("layer.lockLayers", json!({"all": locked})).unwrap();
        assert_eq!(layer(&s, id).locks.all, locked);
        assert!(s.is_enabled("layer.smartObjects.exportContents"), "Export Contents enabled, Lock All {locked}");
    }
    // Embed All Linked needs a linked smart object; make this one linked.
    s.edit("link", |doc, _| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(id).unwrap().content else { panic!("a smart object") };
        sm.source = SmartSource::Linked { path: "contents.png".into() };
        Ok(())
    })
    .unwrap();
    let kept = [
        "layer.smartObjects.embedAllLinked",
        "layer.smartObjects.convertToLinked",
        "layer.smartObjects.updateAllModifiedContent",
        "layer.smartObjects.stackMode.mean",
    ];
    for cmd in kept {
        assert!(s.is_enabled(cmd), "{cmd} enabled without the lock");
    }
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    assert!(layer(&s, id).locks.all, "the fixture is fully locked");
    for cmd in kept {
        assert!(s.is_enabled(cmd), "{cmd} stays enabled with Lock All");
    }
}

/// Without locks the four items still do what they did on main.
#[test]
fn without_locks_the_commands_still_work() {
    let (mut s, id) = smart_session();
    // New Smart Object via Copy: a second smart object above the original.
    let copy = s.execute(COPY, json!({})).unwrap()["layer"].as_u64().unwrap();
    assert_ne!(LayerId(copy), id, "a copy");
    assert!(matches!(&layer(&s, LayerId(copy)).content, LayerContent::Smart(_)), "the copy is a smart object");
    // Edit Contents: opens the contents as a document and switches to it.
    let r = s.execute(EDIT, json!({"layer": id.0})).unwrap();
    assert!(r.get("document").is_some(), "the contents document opens");
    s.set_active(0);
    // Convert to Layers: the smart object is replaced by its contents (a new id).
    let r = s.execute(CONVERT, json!({"layer": id.0})).unwrap();
    let unpacked = LayerId(r["layer"].as_u64().unwrap());
    assert_ne!(unpacked, id, "replaced by the contents");
    assert!(!matches!(&layer(&s, unpacked).content, LayerContent::Smart(_)), "unpacked");
    // Rasterize: the smart object becomes pixels.
    s.execute(RASTERIZE, json!({"layer": copy})).unwrap();
    assert!(matches!(&layer(&s, LayerId(copy)).content, LayerContent::Raster(_)), "rasterized");
}

/// The partial locks (pixels, position, artboard) were not measured: the four items stay
/// enabled, as on main.
#[test]
fn partial_locks_keep_todays_behaviour() {
    for lock in ["pixels", "position", "artboard"] {
        let (mut s, id) = smart_session();
        s.execute("layer.lockLayers", json!({lock: true})).unwrap();
        assert!(!layer(&s, id).locks.all, "only the partial lock");
        for cmd in GREYED {
            assert!(s.is_enabled(cmd), "{cmd} enabled with Lock {lock}, as today");
        }
    }
}

fn green_png(name: &str) -> String {
    let px: Vec<u8> = (0..8 * 8).flat_map(|_| [0u8, 200, 0]).collect();
    let img = photocraft_codecs::Image::from_u8(8, 8, photocraft_codecs::ChannelLayout::Rgb, px).unwrap();
    let bytes = photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap();
    let path = std::env::temp_dir().join(format!("pc-lock-all-{name}-{}.png", std::process::id()));
    std::fs::write(&path, bytes).unwrap();
    path.to_str().unwrap().to_string()
}

const REPLACE: &str = "layer.smartObjects.replaceContents";
const RELINK: &str = "layer.smartObjects.relinkToFile";
const TO_SMART: &str = "layer.smartObjects.convertToSmartObject";

/// Measured in the reference application (#26177): Replace Contents and Relink to File grey out
/// with Lock All on the smart object, and run anyway they refuse and change nothing.
#[test]
fn replace_contents_and_relink_are_greyed_and_refused_with_lock_all() {
    let (mut s, id) = smart_session();
    let png = green_png("replace");
    for cmd in [REPLACE, RELINK] {
        assert!(s.is_enabled(cmd), "{cmd} enabled without the lock");
    }
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    for cmd in [REPLACE, RELINK] {
        refused(&mut s, cmd, json!({"path": png}), "locked");
        refused(&mut s, cmd, json!({"path": png, "layer": id.0}), "locked");
    }
    // The pixel-level entry points the file pickers use refuse too.
    let before = s.active().unwrap().doc.clone();
    assert!(replace_contents_bytes(&mut s, id, "green.png", std::fs::read(&png).unwrap()).is_err());
    assert!(s.active().unwrap().doc == before, "nothing changed");
    s.execute("layer.lockLayers", json!({"all": false})).unwrap();
    s.execute(REPLACE, json!({"path": png})).unwrap();
}

/// A locked copy is not rewritten through an unlocked instance that shares its contents.
#[test]
fn replace_contents_through_an_unlocked_instance_refuses_when_a_sharing_copy_is_locked() {
    let (mut s, id) = smart_session();
    let copy = LayerId(s.execute("layer.duplicate", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.execute("layer.lockLayers", json!({"all": true})).unwrap(); // the active copy
    select(&mut s, &[id]);
    assert!(layer(&s, copy).locks.all && !layer(&s, id).locks.all, "only the copy is locked");
    refused(&mut s, REPLACE, json!({"path": green_png("shared"), "layer": id.0}), "locked");
}

/// Convert to Smart Object (and Convert for Smart Filters, which wraps the same pixels) refuse a
/// Lock All layer: the reference reports the command as not available.
#[test]
fn convert_to_smart_object_is_greyed_and_refused_for_a_lock_all_layer() {
    for cmd in [TO_SMART, "filter.convertForSmartFilters"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        paint_active(&mut s);
        let id = s.active().unwrap().active_layer.unwrap();
        assert!(s.is_enabled(cmd), "{cmd} enabled without the lock");
        s.execute("layer.lockLayers", json!({"all": true})).unwrap();
        refused(&mut s, cmd, json!({}), "locked");
        refused(&mut s, cmd, json!({"layer": id.0}), "locked");
        assert!(matches!(&layer(&s, id).content, LayerContent::Raster(_)), "{cmd}: still pixels");
    }
}

/// With several layers selected, one locked layer refuses the whole conversion.
#[test]
fn convert_to_smart_object_refuses_a_selection_with_a_locked_layer() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let low = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let high = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.select", json!({"layer": low.0})).unwrap();
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    select(&mut s, &[low, high]);
    refused(&mut s, TO_SMART, json!({}), "locked");
}

/// A Lock All group locks the smart object inside it: the items refuse it as if the object itself
/// were locked, also Replace Contents through an unlocked instance outside the group that shares
/// its contents.
#[test]
fn a_lock_all_group_locks_the_smart_object_inside_it() {
    let (mut s, id) = smart_session();
    let outside = LayerId(s.execute("layer.duplicate", json!({})).unwrap()["layer"].as_u64().unwrap());
    select(&mut s, &[id]);
    let group = LayerId(s.execute("layer.groupLayers", json!({})).unwrap()["layer"].as_u64().unwrap());
    select(&mut s, &[group]);
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    select(&mut s, &[id]);
    assert!(!layer(&s, id).locks.all && !layer(&s, outside).locks.all, "only the group is locked");
    for cmd in GREYED {
        refused(&mut s, cmd, json!({}), "locked");
    }
    refused(&mut s, REPLACE, json!({"path": green_png("group")}), "locked");
    select(&mut s, &[outside]);
    refused(&mut s, REPLACE, json!({"path": green_png("group-shared"), "layer": outside.0}), "locked");
}

/// Convert to Smart Object (and for Smart Filters) naming its layer wraps that layer only, so a
/// locked layer elsewhere in the selection doesn't refuse it; the menu still reads the selection.
#[test]
fn a_named_conversion_ignores_a_locked_layer_elsewhere_in_the_selection() {
    for cmd in [TO_SMART, "filter.convertForSmartFilters"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        let locked = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.lockLayers", json!({"all": true})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        let free = s.active().unwrap().active_layer.unwrap();
        paint_active(&mut s);
        select(&mut s, &[locked, free]);
        if cmd == TO_SMART {
            assert!(!s.is_enabled(cmd), "{cmd}: the menu reads the whole selection");
        }
        let id = LayerId(s.execute(cmd, json!({"layer": free.0})).unwrap()["layer"].as_u64().unwrap());
        assert!(matches!(&layer(&s, id).content, LayerContent::Smart(_)), "{cmd}: the named layer is wrapped");
        assert!(matches!(&layer(&s, locked).content, LayerContent::Raster(_)), "{cmd}: the locked layer is left alone");
    }
}

/// Replace Contents and Relink to File asked about a named smart object answer for that one: an
/// unlocked object is enabled while a locked one is active, as the named call runs, and a named
/// locked object is greyed whatever is active.
#[test]
fn a_named_replace_query_judges_the_named_smart_object() {
    let (mut s, locked) = smart_session();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint_active(&mut s);
    let free = LayerId(s.execute(TO_SMART, json!({})).unwrap()["layer"].as_u64().unwrap());
    select(&mut s, &[locked]);
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    for cmd in [REPLACE, RELINK] {
        assert!(!s.is_enabled(cmd), "{cmd}: the active locked object is greyed");
        assert!(s.is_enabled_with(cmd, &json!({"layer": free.0})), "{cmd}: the named unlocked object is enabled");
        assert_eq!(s.disabled_reason_with(cmd, &json!({"layer": free.0})), None, "{cmd}");
        select(&mut s, &[free]);
        assert!(!s.is_enabled_with(cmd, &json!({"layer": locked.0})), "{cmd}: the named locked object is greyed");
        select(&mut s, &[locked]);
    }
}
