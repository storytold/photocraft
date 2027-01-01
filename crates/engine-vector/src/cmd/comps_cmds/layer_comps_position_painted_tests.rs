//! #30472: Applying a layer comp restores whole-pixel layer moves without shifting layers whose
//! pixel bounds changed from painting, filling, or pixel transforms.

use super::*;
use photocraft_doc::Layer;
use photocraft_doc::comps::position_bounds;
use photocraft_geom::Rect;

fn red_session() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 128, "height": 128, "background": "transparent"})).unwrap();
    let red = s
        .edit("Red", |doc, active| {
            let fmt = doc.pixel_format();
            let mut l = Layer::raster("Red", fmt);
            l.surface_mut().unwrap().fill_rect(Rect::new(20, 20, 100, 100), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
            let id = l.id;
            doc.layers.push(l);
            *active = Some(id);
            Ok(id)
        })
        .unwrap();
    (s, red)
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn red_bounds(s: &Session, id: LayerId) -> Rect {
    position_bounds(doc(s).layer(id).unwrap())
}

fn paint_corner(s: &mut Session, id: LayerId) {
    s.edit("Paint corner", |doc, _| {
        let fmt = doc.pixel_format();
        let blue = photocraft_raster::from_rgba(&fmt, [0.0, 0.0, 1.0, 1.0]);
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 10, 10), &blue);
        Ok(())
    })
    .unwrap();
}

#[test]
fn painting_after_comp_does_not_shift_layer_on_apply() {
    let (mut s, red) = red_session();
    let comp = s.execute("layerComp.new", json!({"name": "Comp C"})).unwrap()["comp"].clone();
    assert_eq!(red_bounds(&s, red), Rect::new(20, 20, 100, 100));

    // Paint a 10×10 blue square at (0, 0), expanding Red's content bounds to (0, 0)..(100, 100).
    paint_corner(&mut s, red);
    assert_eq!(red_bounds(&s, red), Rect::new(0, 0, 100, 100));

    // Applying Comp C must leave Red's pixels right where they are.
    s.execute("layerComp.apply", json!({"comp": comp})).unwrap();
    assert_eq!(red_bounds(&s, red), Rect::new(0, 0, 100, 100));
    let surf = doc(&s).layer(red).unwrap().surface().unwrap();
    assert!(surf.pixel(5, 5)[2] > 0.9 && surf.pixel(5, 5)[3] > 0.9, "painted square stayed at (0, 0)");
    assert!(surf.pixel(50, 50)[0] > 0.9 && surf.pixel(50, 50)[3] > 0.9, "original red stayed at (20, 20)..(100, 100)");
    assert!(surf.pixel(105, 105)[3] < 0.1, "layer was not shifted down-right");
}

#[test]
fn move_tool_still_restores_and_undo_and_last_state_return_moved_position() {
    let (mut s, red) = red_session();
    let comp = s.execute("layerComp.new", json!({"name": "Comp C"})).unwrap()["comp"].clone();

    // Move Red with the Move tool, then paint at (0, 0) as well.
    s.execute("layer.translate", json!({"layer": red.0, "dx": 15, "dy": -7})).unwrap();
    assert_eq!(red_bounds(&s, red), Rect::new(35, 13, 115, 93));
    paint_corner(&mut s, red);
    assert_eq!(red_bounds(&s, red), Rect::new(0, 0, 115, 93));

    // Applying Comp C undoes ONLY the (15, -7) move, not the paint at (0, 0).
    s.execute("layerComp.apply", json!({"comp": comp})).unwrap();
    assert_eq!(red_bounds(&s, red), Rect::new(-15, 7, 100, 100));

    // Last Document State brings back the moved + painted position.
    s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
    assert_eq!(red_bounds(&s, red), Rect::new(0, 0, 115, 93));

    // Undo restores the applied comp state, and another Undo returns to before the comp was applied.
    assert!(s.undo());
    assert_eq!(red_bounds(&s, red), Rect::new(-15, 7, 100, 100));
    assert!(s.undo());
    assert_eq!(red_bounds(&s, red), Rect::new(0, 0, 115, 93));
}

#[test]
fn pixel_transform_after_comp_is_not_undone_on_apply() {
    let (mut s, red) = red_session();
    let comp = s.execute("layerComp.new", json!({"name": "Comp C"})).unwrap()["comp"].clone();

    s.execute("edit.transform", json!({"scaleX": 50.0, "scaleY": 50.0})).unwrap();
    let after_transform = red_bounds(&s, red);
    assert_ne!(after_transform, Rect::new(20, 20, 100, 100), "transform changed bounds");

    s.execute("layerComp.apply", json!({"comp": comp})).unwrap();
    assert_eq!(red_bounds(&s, red), after_transform, "applying the comp did not shift or undo the transform");
}

#[test]
fn psd_and_tiff_roundtrip_restore_moved_layers_and_ignore_later_paint() {
    let (mut s, red) = red_session();
    s.execute("layerComp.new", json!({"name": "Comp C"})).unwrap();
    s.execute("layer.translate", json!({"layer": red.0, "dx": 12, "dy": -5})).unwrap();
    assert_eq!(red_bounds(&s, red), Rect::new(32, 15, 112, 95));

    for (name, opts) in [
        ("comps.psd", photocraft_io::ExportOptions::default()),
        ("comps.tif", photocraft_io::ExportOptions { tiff_layers: true, ..Default::default() }),
    ] {
        let bytes = photocraft_io::export(doc(&s), name, &opts).unwrap().bytes;
        let mut loaded = photocraft_io::import(name, &bytes).unwrap().document;
        let lid = loaded.layers.iter().find(|l| l.name == "Red").unwrap().id;
        assert_eq!(position_bounds(loaded.layer(lid).unwrap()), Rect::new(32, 15, 112, 95), "{name}");

        // Applying Comp C restores the moved layer to its recorded position.
        let mut restored = loaded.clone();
        let comp = restored.layer_comps[0].clone();
        apply_comp(&mut restored, &comp, false);
        assert_eq!(position_bounds(restored.layer(lid).unwrap()), Rect::new(20, 20, 100, 100), "{name}: moved layer restored");

        // Painting at (0, 0) after loading does not add an extra shift when applying Comp C.
        let fmt = loaded.pixel_format();
        let blue = photocraft_raster::from_rgba(&fmt, [0.0, 0.0, 1.0, 1.0]);
        loaded.layer_mut(lid).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 10, 10), &blue);
        let comp = loaded.layer_comps[0].clone();
        apply_comp(&mut loaded, &comp, false);
        assert_eq!(position_bounds(loaded.layer(lid).unwrap()), Rect::new(-12, 5, 100, 100), "{name}: only the move delta was applied");
    }
}

#[test]
fn pcraft_roundtrip_and_legacy_pcraft_restore_moved_layers_without_paint_shift() {
    // New .pcraft: paint after comp, save, reload, apply -> pixels stay in place.
    let (mut s, red) = red_session();
    s.execute("layerComp.new", json!({"name": "Comp C"})).unwrap();
    paint_corner(&mut s, red);
    let bytes = photocraft_format::save_to_bytes(doc(&s), &photocraft_format::SaveOptions::default()).unwrap();
    let mut loaded = photocraft_format::load_from_bytes(&bytes).unwrap();
    let lid = loaded.layers.iter().find(|l| l.name == "Red").unwrap().id;
    let comp = loaded.layer_comps[0].clone();
    apply_comp(&mut loaded, &comp, false);
    assert_eq!(position_bounds(loaded.layer(lid).unwrap()), Rect::new(0, 0, 100, 100));

    // Legacy .pcraft (saved without Layer::comp_position): move layer, clear comp_position before
    // saving to simulate an older file, reload, verify both restoring the move and painting after load.
    let (mut s2, red2) = red_session();
    s2.execute("layerComp.new", json!({"name": "Comp C"})).unwrap();
    s2.execute("layer.translate", json!({"layer": red2.0, "dx": 10, "dy": -4})).unwrap();
    let mut legacy_doc = doc(&s2).clone();
    for l in &mut legacy_doc.layers {
        l.comp_position = None;
    }
    let legacy_bytes = photocraft_format::save_to_bytes(&legacy_doc, &photocraft_format::SaveOptions::default()).unwrap();

    let mut restored = photocraft_format::load_from_bytes(&legacy_bytes).unwrap();
    let lid = restored.layers.iter().find(|l| l.name == "Red").unwrap().id;
    let comp = restored.layer_comps[0].clone();
    apply_comp(&mut restored, &comp, false);
    assert_eq!(position_bounds(restored.layer(lid).unwrap()), Rect::new(20, 20, 100, 100), "legacy .pcraft restores moved layer");

    let mut painted = photocraft_format::load_from_bytes(&legacy_bytes).unwrap();
    let lid = painted.layers.iter().find(|l| l.name == "Red").unwrap().id;
    let fmt = painted.pixel_format();
    let blue = photocraft_raster::from_rgba(&fmt, [0.0, 0.0, 1.0, 1.0]);
    painted.layer_mut(lid).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 10, 10), &blue);
    let comp = painted.layer_comps[0].clone();
    apply_comp(&mut painted, &comp, false);
    assert_eq!(position_bounds(painted.layer(lid).unwrap()), Rect::new(-10, 4, 100, 100), "legacy .pcraft ignores paint added after load");
}
