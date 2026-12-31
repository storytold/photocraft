use super::*;

/// A 20 × 14 PNG whose every pixel is different, or its negative.
fn picture(negative: bool) -> Vec<u8> {
    let shade = |v: u8| if negative { 255 - v } else { v };
    let px: Vec<u8> = (0..14u8).flat_map(|y| (0..20u8).flat_map(move |x| [x * 12, y * 17, x * 5 + y * 9].map(shade))).collect();
    let image = photocraft_codecs::Image::from_u8(20, 14, photocraft_codecs::ChannelLayout::Rgb, px).unwrap();
    photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap()
}

/// A document of 120 × 90 with a tiled [`picture`] at (30, 25).
fn tiled_session(tiling: Value) -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 120, "height": 90})).unwrap();
    let source = SmartSource::Embedded { file_name: "tile.png".into(), bytes: Arc::new(picture(false)) };
    let object = SmartObject::new(source, Affine::translate(30.0, 25.0), None);
    let id = s
        .edit("Place", |doc, active| {
            let layer = Layer::new("tile", LayerContent::Smart(object));
            let id = layer.id;
            doc.layers.push(layer);
            *active = Some(id);
            Ok(id)
        })
        .unwrap();
    let mut params = json!({"layer": id.0});
    params.as_object_mut().unwrap().extend(tiling.as_object().unwrap().clone());
    s.execute(SET_TILING, params).unwrap();
    (s, id)
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn object(doc: &Document, id: LayerId) -> &SmartObject {
    let LayerContent::Smart(sm) = &doc.layer(id).unwrap().content else { panic!("not a smart object") };
    sm
}

/// The largest difference in a sample between what `id` shows and a drawing of it from its source with nothing kept.
fn off_from_redraw(doc: &Document, id: LayerId) -> u8 {
    crate::smart_cmds::purge_stack_cache();
    let mut fresh = doc.layer(id).unwrap().clone();
    assert!(refresh_layer(doc, &mut fresh).unwrap());
    let shown = object(doc, id).cache.as_ref().unwrap();
    assert!(doc.bounds().contains_rect(&shown.content_bounds()), "copies past the canvas");
    let r = doc.bounds();
    let fresh = fresh.surface().unwrap().to_interleaved(r);
    shown.to_interleaved(r).iter().zip(&fresh).map(|(a, b)| a.abs_diff(*b)).max().unwrap()
}

fn holes(doc: &Document, id: LayerId) -> usize {
    let (shown, r) = (object(doc, id).cache.as_ref().unwrap(), doc.bounds());
    shown.to_interleaved(r).as_chunks::<4>().0.iter().filter(|p| p[3] != 255).count()
}

#[test]
fn copies_cover_the_canvas_after_every_edit_of_the_placement_or_the_canvas() {
    let edits = [
        ("layer.translate", json!({"dx": 47, "dy": -31})),
        ("edit.transform", json!({"scaleX": 160, "scaleY": 70})),
        ("edit.transform", json!({"rotate": 25})),
        ("layer.translate", json!({"dx": -13, "dy": 22})),
        ("image.canvasSize", json!({"width": 200, "height": 150, "anchor": "topLeft"})),
        ("image.crop", json!({"x": 20, "y": 10, "width": 130, "height": 85})),
        ("image.imageRotation.90cw", json!({})),
        ("image.imageSize", json!({"width": 170, "height": 260})),
        ("layer.duplicate", json!({})),
        ("edit.transform", json!({"scaleX": 1200, "scaleY": 1200})),
    ];
    let (mut s, _) = tiled_session(json!({}));
    for (command, params) in edits {
        s.execute(command, params).unwrap_or_else(|e| panic!("{command}: {e}"));
        let id = s.active().unwrap().active_layer.unwrap();
        assert_eq!(holes(doc(&s), id), 0, "holes after {command}");
        // A strip sampled on its own can round the last bit the other way.
        assert!(off_from_redraw(doc(&s), id) <= 1, "stale copies after {command}");
    }
}

#[test]
fn a_drag_shows_what_the_move_commits() {
    for turn in [0.0, 25.0] {
        let (mut s, id) = tiled_session(json!({"down": "mirror"}));
        s.execute("edit.transform", json!({"rotate": turn, "scaleX": 130, "scaleY": 130})).unwrap();
        let shown = crate::layer_multi_cmds::moved(doc(&s), &[id], 33, 21).unwrap();
        assert_eq!(holes(&shown, id), 0);
        s.execute("layer.translate", json!({"dx": 33, "dy": 21, "nest": false})).unwrap();
        let area = shown.bounds();
        let [a, b] = [&shown, doc(&s)].map(|d| object(d, id).cache.as_ref().unwrap().to_interleaved(area));
        // Other tests may purge what is kept in between, and a strip sampled on its own can round the other way.
        assert!(a.iter().zip(&b).all(|(a, b)| a.abs_diff(*b) <= 1), "turned by {turn}");
    }
}

/// A step that moves the object and changes its contents too leaves none of the old pixels behind.
#[test]
fn new_contents_on_a_moved_object_replace_every_copy() {
    let (mut s, id) = tiled_session(json!({}));
    s.execute("edit.transform", json!({"rotate": 25})).unwrap();
    s.edit("Replace and move", |doc, _| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(id).unwrap().content else { panic!("not a smart object") };
        sm.source = SmartSource::Embedded { file_name: "tile.png".into(), bytes: Arc::new(picture(true)) };
        // Drawn where it was, as Replace Contents does, then moved.
        refresh_or_fail_in(doc, id, &JobCtx::new())?;
        let LayerContent::Smart(sm) = &mut doc.layer_mut(id).unwrap().content else { panic!("not a smart object") };
        crate::smart_cmds::shift_smart(sm, 9, -4);
        Ok(())
    })
    .unwrap();
    assert!(off_from_redraw(doc(&s), id) <= 1);
}

#[test]
fn the_object_keeps_its_own_box() {
    let (mut s, id) = tiled_session(json!({}));
    let own = |s: &Session| crate::transform_cmds::whole_layer_bounds(doc(s), doc(s).layer(id).unwrap());
    assert_eq!(own(&s), Rect::new(30, 25, 50, 39));
    // Scaled about its own centre, not the canvas's.
    s.execute("edit.transform", json!({"scaleX": 200, "scaleY": 200})).unwrap();
    assert_eq!(own(&s), Rect::new(20, 18, 60, 46));
    s.execute(SET_TILING, json!({"enabled": false})).unwrap();
    assert_eq!(object(doc(&s), id).cache.as_ref().unwrap().content_bounds(), Rect::new(20, 18, 60, 46));
}

#[test]
fn a_bent_object_shows_alone_until_the_bend_is_cleared() {
    let (mut s, id) = tiled_session(json!({"across": "mirror"}));
    let before = object(doc(&s), id).cache.clone();
    s.execute("edit.transform", json!({"quad": [[30, 25], [50, 27], [48, 39], [30, 37]]})).unwrap();
    assert!(holes(doc(&s), id) > 0);
    // It can't be tiled in another way meanwhile, but the tiling it has can be taken away.
    for params in [json!({"across": "repeat"}), json!({})] {
        assert!(s.execute(SET_TILING, params).is_err());
    }
    s.execute(SET_TILING, json!({"enabled": false})).unwrap();
    assert_eq!(object(doc(&s), id).tiling, None);
    s.execute("history.undo", json!({})).unwrap();
    s.execute("history.undo", json!({})).unwrap();
    assert!(object(doc(&s), id).cache == before);
    // Cleared by a command, not by going back.
    s.execute("edit.transform", json!({"quad": [[30, 25], [50, 27], [48, 39], [30, 37]]})).unwrap();
    s.execute("layer.smartObjects.resetTransform", json!({})).unwrap();
    assert_eq!(holes(doc(&s), id), 0);
    assert!(off_from_redraw(doc(&s), id) <= 1);
}

/// With contents that can't be read the copies can't follow a change, which is refused instead of leaving gaps or pixels
/// of the old place.
#[test]
fn an_unreadable_object_refuses_what_it_cannot_be_redrawn_for() {
    let (mut s, id) = tiled_session(json!({}));
    s.edit("Lose the file", |doc, _| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(id).unwrap().content else { panic!("not a smart object") };
        sm.source = SmartSource::Linked { path: "/no/such/file.png".into() };
        Ok(())
    })
    .unwrap();
    crate::smart_cmds::purge_stack_cache();
    let before = doc(&s).clone();
    assert_eq!(object_box(before.layer(id).unwrap()), Some(Rect::new(30, 25, 50, 39)));
    for (command, params) in [
        ("layer.translate", json!({"dx": 9, "dy": 4})),
        ("edit.transform", json!({"rotate": 25})),
        ("edit.transform", json!({"quad": [[30, 25], [50, 27], [48, 39], [30, 37]]})),
        ("image.canvasSize", json!({"width": 200, "height": 150, "anchor": "topLeft"})),
    ] {
        let refused = s.execute(command, params).unwrap_err().to_string();
        assert!(refused.contains("can't be read"), "{command}: {refused}");
        assert!(doc(&s).layers == before.layers && doc(&s).bounds() == before.bounds(), "{command} changed something");
    }
    // Its pixels cover a smaller canvas as they are.
    s.execute("image.crop", json!({"x": 20, "y": 10, "width": 70, "height": 60})).unwrap();
    assert_eq!((holes(doc(&s), id), object_box(doc(&s).layer(id).unwrap())), (0, Some(Rect::new(10, 15, 30, 29))));
    // What doesn't touch the object goes on.
    s.execute("layer.new.layer", json!({})).unwrap();
}

/// Its position is the object's own: turning it over in place is no move, for a comp or anyone who asks.
#[test]
fn a_flip_in_place_leaves_the_object_where_it_is() {
    let (mut s, id) = tiled_session(json!({}));
    let here = |s: &Session| (object_box(doc(s).layer(id).unwrap()), photocraft_doc::comps::layer_position(doc(s).layer(id).unwrap()));
    let before = here(&s);
    assert_eq!(before.1, Some((30, 25)));
    s.execute("edit.transform", json!({"scaleX": -100})).unwrap();
    assert!(object(doc(&s), id).transform.m[0] < 0.0);
    assert_eq!(here(&s), before);
}

/// Bent, the object moves without its copies, whole also where it reaches past the canvas.
#[test]
fn the_pixels_of_the_object_alone_have_no_copies() {
    let (mut s, id) = tiled_session(json!({}));
    for (dx, turn) in [(0, 0.0), (-40, 0.0), (45, 25.0)] {
        s.execute("edit.transform", json!({"rotate": turn})).unwrap();
        s.execute("layer.translate", json!({"dx": dx, "dy": 0, "nest": false})).unwrap();
        let l = doc(&s).layer(id).unwrap();
        let (own, area) = own_pixels(doc(&s), l).unwrap();
        assert_eq!(area, object_box(l).unwrap());
        let opaque = own.to_interleaved(area).as_chunks::<4>().0.iter().filter(|p| p[3] > 127).count();
        assert!(opaque.abs_diff(20 * 14) <= 12, "{opaque} pixels at {area:?}");
    }
}

/// The layer named is judged, whatever is active.
#[test]
fn a_named_object_is_tiled_while_another_layer_is_active() {
    let (mut s, id) = tiled_session(json!({}));
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute(SET_TILING, json!({"layer": id.0, "across": "off"})).unwrap();
    assert_eq!(object(doc(&s), id).tiling.map(|t| t.across), Some(TileRepeat::Off));
}

/// A vector drawing's size is seldom whole pixels: its copies meet all the same, at the drawing's own spacing.
#[test]
fn copies_of_a_vector_drawing_meet_without_a_seam() {
    let svg =
        |w: f64, h: f64| format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}"><rect width="100%" height="100%" fill="blue"/></svg>"#);
    for (w, h, k) in [(4.0, 4.0, 1.1), (18.9, 12.3, 1.0), (30.5, 20.0, 0.37), (7.0, 5.0, 3.3)] {
        for turn in [0.0f64, 25.0] {
            let (mut s, id) = tiled_session(json!({}));
            let (sin, cos) = turn.to_radians().sin_cos();
            s.edit("Vector", |doc, _| {
                let LayerContent::Smart(sm) = &mut doc.layer_mut(id).unwrap().content else { panic!("not a smart object") };
                sm.source = SmartSource::Embedded { file_name: "tile.svg".into(), bytes: Arc::new(svg(w, h).into_bytes()) };
                sm.transform = Affine { m: [k * cos, k * sin, -k * sin, k * cos, 30.0, 25.0] };
                refresh_or_fail_in(doc, id, &JobCtx::new())
            })
            .unwrap();
            let sm = object(doc(&s), id);
            let size = sm.tiling.unwrap().contents.unwrap();
            assert!((f64::from(size[0]) - w).abs() < 1e-3 && (f64::from(size[1]) - h).abs() < 1e-3, "{size:?}");
            assert_eq!(holes(doc(&s), id), 0, "{w} x {h} at {k}, turned by {turn}");
        }
    }
}

/// A linked file changed back to what it was before finds its pixels ready: what is kept for moves is not of the other one.
#[test]
fn a_linked_file_changed_back_and_forth_shows_what_it_holds() {
    let dir = std::env::temp_dir().join(format!("photocraft-tiling-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("tile.png");
    let (mut s, id) = tiled_session(json!({}));
    let of = |w: u32, h: u32, colour: [u8; 3]| {
        let image = photocraft_codecs::Image::from_u8(w, h, photocraft_codecs::ChannelLayout::Rgb, colour.repeat((w * h) as usize)).unwrap();
        photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap()
    };
    let (a, b) = (of(4, 4, [200, 30, 30]), of(8, 8, [30, 30, 200]));
    std::fs::write(&path, &a).unwrap();
    s.edit("Link", |doc, _| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(id).unwrap().content else { panic!("not a smart object") };
        sm.source = SmartSource::Linked { path: path.to_string_lossy().into_owned() };
        refresh_or_fail_in(doc, id, &JobCtx::new())
    })
    .unwrap();
    for (bytes, side, blue) in [(&b, 8.0, true), (&a, 4.0, false), (&b, 8.0, true), (&a, 4.0, false)] {
        std::fs::write(&path, bytes).unwrap();
        s.edit("Update", |doc, _| refresh_or_fail_in(doc, id, &JobCtx::new())).unwrap();
        assert_eq!(object(doc(&s), id).tiling.unwrap().contents, Some([side; 2]));
        s.execute("layer.translate", json!({"dx": 3, "dy": 0, "nest": false})).unwrap();
        let p = object(doc(&s), id).cache.as_ref().unwrap().pixel(2, 2);
        assert_eq!(p[2] > p[0], blue, "{p:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Undoing an update of a linked file brings back the pixels of the old one: a move adds none of the new file's to them.
#[test]
fn a_move_after_an_undone_update_shows_one_version_of_the_file() {
    let dir = std::env::temp_dir().join(format!("photocraft-tiling-undo-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("tile.png");
    let write = |colour: [u8; 3]| {
        let image = photocraft_codecs::Image::from_u8(20, 14, photocraft_codecs::ChannelLayout::Rgb, colour.repeat(20 * 14)).unwrap();
        std::fs::write(&path, photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap()).unwrap();
    };
    let (mut s, id) = tiled_session(json!({}));
    s.execute("edit.transform", json!({"rotate": 25})).unwrap();
    write([200, 30, 30]);
    s.edit("Link", |doc, _| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(id).unwrap().content else { panic!("not a smart object") };
        sm.source = SmartSource::Linked { path: path.to_string_lossy().into_owned() };
        refresh_or_fail_in(doc, id, &JobCtx::new())
    })
    .unwrap();
    write([30, 30, 200]);
    s.edit("Update", |doc, _| refresh_or_fail_in(doc, id, &JobCtx::new())).unwrap();
    s.execute("history.undo", json!({})).unwrap();
    s.execute("layer.translate", json!({"dx": 31, "dy": 22, "nest": false})).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let r = doc(&s).bounds();
    let shown = object(doc(&s), id).cache.as_ref().unwrap().to_interleaved(r);
    let blue = |p: &[u8; 4]| p[2] > p[0];
    let pixels = shown.as_chunks::<4>().0;
    // The old one, or all of the new one where another test has purged what was kept.
    assert!(pixels.iter().all(|p| blue(p) == blue(&pixels[0])), "two versions in one picture");
}

/// Refused after all its checks passed, the command leaves a floating piece as it was.
#[test]
fn a_refused_tiling_leaves_a_floating_piece_floating() {
    let (mut s, id) = tiled_session(json!({}));
    // Fine with copies, which end at the canvas, but far too large alone.
    s.execute("edit.transform", json!({"scaleX": 9_000_000, "scaleY": 9_000_000})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("Paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(10, 10, 60, 60), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 20, "y": 20, "width": 20, "height": 20})).unwrap();
    s.execute("select.float", json!({"dx": 5, "dy": 5})).unwrap();
    let before = s.active().unwrap().history.past_len();
    s.execute(SET_TILING, json!({"layer": id.0, "enabled": false})).unwrap_err();
    assert!(s.active().unwrap().floating.is_some());
    assert_eq!(s.active().unwrap().history.past_len(), before);
}

/// The dead ends of measuring pixels: all of these work with the object, not with its copies.
#[test]
fn commands_that_measure_the_layer_take_the_object() {
    let (mut s, id) = tiled_session(json!({}));
    let own = Rect::new(30, 25, 50, 39);
    assert_eq!(crate::slice_cmds::layer_bounds(doc(&s).layer(id).unwrap()), own);
    s.execute("layer.translate", json!({"dx": 85, "dy": 0, "nest": false})).unwrap();
    assert_eq!(crate::extra_cmds::reveal_all_bounds(doc(&s)), Rect::new(0, 0, 135, 90));
    let placed = s.execute("layer.setPosition", json!({"layer": id.0, "x": 10, "y": 20})).unwrap();
    assert_eq!(placed["bounds"], json!([10, 20, 20, 14]));
    let board = s.execute("layer.new.artboardFromLayers", json!({})).unwrap();
    let board = LayerId(board["layer"].as_u64().unwrap());
    assert_eq!(doc(&s).layer(board).unwrap().artboard().map(|a| (a.rect.width(), a.rect.height())), Some((20, 14)));
}

/// A drag frame needs no resampling: it finds what the last drawing made, also for a second object with the same file.
#[test]
fn objects_with_the_same_contents_share_a_drawing_and_each_finds_it() {
    let (s, id) = tiled_session(json!({}));
    let first = doc(&s).layer(id).unwrap();
    let mut second = Layer::new("second", first.content.clone());
    let LayerContent::Smart(sm) = &mut second.content else { panic!("not a smart object") };
    sm.contents_id = SmartContentsId::fresh();
    let other = shown(sm, doc(&s));
    // Drawn again if another test purged in between.
    let both = (0..50).any(|_| {
        for l in [first, &second] {
            let (sm, tiling) = tiled(l).unwrap();
            let (image, scale) = source_drawn(doc(&s), sm).unwrap();
            place(doc(&s), &image, scale, sm, tiling, Some([0; 4])).unwrap();
        }
        let ready = READY.lock().unwrap_or_else(PoisonError::into_inner);
        let of = |known: &Shown| ready.iter().find(|r| r.shown == *known);
        of(&shown(object(doc(&s), id), doc(&s))).zip(of(&other)).is_some_and(|(a, b)| Arc::ptr_eq(&a.prepared, &b.prepared))
    });
    assert!(both);
}
