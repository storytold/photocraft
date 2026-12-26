use photocraft_doc::{LayerContent, Locks};
use serde_json::json;

#[test]
fn rasterizing_type_style_clears_full_locks_but_keeps_partial_locks() {
    let full = Locks { all: true, position: true, ..Locks::default() };
    let partial = Locks { position: true, ..Locks::default() };
    for (locks, locked_group, expected) in [(full, false, Locks::default()), (partial, false, partial), (full, true, full)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
        s.execute("type.create", json!({"text": "Hi", "x": 8, "y": 30, "size": 20})).unwrap();
        s.execute("layer.layerStyle.dropShadow", json!({"size": 2})).unwrap();
        let id = s.active().unwrap().active_layer.unwrap();
        if locked_group {
            s.execute("layer.new.groupFromLayers", json!({})).unwrap();
            s.execute("layer.lockLayers", json!({"all": true})).unwrap();
            s.execute("layer.select", json!({"layer": id.0})).unwrap();
        }
        s.edit("Lock type", |doc, _| {
            doc.layer_mut(id).unwrap().locks = locks;
            Ok(())
        })
        .unwrap();
        let before = s.active().unwrap().doc.clone();

        s.execute("layer.rasterize.layerStyle", json!({})).unwrap();
        let layer = s.active().unwrap().doc.layer(id).unwrap();
        assert!(matches!(layer.content, LayerContent::Raster(_)));
        assert_eq!(layer.locks, expected);
        assert!(s.undo());
        assert_eq!(s.active().unwrap().doc, before);
    }
}
