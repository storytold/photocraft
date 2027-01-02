use super::*;
use crate::actions_cmds::ActionsExt;
use photocraft_color::BlendMode;
use photocraft_doc::Layer;
use photocraft_geom::Rect;

fn session(depth: u32) -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48, "depth": depth})).unwrap();
    let (a, b) = s
        .edit("setup", |doc, _| {
            let fmt = doc.pixel_format();
            let mut a = Layer::raster("A", fmt);
            a.surface_mut().unwrap().fill_rect(Rect::new(4, 4, 14, 14), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
            let mut b = Layer::raster("B", fmt);
            b.surface_mut().unwrap().fill_rect(Rect::new(30, 20, 40, 30), &photocraft_raster::from_rgba(&fmt, [0.0, 0.0, 1.0, 1.0]));
            let (ia, ib) = (a.id, b.id);
            doc.layers.push(a);
            doc.layers.push(b);
            Ok((ia, ib))
        })
        .unwrap();
    (s, a, b)
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn pos(s: &Session, id: LayerId) -> Option<(i32, i32)> {
    layer_position(doc(s).layer(id).unwrap())
}

#[test]
fn applying_a_comp_hides_new_layers_when_it_records_visibility() {
    for visibility in [false, true] {
        let (mut s, existing, removed) = session(8);
        let comp = s.execute("layerComp.new", json!({"visibility": visibility})).unwrap()["comp"].clone();
        s.execute("layer.delete", json!({"layer": removed.0})).unwrap();
        let added = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().map(LayerId).unwrap();
        assert!(doc(&s).layer(added).unwrap().visible);

        for _ in 0..2 {
            s.execute("layerComp.apply", json!({"comp": comp})).unwrap();
            assert!(doc(&s).layer(existing).unwrap().visible);
            assert_eq!(doc(&s).layer(added).unwrap().visible, !visibility);
        }

        s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
        assert!(doc(&s).layer(added).unwrap().visible);
    }
}

#[test]
fn reapplying_after_moving_an_uncaptured_layer_refreshes_the_backup() {
    let (mut s, _, _) = session(8);
    let comp = s.execute("layerComp.new", json!({"visibility": false, "position": true, "appearance": false})).unwrap()["comp"].clone();
    let added = s
        .edit("add", |doc, _| {
            let fmt = doc.pixel_format();
            let mut c = Layer::raster("C", fmt);
            c.surface_mut().unwrap().fill_rect(Rect::new(20, 4, 28, 12), &photocraft_raster::from_rgba(&fmt, [0.0, 1.0, 0.0, 1.0]));
            let id = c.id;
            doc.layers.push(c);
            Ok(id)
        })
        .unwrap();
    s.execute("layerComp.apply", json!({"comp": comp})).unwrap();
    s.execute("layer.translate", json!({"layer": added.0, "dx": 6, "dy": 3})).unwrap();
    let moved = pos(&s, added);
    s.execute("layerComp.apply", json!({"comp": comp})).unwrap();
    s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
    assert_eq!(pos(&s, added), moved, "the backup keeps the layer where it was moved");
}

/// A comp that moves an artboard carries the children it has no state for; reapplying it must not take that carried
/// move for a user edit and replace the backup that knows where they were and that they were shown.
#[test]
fn reapplying_a_comp_that_moves_an_artboard_keeps_the_backup_of_its_new_child() {
    let (mut s, _, _) = session(8);
    let board = s
        .edit("board", |doc, _| {
            let fmt = doc.pixel_format();
            let mut child = Layer::raster("in", fmt);
            child.surface_mut().unwrap().fill_rect(Rect::new(2, 2, 6, 6), &photocraft_raster::from_rgba(&fmt, [1.0, 1.0, 0.0, 1.0]));
            let mut g = Layer::group("Artboard 1", vec![child]);
            if let photocraft_doc::LayerContent::Group(gr) = &mut g.content {
                gr.artboard = Some(photocraft_doc::Artboard::new(Rect::new(0, 0, 24, 24)));
            }
            let id = g.id;
            doc.layers.push(g);
            Ok(id)
        })
        .unwrap();
    let comp = s.execute("layerComp.new", json!({"visibility": true, "position": true, "appearance": false})).unwrap()["comp"].clone();
    s.execute("layer.translate", json!({"layer": board.0, "dx": 10, "dy": 6})).unwrap();
    let added = s
        .edit("add", |doc, _| {
            let fmt = doc.pixel_format();
            let mut c = Layer::raster("C", fmt);
            c.surface_mut().unwrap().fill_rect(Rect::new(20, 14, 26, 20), &photocraft_raster::from_rgba(&fmt, [0.0, 1.0, 0.0, 1.0]));
            let id = c.id;
            doc.layer_mut(board).unwrap().children_mut().unwrap().push(c);
            Ok(id)
        })
        .unwrap();
    let (board_at, child_at) = (pos(&s, board), pos(&s, added));
    s.execute("layerComp.apply", json!({"comp": comp})).unwrap();
    assert_ne!(pos(&s, added), child_at, "the comp carries the new child with its artboard");
    s.execute("layerComp.apply", json!({"comp": comp})).unwrap();
    s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
    assert_eq!(pos(&s, board), board_at);
    assert_eq!(pos(&s, added), child_at, "the backup keeps the child where it was");
    assert!(doc(&s).layer(added).unwrap().visible, "the backup keeps the child shown");
}

/// Cycling unedited comps keeps the backup even when a comp leaves a layer where an earlier comp put it: comp A
/// predates the artboard, comp B holds it at its first place, and the document moved it on and gave it a new child.
/// Applying B then A puts the artboard back with B and hides it with A; applying A again changes nothing, so the
/// backup must still hold the moved artboard and its shown child.
#[test]
fn reapplying_a_comp_after_another_moved_an_uncaptured_artboard_keeps_the_backup() {
    let (mut s, _, _) = session(8);
    let a = s.execute("layerComp.new", json!({})).unwrap()["comp"].clone();
    let board = s
        .edit("board", |doc, _| {
            let fmt = doc.pixel_format();
            let mut child = Layer::raster("in", fmt);
            child.surface_mut().unwrap().fill_rect(Rect::new(2, 2, 6, 6), &photocraft_raster::from_rgba(&fmt, [1.0, 1.0, 0.0, 1.0]));
            let mut g = Layer::group("Artboard 1", vec![child]);
            if let photocraft_doc::LayerContent::Group(gr) = &mut g.content {
                gr.artboard = Some(photocraft_doc::Artboard::new(Rect::new(0, 0, 24, 24)));
            }
            let id = g.id;
            doc.layers.push(g);
            Ok(id)
        })
        .unwrap();
    let b = s.execute("layerComp.new", json!({})).unwrap()["comp"].clone();
    s.execute("layer.translate", json!({"layer": board.0, "dx": 10, "dy": 0})).unwrap();
    let added = s
        .edit("add", |doc, _| {
            let fmt = doc.pixel_format();
            let mut c = Layer::raster("C", fmt);
            c.surface_mut().unwrap().fill_rect(Rect::new(20, 14, 26, 20), &photocraft_raster::from_rgba(&fmt, [0.0, 1.0, 0.0, 1.0]));
            let id = c.id;
            doc.layer_mut(board).unwrap().children_mut().unwrap().push(c);
            Ok(id)
        })
        .unwrap();
    let (board_at, child_at) = (pos(&s, board), pos(&s, added));
    s.execute("layerComp.apply", json!({"comp": b})).unwrap();
    assert_ne!(pos(&s, board), board_at, "comp B puts the artboard back");
    s.execute("layerComp.apply", json!({"comp": a})).unwrap();
    s.execute("layerComp.apply", json!({"comp": a})).unwrap();
    s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
    assert_eq!(pos(&s, board), board_at, "the backup keeps the artboard where it was moved");
    assert_eq!(pos(&s, added), child_at, "the backup keeps the child where it was");
    assert!(doc(&s).layer(board).unwrap().visible, "the backup keeps the artboard shown");
    assert!(doc(&s).layer(added).unwrap().visible, "the backup keeps the child shown");
}

/// The same sequence with a step that leaves the layers alone (Select All) between the two applications of A: the
/// backup must still hold the artboard where it was moved and its shown child.
#[test]
fn reapplying_a_comp_after_a_selection_step_keeps_the_backup() {
    let (mut s, _, _) = session(8);
    let a = s.execute("layerComp.new", json!({})).unwrap()["comp"].clone();
    let board = s
        .edit("board", |doc, _| {
            let fmt = doc.pixel_format();
            let mut child = Layer::raster("in", fmt);
            child.surface_mut().unwrap().fill_rect(Rect::new(2, 2, 6, 6), &photocraft_raster::from_rgba(&fmt, [1.0, 1.0, 0.0, 1.0]));
            let mut g = Layer::group("Artboard 1", vec![child]);
            if let photocraft_doc::LayerContent::Group(gr) = &mut g.content {
                gr.artboard = Some(photocraft_doc::Artboard::new(Rect::new(0, 0, 24, 24)));
            }
            let id = g.id;
            doc.layers.push(g);
            Ok(id)
        })
        .unwrap();
    let b = s.execute("layerComp.new", json!({})).unwrap()["comp"].clone();
    s.execute("layer.translate", json!({"layer": board.0, "dx": 10, "dy": 0})).unwrap();
    let added = s
        .edit("add", |doc, _| {
            let fmt = doc.pixel_format();
            let mut c = Layer::raster("C", fmt);
            c.surface_mut().unwrap().fill_rect(Rect::new(20, 14, 26, 20), &photocraft_raster::from_rgba(&fmt, [0.0, 1.0, 0.0, 1.0]));
            let id = c.id;
            doc.layer_mut(board).unwrap().children_mut().unwrap().push(c);
            Ok(id)
        })
        .unwrap();
    let (board_at, child_at) = (pos(&s, board), pos(&s, added));
    s.execute("layerComp.apply", json!({"comp": b})).unwrap();
    s.execute("layerComp.apply", json!({"comp": a})).unwrap();
    s.execute("select.all", json!({})).unwrap();
    assert_ne!(s.active().unwrap().history.undo_label(), Some(APPLY_LABEL), "a step that is not an application came last");
    s.execute("layerComp.apply", json!({"comp": a})).unwrap();
    s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
    assert_eq!(pos(&s, board), board_at, "the backup keeps the artboard where it was moved");
    assert_eq!(pos(&s, added), child_at, "the backup keeps the child where it was");
    assert!(doc(&s).layer(board).unwrap().visible, "the backup keeps the artboard shown");
    assert!(doc(&s).layer(added).unwrap().visible, "the backup keeps the child shown");
}

#[test]
fn capture_apply_visibility_position_appearance_independently() {
    for depth in [8, 16, 32] {
        let (mut s, a, b) = session(depth);
        let c1 = s.execute("layerComp.new", json!({"name": "Start"})).unwrap()["comp"].as_u64().unwrap();
        // Change all three properties.
        s.execute("layer.translate", json!({"layer": a.0, "dx": 10, "dy": 5})).unwrap();
        s.edit("t", |d, _| {
            let l = d.layer_mut(b).unwrap();
            l.visible = false;
            l.blend = BlendMode::Multiply;
            l.opacity = 0.5;
            Ok(())
        })
        .unwrap();
        assert_eq!(pos(&s, a), Some((14, 9)));

        // Visibility only.
        s.execute("layerComp.setOptions", json!({"comp": c1, "position": false, "appearance": false})).unwrap();
        s.execute("layerComp.apply", json!({"comp": c1})).unwrap();
        assert!(doc(&s).layer(b).unwrap().visible, "{depth}");
        assert_eq!(pos(&s, a), Some((14, 9)));
        assert_eq!(doc(&s).layer(b).unwrap().blend, BlendMode::Multiply);

        // Position only.
        s.edit("t", |d, _| {
            d.layer_mut(b).unwrap().visible = false;
            Ok(())
        })
        .unwrap();
        s.execute("layerComp.setOptions", json!({"comp": c1, "visibility": false, "position": true})).unwrap();
        s.execute("layerComp.apply", json!({})).unwrap();
        assert_eq!(pos(&s, a), Some((4, 4)));
        assert!(!doc(&s).layer(b).unwrap().visible);

        // Appearance only.
        s.execute("layerComp.setOptions", json!({"comp": "Start", "position": false, "appearance": true})).unwrap();
        s.execute("layerComp.apply", json!({})).unwrap();
        let lb = doc(&s).layer(b).unwrap();
        assert_eq!((lb.blend, lb.opacity, lb.visible), (BlendMode::Normal, 1.0, false));
        // Pixels really moved (not just bounds bookkeeping).
        let surf = doc(&s).layer(a).unwrap().surface().unwrap();
        assert!(surf.pixel(5, 5)[3] > 0.9 && surf.pixel(16, 11)[3] < 0.1);
    }
}

/// Partial updates retain other saved properties, follow live layers and remain undoable.
#[test]
fn partial_updates_preserve_saved_properties_and_live_layer_order() {
    for depth in [8, 16, 32] {
        for what in ["visibility", "position", "appearance"] {
            for every in [false, true] {
                let (mut s, a, b) = session(depth);
                let first = s.execute("layerComp.new", json!({"name": "First"})).unwrap()["comp"].as_u64().unwrap() as u32;
                let second = s.execute("layerComp.new", json!({"name": "Second"})).unwrap()["comp"].as_u64().unwrap() as u32;
                let saved = doc(&s).comp(first).unwrap().states.clone();
                s.execute("layer.translate", json!({"layer": a.0, "dx": 6, "dy": -3})).unwrap();
                let c = s
                    .edit("change layers", |d, active| {
                        let layer = d.layer_mut(a).unwrap();
                        layer.visible = false;
                        layer.blend = BlendMode::Multiply;
                        layer.opacity = 0.25;
                        layer.fill_opacity = 0.5;
                        d.remove(b);
                        let fmt = d.pixel_format();
                        let mut added = Layer::raster("C", fmt);
                        added.surface_mut().unwrap().fill_rect(Rect::new(50, 20, 52, 22), &photocraft_raster::from_rgba(&fmt, [0.2, 0.4, 0.6, 1.0]));
                        added.visible = false;
                        added.opacity = 0.75;
                        let id = added.id;
                        d.layers.push(added);
                        *active = Some(id);
                        Ok(id)
                    })
                    .unwrap();
                let target = if every { json!("*") } else { json!(first) };
                s.execute("layerComp.update", json!({"comp": target, "what": what})).unwrap();
                let comp = doc(&s).comp(first).unwrap();
                let mut expected: Vec<_> = saved.iter().filter(|st| st.layer != b).map(|st| st.layer).collect();
                expected.push(c);
                assert_eq!(comp.states.iter().map(|st| st.layer).collect::<Vec<_>>(), expected);
                assert!(comp.state(b).is_none());
                let old = comp.state(a).unwrap();
                assert_eq!(old.visible, Some(what != "visibility"));
                assert_eq!(old.position, Some(if what == "position" { (10, 1) } else { (4, 4) }));
                let app = old.appearance.as_ref().unwrap();
                let expected = if what == "appearance" { (BlendMode::Multiply, 0.25, 0.5) } else { (BlendMode::Normal, 1.0, 1.0) };
                assert_eq!((app.blend, app.opacity, app.fill_opacity), expected);
                let added = comp.state(c).unwrap();
                assert_eq!(added.visible, Some(false));
                assert_eq!(added.position, (what == "position").then_some((50, 20)));
                assert_eq!(added.appearance.is_some(), what == "appearance");
                if let Some(app) = &added.appearance {
                    assert_eq!(app.opacity, 0.75);
                }
                let updated = comp.states.clone();
                assert_eq!(&doc(&s).comp(second).unwrap().states, if every { &updated } else { &saved });
                assert!(s.undo());
                assert_eq!(doc(&s).comp(first).unwrap().states, saved);
                assert!(s.redo());
                assert_eq!(doc(&s).comp(first).unwrap().states, updated);
            }
        }
    }
}

/// Application flags do not change what an explicit update captures or preserves.
#[test]
fn updates_match_full_capture_for_every_comp_flag_combination() {
    for flags in 0..8 {
        for what in ["all", "visibility", "position", "appearance"] {
            let (mut s, a, b) = session(8);
            let id = s
                .execute(
                    "layerComp.new",
                    json!({
                        "visibility": flags & 1 != 0,
                        "position": flags & 2 != 0,
                        "appearance": flags & 4 != 0,
                    }),
                )
                .unwrap()["comp"]
                .as_u64()
                .unwrap() as u32;
            let mut expected = doc(&s).comp(id).unwrap().clone();
            s.execute("layer.translate", json!({"layer": a.0, "dx": 6, "dy": -3})).unwrap();
            s.edit("change properties", |d, _| {
                let layer = d.layer_mut(b).unwrap();
                layer.visible = false;
                layer.blend = BlendMode::Multiply;
                layer.opacity = 0.25;
                layer.fill_opacity = 0.5;
                Ok(())
            })
            .unwrap();
            // The previous implementation always captured every property, then merged only
            // the requested field. Full capture itself is unchanged by the optimization.
            expected.states = capture_states(doc(&s))
                .into_iter()
                .map(|live| {
                    if what == "all" {
                        return live;
                    }
                    let mut saved = expected.state(live.layer).unwrap().clone();
                    match what {
                        "visibility" => saved.visible = live.visible,
                        "position" => saved.position = live.position,
                        _ => saved.appearance = live.appearance,
                    }
                    saved
                })
                .collect();
            s.execute("layerComp.update", json!({"comp": id, "what": what})).unwrap();
            assert_eq!(doc(&s).comp(id).unwrap(), &expected, "flags={flags}, what={what}");
        }
    }
}

#[test]
fn undo_redo_and_last_document_state() {
    let (mut s, a, _) = session(8);
    s.execute("layerComp.new", json!({})).unwrap();
    assert_eq!(doc(&s).layer_comps[0].name, "Layer Comp 1");
    s.execute("layer.translate", json!({"layer": a.0, "dx": 3, "dy": 0})).unwrap();
    // A fresh document state (not a comp) is remembered when a comp is applied over it.
    s.execute("layerComp.apply", json!({})).unwrap();
    assert_eq!(pos(&s, a), Some((4, 4)));
    assert!(doc(&s).last_document_state.is_some());
    s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
    assert_eq!(pos(&s, a), Some((7, 4)));
    assert_eq!(doc(&s).last_applied_comp, None);
    // Each step is one undo.
    assert!(s.undo());
    assert_eq!(pos(&s, a), Some((4, 4)));
    assert!(s.undo());
    assert_eq!(pos(&s, a), Some((7, 4)));
    assert!(s.redo());
    assert_eq!(pos(&s, a), Some((4, 4)));
    s.execute("layerComp.delete", json!({})).unwrap();
    assert!(doc(&s).layer_comps.is_empty());
    assert!(s.undo());
    assert_eq!(doc(&s).layer_comps.len(), 1);
}

#[test]
fn ordinary_layout_edits_become_the_last_document_state() {
    for depth in [8, 16, 32] {
        for (command, mut params) in [
            ("layer.translate", json!({"dx": 9, "dy": 3})),
            ("layer.setProps", json!({"visible": false})),
            ("layer.setProps", json!({"opacity": 0.25})),
            ("layer.setProps", json!({"blend": "multiply"})),
        ] {
            let (mut s, a, _) = session(depth);
            s.execute("layerComp.new", json!({})).unwrap();
            params["layer"] = json!(a.0);
            s.execute(command, params).unwrap();
            let edited = capture_states(doc(&s));
            s.execute("layerComp.apply", json!({})).unwrap();
            assert_ne!(capture_states(doc(&s)), edited);
            assert!(s.is_enabled("layerComp.restoreLastDocumentState"));
            s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
            assert_eq!(capture_states(doc(&s)), edited, "{depth}-bit");
        }
    }
}

#[test]
fn cycling_comps_keeps_the_latest_edited_layout() {
    let (mut s, a, _) = session(8);
    let one = s.execute("layerComp.new", json!({"name": "One"})).unwrap()["comp"].clone();
    s.execute("layer.translate", json!({"layer": a.0, "dx": 10, "dy": 0})).unwrap();
    let two = s.execute("layerComp.new", json!({"name": "Two"})).unwrap()["comp"].clone();
    for dx in [7, 13] {
        s.execute("layer.translate", json!({"layer": a.0, "dx": dx, "dy": 0})).unwrap();
        let edited = capture_states(doc(&s));
        s.execute("layerComp.apply", json!({"comp": one})).unwrap();
        s.execute("layerComp.apply", json!({"comp": two})).unwrap();
        s.execute("layerComp.apply", json!({"comp": two})).unwrap();
        s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
        assert_eq!(capture_states(doc(&s)), edited);
    }
}

#[test]
fn unrecorded_properties_do_not_replace_the_backup_on_reapply() {
    let (mut s, a, _) = session(8);
    s.execute("layerComp.new", json!({"position": false, "appearance": false})).unwrap();
    s.execute("layer.translate", json!({"layer": a.0, "dx": 10, "dy": 0})).unwrap();
    s.execute("layer.setProps", json!({"layer": a.0, "visible": false, "opacity": 0.5})).unwrap();
    let edited = capture_states(doc(&s));
    s.execute("layerComp.apply", json!({})).unwrap();
    assert!(doc(&s).layer(a).unwrap().visible);
    s.execute("layerComp.apply", json!({})).unwrap();
    s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
    assert_eq!(capture_states(doc(&s)), edited);
}

#[test]
fn manage_comps_and_cycle() {
    let (mut s, _, b) = session(8);
    let c1 = s.execute("layerComp.new", json!({"name": "One", "comment": "first"})).unwrap()["comp"].as_u64().unwrap();
    s.edit("hide", |d, _| {
        d.layer_mut(b).unwrap().visible = false;
        Ok(())
    })
    .unwrap();
    let c2 = s.execute("layerComp.new", json!({"name": "Two"})).unwrap()["comp"].as_u64().unwrap();
    let c3 = s.execute("layerComp.duplicate", json!({"comp": c1})).unwrap()["comp"].as_u64().unwrap();
    let names: Vec<_> = doc(&s).layer_comps.iter().map(|c| c.name.clone()).collect();
    assert_eq!(names, ["One", "One copy", "Two"]);
    s.execute("layerComp.rename", json!({"comp": c3, "name": "Three"})).unwrap();
    s.execute("layerComp.setComment", json!({"comp": "Three", "comment": "dup"})).unwrap();
    assert_eq!(doc(&s).comp(c3 as u32).unwrap().comment, "dup");
    // Next/previous cycle through the list order and wrap.
    s.execute("layerComp.apply", json!({"comp": c2})).unwrap();
    s.execute("layerComp.next", json!({})).unwrap();
    assert_eq!(doc(&s).last_applied_comp, Some(c1 as u32));
    assert!(doc(&s).layer(b).unwrap().visible);
    s.execute("layerComp.previous", json!({})).unwrap();
    assert_eq!(doc(&s).last_applied_comp, Some(c2 as u32));
    assert!(!doc(&s).layer(b).unwrap().visible);
    let l = s.execute("layerComp.list", json!({})).unwrap();
    assert_eq!(l["comps"].as_array().unwrap().len(), 3);
    // Update one property: the visibility recorded in "One" follows the document again.
    s.execute("layerComp.update", json!({"comp": c1, "what": "visibility"})).unwrap();
    assert_eq!(doc(&s).comp(c1 as u32).unwrap().state(b).unwrap().visible, Some(false));
    s.execute("layerComp.update", json!({"comp": "*"})).unwrap();
}

#[test]
fn warnings_for_deleted_layers() {
    let (mut s, a, _) = session(8);
    s.execute("layerComp.new", json!({})).unwrap();
    assert_eq!(s.execute("layerComp.updateWarnings", json!({})).unwrap()["count"], 0);
    s.edit("del", |d, _| {
        d.remove(a);
        Ok(())
    })
    .unwrap();
    let w = s.execute("layerComp.updateWarnings", json!({})).unwrap();
    assert_eq!(w["count"], 1);
    assert_eq!(w["warnings"][0]["missingLayers"][0], a.0);
    // Applying still works (missing layers are skipped) and reports them.
    assert_eq!(s.execute("layerComp.apply", json!({})).unwrap()["missingLayers"], 1);
    s.execute("layerComp.updateWarnings", json!({"clear": true})).unwrap();
    assert_eq!(s.execute("layerComp.updateWarnings", json!({})).unwrap()["count"], 0);
}

#[test]
fn disabled_states_and_bad_params() {
    let mut s = crate::session();
    assert!(!s.is_enabled("layerComp.new"));
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    assert!(s.is_enabled("layerComp.new"));
    for id in
        ["layerComp.apply", "layerComp.update", "layerComp.next", "layerComp.delete", "file.export.layerCompsToFiles", "layerComp.restoreLastDocumentState"]
    {
        assert!(!s.is_enabled(id), "{id}");
    }
    s.execute("layerComp.new", json!({})).unwrap();
    assert!(s.execute("layerComp.apply", json!({"comp": 999})).is_err());
    assert!(s.execute("layerComp.apply", json!({"comp": "nope"})).is_err());
    assert!(s.execute("layerComp.update", json!({"what": "colour"})).is_err());
    assert!(s.execute("layerComp.rename", json!({})).is_err());
    assert!(s.execute("layerComp.setOptions", json!({})).is_err());
}

#[test]
fn export_comps_to_files_naming() {
    let (mut s, _, b) = session(8);
    s.execute("layerComp.new", json!({"name": "With B"})).unwrap();
    s.edit("hide", |d, _| {
        d.layer_mut(b).unwrap().visible = false;
        Ok(())
    })
    .unwrap();
    s.execute("layerComp.new", json!({"name": "No/B"})).unwrap();
    let dir = std::env::temp_dir().join(format!("photocraft-comps-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let d = dir.to_string_lossy().into_owned();
    let r = s.execute("file.export.layerCompsToFiles", json!({"dir": d, "prefix": "doc"})).unwrap();
    let files: Vec<String> = r["files"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    assert_eq!(files.len(), 2);
    assert!(files[0].ends_with("doc_0000_With-B.png"), "{files:?}");
    assert!(files[1].ends_with("doc_0001_No_B.png"), "{files:?}");
    // Each file shows its comp: B's blue square only in the first.
    let blue = |path: &str| {
        let doc = photocraft_io::import("x.png", &std::fs::read(path).unwrap()).unwrap().document;
        photocraft_compose::render(&doc, Rect::new(35, 25, 36, 26)).px[0]
    };
    assert!(blue(&files[0])[2] > 0.9 && blue(&files[0])[0] < 0.1);
    assert!(blue(&files[1])[2] > 0.9 && blue(&files[1])[0] > 0.9);
    let r = s.execute("file.export.layerCompsToFiles", json!({"dir": d, "selectedOnly": true, "format": "jpg"})).unwrap();
    assert_eq!(r["files"].as_array().unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn out_of_range_comp_ids_are_rejected_not_wrapped() {
    // #914: 2^32 + id used to wrap to a real comp.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    let c = s.execute("layerComp.new", json!({"name": "Start"})).unwrap()["comp"].as_u64().unwrap();
    let wrapped = (1u64 << 32) + c;
    assert!(s.execute("layerComp.delete", json!({"comp": wrapped})).is_err());
    assert!(s.execute("layerComp.setOptions", json!({"comp": wrapped, "name": "renamed"})).is_err());
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.layer_comps.len(), 1);
    assert_eq!(doc.layer_comps[0].name, "Start");
    let dir = std::env::temp_dir().join(format!("photocraft-comps-wrap-{}", std::process::id()));
    let r = s.execute("file.export.layerCompsToFiles", json!({"dir": dir.to_string_lossy(), "comps": [wrapped]}));
    assert!(r.is_err());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn unreachable_comp_positions_leave_the_layer_in_place() {
    // #1017: a recorded position whose distance from the layer's current one leaves i32 range
    // (e.g. from a file) panicked on apply. The move is skipped; visibility still applies.
    for target in [(i32::MIN, 4), (4, i32::MIN)] {
        let (mut s, a, b) = session(8);
        let comp = LayerComp {
            id: 1,
            name: "Far".into(),
            comment: String::new(),
            apply_visibility: true,
            apply_position: true,
            apply_appearance: false,
            states: vec![
                CompLayerState { layer: a, visible: Some(false), position: Some(target), appearance: None },
                // Control: an ordinary position on another layer still moves it.
                CompLayerState { layer: b, visible: None, position: Some((31, 22)), appearance: None },
            ],
        };
        s.edit("far", |d, _| {
            apply_comp(d, &comp, false);
            Ok(())
        })
        .unwrap();
        assert_eq!(pos(&s, a), Some((4, 4)), "{target:?}");
        assert!(!doc(&s).layer(a).unwrap().visible);
        assert_eq!(pos(&s, b), Some((31, 22)));
    }
}

#[test]
fn clearing_one_comps_warning_leaves_the_others() {
    // Regression for #4197: the per-comp warning icon cleared every comp's warnings.
    let (mut s, a, _) = session(8);
    let c1 = s.execute("layerComp.new", json!({"name": "One"})).unwrap()["comp"].as_u64().unwrap();
    let c2 = s.execute("layerComp.new", json!({"name": "Two"})).unwrap()["comp"].as_u64().unwrap();
    s.edit("del", |d, _| {
        d.remove(a);
        Ok(())
    })
    .unwrap();
    // Reporting can be limited to one comp too.
    let w = s.execute("layerComp.updateWarnings", json!({"comp": c2})).unwrap();
    assert_eq!(w["count"], 1);
    assert_eq!(w["warnings"][0]["comp"], c2);
    s.execute("layerComp.updateWarnings", json!({"clear": true, "comp": c1})).unwrap();
    assert!(doc(&s).comp(c1 as u32).unwrap().missing_layers(doc(&s)).is_empty());
    assert_eq!(doc(&s).comp(c2 as u32).unwrap().missing_layers(doc(&s)), vec![a]);
    let w = s.execute("layerComp.updateWarnings", json!({})).unwrap();
    assert_eq!(w["count"], 1);
    assert_eq!(w["warnings"][0]["comp"], c2);
    // Without "comp" every comp is cleared (Clear All Layer Comp Warnings).
    s.execute("layerComp.updateWarnings", json!({"clear": true})).unwrap();
    assert_eq!(s.execute("layerComp.updateWarnings", json!({})).unwrap()["count"], 0);
}

#[test]
fn clearing_warnings_of_an_unknown_comp_is_an_error() {
    let (mut s, a, _) = session(8);
    let c1 = s.execute("layerComp.new", json!({})).unwrap()["comp"].as_u64().unwrap();
    s.edit("del", |d, _| {
        d.remove(a);
        Ok(())
    })
    .unwrap();
    let before = doc(&s).layer_comps.clone();
    for bad in [json!(c1 + 99), json!("nope"), json!(-1), json!(1.5), json!(true), json!([c1])] {
        assert!(s.execute("layerComp.updateWarnings", json!({"clear": true, "comp": bad})).is_err(), "{bad}");
    }
    assert_eq!(doc(&s).layer_comps, before);
    assert_eq!(s.execute("layerComp.updateWarnings", json!({})).unwrap()["count"], 1);
}

#[test]
fn reorder_comps_preserves_capture_and_applied_state_and_undoes() {
    let (mut s, _, _) = session(8);
    for name in ["One", "Two", "Three"] {
        s.execute("layerComp.new", json!({"name":name})).unwrap();
    }
    let before = doc(&s).layer_comps.clone();
    let applied = doc(&s).last_applied_comp;
    let steps = s.active().unwrap().history.past_len();
    s.execute("layerComp.reorder", json!({"comp":"One", "index":2})).unwrap();
    assert_eq!(doc(&s).layer_comps, vec![before[1].clone(), before[2].clone(), before[0].clone()]);
    assert_eq!(doc(&s).last_applied_comp, applied);
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
    assert!(s.undo());
    assert_eq!(doc(&s).layer_comps, before);
    assert!(s.redo());
    s.execute("layerComp.reorder", json!({"comp":before[0].id, "index":0})).unwrap();
    assert_eq!(doc(&s).layer_comps, before);
    let steps = s.active().unwrap().history.past_len();
    s.execute("layerComp.reorder", json!({"comp":"One", "index":0})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), steps);
}

#[test]
fn reorder_comps_rejects_bad_indices_without_changes() {
    let mut s = crate::session();
    assert!(!s.is_enabled("layerComp.reorder"));
    s.execute("file.new", json!({"width":8, "height":8})).unwrap();
    assert!(!s.is_enabled("layerComp.reorder"));
    s.execute("layerComp.new", json!({"name":"Only"})).unwrap();
    let before = doc(&s).layer_comps.clone();
    let steps = s.active().unwrap().history.past_len();
    for index in [Value::Null, json!(-1), json!(1), json!(1.5), json!("0"), json!(u64::MAX)] {
        assert!(s.execute("layerComp.reorder", json!({"index":index})).is_err());
    }
    assert!(s.execute("layerComp.reorder", json!({"comp":"Missing", "index":0})).is_err());
    assert_eq!(doc(&s).layer_comps, before);
    assert_eq!(s.active().unwrap().history.past_len(), steps);
}

/// Apply Layer Comp is recorded by the comp's name, not its document-local id: played in another
/// document it applies that document's comp of the name, or stops when there is none (#7181).
#[test]
fn a_recorded_apply_layer_comp_finds_the_comp_by_name() {
    let (mut s, _, _) = session(8);
    s.execute("layerComp.new", json!({"name": "Wanted"})).unwrap();
    let wanted = doc(&s).layer_comps[0].id;
    s.execute("actions.record", json!({"name": "ApplyWanted"})).unwrap();
    s.execute("layerComp.apply", json!({"comp": wanted})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    // `{}` and `null` apply the marked comp; they are recorded by name too.
    s.execute("actions.record", json!({"name": "ApplyLast"})).unwrap();
    s.execute("layerComp.apply", json!({})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    s.execute("actions.record", json!({"name": "ApplyNull"})).unwrap();
    s.execute("layerComp.apply", Value::Null).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    for action in ["ApplyWanted", "ApplyLast", "ApplyNull"] {
        let steps = s.execute("actions.get", json!({"action": action})).unwrap()["steps"].clone();
        assert_eq!(steps, json!([["layerComp.apply", {"comp": "Wanted"}]]), "{action}");
    }

    // A second document whose comp with the recorded id is another one.
    let (mut other, _, ob) = session(8);
    *other.actions_mut() = s.actions().clone();
    let show = |s: &mut Session, visible: bool| {
        s.edit("t", |d, _| {
            d.layer_mut(ob).unwrap().visible = visible;
            Ok(())
        })
        .unwrap();
    };
    show(&mut other, false);
    other.execute("layerComp.new", json!({"name": "Different"})).unwrap();
    show(&mut other, true);
    other.execute("layerComp.new", json!({"name": "Wanted"})).unwrap();
    assert_eq!(doc(&other).layer_comps[0].id, wanted, "the recorded id names `Different` here");
    show(&mut other, false);
    other.execute("actions.play", json!({"action": "ApplyWanted"})).unwrap();
    let applied = doc(&other).last_applied_comp.and_then(|id| doc(&other).comp(id)).map(|c| c.name.clone());
    assert_eq!(applied.as_deref(), Some("Wanted"));
    assert!(doc(&other).layer(ob).unwrap().visible, "Wanted shows the layer");

    // A document without a comp of that name stops the action instead of applying another one.
    other.execute("layerComp.delete", json!({"comp": "Wanted"})).unwrap();
    show(&mut other, false);
    let before = (doc(&other).last_applied_comp, doc(&other).layer(ob).unwrap().visible);
    let played = other.execute("actions.play", json!({"action": "ApplyWanted"})).unwrap();
    assert_eq!(played["ran"], 0, "{played}");
    assert!(played["failed"]["error"].as_str().unwrap().contains("no layer comp named \"Wanted\""), "{played}");
    assert_eq!((doc(&other).last_applied_comp, doc(&other).layer(ob).unwrap().visible), before, "the document is unchanged");
}

/// Updating one property of a comp that does not record visibility must leave a new layer's visibility unrecorded: the
/// PSD writer emits `enab` from the state, which would hide the layer in the exported comp.
#[test]
fn updating_a_comp_without_visibility_leaves_a_new_layers_visibility_unrecorded() {
    for what in ["position", "appearance"] {
        let (mut s, _, _) = session(8);
        let comp = s.execute("layerComp.new", json!({"visibility": false})).unwrap()["comp"].as_u64().unwrap() as u32;
        let added = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().map(LayerId).unwrap();
        s.execute("layerComp.update", json!({"comp": comp, "what": what})).unwrap();
        let state = doc(&s).comp(comp).unwrap().state(added).cloned().expect("the new layer is recorded");
        assert_eq!(state.visible, None, "{what}");
    }
}

/// Deleting a layer the last applied comp recorded is an edit: the next application must save the edited layout as the
/// backup, so restoring returns the remaining layers to what they were before it, not before the first comp.
#[test]
fn deleting_a_recorded_layer_after_an_application_refreshes_the_backup() {
    let (mut s, a, b) = session(8);
    let first = s.execute("layerComp.new", json!({"name": "First"})).unwrap()["comp"].clone();
    let second = s.execute("layerComp.new", json!({"name": "Second"})).unwrap()["comp"].clone();
    let home = pos(&s, a);
    s.execute("layer.translate", json!({"layer": a.0, "dx": 6, "dy": 3})).unwrap();
    s.execute("layerComp.apply", json!({"comp": first})).unwrap();
    assert_eq!(pos(&s, a), home, "the comp puts A back");
    s.execute("layer.delete", json!({"layer": b.0})).unwrap();
    s.execute("layerComp.apply", json!({"comp": second})).unwrap();
    s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
    assert_eq!(pos(&s, a), home, "the backup holds the layout edited before the second application");
}

/// Hiding a layer with Make Layer Visibility Changes Undoable off leaves no history step, so the label and the
/// stored states still look like the last application. The backup must still take the hidden layer.
#[test]
fn an_unrecorded_hide_after_an_application_refreshes_the_backup() {
    for select_all_between in [false, true] {
        let (mut s, a, _) = session(8);
        s.execute("history.options", json!({"makeLayerVisibilityChangesUndoable": false})).unwrap();
        let comp = s.execute("layerComp.new", json!({})).unwrap()["comp"].clone();
        s.execute("layer.translate", json!({"layer": a.0, "dx": 10, "dy": 0})).unwrap();
        s.execute("layerComp.apply", json!({"comp": comp})).unwrap();
        let moved = pos(&s, a);
        let steps = s.active().unwrap().history.entries().len();
        s.execute("layer.hideLayers", json!({"layer": a.0})).unwrap();
        assert_eq!(s.active().unwrap().history.entries().len(), steps, "the hide records no history step");
        assert!(!doc(&s).layer(a).unwrap().visible);
        if select_all_between {
            s.execute("select.all", json!({})).unwrap();
        }
        s.execute("layerComp.apply", json!({"comp": comp})).unwrap();
        s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
        assert!(!doc(&s).layer(a).unwrap().visible, "the backup keeps the layer hidden (select all between: {select_all_between})");
        assert_eq!(pos(&s, a), moved);
    }
}

fn bounds(s: &Session, id: LayerId) -> Rect {
    photocraft_doc::comps::position_bounds(doc(s).layer(id).unwrap())
}

/// A comp made on an opened PSD without comps changes nothing the merged image shows, so a save
/// still writes the file's own merged image.
#[test]
fn a_new_comp_on_an_opened_psd_keeps_its_merged_image() {
    let (s, _, _) = session(8);
    let psd = photocraft_io::export(doc(&s), "kept.psd", &photocraft_io::ExportOptions::default()).unwrap().bytes;
    let opened = photocraft_io::import("kept.psd", &psd).unwrap().document;
    assert!(opened.layer_comps.is_empty());
    let mut s = crate::session();
    s.add_document(opened, None);
    assert!(photocraft_doc::PsdMergedImage::for_unchanged(doc(&s)).is_some(), "the opened file keeps its merged image");

    s.execute("layerComp.new", json!({"name": "Comp C"})).unwrap();
    assert!(doc(&s).layers.iter().any(|l| l.comp_position.is_some()), "the comp latched positions");
    assert!(photocraft_doc::PsdMergedImage::for_unchanged(doc(&s)).is_some(), "a new comp keeps the merged image");
}

#[test]
fn wrapped_moves_across_the_edge_are_restored_by_the_comp() {
    let (mut s, a, _) = session(8);
    let before = bounds(&s, a);
    let comp = s.execute("layerComp.new", json!({})).unwrap()["comp"].clone();

    // Two Pattern Preview drags: the pixels fold back into the canvas the second time.
    s.execute("layer.translate", json!({"layer": a.0, "dx": 40, "dy": 0, "wrap": true})).unwrap();
    s.execute("layer.translate", json!({"layer": a.0, "dx": 40, "dy": 0, "wrap": true})).unwrap();
    assert_eq!(bounds(&s, a), Rect::new(20, before.y0, 30, before.y1));

    s.execute("layerComp.apply", json!({"comp": comp})).unwrap();
    assert_eq!(bounds(&s, a), before, "the comp put the folded layer back");
}

#[test]
fn a_move_only_free_transform_is_restored_by_the_comp() {
    let (mut s, a, _) = session(8);
    let before = bounds(&s, a);
    let comp = s.execute("layerComp.new", json!({})).unwrap()["comp"].clone();

    s.execute("edit.transform", json!({"layer": a.0, "dx": 10, "dy": 6})).unwrap();
    assert_eq!(bounds(&s, a), Rect::new(before.x0 + 10, before.y0 + 6, before.x1 + 10, before.y1 + 6));

    s.execute("layerComp.apply", json!({"comp": comp})).unwrap();
    assert_eq!(bounds(&s, a), before, "the comp moved the layer back");
}

#[test]
fn an_artboard_origin_changed_without_its_contents_is_restored_by_the_comp() {
    let (mut s, _, _) = session(8);
    let board = s.execute("layer.new.artboard", json!({"rect": [10, 10, 20, 20]})).unwrap()["layer"].as_u64().map(LayerId).unwrap();
    let before = bounds(&s, board);
    let comp = s.execute("layerComp.new", json!({})).unwrap()["comp"].clone();

    s.execute("layer.artboard.set", json!({"layer": board.0, "x": 30, "y": 25, "moveContents": false})).unwrap();
    assert_ne!((bounds(&s, board).x0, bounds(&s, board).y0), (before.x0, before.y0), "the origin moved");

    s.execute("layerComp.apply", json!({"comp": comp})).unwrap();
    assert_eq!((bounds(&s, board).x0, bounds(&s, board).y0), (before.x0, before.y0), "the comp put the board's origin back");
}

#[test]
fn a_move_only_free_transform_of_a_shape_or_smart_object_is_restored_by_the_comp() {
    let (mut s, a, b) = session(8);
    let shape =
        s.execute("shape.create", json!({"kind": "rect", "rect": [20, 25, 12, 10], "fill": "#ff0000"})).unwrap()["layer"].as_u64().map(LayerId).unwrap();
    let smart = s.execute("layer.smartObjects.convertToSmartObject", json!({"layer": b.0})).unwrap()["layer"].as_u64().map(LayerId).unwrap();
    let before = [a, shape, smart].map(|id| bounds(&s, id));
    let comp = s.execute("layerComp.new", json!({})).unwrap()["comp"].clone();

    // The shape and the smart object alone, then both beside a pixel layer in one box.
    s.execute("edit.transform", json!({"layer": shape.0, "dx": 6, "dy": 3})).unwrap();
    s.execute("edit.transform", json!({"layer": smart.0, "dx": 5, "dy": 2})).unwrap();
    s.execute("edit.transform", json!({"layers": [a.0, shape.0, smart.0], "dx": 4, "dy": 1})).unwrap();
    assert_ne!(bounds(&s, shape), before[1], "the shape moved");
    assert_ne!(bounds(&s, smart), before[2], "the smart object moved");

    s.execute("layerComp.apply", json!({"comp": comp})).unwrap();
    for (id, was) in [a, shape, smart].into_iter().zip(before) {
        assert_eq!(bounds(&s, id), was, "the comp moved layer {} back", id.0);
    }
}

#[test]
fn transforming_the_contents_of_an_artboard_leaves_its_board_in_place_for_the_comp() {
    let (mut s, a, _) = session(8);
    s.execute("layer.select", json!({"layer": a.0})).unwrap();
    let board = s.execute("layer.new.artboardFromLayers", json!({"name": "Board"})).unwrap()["layer"].as_u64().map(LayerId).unwrap();
    let (board_before, child_before) = (bounds(&s, board), bounds(&s, a));
    let comp = s.execute("layerComp.new", json!({})).unwrap()["comp"].clone();

    s.execute("edit.transform", json!({"layer": board.0, "dx": 3, "dy": 0})).unwrap();
    assert_eq!(bounds(&s, board), board_before, "the board stays where it is");
    assert_ne!(bounds(&s, a), child_before, "its contents moved");

    s.execute("layerComp.apply", json!({"comp": comp})).unwrap();
    assert_eq!(bounds(&s, board), board_before, "the comp left the board in place");
    assert_eq!(bounds(&s, a), child_before, "the comp put the contents back");
}

#[test]
fn half_pixel_free_transforms_of_a_shape_there_and_back_leave_the_comp_nothing_to_undo() {
    let (mut s, _, _) = session(8);
    let shape =
        s.execute("shape.create", json!({"kind": "rect", "rect": [20, 25, 12, 10], "fill": "#ff0000"})).unwrap()["layer"].as_u64().map(LayerId).unwrap();
    let before = bounds(&s, shape);
    let comp = s.execute("layerComp.new", json!({})).unwrap()["comp"].clone();

    s.execute("edit.transform", json!({"layer": shape.0, "dx": 0.5, "dy": 0})).unwrap();
    s.execute("edit.transform", json!({"layer": shape.0, "dx": -0.5, "dy": 0})).unwrap();
    assert_eq!(bounds(&s, shape), before, "the shape is where it started");
    s.execute("layerComp.apply", json!({"comp": comp})).unwrap();
    assert_eq!(bounds(&s, shape), before, "the comp did not move the unmoved shape");

    // A move by a fraction is still undone by the comp: the drawing moved, so the position did.
    s.execute("edit.transform", json!({"layer": shape.0, "dx": 10.5, "dy": 0})).unwrap();
    assert_ne!(bounds(&s, shape).x0, before.x0, "the shape moved");
    s.execute("layerComp.apply", json!({"comp": comp})).unwrap();
    assert_eq!(bounds(&s, shape).x0, before.x0, "the comp moved the shape back");
}

#[test]
fn a_shape_hanging_past_the_left_and_top_edge_is_restored_by_the_comp() {
    let (mut s, _, _) = session(8);
    let shape =
        s.execute("shape.create", json!({"kind": "rect", "rect": [-20, -15, 50, 40], "fill": "#ff0000"})).unwrap()["layer"].as_u64().map(LayerId).unwrap();
    let origin = |s: &Session| {
        let shape = doc(s).layer(shape).and_then(|l| match &l.content {
            photocraft_doc::LayerContent::Shape(sh) => Some(sh),
            _ => None,
        });
        shape.and_then(|sh| sh.path.curve_bounds()).map(|(x0, y0, _, _)| (x0.round() as i32, y0.round() as i32))
    };
    let before = origin(&s).unwrap();
    let comp = s.execute("layerComp.new", json!({})).unwrap()["comp"].clone();

    // The canvas clips what is drawn, so the drawn top-left stays at 0 while the shape moves.
    s.execute("edit.transform", json!({"layer": shape.0, "dx": 10, "dy": 7})).unwrap();
    assert_eq!(origin(&s), Some((before.0 + 10, before.1 + 7)), "the shape moved");

    s.execute("layerComp.apply", json!({"comp": comp})).unwrap();
    assert_eq!(origin(&s), Some(before), "the comp moved the shape back");
}
