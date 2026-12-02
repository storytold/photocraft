use photocraft_doc::{Layer, LayerId, Locks};
use serde_json::json;

use crate::Session;

const GROUP_FROM_LAYERS: &str = "layer.new.groupFromLayers";

struct Fixture {
    session: Session,
    shared: LayerId,
    source: LayerId,
    leaving: LayerId,
    staying: LayerId,
}

fn fixture(source_locks: Locks, shared_locks: Locks, own_locks: Locks) -> Fixture {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    let (shared, source, leaving, staying) = session
        .edit("Fixture layers", |doc, active| {
            let mut leaving = Layer::raster("Leaving", doc.pixel_format());
            leaving.locks = own_locks;
            let staying = Layer::raster("Staying", doc.pixel_format());
            let (leaving_id, staying_id) = (leaving.id, staying.id);
            let mut source = Layer::group("Source", vec![leaving]);
            source.locks = source_locks;
            let source_id = source.id;
            let destination = Layer::group("Destination", vec![staying]);
            let mut shared = Layer::group("Shared", vec![source, destination]);
            shared.locks = shared_locks;
            let shared_id = shared.id;
            doc.layers.push(shared);
            *active = Some(staying_id);
            Ok((shared_id, source_id, leaving_id, staying_id))
        })
        .unwrap();
    for (layer, mode) in [(leaving, "replace"), (staying, "add")] {
        session.execute("layer.select", json!({"layer": layer.0, "mode": mode})).unwrap();
    }
    Fixture { session, shared, source, leaving, staying }
}

fn group(session: &mut Session, command: &str) -> LayerId {
    LayerId(session.execute(command, json!({})).unwrap()["layer"].as_u64().unwrap())
}

#[test]
fn group_from_layers_carries_each_departed_lock_in_the_grouping_undo_step() {
    for locks in [
        Locks { all: true, ..Default::default() },
        Locks { position: true, ..Default::default() },
        Locks { transparency: true, ..Default::default() },
        Locks { pixels: true, ..Default::default() },
        Locks { artboard: true, ..Default::default() },
        Locks { position: true, transparency: true, ..Default::default() },
    ] {
        let Fixture { mut session, source, leaving, staying, .. } = fixture(locks, Locks::default(), Locks::default());
        let state = session.active().unwrap();
        let before = state.doc.clone();
        let steps = state.history.past_len();
        let group = group(&mut session, GROUP_FROM_LAYERS);
        let state = session.active().unwrap();
        let doc = &state.doc;
        assert_eq!(state.history.past_len(), steps + 1);
        assert!(doc.layer(source).unwrap().children().unwrap().is_empty());
        assert_eq!(doc.layer(group).unwrap().children().unwrap().iter().map(|layer| layer.id).collect::<Vec<_>>(), [leaving, staying]);
        assert_eq!(doc.layer(group).unwrap().locks, Locks::default());
        assert_eq!(doc.layer(leaving).unwrap().locks, locks);
        assert_eq!(doc.layer(staying).unwrap().locks, Locks::default());
        session.undo();
        assert_eq!(session.active().unwrap().doc, before);
    }
}

#[test]
fn group_from_layers_keeps_shared_locks_inherited_and_keeps_own_locks() {
    let shared_locks = Locks { pixels: true, position: true, ..Default::default() };
    let source_locks = Locks { position: true, ..Default::default() };
    let own_locks = Locks { artboard: true, ..Default::default() };
    let Fixture { mut session, shared, leaving, staying, .. } = fixture(source_locks, shared_locks, own_locks);
    let group = group(&mut session, GROUP_FROM_LAYERS);
    let doc = &session.active().unwrap().doc;
    let new_own_locks = own_locks.union(source_locks);
    assert_eq!(doc.layer(leaving).unwrap().locks, new_own_locks);
    assert_eq!(doc.layer(staying).unwrap().locks, Locks::default());
    assert_eq!(doc.layer(group).unwrap().locks, Locks::default());
    assert_eq!(doc.effective_locks(staying), shared_locks);

    session
        .edit("Unlock ancestor", |doc, _| {
            doc.layer_mut(shared).unwrap().locks = Locks::default();
            Ok(())
        })
        .unwrap();
    let doc = &session.active().unwrap().doc;
    assert_eq!(doc.effective_locks(leaving), new_own_locks);
    assert!(!doc.effective_locks(staying).any());
    let error = session.execute("layer.translate", json!({"layer": leaving.0, "dx": 1})).unwrap_err();
    assert!(error.to_string().contains("locked"), "{error}");
}

/// The fixture's stack, with a layer clipped to the base that leaves: Shared{Source{Base, Clipped*},
/// Destination{Staying}}, with Base and Staying selected.
fn clipped_fixture(source_locks: Locks) -> (Session, LayerId, LayerId, LayerId) {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    let (base, clipped, staying) = session
        .edit("Fixture layers", |doc, active| {
            let base = Layer::raster("Base", doc.pixel_format());
            let mut clipped = Layer::raster("Clipped", doc.pixel_format());
            clipped.clipped = true;
            let staying = Layer::raster("Staying", doc.pixel_format());
            let (base_id, clipped_id, staying_id) = (base.id, clipped.id, staying.id);
            let mut source = Layer::group("Source", vec![base, clipped]);
            source.locks = source_locks;
            let destination = Layer::group("Destination", vec![staying]);
            let mut shared = Layer::group("Shared", vec![source, destination]);
            doc.layers.push(shared);
            *active = Some(base_id);
            Ok((base_id, clipped_id, staying_id))
        })
        .unwrap();
    for (layer, mode) in [(base, "replace"), (staying, "add")] {
        session.execute("layer.select", json!({"layer": layer.0, "mode": mode})).unwrap();
    }
    (session, base, clipped, staying)
}

/// #18846: the layers clipped to a base travel with it into the new group, so they leave the same
/// ancestors and must carry the same departed locks.
#[test]
fn group_from_layers_carries_the_departed_lock_to_the_layers_clipped_to_the_base() {
    for locks in [Locks { all: true, ..Default::default() }, Locks { position: true, pixels: true, ..Default::default() }] {
        let (mut session, base, clipped, staying) = clipped_fixture(locks);
        let group = group(&mut session, GROUP_FROM_LAYERS);
        let doc = &session.active().unwrap().doc;
        let children: Vec<_> = doc.layer(group).unwrap().children().unwrap().iter().map(|layer| layer.id).collect();
        assert!(children.contains(&base) && children.contains(&clipped) && children.contains(&staying), "{children:?}");
        assert_eq!(doc.layer(base).unwrap().locks, locks, "the base");
        assert_eq!(doc.layer(clipped).unwrap().locks, locks, "the layer clipped to it");
        assert!(doc.layer(clipped).unwrap().clipped, "still clipped");
        assert_eq!(doc.layer(staying).unwrap().locks, Locks::default());
        assert_eq!(doc.layer(group).unwrap().locks, Locks::default());
    }
}

#[test]
fn group_layers_shortcut_keeps_its_existing_lock_behavior() {
    let locks = Locks { all: true, ..Default::default() };
    let Fixture { mut session, leaving, .. } = fixture(locks, Locks::default(), Locks::default());
    group(&mut session, "layer.groupLayers");
    let doc = &session.active().unwrap().doc;
    assert!(!doc.layer(leaving).unwrap().locks.any());
}
