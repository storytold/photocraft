//! Relink to File honours the new file's resolution, as Place does (#31754).

use std::path::Path;

use photocraft_geom::{Rect, Size};

use super::*;

const RELINK: &str = "layer.smartObjects.relinkToFile";

fn doc_session(w: u32, h: u32, ppi: f64) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h, "resolution": ppi, "depth": 8})).unwrap();
    s
}

/// Writes an opaque `w` × `h` image at `ppi` to `path` and checks it reads back at that resolution.
fn write_image(path: &Path, w: u32, h: u32, ppi: f64, color: [f32; 4]) {
    let mut doc = Document::new("art", Size::new(w, h), ColorMode::Rgb, SampleType::U8);
    doc.resolution_dpi = ppi as f32;
    let mut layer = Layer::raster("Pixels", doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(Rect::from_size(Size::new(w, h)), &color);
    doc.layers.push(layer);
    let name = path.file_name().unwrap().to_str().unwrap();
    let bytes = photocraft_io::export(&doc, name, &photocraft_io::ExportOptions::default()).unwrap().bytes;
    let back = photocraft_io::import(name, &bytes).unwrap().document;
    assert_eq!((back.size.width, back.size.height, f64::from(back.resolution_dpi)), (w, h, ppi), "{name} keeps its size and resolution");
    std::fs::write(path, bytes).unwrap();
}

fn placed_size(s: &Session, id: LayerId) -> (f64, f64) {
    let doc = &s.active().unwrap().doc;
    let layer = doc.layer(id).unwrap();
    let (_, quad) = super::super::placed_box(doc, layer).unwrap();
    let width = ((quad[1][0] - quad[0][0]).powi(2) + (quad[1][1] - quad[0][1]).powi(2)).sqrt();
    let height = ((quad[3][0] - quad[0][0]).powi(2) + (quad[3][1] - quad[0][1]).powi(2)).sqrt();
    (width, height)
}

fn rendered_size(s: &Session, id: LayerId) -> (u32, u32) {
    let bounds = smart(&s.active().unwrap().doc, id).unwrap().cache.as_ref().unwrap().content_bounds();
    (bounds.width(), bounds.height())
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

#[test]
fn relink_to_higher_resolution_scales_layer_to_physical_size() {
    let dir = tempfile::tempdir().unwrap();
    let old_72 = dir.path().join("old_72.png");
    let new_300 = dir.path().join("new_300.png");
    write_image(&old_72, 100, 60, 72.0, [1.0, 0.0, 0.0, 1.0]);
    write_image(&new_300, 100, 60, 300.0, [0.0, 0.0, 1.0, 1.0]);

    for linked in [true, false] {
        let mut s = doc_session(400, 300, 72.0);
        let id = if linked {
            let r = s.execute("file.placeLinked", json!({"path": old_72})).unwrap();
            LayerId(r["layer"].as_u64().unwrap())
        } else {
            let r = s.execute("layer.new.layer", json!({"name": "Art"})).unwrap();
            let id = LayerId(r["layer"].as_u64().unwrap());
            s.edit("Fill", |doc, _| {
                doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::new(150, 120, 250, 180), &[1.0, 0.0, 0.0, 1.0]);
                Ok(())
            })
            .unwrap();
            let r = s.execute("layer.smartObjects.convertToSmartObject", json!({"layer": id.0})).unwrap();
            LayerId(r["layer"].as_u64().unwrap())
        };

        assert_eq!(rendered_size(&s, id), (100, 60));
        s.execute(RELINK, json!({"layer": id.0, "path": new_300})).unwrap();

        let (pw, ph) = placed_size(&s, id);
        assert!(close(pw, 24.0) && close(ph, 14.4), "linked={linked}: placed {pw}×{ph}");
        let (rw, rh) = rendered_size(&s, id);
        assert!(rw.abs_diff(24) <= 2 && rh.abs_diff(14) <= 2, "linked={linked}: rendered {rw}×{rh}");
    }
}

#[test]
fn relink_from_higher_resolution_to_document_resolution_restores_pixel_size() {
    let dir = tempfile::tempdir().unwrap();
    let src_300 = dir.path().join("src_300.png");
    let src_72 = dir.path().join("src_72.png");
    write_image(&src_300, 100, 60, 300.0, [1.0, 0.0, 0.0, 1.0]);
    write_image(&src_72, 80, 80, 72.0, [0.0, 1.0, 0.0, 1.0]);

    let mut s = doc_session(400, 300, 72.0);
    let r = s.execute("file.placeLinked", json!({"path": src_300})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    let (pw, ph) = placed_size(&s, id);
    assert!(close(pw, 24.0) && close(ph, 14.4), "placed {pw}×{ph}");

    s.execute(RELINK, json!({"layer": id.0, "path": src_72})).unwrap();

    let (pw, ph) = placed_size(&s, id);
    assert!(close(pw, 80.0) && close(ph, 80.0), "relinked placed {pw}×{ph}");
    let (rw, rh) = rendered_size(&s, id);
    assert!(rw.abs_diff(80) <= 2 && rh.abs_diff(80) <= 2, "relinked rendered {rw}×{rh}");
}

#[test]
fn relink_preserves_user_scale_and_rotation_on_top_of_resolution_ratio() {
    let dir = tempfile::tempdir().unwrap();
    let src_300 = dir.path().join("src_300.png");
    let src_72 = dir.path().join("src_72.png");
    write_image(&src_300, 100, 60, 300.0, [1.0, 0.0, 0.0, 1.0]);
    write_image(&src_72, 80, 80, 72.0, [0.0, 1.0, 0.0, 1.0]);

    let mut s = doc_session(400, 300, 72.0);
    let r = s.execute("file.placeLinked", json!({"path": src_300})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    // User doubles the layer's size and rotates it 90°: scale becomes 0.48.
    s.execute("edit.transform", json!({"layer": id.0, "scaleX": 200.0, "scaleY": 200.0, "rotate": 90.0})).unwrap();
    let before = smart(&s.active().unwrap().doc, id).unwrap().transform;
    assert!(close(before.m[0], 0.0) && close(before.m[1].abs(), 0.48), "before: {:?}", before.m);

    s.execute(RELINK, json!({"layer": id.0, "path": src_72})).unwrap();
    let after = smart(&s.active().unwrap().doc, id).unwrap().transform;
    assert!(close(after.m[0], 0.0) && close(after.m[1].abs(), 2.0), "after: {:?}", after.m);
    let (pw, ph) = placed_size(&s, id);
    assert!(close(pw, 160.0) && close(ph, 160.0), "placed {pw}×{ph}");
}

#[test]
fn relink_same_resolution_or_lower_than_document_keeps_transform() {
    let dir = tempfile::tempdir().unwrap();
    let a_72 = dir.path().join("a_72.png");
    let b_72 = dir.path().join("b_72.png");
    let c_36 = dir.path().join("c_36.png");
    write_image(&a_72, 100, 60, 72.0, [1.0, 0.0, 0.0, 1.0]);
    write_image(&b_72, 80, 80, 72.0, [0.0, 1.0, 0.0, 1.0]);
    write_image(&c_36, 80, 80, 36.0, [0.0, 0.0, 1.0, 1.0]);

    let mut s = doc_session(400, 300, 72.0);
    let r = s.execute("file.placeLinked", json!({"path": a_72})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    let before = smart(&s.active().unwrap().doc, id).unwrap().transform;

    s.execute(RELINK, json!({"layer": id.0, "path": b_72})).unwrap();
    assert_eq!(smart(&s.active().unwrap().doc, id).unwrap().transform, before);

    s.execute(RELINK, json!({"layer": id.0, "path": c_36})).unwrap();
    assert_eq!(smart(&s.active().unwrap().doc, id).unwrap().transform, before);
}

#[test]
fn relink_between_a_file_above_and_one_below_document_resolution_keeps_transform() {
    let dir = tempfile::tempdir().unwrap();
    let src_300 = dir.path().join("src_300.png");
    let src_36 = dir.path().join("src_36.png");
    write_image(&src_300, 100, 60, 300.0, [1.0, 0.0, 0.0, 1.0]);
    write_image(&src_36, 80, 80, 36.0, [0.0, 0.0, 1.0, 1.0]);

    let mut s = doc_session(400, 300, 72.0);
    let r = s.execute("file.placeLinked", json!({"path": src_300})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    let before = smart(&s.active().unwrap().doc, id).unwrap().transform;

    // 300 ppi to 36 ppi: the new file is below the document's resolution.
    s.execute(RELINK, json!({"layer": id.0, "path": src_36})).unwrap();
    assert_eq!(smart(&s.active().unwrap().doc, id).unwrap().transform, before);

    // 36 ppi back to 300 ppi: the old file is below the document's resolution.
    let before = smart(&s.active().unwrap().doc, id).unwrap().transform;
    s.execute(RELINK, json!({"layer": id.0, "path": src_300})).unwrap();
    assert_eq!(smart(&s.active().unwrap().doc, id).unwrap().transform, before);
}

#[test]
fn relink_with_missing_old_file_keeps_transform() {
    let dir = tempfile::tempdir().unwrap();
    let src_300 = dir.path().join("src_300.png");
    let src_72 = dir.path().join("src_72.png");
    write_image(&src_300, 100, 60, 300.0, [1.0, 0.0, 0.0, 1.0]);
    write_image(&src_72, 80, 80, 72.0, [0.0, 1.0, 0.0, 1.0]);

    let mut s = doc_session(400, 300, 72.0);
    let r = s.execute("file.placeLinked", json!({"path": src_300})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    let before = smart(&s.active().unwrap().doc, id).unwrap().transform;

    std::fs::remove_file(&src_300).unwrap();
    s.execute(RELINK, json!({"layer": id.0, "path": src_72})).unwrap();
    assert_eq!(smart(&s.active().unwrap().doc, id).unwrap().transform, before);
}

#[test]
fn relink_updates_shared_copies_and_undo_restores_in_one_step() {
    let dir = tempfile::tempdir().unwrap();
    let old_72 = dir.path().join("old_72.png");
    let new_300 = dir.path().join("new_300.png");
    write_image(&old_72, 100, 60, 72.0, [1.0, 0.0, 0.0, 1.0]);
    write_image(&new_300, 100, 60, 300.0, [0.0, 0.0, 1.0, 1.0]);

    let mut s = doc_session(400, 300, 72.0);
    let r = s.execute("file.placeLinked", json!({"path": old_72})).unwrap();
    let first = LayerId(r["layer"].as_u64().unwrap());
    let dup = s.execute("layer.duplicate", json!({"layer": first.0})).unwrap();
    let second = LayerId(dup["layer"].as_u64().unwrap());
    s.execute("edit.transform", json!({"layer": second.0, "scaleX": 200.0, "scaleY": 200.0})).unwrap();

    let first_before = smart(&s.active().unwrap().doc, first).unwrap().transform;
    let second_before = smart(&s.active().unwrap().doc, second).unwrap().transform;
    let steps = s.active().unwrap().history.past_len();

    s.execute(RELINK, json!({"layer": first.0, "path": new_300})).unwrap();

    let (fw, fh) = placed_size(&s, first);
    let (sw, sh) = placed_size(&s, second);
    assert!(close(fw, 24.0) && close(fh, 14.4), "first: {fw}×{fh}");
    assert!(close(sw, 48.0) && close(sh, 28.8), "second: {sw}×{sh}");
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Relink to File"));

    assert!(s.undo());
    assert_eq!(smart(&s.active().unwrap().doc, first).unwrap().transform, first_before);
    assert_eq!(smart(&s.active().unwrap().doc, second).unwrap().transform, second_before);
    assert_eq!(rendered_size(&s, first), (100, 60));
    assert_eq!(rendered_size(&s, second), (200, 120));
}

#[test]
fn relink_keeps_framed_copy_placement_while_scaling_unframed_shared_copy() {
    let dir = tempfile::tempdir().unwrap();
    let old_72 = dir.path().join("old_72.png");
    let new_300 = dir.path().join("new_300.png");
    write_image(&old_72, 100, 60, 72.0, [1.0, 0.0, 0.0, 1.0]);
    write_image(&new_300, 100, 60, 300.0, [0.0, 0.0, 1.0, 1.0]);

    let mut s = doc_session(400, 300, 72.0);
    let r = s.execute("file.placeLinked", json!({"path": old_72})).unwrap();
    let unframed = LayerId(r["layer"].as_u64().unwrap());
    let dup = s.execute("layer.duplicate", json!({"layer": unframed.0})).unwrap();
    let framed = LayerId(dup["layer"].as_u64().unwrap());
    let frame_res = s.execute("layer.new.frame", json!({"x": 150.0, "y": 120.0, "width": 100.0, "height": 60.0, "layer": framed.0})).unwrap();
    assert_eq!(frame_res["content"].as_u64(), Some(framed.0));
    {
        let doc = &s.active().unwrap().doc;
        assert!(crate::frame_cmds::frame_of(doc, framed).is_some(), "framed copy must be inside a frame");
        assert!(crate::frame_cmds::frame_of(doc, unframed).is_none(), "unframed copy must not be inside a frame");
    }

    let framed_before = smart(&s.active().unwrap().doc, framed).unwrap().transform;
    let unframed_before = smart(&s.active().unwrap().doc, unframed).unwrap().transform;

    for target in [unframed, framed] {
        s.execute(RELINK, json!({"layer": target.0, "path": new_300})).unwrap();

        assert_eq!(smart(&s.active().unwrap().doc, framed).unwrap().transform, framed_before);
        let (fw, fh) = placed_size(&s, framed);
        assert!(close(fw, 100.0) && close(fh, 60.0), "target={target:?}: framed placed {fw}×{fh}");

        let (uw, uh) = placed_size(&s, unframed);
        assert!(close(uw, 24.0) && close(uh, 14.4), "target={target:?}: unframed placed {uw}×{uh}");

        assert!(s.undo());
        assert_eq!(smart(&s.active().unwrap().doc, framed).unwrap().transform, framed_before);
        assert_eq!(smart(&s.active().unwrap().doc, unframed).unwrap().transform, unframed_before);
    }
}
