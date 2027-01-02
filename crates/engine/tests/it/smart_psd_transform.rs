//! Transforms of a PSD placed layer whose record stores another size (`Sz  `) than its contents
//! have in pixels (#27064): only the transform may move or resize the art the file shows.

use crate::smart_psd::{same_frame, session, shown, smart, with_stored_size_scaled};
use photocraft_doc::{Document, LayerContent, LayerId};
use photocraft_engine::Session;
use photocraft_engine::smart_cmds::{placed_box, refresh_layer};
use photocraft_geom::Rect;
use serde_json::{Value, json};
use std::cell::RefCell;

/// A document opened from a PSD whose placed layer stores `k` times its contents' pixel size. Each test thread
/// exports and imports one file (in memory) per stored size `k`; later calls get a clone of it.
fn opened(k: f64) -> (Session, u64) {
    thread_local!(static OPENED: RefCell<Vec<(f64, Document)>> = const { RefCell::new(Vec::new()) });
    let doc = OPENED.with_borrow_mut(|files| {
        let at = files.iter().position(|(stored, _)| *stored == k).unwrap_or_else(|| {
            files.push((k, placed_document(k)));
            files.len() - 1
        });
        files[at].1.clone()
    });
    let (id, _) = smart(&doc);
    let mut s = Session::new();
    s.add_document(doc, None);
    s.select_layer(LayerId(id)).unwrap();
    (s, id)
}

fn placed_document(k: f64) -> Document {
    let mut s = session(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap().0;
    s.execute("edit.transform", json!({"layer": id, "matrix": [0.5, 0, 0, 0.5, 20, 12]})).unwrap();
    photocraft_io::import("placed.psd", &with_stored_size_scaled(&s.active().unwrap().doc, k)).unwrap().document
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

/// The largest difference between two renders of smart object `id`, colours weighted by alpha.
fn difference(a: &Document, b: &Document, id: (u64, u64)) -> f32 {
    let cache = |d: &Document, id| match &d.layer(LayerId(id)).unwrap().content {
        LayerContent::Smart(sm) => sm.cache.clone().unwrap(),
        _ => panic!("not a smart object"),
    };
    let (ca, cb) = (cache(a, id.0), cache(b, id.1));
    let r = ca.content_bounds().union(&cb.content_bounds());
    let (pa, pb) = (ca.read_region(r), cb.read_region(r));
    let n = ca.format().channels();
    pa.chunks_exact(n).zip(pb.chunks_exact(n)).flat_map(|(p, q)| (0..n - 1).map(move |c| (p[c] * p[n - 1] - q[c] * q[n - 1]).abs())).fold(0.0, f32::max)
}

fn quad(d: &Document, id: u64) -> [[f64; 2]; 4] {
    placed_box(d, d.layer(LayerId(id)).unwrap()).expect("a placed box").1
}

fn close(a: [[f64; 2]; 4], b: [[f64; 2]; 4]) -> bool {
    a.iter().flatten().zip(b.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-6)
}

#[test]
fn a_move_keeps_the_size_of_a_layer_stored_at_another_size() {
    for k in [0.5, 2.0] {
        let (mut s, id) = opened(k);
        let before = shown(doc(&s), id);
        s.execute("edit.transform", json!({"dx": 10, "dy": 0})).unwrap();
        let after = shown(doc(&s), id);
        assert!(same_frame(after, before.translate(10, 0)), "stored at {k}: {before:?} moved to {after:?}");
    }
}

#[test]
fn the_box_opens_around_the_art_the_file_shows() {
    for k in [0.5, 2.0] {
        let (s, id) = opened(k);
        let (art, q) = (shown(doc(&s), id), quad(doc(&s), id));
        let framed = Rect::new(q[0][0].floor() as i32, q[0][1].floor() as i32, q[2][0].ceil() as i32, q[2][1].ceil() as i32);
        let (twin, tid) = opened(1.0);
        assert_eq!(framed.intersect(&art), art, "stored at {k}: the art {art:?} is inside its box {q:?}");
        assert!(close(q, quad(doc(&twin), tid)), "stored at {k}: the box is the one of the same art stored at its own size");
    }
}

#[test]
fn every_transform_of_one_layer_acts_as_on_a_layer_stored_at_its_own_size() {
    transforms_act_as_on_a_twin("alone");
}

#[test]
fn every_transform_of_its_group_acts_as_on_a_layer_stored_at_its_own_size() {
    transforms_act_as_on_a_twin("group");
}

#[test]
fn every_transform_of_several_layers_acts_as_on_a_layer_stored_at_its_own_size() {
    transforms_act_as_on_a_twin("several");
}

/// Each transform gives the pixels and the box it gives on the same art stored at its own size, for the
/// layer by itself, in a group that is transformed, and among several layers; a save and reopen keeps it there.
fn transforms_act_as_on_a_twin(inside: &str) {
    let distort = json!({"rect": [20, 12, 60, 40], "quad": [[22, 10], [70, 16], [64, 46], [16, 38]]});
    let cases: [(&str, Value); 6] = [
        ("edit.transform", json!({"dx": 7, "dy": 3})),
        ("edit.transform", json!({"scaleX": 150, "scaleY": 80})),
        ("edit.transform", json!({"rotate": 30})),
        ("edit.transform", distort),
        ("edit.transform.flipHorizontal", json!({})),
        ("edit.transform.rotate90Cw", json!({})),
    ];
    // The two stored sizes, smaller and larger than the contents, take turns.
    for (i, (command, params)) in cases.iter().enumerate() {
        let k = [0.5, 2.0][(i + usize::from(inside == "group")) % 2];
        let run = |k: f64| {
            let (mut s, id) = opened(k);
            match inside {
                "group" => {
                    s.execute("layer.groupLayers", json!({})).unwrap();
                }
                "several" => {
                    s.execute("layer.duplicate", json!({"layer": id})).unwrap();
                    s.execute("select.allLayers", json!({})).unwrap();
                }
                _ => {}
            }
            s.execute(command, params.clone()).unwrap();
            (s, id)
        };
        let (twin, tid) = run(1.0);
        let what = format!("{command} {params} {inside}, stored at {k}");
        let (s, id) = run(k);
        assert!(same_frame(shown(doc(&s), id), shown(doc(&twin), tid)), "{what}: {:?} vs {:?}", shown(doc(&s), id), shown(doc(&twin), tid));
        assert!(difference(doc(&s), doc(&twin), (id, tid)) < 0.02, "{what}: other pixels");
        assert!(close(quad(doc(&s), id), quad(doc(&twin), tid)), "{what}: another box");
        if inside == "alone" {
            let out = photocraft_io::export(doc(&s), "psd", &Default::default()).unwrap();
            let back = photocraft_io::import("again.psd", &out.bytes).unwrap().document;
            let (bid, _) = smart(&back);
            let mut l = back.layer(LayerId(bid)).unwrap().clone();
            assert!(refresh_layer(&back, &mut l).unwrap());
            let LayerContent::Smart(sm) = &l.content else { panic!("smart") };
            let drawn = sm.cache.as_ref().unwrap().content_bounds();
            let want = shown(doc(&s), id);
            assert!(same_frame(shown(&back, bid), want) && same_frame(drawn, want), "{what}: reopened at {drawn:?}, saved at {want:?}");
        }
    }
}

/// Everything that draws the layer again from its contents keeps it where the file showed it, twice in a row too.
#[test]
fn drawing_the_contents_again_keeps_the_frame() {
    for k in [0.5, 2.0] {
        let (mut s, id) = opened(k);
        let before = shown(doc(&s), id);
        s.execute("image.adjustments.invert", json!({})).unwrap();
        assert!(same_frame(shown(doc(&s), id), before), "stored at {k}: a smart filter");
        s.execute("edit.transform", json!({"dx": 5, "dy": 0})).unwrap();
        s.execute("edit.transform", json!({"dx": -5, "dy": 0})).unwrap();
        assert!(same_frame(shown(doc(&s), id), before), "stored at {k}: moved there and back");
    }
}

/// The record of a layer stored at its contents' own size stays the file's.
#[test]
fn a_layer_stored_at_its_own_size_keeps_its_record() {
    let (mut s, id) = opened(1.0);
    let before = smart(doc(&s)).1;
    s.execute("edit.transform", json!({"dx": 10, "dy": 0})).unwrap();
    let after = smart(doc(&s)).1;
    assert_eq!(after.psd_raw, before.psd_raw);
    assert_eq!(after.transform.m[..4], before.transform.m[..4], "layer {id}");
}

/// Reset Transforms goes to the contents' own pixel size, also where the stored size made the placement
/// read as 100 % already.
#[test]
fn reset_transforms_goes_to_the_contents_pixel_size() {
    let (mut s, id) = opened(0.5);
    let before = shown(doc(&s), id);
    s.execute("layer.smartObjects.resetTransform", json!({"layer": id})).unwrap();
    let after = shown(doc(&s), id);
    assert!((after.width() as i32 - 2 * before.width() as i32).abs() <= 2, "{before:?} became {after:?}, twice as large");
}

/// A mesh warp bends the layer as it bends the same art stored at its own size: the mesh spans the contents.
#[test]
fn a_mesh_warp_acts_as_on_a_layer_stored_at_its_own_size() {
    let run = |k: f64| {
        let (mut s, id) = opened(k);
        let q = quad(doc(&s), id);
        let (w, h) = (q[2][0] - q[0][0], q[2][1] - q[0][1]);
        let points: Vec<[f64; 2]> = (0..16)
            .map(|i| {
                let (u, v) = (f64::from(i % 4) / 3.0, f64::from(i / 4) / 3.0);
                let bend = if i % 4 == 1 || i % 4 == 2 { 6.0 } else { 0.0 };
                [q[0][0] + u * w, q[0][1] + v * h + bend]
            })
            .collect();
        s.execute("edit.transform.warp", json!({"layer": id, "style": "custom", "mesh": {"us": [0, 1], "vs": [0, 1], "points": points}})).unwrap();
        (s, id)
    };
    let (twin, tid) = run(1.0);
    for k in [0.5, 2.0] {
        let (s, id) = run(k);
        assert!(same_frame(shown(doc(&s), id), shown(doc(&twin), tid)), "stored at {k}: {:?} vs {:?}", shown(doc(&s), id), shown(doc(&twin), tid));
        assert!(difference(doc(&s), doc(&twin), (id, tid)) < 0.02, "stored at {k}: other pixels");
    }
}

/// A frame's fit commands place the image as they place the same art stored at its own size.
#[test]
fn a_frame_fits_the_image_as_one_stored_at_its_own_size() {
    for (mode, k) in [("contentToFrame", 0.5), ("frameToContent", 2.0), ("centerContent", 0.5)] {
        let run = |k: f64| {
            let (mut s, id) = opened(k);
            let made = s.execute("layer.new.frame", json!({"x": 8, "y": 4, "width": 40, "height": 50})).unwrap();
            let frame = made["layer"].as_u64().unwrap();
            // As a file opens it: the placed layer in the frame, not drawn again yet.
            s.edit("Framed image", |doc, _| {
                let image = doc.remove(LayerId(id)).unwrap();
                *doc.layer_mut(LayerId(frame)).unwrap().children_mut().unwrap() = vec![image];
                Ok(())
            })
            .unwrap();
            s.execute("layer.frame.fit", json!({"layer": frame, "mode": mode})).unwrap();
            let art = shown(doc(&s), id);
            (art, doc(&s).layer(LayerId(frame)).unwrap().frame.as_ref().unwrap().transform.m)
        };
        let (art, frame) = run(1.0);
        let (got, got_frame) = run(k);
        assert!(same_frame(got, art), "{mode}, stored at {k}: {got:?} vs {art:?}");
        assert!(got_frame.iter().zip(&frame).all(|(a, b)| (a - b).abs() < 1e-6), "{mode}, stored at {k}: frame {got_frame:?} vs {frame:?}");
    }
}

/// Update All Modified Content redraws contents stored in the PSD where the file showed them.
#[test]
fn updating_modified_content_keeps_the_frame() {
    for k in [0.5, 2.0] {
        let (mut s, id) = opened(k);
        let (before, was) = (shown(doc(&s), id), quad(doc(&s), id));
        for time in ["once", "twice"] {
            let updated = s.execute("layer.smartObjects.updateAllModifiedContent", json!({})).unwrap();
            assert_eq!(updated["updated"], json!([id]));
            assert!(same_frame(shown(doc(&s), id), before), "{time}, stored at {k}: {before:?} became {:?}", shown(doc(&s), id));
            assert!(close(quad(doc(&s), id), was), "{time}, stored at {k}: another box");
        }
    }
}

/// Saving edited SVG contents back keeps the layer's frame.
#[test]
fn updating_svg_contents_keeps_the_frame() {
    let svg =
        |colour: &str| format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="{colour}"/></svg>"##);
    for k in [0.5, 1.0, 2.0] {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 200, "height": 120})).unwrap();
        photocraft_engine::file_cmds::place_bytes(&mut s, "logo.svg", svg("#ff0000").into_bytes(), None, &json!({"scale": 200})).unwrap();
        let opened = photocraft_io::import("placed.psd", &with_stored_size_scaled(doc(&s), k)).unwrap().document;
        let (id, _) = smart(&opened);
        let mut s = Session::new();
        s.add_document(opened, None);
        s.select_layer(LayerId(id)).unwrap();
        let before = shown(doc(&s), id);
        let out = s.execute("layer.smartObjects.exportSvg", json!({"layer": id})).unwrap();
        let edited =
            json!({"layer": id, "svg": svg("#0000ff"), "document": out["document"], "fingerprint": out["fingerprint"], "contentsId": out["contentsId"]});
        let updated = s.execute("layer.smartObjects.updateSvg", edited).unwrap();
        assert_eq!(updated["updated"], true);
        assert!(same_frame(shown(doc(&s), id), before), "stored at {k}: {before:?} became {:?}", shown(doc(&s), id));
    }
}

/// A redraw that fails leaves the layer as it was: its placement and record belong to the pixels it keeps.
#[test]
fn a_failed_redraw_leaves_the_layer_alone() {
    let (mut s, id) = opened(0.5);
    s.edit("Unusable filter", |doc, _| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(LayerId(id)).unwrap().content else { panic!("smart") };
        sm.smart_filters.push(photocraft_doc::SmartFilter {
            command: "filter.blur.shapeBlur".into(),
            params: json!({"shapeName": "Missing"}),
            blend: photocraft_doc::BlendMode::Normal,
            opacity: 1.0,
            visible: true,
        });
        Ok(())
    })
    .unwrap();
    let mut layer = doc(&s).layer(LayerId(id)).unwrap().clone();
    let before = smart(doc(&s)).1;
    assert!(refresh_layer(doc(&s), &mut layer).is_err(), "the filter has no shape to blur with");
    let LayerContent::Smart(after) = &layer.content else { panic!("smart") };
    assert_eq!(after.transform, before.transform);
    assert_eq!(after.psd_raw, before.psd_raw);
}

/// An imported Puppet Warp mesh on layer `id`, made for the placement the layer has now.
fn with_puppet_mesh(s: &mut Session, id: u64) {
    s.edit("Imported puppet mesh", |doc, _| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(LayerId(id)).unwrap().content else { panic!("smart") };
        let pins = json!([{"src": [30, 25], "dst": [36, 29]}]);
        let verts = [[8.0, 8.0], [62.0, 8.0], [62.0, 42.0], [8.0, 42.0]];
        let mesh = json!({"pins": pins, "verts": verts, "deformed": verts, "tris": [[0, 1, 2], [0, 2, 3]], "placement": sm.placement_json()});
        sm.smart_filters.push(photocraft_doc::SmartFilter {
            command: "layer.smartObjects.puppetWarp".into(),
            params: json!({"pins": pins, "interpolation": "bilinear", "mesh": mesh}),
            blend: photocraft_doc::BlendMode::Normal,
            opacity: 1.0,
            visible: true,
        });
        Ok(())
    })
    .unwrap();
}

/// A redraw that only restates the placement in the contents' pixels leaves an imported Puppet Warp
/// mesh in force: the art lands where it did, so the mesh (document pixels) still fits.
#[test]
fn restating_the_placement_keeps_an_imported_puppet_mesh() {
    for k in [0.5, 2.0] {
        let (mut s, id) = opened(k);
        with_puppet_mesh(&mut s, id);
        let mut layer = doc(&s).layer(LayerId(id)).unwrap().clone();
        let LayerContent::Smart(before) = &layer.content else { panic!("smart") };
        let was = before.placement_json();
        assert!(refresh_layer(doc(&s), &mut layer).unwrap(), "stored at {k}: redrawn");
        let LayerContent::Smart(after) = &layer.content else { panic!("smart") };
        assert_ne!(after.placement_json(), was, "stored at {k}: the placement was restated");
        assert_eq!(after.smart_filters[0].params["mesh"]["placement"], after.placement_json(), "stored at {k}: the mesh follows the restated placement");
        // The retained mesh is the one drawn: it is kept, readable and accepted by the warp.
        let kept = photocraft_engine::commands::distort_cmds::placed_puppet_params("layer.smartObjects.puppetWarp", &after.smart_filters[0].params, after);
        let (mesh, deformed) =
            photocraft_engine::commands::distort_cmds::stored_puppet_mesh(&kept).unwrap_or_else(|| panic!("stored at {k}: the mesh is kept"));
        let art = after.cache.as_ref().expect("rendered");
        let drawn = photocraft_algo::puppet::warp_with_mesh(art, art.content_bounds(), &mesh, &deformed, photocraft_algo::transform::Interp::Bilinear);
        assert!(drawn.is_some(), "stored at {k}: the mesh is drawable");
    }
}

/// A scale by the ratio of the two sizes gives the placement, in pixels, the numbers the mesh was made
/// for in the stored size: the mesh is for the smaller art all the same, and is not drawn.
#[test]
fn a_scale_by_the_size_ratio_does_not_revive_an_imported_puppet_mesh() {
    for k in [0.5, 2.0] {
        let (mut s, id) = opened(k);
        s.edit("At the origin", |doc, _| {
            let LayerContent::Smart(sm) = &mut doc.layer_mut(LayerId(id)).unwrap().content else { panic!("smart") };
            sm.transform.m[4..].fill(0.0);
            Ok(())
        })
        .unwrap();
        with_puppet_mesh(&mut s, id);
        let placement = smart(doc(&s)).1.placement_json();
        s.execute("edit.transform", json!({"layer": id, "matrix": [1.0 / k, 0, 0, 1.0 / k, 0, 0]})).unwrap();
        let after = smart(doc(&s)).1;
        assert_eq!(after.placement_json(), placement, "stored at {k}: the same numbers, in other units");
        let params = photocraft_engine::commands::distort_cmds::placed_puppet_params("layer.smartObjects.puppetWarp", &after.smart_filters[0].params, &after);
        assert!(params.get("mesh").is_none(), "stored at {k}: the mesh is not drawn");
    }
}

/// New Smart Object via Copy restates the copy's placement too: its mesh follows, as the original's would.
#[test]
fn a_copy_keeps_an_imported_puppet_mesh() {
    let (mut s, id) = opened(0.5);
    with_puppet_mesh(&mut s, id);
    s.execute("layer.smartObjects.newSmartObjectViaCopy", json!({"layer": id})).unwrap();
    let copy = s.active().unwrap().active_layer.unwrap();
    assert_ne!(copy.0, id);
    let LayerContent::Smart(sm) = &doc(&s).layer(copy).unwrap().content else { panic!("smart") };
    assert_eq!(sm.smart_filters[0].params["mesh"]["placement"], sm.placement_json());
}

/// Every way that only restates the placement in the contents' pixels leaves an imported Puppet Warp
/// mesh in force: the art lands where it did, so the mesh (document pixels) still fits and is drawn.
#[test]
fn a_restated_layer_is_drawn_through_its_imported_puppet_mesh() {
    for (way, k) in [("redraw", 0.5), ("replace", 2.0), ("save contents", 0.5)] {
        let (mut s, id) = opened(k);
        let art = shown(doc(&s), id);
        s.edit("Imported puppet mesh", |doc, _| {
            let LayerContent::Smart(sm) = &mut doc.layer_mut(LayerId(id)).unwrap().content else { panic!("smart") };
            // The stored mesh moves the art by (20, 10); its pins, were they solved again, by (6, 4).
            let pins = json!([{"src": [30, 25], "dst": [36, 29]}]);
            let verts = [[0.0, 0.0], [80.0, 0.0], [80.0, 60.0], [0.0, 60.0]];
            let deformed = verts.map(|[x, y]| [x + 20.0, y + 10.0]);
            let mesh = json!({"pins": pins, "verts": verts, "deformed": deformed, "tris": [[0, 1, 2], [0, 2, 3]], "placement": sm.placement_json()});
            sm.smart_filters.push(photocraft_doc::SmartFilter {
                command: "layer.smartObjects.puppetWarp".into(),
                params: json!({"pins": pins, "interpolation": "bilinear", "mesh": mesh}),
                blend: photocraft_doc::BlendMode::Normal,
                opacity: 1.0,
                visible: true,
            });
            Ok(())
        })
        .unwrap();
        let was = smart(doc(&s)).1.placement_json();
        match way {
            "redraw" => {
                s.edit("Redraw", |doc, _| {
                    let mut layer = doc.layer(LayerId(id)).unwrap().clone();
                    refresh_layer(doc, &mut layer)?;
                    *doc.layer_mut(LayerId(id)).unwrap() = layer;
                    Ok(())
                })
                .unwrap();
            }
            "replace" => {
                let (name, bytes) = photocraft_engine::smart_cmds::contents_of(doc(&s), LayerId(id)).unwrap();
                photocraft_engine::smart_cmds::replace_contents_bytes(&mut s, LayerId(id), &name, bytes.to_vec()).unwrap();
            }
            _ => {
                s.execute("layer.smartObjects.editContents", json!({"layer": id})).unwrap();
                s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
            }
        }
        // Edit Contents leaves the contents' document in front.
        let doc = &s.documents().iter().find(|d| d.doc.layer(LayerId(id)).is_some()).expect("the parent").doc;
        let LayerContent::Smart(after) = &doc.layer(LayerId(id)).unwrap().content else { panic!("smart") };
        assert_ne!(after.placement_json(), was, "{way}, stored at {k}: the placement was restated");
        let got = shown(doc, id);
        assert!(same_frame(got, art.translate(20, 10)), "{way}, stored at {k}: the stored mesh is drawn: {art:?} became {got:?}");
    }
}
