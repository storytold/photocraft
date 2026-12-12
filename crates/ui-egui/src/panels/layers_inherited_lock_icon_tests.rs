//! #18276: inherited locks are row state, separate from the layer's own lock buttons.

use craft::layers::ui::tree::{LayerInfo, LayerTree};
use photocraft_doc::{Layer, LayerId};
use serde_json::json;

use super::PhotoLayers;
use crate::PhotocraftApp;

struct Layers {
    outer: LayerId,
    inner: LayerId,
    child: LayerId,
    own_lock: LayerId,
    outside: LayerId,
}

fn fixture() -> (Box<PhotocraftApp>, Layers) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16, "background": "transparent"})).unwrap();
    let format = app.session.active().unwrap().doc.pixel_format();
    let child = Layer::raster("B1", format);
    let mut own_lock = Layer::raster("C1", format);
    own_lock.locks.pixels = true;
    let inner = Layer::group("Inner", vec![own_lock.clone()]);
    let mut outer = Layer::group("G2", vec![child.clone(), inner.clone()]);
    outer.locks.all = true;
    let outside = Layer::raster("Outside", format);
    let ids = Layers { outer: outer.id, inner: inner.id, child: child.id, own_lock: own_lock.id, outside: outside.id };
    app.session
        .edit("fixture", |doc, _| {
            doc.layers = vec![outside, outer].into();
            Ok(())
        })
        .unwrap();
    app.run("layer.select", json!({"layer": ids.child.0})).unwrap();
    (app, ids)
}

fn row(app: &PhotocraftApp, id: LayerId) -> LayerInfo {
    let st = app.session.active().unwrap();
    PhotoLayers::new(app, st, &Default::default(), false, None).info(&id)
}

#[test]
fn nested_layers_and_groups_report_inherited_locks_and_accessible_words() {
    let (app, ids) = fixture();
    for id in [ids.inner, ids.child, ids.own_lock] {
        let info = row(&app, id);
        assert!(info.inherited_lock, "{} inherits G2's lock", info.name);
        assert_eq!(info.description.as_deref(), Some("Locked by group"));
    }
    assert!(!row(&app, ids.child).locks.any(), "own lock buttons stay unset");
    assert!(row(&app, ids.own_lock).locks.pixels, "the own lock is retained beside inheritance");
    assert!(row(&app, ids.outer).locks.all);
    for id in [ids.outer, ids.outside] {
        let info = row(&app, id);
        assert!(!info.inherited_lock);
        assert!(info.description.is_none());
    }
    let st = app.session.active().unwrap();
    let properties = PhotoLayers::new(&app, st, &Default::default(), false, None).properties().unwrap();
    assert!(!properties.locks.any(), "the header keeps the child's own lock state");
}

#[test]
fn unlocking_the_group_clears_inheritance_and_keeps_the_childs_own_lock() {
    let (mut app, ids) = fixture();
    app.run("layer.select", json!({"layer": ids.outer.0})).unwrap();
    app.run("layer.lockLayers", json!({"all": false})).unwrap();
    for id in [ids.inner, ids.child, ids.own_lock] {
        let info = row(&app, id);
        assert!(!info.inherited_lock, "{} no longer inherits a lock", info.name);
        assert!(info.description.is_none());
    }
    assert!(row(&app, ids.own_lock).locks.pixels);
    assert!(!row(&app, ids.child).locks.any());
}

#[test]
fn a_group_created_inside_a_locked_group_inherits_its_row_lock() {
    let (mut app, _) = fixture();
    app.run("layer.new.groupFromLayers", json!({"name": "Group 1"})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    let info = row(&app, id);
    assert!(info.inherited_lock);
    assert!(!info.locks.any());
    assert_eq!(info.description.as_deref(), Some("Locked by group"));
}
