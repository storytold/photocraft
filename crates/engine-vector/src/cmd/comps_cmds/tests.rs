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

/// Also a comp that does not record visibility hides them (#32322); a layer it knows keeps the visibility it has.
#[test]
fn applying_a_comp_hides_new_layers_and_the_last_document_state_shows_them() {
    for visibility in [false, true] {
        let (mut s, existing, removed) = session(8);
        let comp = s.execute("layerComp.new", json!({"visibility": visibility})).unwrap()["comp"].clone();
        s.execute("layer.delete", json!({"layer": removed.0})).unwrap();
        s.execute("layer.hideLayers", json!({"layer": existing.0})).unwrap();
        let added = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().map(LayerId).unwrap();
        assert!(doc(&s).layer(added).unwrap().visible);

        for _ in 0..2 {
            s.execute("layerComp.apply", json!({"comp": comp})).unwrap();
            assert_eq!(doc(&s).layer(existing).unwrap().visible, visibility);
            assert!(!doc(&s).layer(added).unwrap().visible);
        }

        s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
        assert!(doc(&s).layer(added).unwrap().visible);
        assert!(!doc(&s).layer(existing).unwrap().visible);
    }
}

/// Adds a group, or an artboard, holding one shown layer, as after a capture.
fn add_group(s: &mut Session, shown: bool, artboard: bool) -> (LayerId, LayerId) {
    s.edit("add", |doc, _| {
        let child = Layer::raster("inside", doc.pixel_format());
        let inside = child.id;
        let mut group = Layer::group("added", vec![child]);
        group.visible = shown;
        if artboard && let photocraft_doc::LayerContent::Group(g) = &mut group.content {
            g.artboard = Some(photocraft_doc::comps::Artboard::new(Rect::new(0, 0, 20, 20)));
        }
        let id = group.id;
        doc.layers.push(group);
        Ok((id, inside))
    })
    .unwrap()
}

/// #32322: a group or artboard added after the capture stays shown or hidden as it is; only the layers inside it are
/// hidden, and Last Document State shows them again.
#[test]
fn applying_a_comp_leaves_new_groups_and_artboards_as_they_are() {
    for case in 0..8 {
        let [visibility, shown, artboard] = [case & 1 != 0, case & 2 != 0, case & 4 != 0];
        let (mut s, _, _) = session(8);
        let comp = s.execute("layerComp.new", json!({"visibility": visibility})).unwrap()["comp"].clone();
        let (group, inside) = add_group(&mut s, shown, artboard);
        let state = |s: &Session| [group, inside].map(|id| doc(s).layer(id).unwrap().visible);
        for _ in 0..2 {
            s.execute("layerComp.apply", json!({"comp": comp})).unwrap();
            assert_eq!(state(&s), [shown, false], "visibility {visibility}, artboard {artboard}");
        }
        s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
        assert_eq!(state(&s), [shown, true], "visibility {visibility}, artboard {artboard}");
    }
}

/// A comp that knows the group and one that doesn't: cycling them keeps the backup of the layout before both, and
/// hiding the group by hand between them is an edit the backup takes.
#[test]
fn cycling_a_comp_that_knows_a_group_and_one_that_does_not_keeps_the_backup() {
    for hide in [false, true] {
        let (mut s, _, _) = session(8);
        let older = s.execute("layerComp.new", json!({"name": "Older"})).unwrap()["comp"].clone();
        let (group, inside) = add_group(&mut s, false, false);
        let newer = s.execute("layerComp.new", json!({"name": "Newer"})).unwrap()["comp"].clone();
        s.execute("layer.showLayers", json!({"layer": group.0})).unwrap();
        for comp in [&newer, &older] {
            s.execute("layerComp.apply", json!({"comp": comp})).unwrap();
            assert!(!doc(&s).layer(group).unwrap().visible, "hidden by the newer comp, left so by the older one");
        }
        if hide {
            s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
            s.execute("layerComp.apply", json!({"comp": older})).unwrap();
            assert!(doc(&s).layer(group).unwrap().visible);
            s.execute("layer.hideLayers", json!({"layer": group.0})).unwrap();
        }
        s.execute("layerComp.apply", json!({"comp": newer})).unwrap();
        s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
        assert_eq!(doc(&s).layer(group).unwrap().visible, !hide, "hidden by hand: {hide}");
        assert_eq!(doc(&s).layer(inside).unwrap().visible, !hide, "the edit was made while the older comp hid the layer inside");
    }
}

/// Updating one property of a comp that restores visibility records a new layer as hidden and a new group as it is.
#[test]
fn a_partial_update_records_a_new_group_as_it_is() {
    let (mut s, _, _) = session(8);
    let comp = s.execute("layerComp.new", json!({})).unwrap()["comp"].as_u64().unwrap() as u32;
    let (group, inside) = add_group(&mut s, true, false);
    s.execute("layerComp.update", json!({"comp": comp, "what": "position"})).unwrap();
    let recorded = [group, inside].map(|id| doc(&s).comp(comp).unwrap().state(id).unwrap().visible);
    assert_eq!(recorded, [Some(true), Some(false)]);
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
    // The comp hid the new layer (#32322); it is shown again to be moved.
    s.execute("layer.setProps", json!({"layer": added.0, "visible": true})).unwrap();
    s.execute("layer.translate", json!({"layer": added.0, "dx": 6, "dy": 3})).unwrap();
    let moved = pos(&s, added);
    s.execute("layerComp.apply", json!({"comp": comp})).unwrap();
    s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
    assert_eq!(pos(&s, added), moved, "the backup keeps the layer where it was moved");
    assert!(doc(&s).layer(added).unwrap().visible, "and shown");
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

/// A document with the comp `plain`, a group "Later" that `plain` does not know, and the comp `hides_group`, which hides it.
/// Visibility changes leave no history step.
fn session_with_a_later_group() -> (Session, Value, Value) {
    let (mut s, a, _) = session(8);
    s.execute("history.options", json!({"makeLayerVisibilityChangesUndoable": false})).unwrap();
    let plain = s.execute("layerComp.new", json!({})).unwrap()["comp"].clone();
    s.execute("layer.duplicate", json!({"layer": a.0})).unwrap();
    s.execute("layer.groupLayers", json!({"name": "Later"})).unwrap();
    let hides_group = s.execute("layerComp.new", json!({})).unwrap()["comp"].clone();
    let group = later_group(&s);
    s.execute("layer.hideLayers", json!({"layer": group.0})).unwrap();
    s.execute("layerComp.update", json!({"comp": hides_group})).unwrap();
    s.execute("layer.showLayers", json!({"layer": group.0})).unwrap();
    (s, plain, hides_group)
}

fn later_group(s: &Session) -> LayerId {
    doc(s).walk().into_iter().map(|(_, _, l)| l).find(|l| l.is_group()).unwrap().id
}

fn later_group_shows(s: &Session) -> bool {
    doc(s).layer(later_group(s)).unwrap().visible
}

/// The same with a group added after the capture, which applying the comp leaves as it is (#32322), also when history
/// holds one state only. A group an earlier comp hid is not such a change: the backup from before both comps stays.
#[test]
fn an_unrecorded_hide_of_a_group_the_comp_does_not_know_refreshes_the_backup() {
    for history_states in [1, 50] {
        let (mut s, plain, hides_group) = session_with_a_later_group();
        s.execute("prefs.set", json!({"path": "performance.historyStates", "value": history_states})).unwrap();
        for comp in [&hides_group, &plain, &plain] {
            s.execute("layerComp.apply", json!({"comp": comp})).unwrap();
        }
        assert!(!later_group_shows(&s), "the other comp hid it");
        s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
        assert!(later_group_shows(&s), "the backup from before the comps, with {history_states} states");

        s.execute("layerComp.apply", json!({"comp": plain})).unwrap();
        let group = later_group(&s);
        s.execute("layer.hideLayers", json!({"layer": group.0})).unwrap();
        s.execute("layerComp.apply", json!({"comp": plain})).unwrap();
        s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
        assert!(!later_group_shows(&s), "the backup keeps the hide, with {history_states} states");
    }
}

/// A reopened or duplicated document has no history of the comps applied before (#32322).
#[test]
fn a_group_an_earlier_comp_hid_keeps_its_backup_in_a_reopened_or_duplicated_document() {
    for copy in ["psd", "pcraft", "duplicate"] {
        let (mut s, plain, hides_group) = session_with_a_later_group();
        s.execute("layerComp.apply", json!({"comp": hides_group})).unwrap();
        s.execute("layerComp.apply", json!({"comp": plain})).unwrap();
        match copy {
            "psd" => {
                let bytes = photocraft_io::export(doc(&s), "psd", &Default::default()).unwrap().bytes;
                s.add_document(photocraft_io::import("x.psd", &bytes).unwrap().document, None);
            }
            "pcraft" => {
                let bytes = photocraft_format::save_to_bytes(doc(&s), &Default::default()).unwrap();
                s.add_document(photocraft_format::load_from_bytes(&bytes).unwrap(), None);
            }
            _ => drop(s.execute("image.duplicate", json!({})).unwrap()),
        }
        assert!(!later_group_shows(&s), "{copy}: as saved");
        s.execute("layerComp.apply", json!({"comp": plain})).unwrap();
        s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
        assert!(later_group_shows(&s), "{copy}: the backup from before the comps");

        s.execute("layerComp.apply", json!({"comp": plain})).unwrap();
        let group = later_group(&s);
        s.execute("layer.setProps", json!({"layer": group.0, "visible": false})).unwrap();
        s.execute("layerComp.apply", json!({"comp": plain})).unwrap();
        s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
        assert!(!later_group_shows(&s), "{copy}: a hide of one's own is an edit");
    }
}
