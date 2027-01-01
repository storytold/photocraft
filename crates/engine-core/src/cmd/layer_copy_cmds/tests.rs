use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Document, LayerContent, LayerId};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

/// Document 0 (`w`×`h`, `depth`) with a red 10×10 square at (4, 6) on layer "paint" above the
/// Background, and document 1 (60×50, 8-bit RGB). Document 0 is active.
fn two_docs(w: u32, h: u32, depth: u32) -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h, "depth": depth})).unwrap();
    let paint = LayerId(s.execute("layer.new.layer", json!({"name": "paint"})).unwrap()["layer"].as_u64().unwrap());
    // Painted directly: Fill is engine-paint's, which these engine-core tests don't run.
    s.edit("Paint", |doc, _| {
        let surf = crate::pixels_mut(doc.layer_mut(paint).unwrap())?;
        for y in 6..16 {
            for x in 4..14 {
                surf.write_pixel(x, y, &[1.0, 0.0, 0.0, 1.0]);
            }
        }
        Ok(())
    })
    .unwrap();
    s.execute("file.new", json!({"width": 60, "height": 50})).unwrap();
    s.set_active(0);
    (s, paint)
}

fn doc(s: &Session, i: usize) -> &Document {
    &s.documents()[i].doc
}

fn bounds(s: &Session, i: usize, id: LayerId) -> Rect {
    crate::layer_multi_cmds::layer_bounds(doc(s, i).layer(id).unwrap()).unwrap()
}

fn copied(r: &Value) -> LayerId {
    LayerId(r["layers"][0].as_u64().unwrap())
}

/// #34352: the source pixel lies outside its own board, so Duplicate Layer must centre it on the active board.
#[test]
fn a_centred_pixel_overlaps_the_active_artboard_on_both_axes() {
    for (width, height, x, y) in [(1, 1, 10, 10), (1, 5, 10, 11), (5, 1, 11, 10)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 200, "height": 200})).unwrap();
        s.execute("layer.new.artboard", json!({"rect": [100, 100, 50, 50]})).unwrap();
        let pixel = LayerId(s.execute("layer.new.layer", json!({"name": "Pixel"})).unwrap()["layer"].as_u64().unwrap());
        s.edit("Paint", |doc, _| {
            crate::pixels_mut(doc.layer_mut(pixel).unwrap())?.write_pixel(0, 0, &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
        s.execute("file.new", json!({"width": 50, "height": 50})).unwrap();
        let board = s.execute("layer.new.artboard", json!({"rect": [10, 10, width, height]})).unwrap();
        s.execute("layer.new.layer", json!({"name": "Inside"})).unwrap();
        s.set_active(0);
        let reply = s.execute("layer.copyToDocument", json!({"document": 1, "layers": [pixel.0], "centerOutside": true, "activate": false})).unwrap();
        let id = copied(&reply);
        assert_eq!(doc(&s, 1).artboard_of(id), Some(LayerId(board["layer"].as_u64().unwrap())));
        // On the longer axis the measured move still stops one pixel short of the centre (#27139).
        assert_eq!(bounds(&s, 1, id), Rect::from_xywh(x, y, 1, 1));
    }
}

#[test]
fn copying_linked_layers_does_not_join_an_unrelated_destination_group() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    let src_a = LayerId(s.execute("layer.new.layer", json!({"name": "Source A"})).unwrap()["layer"].as_u64().unwrap());
    let src_b = LayerId(s.execute("layer.new.layer", json!({"name": "Source B"})).unwrap()["layer"].as_u64().unwrap());
    s.edit("link source", |d, _| {
        d.layer_mut(src_a).unwrap().link_group = Some(1);
        d.layer_mut(src_b).unwrap().link_group = Some(1);
        Ok(())
    })
    .unwrap();

    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    let dst_a = LayerId(s.execute("layer.new.layer", json!({"name": "Destination A"})).unwrap()["layer"].as_u64().unwrap());
    let dst_b = LayerId(s.execute("layer.new.layer", json!({"name": "Destination B"})).unwrap()["layer"].as_u64().unwrap());
    s.edit("link destination", |d, _| {
        d.layer_mut(dst_a).unwrap().link_group = Some(1);
        d.layer_mut(dst_b).unwrap().link_group = Some(1);
        Ok(())
    })
    .unwrap();
    s.set_active(0);
    let result = s.execute("layer.copyToDocument", json!({"document": 1, "layers": [src_a.0, src_b.0]})).unwrap();
    let ids: Vec<LayerId> = result["layers"].as_array().unwrap().iter().map(|id| LayerId(id.as_u64().unwrap())).collect();
    assert_eq!(ids.len(), 2);
    let d = doc(&s, 1);
    assert_eq!(d.layer(dst_a).unwrap().link_group, Some(1));
    assert_eq!(d.layer(dst_b).unwrap().link_group, Some(1));
    let first_group = d.layer(ids[0]).unwrap().link_group;
    assert_eq!(first_group, d.layer(ids[1]).unwrap().link_group, "the copied pair stays linked");
    assert!(first_group.is_some());
    assert_ne!(first_group, Some(1), "copied links must not merge with existing ones");

    assert!(s.undo());
    assert!(doc(&s, 1).layer(ids[0]).is_none());
    assert!(s.redo());
    assert_eq!(doc(&s, 1).layer(ids[0]).unwrap().link_group, first_group);
}

#[test]
fn copied_link_groups_are_distinct_from_each_other_and_destination() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    let a = LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    let b = LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.edit("link independent source groups", |d, _| {
        d.layer_mut(a).unwrap().link_group = Some(1);
        d.layer_mut(b).unwrap().link_group = Some(2);
        Ok(())
    })
    .unwrap();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    s.set_active(0);
    let copied = s.execute("layer.copyToDocument", json!({"document": 1, "layers": [a.0, b.0]})).unwrap();
    let ids: Vec<LayerId> = copied["layers"].as_array().unwrap().iter().map(|id| LayerId(id.as_u64().unwrap())).collect();
    let first = doc(&s, 1).layer(ids[0]).unwrap().link_group;
    let second = doc(&s, 1).layer(ids[1]).unwrap().link_group;
    assert!(first.is_some() && second.is_some());
    assert_ne!(first, second);
}

/// #32895: Duplicate Layer (`centerOutside`) into a document whose active layer is a group puts the copies directly
/// above the group, not inside it. With a layer in the group active they still go inside, above that layer.
#[test]
fn duplicated_layers_land_above_an_active_group() {
    let names = |layers: &[photocraft_doc::Layer]| layers.iter().map(|l| l.name.clone()).collect::<Vec<_>>();
    for (inner_active, expanded) in [(false, true), (false, false), (true, true)] {
        let (mut s, paint) = two_docs(60, 50, 8);
        let top = s.execute("layer.new.layer", json!({"name": "top"})).unwrap()["layer"].as_u64().unwrap();
        s.set_active(1);
        let group = LayerId(s.execute("layer.new.group", json!({"name": "G"})).unwrap()["layer"].as_u64().unwrap());
        let inner = LayerId(s.execute("layer.new.layer", json!({"name": "In"})).unwrap()["layer"].as_u64().unwrap());
        s.edit("Expand", |d, active| {
            let Some(LayerContent::Group(g)) = d.layer_mut(group).map(|l| &mut l.content) else { panic!("not a group") };
            g.expanded = expanded;
            *active = Some(if inner_active { inner } else { group });
            Ok(())
        })
        .unwrap();
        s.set_active(0);
        s.execute("layer.copyToDocument", json!({"document": 1, "layers": [paint.0, top], "centerOutside": true, "activate": false})).unwrap();
        let (inside, outside) = (names(doc(&s, 1).layer(group).unwrap().children().unwrap()), names(&doc(&s, 1).layers));
        let case = format!("inner active {inner_active}, open {expanded}");
        if inner_active {
            assert_eq!((inside, outside.len()), (vec!["In".into(), "paint".into(), "top".into()], 2), "{case}");
        } else {
            assert_eq!(inside, ["In"], "{case}");
            assert_eq!(outside[1..], ["G", "paint", "top"], "{case}");
        }
    }
}

/// The type layer `id` of document `i`.
fn text(s: &Session, i: usize, id: LayerId) -> &photocraft_doc::TextLayer {
    match &doc(s, i).layer(id).unwrap().content {
        LayerContent::Text(t) => t,
        other => panic!("not type: {other:?}"),
    }
}

/// Bounds and summed alpha of a layer's rendered pixels.
fn ink(s: &Session, i: usize, id: LayerId) -> (Rect, f64) {
    let surf = doc(s, i).layer(id).unwrap().surface().unwrap();
    let b = surf.content_bounds();
    let a = surf.read_region(b).chunks(surf.channels()).map(|px| f64::from(*px.last().unwrap())).sum();
    (b, a)
}

/// Document 0 at `from` ppi with a 24 pt "H" (leading 30 pt, baseline shift 2 pt, first-line
/// indent 6 pt) and document 1 at `to` ppi; the type layer is selected in document 0.
fn type_docs(from: u32, to: u32) -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 200, "resolution": from})).unwrap();
    let t = LayerId(
        s.execute("type.create", json!({"text": "H", "size": 24, "leading": 30, "baselineShift": 2, "x": 128, "y": 100})).unwrap()["layer"].as_u64().unwrap(),
    );
    s.execute("type.setStyle", json!({"layer": t.0, "firstLineIndent": 6})).unwrap();
    s.execute("file.new", json!({"width": 400, "height": 200, "resolution": to})).unwrap();
    s.set_active(0);
    s.execute("layer.select", json!({"layer": t.0})).unwrap();
    (s, t)
}

/// #9684: an unlinked mask stays put when the layer moves, but a copy carries the whole layer, so an offset copy keeps
/// its masks where they were on the content.
#[test]
fn an_offset_copy_carries_unlinked_masks_with_the_content() {
    let (mut s, paint) = two_docs(40, 30, 8);
    s.execute("select.rect", json!({"x": 9, "y": 0, "width": 31, "height": 30})).unwrap();
    s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    s.execute("layer.layerMask.linked", json!({"linked": false})).unwrap();
    let square = json!({"subpaths": [{"closed": true, "knots": [[0, 8], [40, 8], [40, 30], [0, 30]]}]});
    s.execute("layer.vectorMask.add", json!({"path": square})).unwrap();
    s.execute("layer.vectorMask.linked", json!({"linked": false})).unwrap();
    let r = s.execute("layer.copyToDocument", json!({"document": 1, "layers": [paint.0], "offset": [20, 10]})).unwrap();
    let l = doc(&s, 1).layer(copied(&r)).unwrap();
    let mask = l.mask.as_ref().unwrap();
    let reveals = |x: i32, y: i32| mask.surface.read_region(Rect::new(x, y, x + 1, y + 1))[0] > 0.5;
    assert!(!reveals(28, 20) && reveals(29, 20), "the bitmap mask's edge moved from x 9 to 29");
    assert!(!mask.linked, "and it stays unlinked");
    let vm = l.vector_mask.as_ref().unwrap();
    assert_eq!(vm.path.control_bounds(), Some((20.0, 18.0, 60.0, 40.0)), "the vector mask moved with it");
    assert!(!vm.linked);
    let src = doc(&s, 0).layer(paint).unwrap();
    assert!(src.mask.as_ref().unwrap().surface.read_region(Rect::new(9, 20, 10, 21))[0] > 0.5, "the source is untouched");
}

/// A copy shows the same part of the layer as the source, with its layer and vector mask linked or not, however it gets
/// to its new place, on its own or inside a masked group. Copy takes a lone pixel layer's pixels only, so it is pasted
/// in a group.
#[test]
fn a_moved_copy_shows_what_the_source_shows() {
    for (grouped, way) in [(false, "offset"), (false, "centerOutside"), (true, "offset"), (true, "centerOutside"), (true, "paste")] {
        for linked in [true, false] {
            let label = format!("{way}, grouped {grouped}, linked {linked}");
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
            let paint = LayerId(s.execute("layer.new.layer", json!({"name": "paint"})).unwrap()["layer"].as_u64().unwrap());
            let mut id = paint;
            if grouped {
                id = LayerId(s.execute("layer.groupLayers", json!({"layer": paint.0})).unwrap()["layer"].as_u64().unwrap());
            }
            let path = json!({"subpaths": [{"closed": true, "knots": [[100, 70], [120, 70], [120, 90], [100, 90]]}]});
            s.execute("layer.vectorMask.add", json!({"layer": paint.0, "path": path})).unwrap();
            // A 10x10 square at 104,66 that the layer mask shows from x 109 and the vector mask from y 70.
            s.edit("Paint and mask", |doc, _| {
                let mask = |x0| {
                    let mut m = photocraft_doc::LayerMask::hide_all();
                    m.surface.fill_rect(Rect::new(x0, 60, 120, 90), &[1.0]);
                    m.linked = linked;
                    m
                };
                // An unlinked mask on a group still keeps a `centerOutside` copy where it is (#27230).
                if grouped && way != "centerOutside" {
                    doc.layer_mut(id).unwrap().mask = Some(mask(111));
                }
                let l = doc.layer_mut(paint).unwrap();
                l.mask = Some(mask(109));
                l.vector_mask.as_mut().unwrap().linked = linked;
                crate::pixels_mut(l)?.fill_rect(Rect::new(104, 66, 114, 76), &[1.0, 0.0, 0.0, 1.0]);
                Ok(())
            })
            .unwrap();
            s.execute("file.new", json!({"width": 60, "height": 50})).unwrap();
            s.set_active(0);
            s.execute("layer.select", json!({"layer": id.0})).unwrap();
            let copy = if way == "paste" {
                s.execute("edit.copy", json!({})).unwrap();
                s.set_active(1);
                LayerId(s.execute("edit.paste", json!({})).unwrap()["layer"].as_u64().unwrap())
            } else {
                let mut p = json!({"document": 1, "layers": [id.0]});
                p[way] = if way == "offset" { json!([-84, -46]) } else { json!(true) };
                copied(&s.execute("layer.copyToDocument", p).unwrap())
            };
            let leaf = |i: usize, id: LayerId| {
                let l = doc(&s, i).layer(id).unwrap();
                l.children().map_or(l, |c| &c[0])
            };
            let (from, to) = (leaf(0, id), leaf(1, copy));
            let (a, b) = (from.surface().unwrap().content_bounds(), to.surface().unwrap().content_bounds());
            assert_ne!((a.x0, a.y0), (b.x0, b.y0), "{label}: the copy moved");
            // Its surroundings too, so that nothing more shows either.
            let shown = |i: usize, r: Rect| photocraft_compose::render(doc(&s, i), Rect::new(r.x0 - 4, r.y0 - 4, r.x1 + 4, r.y1 + 4)).into_px();
            let source = shown(0, a);
            assert!(source.iter().any(|p| p != &source[0]), "{label}: part of the square shows");
            assert_eq!(source, shown(1, b), "{label}: the copy shows the same part");
            assert_eq!(to.mask.as_ref().unwrap().linked, linked, "{label}");
            assert_eq!(to.vector_mask.as_ref().unwrap().linked, linked, "{label}");
        }
    }
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-4 * b.abs().max(1.0)
}

/// Checks a copy of `src` (document 0) as `dst` (document 1) at `pt` points (the reference
/// application's rewritten size for 24 pt), then that an edit keeps that size and the pixels.
fn check_rewritten(s: &mut Session, src: LayerId, dst: LayerId, pt: f32, label: &str) {
    let k = pt / 24.0;
    let (from, to) = (text(s, 0, src), text(s, 1, dst));
    assert_eq!(to.transform, from.transform, "{label}: no compensating transform");
    assert!(close(to.size_pt, pt), "{label}: {} pt", to.size_pt);
    let run = &to.runs[0].style;
    assert!(close(run.size_pt, pt), "{label}: run {} pt", run.size_pt);
    assert!(close(run.leading_pt.unwrap(), 30.0 * k), "{label}: leading {:?}", run.leading_pt);
    assert!(close(run.baseline_shift_pt, 2.0 * k), "{label}: baseline shift {}", run.baseline_shift_pt);
    assert_eq!(run.tracking, from.runs[0].style.tracking, "{label}: tracking is in 1/1000 em");
    assert!(close(to.paragraphs[0].style.first_line_indent_pt, 6.0 * k), "{label}: indent {}", to.paragraphs[0].style.first_line_indent_pt);
    let (b0, a0) = ink(s, 0, src);
    assert_eq!(ink(s, 1, dst).0, b0, "{label}: the copy's pixels");
    // Re-laid out at the destination's resolution, the copy renders as the source does.
    s.execute("type.edit", json!({"layer": dst.0, "text": "M"})).unwrap();
    s.execute("type.edit", json!({"layer": dst.0, "text": "H"})).unwrap();
    assert!(close(text(s, 1, dst).size_pt, pt), "{label}: an edit keeps {} pt", text(s, 1, dst).size_pt);
    let (b1, a1) = ink(s, 1, dst);
    assert_eq!(b1, b0, "{label}: after an edit, {b1:?} vs {b0:?}");
    assert!((a1 - a0).abs() <= a0 * 0.005, "{label}: coverage {a1} vs {a0}");
}

/// #9560: a type layer copied between documents of different resolutions keeps its pixels and
/// takes the destination's point size, as in the reference application (measured: 24 pt from
/// 72 ppi is 5.76 pt at 300 ppi, from 300 ppi 100 pt at 72 ppi, with no transform; later edits
/// keep that size). It used to keep 24 pt and re-lay out about 4.2 times larger or smaller on
/// its next edit, and then kept 24 pt behind a compensating transform.
#[test]
fn copied_type_takes_the_destinations_point_size_and_keeps_its_pixels() {
    for (from, to, pt) in [(72, 300, 5.76), (300, 72, 100.0)] {
        let (mut s, t) = type_docs(from, to);
        let id = copied(&s.execute("layer.copyToDocument", json!({"document": 1})).unwrap());
        check_rewritten(&mut s, t, id, pt, &format!("copy {from}→{to}"));
    }
}

/// The same through Copy and Paste in Place of the whole type layer.
#[test]
fn pasted_type_takes_the_destinations_point_size_and_keeps_its_pixels() {
    for (from, to, pt) in [(72, 300, 5.76), (300, 72, 100.0)] {
        let (mut s, t) = type_docs(from, to);
        s.execute("edit.copy", json!({})).unwrap();
        s.set_active(1);
        let id = LayerId(s.execute("edit.pasteSpecial.pasteInPlace", json!({})).unwrap()["layer"].as_u64().unwrap());
        check_rewritten(&mut s, t, id, pt, &format!("paste {from}→{to}"));
    }
}

/// Paragraph text keeps its box (in pixels) and its wrapping: only the point sizes change.
#[test]
fn copied_paragraph_type_keeps_its_box() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 200, "resolution": 72})).unwrap();
    let t =
        LayerId(s.execute("type.create", json!({"text": "Hello wrapping world", "size": 24, "box": [20, 20, 120, 150]})).unwrap()["layer"].as_u64().unwrap());
    s.execute("file.new", json!({"width": 400, "height": 200, "resolution": 300})).unwrap();
    s.set_active(0);
    s.execute("layer.select", json!({"layer": t.0})).unwrap();
    let id = copied(&s.execute("layer.copyToDocument", json!({"document": 1})).unwrap());
    assert_eq!(text(&s, 1, id).shape, text(&s, 0, t).shape);
    assert!(close(text(&s, 1, id).size_pt, 5.76));
    let (b0, _) = ink(&s, 0, t);
    s.execute("type.edit", json!({"layer": id.0, "text": "Hello wrapping world"})).unwrap();
    assert_eq!(ink(&s, 1, id).0, b0, "the same lines after a re-layout");
}

/// Equal resolutions change nothing; one that isn't a positive number lays out at 72 ppi, so it
/// is treated as 72 rather than producing an infinite or zero size.
#[test]
fn retargeting_type_survives_bad_resolutions() {
    let mut d = Document::new("", photocraft_geom::Size::new(10, 10), ColorMode::Rgb, SampleType::U8);
    d.layers.push(photocraft_doc::Layer::new("t", LayerContent::Text(photocraft_doc::TextLayer { text: "H".into(), size_pt: 24.0, ..Default::default() })));
    let size = |d: &Document| match &d.layers[0].content {
        LayerContent::Text(t) => t.size_pt,
        _ => panic!("not type"),
    };
    d.resolution_dpi = 72.0;
    crate::canvas_geom::retarget_type_resolution(&mut d, 72.0);
    assert_eq!(size(&d), 24.0);
    for bad in [0.0, -5.0, f32::NAN, f32::INFINITY] {
        crate::canvas_geom::retarget_type_resolution(&mut d, bad);
        assert_eq!(size(&d), 24.0, "{bad}");
        d.resolution_dpi = bad;
        crate::canvas_geom::retarget_type_resolution(&mut d, 72.0);
        assert_eq!(size(&d), 24.0, "from {bad}");
    }
    // Absurd ratios stay finite and positive.
    d.resolution_dpi = f32::MAX;
    crate::canvas_geom::retarget_type_resolution(&mut d, f32::MIN_POSITIVE);
    assert!(size(&d).is_finite() && size(&d) > 0.0, "{}", size(&d));
    crate::canvas_geom::retarget_type_resolution(&mut d, f32::MAX);
    assert!(size(&d).is_finite() && size(&d) > 0.0, "{}", size(&d));
}

/// A copy started as a job lands the same layers, placement, pixels and history as one run inline.
#[test]
fn a_started_copy_runs_as_a_job_and_lands_like_the_inline_one() {
    let (mut inline, _) = two_docs(40, 30, 16);
    let want = inline.execute("layer.copyToDocument", json!({"document": 1})).unwrap();
    let (mut s, _) = two_docs(40, 30, 16);
    let id = match s.start("layer.copyToDocument", json!({"document": 1})).unwrap() {
        crate::jobs::Started::Job(id) => id,
        crate::jobs::Started::Done(v) => panic!("expected a background job, ran inline: {v}"),
    };
    let t = std::time::Instant::now();
    let event = loop {
        if let Some(e) = s.poll_jobs().into_iter().find(|e| e.id == id) {
            break e;
        }
        assert!(t.elapsed() < std::time::Duration::from_secs(60), "the copy job did not finish");
        std::thread::sleep(std::time::Duration::from_millis(2));
    };
    assert!(matches!(event.outcome, crate::jobs::JobOutcome::Done(_)), "{:?}", event.outcome);
    assert_eq!(s.active_index(), Some(1), "the destination becomes the active document");
    let (got, expected) = (doc(&s, 1), doc(&inline, 1));
    assert_eq!(got.layers.len(), expected.layers.len());
    let id = got.layers[1].id;
    assert_eq!(got.layers[1].name, "paint");
    assert_eq!(bounds(&s, 1, id), bounds(&inline, 1, copied(&want)), "placed as the inline copy is");
    let r = Rect::new(0, 0, 60, 50);
    assert_eq!(got.layers[1].surface().unwrap().read_region(r), expected.layers[1].surface().unwrap().read_region(r), "converted as the inline copy is");
    assert_eq!(s.active().unwrap().history.past_len(), inline.active().unwrap().history.past_len(), "one history step, as inline");
}

/// A copy converted for the destination as it was when the job began doesn't land after the
/// destination's mode changed meanwhile: it fails and leaves the destination as it is.
#[test]
fn a_copy_job_does_not_land_in_a_destination_whose_mode_changed_meanwhile() {
    let (mut s, _) = two_docs(40, 30, 8);
    let id = match s.start("layer.copyToDocument", json!({"document": 1})).unwrap() {
        crate::jobs::Started::Job(id) => id,
        crate::jobs::Started::Done(v) => panic!("expected a background job, ran inline: {v}"),
    };
    // The destination is only read by the job: it can still be edited while the copy runs.
    s.set_active(1);
    s.execute("image.mode.grayscale", json!({})).unwrap();
    let layers = doc(&s, 1).layers.len();
    let t = std::time::Instant::now();
    let event = loop {
        if let Some(e) = s.poll_jobs().into_iter().find(|e| e.id == id) {
            break e;
        }
        assert!(t.elapsed() < std::time::Duration::from_secs(60), "the copy job did not finish");
        std::thread::sleep(std::time::Duration::from_millis(2));
    };
    let crate::jobs::JobOutcome::Failed(why) = &event.outcome else { panic!("the copy landed: {:?}", event.outcome) };
    assert!(why.contains("changed while the layers were copied"), "{why}");
    assert_eq!(doc(&s, 1).layers.len(), layers, "nothing landed in the destination");
}

/// Starts `layer.copyToDocument` to document 1 as a job, runs `meanwhile` while it is running and
/// returns once it has landed.
fn copy_as_job_while(s: &mut Session, meanwhile: impl FnOnce(&mut Session)) -> crate::jobs::JobEvent {
    let id = match s.start("layer.copyToDocument", json!({"document": 1})).unwrap() {
        crate::jobs::Started::Job(id) => id,
        crate::jobs::Started::Done(v) => panic!("expected a background job, ran inline: {v}"),
    };
    meanwhile(s);
    let t = std::time::Instant::now();
    loop {
        if let Some(e) = s.poll_jobs().into_iter().find(|e| e.id == id) {
            return e;
        }
        assert!(t.elapsed() < std::time::Duration::from_secs(60), "the copy job did not finish");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

#[test]
fn an_incoming_layer_cannot_discard_a_move_in_the_destination_channel() {
    for background in [false, true] {
        let (mut s, _) = two_docs(40, 30, 16);
        s.set_active(1);
        s.edit("Paint the destination", |doc, active| {
            crate::pixels_mut(doc.layer_mut(active.unwrap()).unwrap())?.fill_rect(Rect::new(8, 8, 12, 12), &[0., 0., 0., 1.]);
            Ok(())
        })
        .unwrap();
        s.execute("select.rect", json!({"x":8,"y":8,"width":8,"height":8})).unwrap();
        let before = doc(&s, 1).clone();
        let steps = s.active().unwrap().history.past_len();
        let lift = |s: &mut Session| {
            s.set_active(1);
            s.execute("select.float", json!({"target":{"color":0},"dx":3})).unwrap();
        };
        let request = json!({"source":0,"document":1});
        if background {
            s.set_active(0);
            let event = copy_as_job_while(&mut s, lift);
            assert!(matches!(event.outcome,crate::jobs::JobOutcome::Failed(ref why) if why.contains("floating channel")), "{:?}", event.outcome);
        } else {
            lift(&mut s);
            assert!(s.execute("layer.copyToDocument", request.clone()).unwrap_err().to_string().contains("floating channel"));
        }
        let st = s.active().unwrap();
        assert_eq!(*st.doc, before);
        assert_eq!(st.history.past_len(), steps);
        let preview = crate::float_cmds::displayed(st, (0, 0)).unwrap();
        assert_ne!(preview.layers, before.layers);
        assert_eq!(s.execute("select.drop", json!({})).unwrap()["dropped"], true);
        assert_eq!(*doc(&s, 1), preview);
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
        s.execute("layer.copyToDocument", request).unwrap();
        assert_eq!(doc(&s, 1).layers.len(), before.layers.len() + 1);
    }
}

/// Type copied as a job takes the destination's resolution as it is when the copy lands, not as
/// it was when the job began: 24 pt from 72 ppi is 11.52 pt in a destination changed to 150 ppi.
#[test]
fn a_copy_job_takes_the_destinations_resolution_as_it_lands() {
    let (mut s, t) = type_docs(72, 300);
    let event = copy_as_job_while(&mut s, |s| {
        s.set_active(1);
        s.edit("Resolution", |doc, _| {
            doc.resolution_dpi = 150.0;
            Ok(())
        })
        .unwrap();
    });
    assert!(matches!(event.outcome, crate::jobs::JobOutcome::Done(_)), "{:?}", event.outcome);
    let id = doc(&s, 1).layers.last().unwrap().id;
    assert!(close(text(&s, 1, id).size_pt, 11.52), "{} pt", text(&s, 1, id).size_pt);
    assert!(close(text(&s, 1, id).runs[0].style.size_pt, 11.52), "run {} pt", text(&s, 1, id).runs[0].style.size_pt);
    assert_eq!(ink(&s, 1, id).0, ink(&s, 0, t).0, "the copy keeps its pixels");
}

/// A copy job's shapes are rendered for the destination as it is when they land: a shape beyond
/// the edge of a 60-pixel canvas that grew to 120 pixels meanwhile shows, rather than staying
/// clipped away until it is edited.
#[test]
fn a_copy_job_renders_its_shapes_for_the_destination_as_it_lands() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 120, "height": 50})).unwrap();
    s.execute("shape.create", json!({"kind": "rect", "rect": [70, 10, 20, 20], "fill": "#ff0000"})).unwrap();
    s.execute("file.new", json!({"width": 60, "height": 50})).unwrap();
    s.set_active(0);
    let event = copy_as_job_while(&mut s, |s| {
        s.set_active(1);
        s.edit("Canvas Size", |doc, _| {
            doc.size = photocraft_geom::Size::new(120, 50);
            Ok(())
        })
        .unwrap();
    });
    assert!(matches!(event.outcome, crate::jobs::JobOutcome::Done(_)), "{:?}", event.outcome);
    let LayerContent::Shape(sh) = &doc(&s, 1).layers.last().unwrap().content else { panic!("the copy is a shape") };
    let painted = photocraft_compose::bounds::content_bounds(sh.cache.as_ref().expect("a rendered shape"));
    assert!(!painted.is_empty() && painted.x0 >= 70 && painted.x1 <= 90, "the shape shows where it is: {painted:?}");
}

/// Review of #25214: a shape painted only with a pattern the destination does not hold yet is rendered again for a
/// canvas resized while the copy ran with that pattern, so it lands painted rather than clear.
#[test]
fn a_copy_job_renders_a_pattern_shape_with_its_pattern_for_a_resized_destination() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 120, "height": 50})).unwrap();
    let shape = LayerId(s.execute("shape.create", json!({"kind": "rect", "rect": [20, 10, 20, 20], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap());
    s.edit("Pattern fill", |doc, _| {
        let mut tile = photocraft_raster::Surface::new(photocraft_color::PixelFormat::RGBA8);
        tile.fill_rect(Rect::new(0, 0, 4, 4), &[0.0, 0.0, 1.0, 1.0]);
        let mut pattern = photocraft_doc::Pattern::new("blocks", tile, 4, 4);
        pattern.id = "blocks".into();
        doc.patterns.push(pattern);
        if let Some(LayerContent::Shape(sh)) = doc.layer_mut(shape).map(|l| &mut l.content) {
            sh.fill = Some(photocraft_doc::Fill::Pattern { name: "blocks".into(), id: "blocks".into(), scale: 1.0, angle: 0.0, link: true, phase: (0.0, 0.0) });
        }
        Ok(())
    })
    .unwrap();
    s.execute("file.new", json!({"width": 60, "height": 50})).unwrap();
    assert!(doc(&s, 1).patterns.is_empty(), "the destination lacks the pattern");
    s.set_active(0);
    let event = copy_as_job_while(&mut s, |s| {
        s.set_active(1);
        s.edit("Canvas Size", |doc, _| {
            doc.size = photocraft_geom::Size::new(80, 50);
            Ok(())
        })
        .unwrap();
    });
    assert!(matches!(event.outcome, crate::jobs::JobOutcome::Done(_)), "{:?}", event.outcome);
    let LayerContent::Shape(sh) = &doc(&s, 1).layers.last().unwrap().content else { panic!("the copy is a shape") };
    let painted = photocraft_compose::bounds::content_bounds(sh.cache.as_ref().expect("a rendered shape"));
    assert!(!painted.is_empty() && painted.x0 >= 20 && painted.x1 <= 40, "the shape shows its pattern where it is: {painted:?}");
}

/// Review of #29139: a copy brings the patterns the copied layers refer to and no others, so a flat image dragged onto
/// another document leaves the destination's pattern list alone, while a pattern shape, a group holding one and a layer
/// style that uses one still bring theirs.
#[test]
fn a_copy_brings_only_the_patterns_its_layers_use() {
    let pattern = |id: &str| {
        let mut tile = photocraft_raster::Surface::new(photocraft_color::PixelFormat::RGBA8);
        tile.fill_rect(Rect::new(0, 0, 4, 4), &[0.0, 0.0, 1.0, 1.0]);
        let mut pattern = photocraft_doc::Pattern::new(id, tile, 4, 4);
        pattern.id = id.into();
        pattern
    };
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 120, "height": 50})).unwrap();
    let pixels = LayerId(s.execute("layer.new.layer", json!({"name": "pixels"})).unwrap()["layer"].as_u64().unwrap());
    let shape = LayerId(s.execute("shape.create", json!({"kind": "rect", "rect": [20, 10, 20, 20], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap());
    let styled = LayerId(s.execute("layer.new.layer", json!({"name": "styled"})).unwrap()["layer"].as_u64().unwrap());
    s.edit("Patterns", |doc, _| {
        doc.patterns.extend(["unused", "fill", "overlay"].map(pattern));
        if let Some(LayerContent::Shape(sh)) = doc.layer_mut(shape).map(|l| &mut l.content) {
            sh.fill = Some(photocraft_doc::Fill::Pattern { name: "fill".into(), id: "fill".into(), scale: 1.0, angle: 0.0, link: true, phase: (0.0, 0.0) });
        }
        if let Some(l) = doc.layer_mut(styled) {
            l.effects.items.push(photocraft_doc::Effect::PatternOverlay {
                common: photocraft_doc::FxCommon::new(photocraft_doc::BlendMode::Normal, 1.0),
                name: "overlay".into(),
                id: "overlay".into(),
                scale: 1.0,
                angle: 0.0,
                link: true,
                phase: (0.0, 0.0),
            });
        }
        Ok(())
    })
    .unwrap();
    let held = |s: &crate::Session, n: usize| doc(s, n).patterns.iter().map(|p| p.id.clone()).collect::<Vec<_>>();
    let cases = [(vec![pixels], vec![]), (vec![shape], vec!["fill"]), (vec![styled], vec!["overlay"]), (vec![pixels, shape, styled], vec!["fill", "overlay"])];
    for (n, (layers, want)) in cases.into_iter().enumerate() {
        let dest = n + 1;
        s.execute("file.new", json!({"width": 60, "height": 50})).unwrap();
        s.set_active(0);
        let ids: Vec<u64> = layers.iter().map(|l| l.0).collect();
        s.execute("layer.copyToDocument", json!({"source": 0, "document": dest, "layers": ids})).unwrap();
        assert_eq!(held(&s, dest), want, "{layers:?}");
        s.set_active(0);
    }
}

/// Review of #25214: a pattern id the destination takes while a copy job runs (no resize) is its own once the copies
/// land, so a copied shape painted with that id renders with the destination's pattern, which it keeps.
#[test]
fn a_copy_job_renders_a_pattern_shape_with_a_pattern_the_destination_took_meanwhile() {
    let pattern = |rgba: [f32; 4]| {
        let mut tile = photocraft_raster::Surface::new(photocraft_color::PixelFormat::RGBA8);
        tile.fill_rect(Rect::new(0, 0, 4, 4), &rgba);
        let mut pattern = photocraft_doc::Pattern::new("blocks", tile, 4, 4);
        pattern.id = "blocks".into();
        pattern
    };
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 120, "height": 50})).unwrap();
    let shape = LayerId(s.execute("shape.create", json!({"kind": "rect", "rect": [20, 10, 20, 20], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap());
    s.edit("Pattern fill", |doc, _| {
        doc.patterns.push(pattern([0.0, 0.0, 1.0, 1.0]));
        if let Some(LayerContent::Shape(sh)) = doc.layer_mut(shape).map(|l| &mut l.content) {
            sh.fill = Some(photocraft_doc::Fill::Pattern { name: "blocks".into(), id: "blocks".into(), scale: 1.0, angle: 0.0, link: true, phase: (0.0, 0.0) });
        }
        Ok(())
    })
    .unwrap();
    s.execute("file.new", json!({"width": 60, "height": 50})).unwrap();
    assert!(doc(&s, 1).patterns.is_empty(), "the destination lacks the pattern as the job starts");
    s.set_active(0);
    let event = copy_as_job_while(&mut s, |s| {
        s.set_active(1);
        s.edit("Pattern", |doc, _| {
            doc.patterns.push(pattern([0.0, 1.0, 0.0, 1.0]));
            Ok(())
        })
        .unwrap();
    });
    assert!(matches!(event.outcome, crate::jobs::JobOutcome::Done(_)), "{:?}", event.outcome);
    let dest = doc(&s, 1);
    assert_eq!(dest.patterns.iter().filter(|p| p.id == "blocks").count(), 1, "the destination keeps its own pattern of that id");
    let LayerContent::Shape(sh) = &dest.layers.last().unwrap().content else { panic!("the copy is a shape") };
    let mut px = [[0.0f32; 4]; 1];
    sh.cache.as_ref().expect("a rendered shape").read_rgba_into(Rect::new(30, 20, 31, 21), &mut px);
    assert!(px[0][1] > 0.5 && px[0][2] < 0.5, "the copy shows the destination's green pattern, not the source's blue: {:?}", px[0]);
}

/// Two runs of one 60 pt text in a new grayscale document 0 of `depth` bits: "H" in #c04080 (point
/// or paragraph text, `boxed`) and "I" coloured #20a0e0 afterwards. The type layer is selected.
fn coloured_text_in_gray(depth: u32, boxed: bool) -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 160, "height": 100, "depth": depth, "mode": "grayscale"})).unwrap();
    let place = if boxed { json!({"box": [10, 10, 140, 80]}) } else { json!({"x": 10, "y": 70}) };
    let mut p = json!({"text": "HI", "size": 60, "color": "#c04080"});
    p.as_object_mut().unwrap().extend(place.as_object().unwrap().clone());
    let t = LayerId(s.execute("type.create", p).unwrap()["layer"].as_u64().unwrap());
    s.execute("type.setStyle", json!({"layer": t.0, "range": [1, 2], "color": "#20a0e0"})).unwrap();
    (s, t)
}

/// The colours, without repeats, of the fully covered pixels of type layer `id` in document `i`,
/// from left to right: the colour of the first character comes first.
/// Neighbouring 8-bit levels count as one colour: a dithered conversion mixes two of them.
fn solid_colours(s: &Session, i: usize, id: LayerId) -> Vec<Vec<f32>> {
    let surf = doc(s, i).layer(id).unwrap().surface().unwrap();
    let mut out: Vec<Vec<f32>> = Vec::new();
    let (bounds, n) = (surf.content_bounds(), surf.channels());
    let (px, w) = (surf.read_region(bounds), bounds.width() as usize);
    let columns = (0..w).flat_map(|x| px.chunks(n).skip(x).step_by(w));
    for px in columns.filter(|px| px.last() == Some(&1.0)) {
        if !out.iter().any(|c| c.iter().zip(px).all(|(a, b)| (a - b).abs() <= 1.5 / 255.0)) {
            out.push(px.to_vec());
        }
    }
    out
}

/// Types a character into type layer `id` of document `i` and takes it out again: the text is drawn
/// from its stored colours, and must show the greys it showed before, each character its own.
fn check_edit_keeps_the_greys(s: &mut Session, i: usize, id: LayerId, label: &str) {
    s.set_active(i);
    let before = solid_colours(s, i, id);
    assert_eq!(before.len(), 2, "{label}: one colour per run: {before:?}");
    assert!(before.iter().all(|c| (c[0] - c[1]).abs() < 0.01 && (c[1] - c[2]).abs() < 0.01), "{label}: greys: {before:?}");
    s.execute("type.edit", json!({"layer": id.0, "replace": {"start": 2, "end": 2, "text": "I"}})).unwrap();
    s.execute("type.edit", json!({"layer": id.0, "replace": {"start": 2, "end": 3, "text": ""}})).unwrap();
    let after = solid_colours(s, i, id);
    // An 8-bit copy rounds the grey once more than the stored colour does.
    let same = after.len() == before.len() && after.iter().flatten().zip(before.iter().flatten()).all(|(a, b)| (a - b).abs() <= 1.5 / 255.0);
    assert!(same, "{label}: {before:?} before the edit, {after:?} after it");
}

/// #27090: text coloured in a Grayscale document shows as grey. Copied into an RGB document it stays
/// that grey when it is edited; the colour it was given came back.
#[test]
fn gray_text_copied_into_an_rgb_document_stays_gray_when_edited() {
    for (depth, boxed) in [(8, false), (8, true), (16, false)] {
        let (mut s, _) = coloured_text_in_gray(depth, boxed);
        s.execute("file.new", json!({"width": 160, "height": 100, "depth": depth})).unwrap();
        s.set_active(0);
        let id = copied(&s.execute("layer.copyToDocument", json!({"document": 1})).unwrap());
        check_edit_keeps_the_greys(&mut s, 1, id, &format!("{depth}-bit, paragraph text {boxed}"));
    }
}

#[test]
fn gray_text_stays_gray_when_edited_after_the_document_becomes_rgb() {
    let (mut s, t) = coloured_text_in_gray(8, false);
    s.execute("image.mode.rgb", json!({})).unwrap();
    check_edit_keeps_the_greys(&mut s, 0, t, "Image > Mode > RGB Color");
    let (mut s, t) = coloured_text_in_gray(8, false);
    s.execute("edit.convertToProfile", json!({"profile": "srgb", "dither": true})).unwrap();
    assert_eq!(doc(&s, 0).mode, ColorMode::Rgb);
    check_edit_keeps_the_greys(&mut s, 0, t, "Convert to Profile with dither");
}

/// A Grayscale document saved with RGB text colours, as every earlier version did.
#[test]
fn gray_text_of_a_reopened_document_stays_gray_when_edited_as_rgb() {
    let (s, t) = coloured_text_in_gray(8, false);
    let saved = photocraft_format::save_to_bytes(doc(&s, 0), &photocraft_format::SaveOptions::default()).unwrap();
    let opened = photocraft_format::load_from_bytes(&saved).unwrap();
    let LayerContent::Text(text) = &opened.layer(t).unwrap().content else { panic!("the type layer reopens") };
    assert!(text.runs.iter().all(|r| r.style.color.mode == ColorMode::Rgb), "stored as RGB: {:?}", text.runs);
    let mut s = crate::session();
    s.add_document(opened, None);
    s.execute("image.mode.rgb", json!({})).unwrap();
    check_edit_keeps_the_greys(&mut s, 0, t, "reopened");
}

/// The named styles of the text turn grey with it, so it has no local override, and changing
/// another attribute of the style does not bring the colour back.
#[test]
fn a_type_style_turns_gray_with_the_gray_text_that_uses_it() {
    let (mut s, t) = coloured_text_in_gray(8, false);
    s.edit("style", |doc, _| {
        let color = photocraft_doc::Color::rgb(0.75, 0.25, 0.5);
        let attrs = json!({"color": color}).as_object().unwrap().clone();
        doc.text_styles.character.push(photocraft_doc::text_styles::CharacterStyleDef { id: 1, name: "Pink".into(), attrs });
        let Some(LayerContent::Text(text)) = doc.layer_mut(t).map(|l| &mut l.content) else { panic!("a type layer") };
        text.runs[0].style.color = color;
        text.runs[0].style.style_sheet = Some(1);
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.rgb", json!({})).unwrap();
    let style: photocraft_doc::Color = serde_json::from_value(doc(&s, 0).text_styles.character[0].attrs["color"].clone()).unwrap();
    assert_eq!(style, text(&s, 0, t).runs[0].style.color, "the style follows its text");
    assert!((style.c[0] - style.c[1]).abs() < 0.01 && (style.c[1] - style.c[2]).abs() < 0.01, "a grey: {style:?}");
}

#[test]
fn rgb_text_copied_into_another_rgb_document_keeps_its_colour() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 160, "height": 100})).unwrap();
    s.execute("type.create", json!({"text": "H", "size": 60, "x": 10, "y": 70, "color": "#c04080"})).unwrap();
    s.execute("file.new", json!({"width": 160, "height": 100})).unwrap();
    s.set_active(0);
    let id = copied(&s.execute("layer.copyToDocument", json!({"document": 1})).unwrap());
    s.set_active(1);
    s.execute("type.edit", json!({"layer": id.0, "text": "I"})).unwrap();
    let shown = solid_colours(&s, 1, id);
    let want = [192.0 / 255.0, 64.0 / 255.0, 128.0 / 255.0];
    assert!(shown.iter().all(|c| c.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.01)), "{shown:?}");
    assert_eq!(shown.len(), 1);
}

/// #32915: Duplicate Layer (`centerOutside`) of the Background and another layer into another document: the Background's
/// copy is a normal, unlocked layer that keeps its name.
#[test]
fn a_background_duplicated_with_other_layers_keeps_its_name() {
    let (mut s, paint) = two_docs(60, 50, 8);
    let background = doc(&s, 0).background().unwrap().id;
    let r = s.execute("layer.copyToDocument", json!({"document": 1, "layers": [background.0, paint.0], "centerOutside": true, "activate": false})).unwrap();
    let target = doc(&s, 1);
    let copy = target.layer(copied(&r)).unwrap();
    assert_eq!(copy.name, "Background");
    assert!(!target.is_background(copy.id));
    assert_eq!(copy.locks, Default::default());
}
