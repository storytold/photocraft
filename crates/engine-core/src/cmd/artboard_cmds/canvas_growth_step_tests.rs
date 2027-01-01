//! #30863: every artboard command grows the canvas by the same whole steps when a board sticks out
//! past an edge: `S * (over / S + 1)`, with `S` chosen once per change from the pre-growth canvas
//! (canvas width/height up to 1,048,576 px, and 1024 px on both axes above that).

use super::*;
use photocraft_geom::Rect;

fn doc_session(width: u32, height: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": width, "height": height, "background": "white"})).unwrap();
    s
}

fn size(s: &Session) -> (u32, u32) {
    let d = &s.active().unwrap().doc;
    (d.size.width, d.size.height)
}

fn board_rect(s: &Session, id: LayerId) -> Rect {
    s.active().unwrap().doc.layer(id).unwrap().artboard().unwrap().rect
}

fn add_raster(s: &mut Session, name: &str, r: Rect) -> LayerId {
    s.edit("add raster", |doc, active| {
        let fmt = doc.pixel_format();
        let mut l = Layer::raster(name, fmt);
        l.surface_mut().unwrap().fill_rect(r, &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
        let id = doc.insert_above(None, l);
        *active = Some(id);
        Ok(id)
    })
    .unwrap()
}

fn raster_bounds(s: &Session, id: LayerId) -> Rect {
    s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().content_bounds()
}

#[test]
fn new_artboard_matches_measured_table_and_area_threshold() {
    // 800x600: right edge 1600 (exact multiple of S=800) adds one more step -> 2400.
    let mut s = doc_session(800, 600);
    s.execute("layer.new.artboard", json!({"rect": [800, 0, 800, 600]})).unwrap();
    assert_eq!(size(&s), (2400, 600));

    // 800x600: right edge 2200 (over=1400, S=800 -> 2*800) -> 2400.
    let mut s = doc_session(800, 600);
    s.execute("layer.new.artboard", json!({"rect": [1400, 0, 800, 600]})).unwrap();
    assert_eq!(size(&s), (2400, 600));

    // 800x600: left -801, top -1 -> 2400x1200, content shifted +1600, +600.
    let mut s = doc_session(800, 600);
    let mark = add_raster(&mut s, "Mark", Rect::new(10, 20, 30, 40));
    s.active_mut().unwrap().color_samplers.push([5.0, 6.0]);
    let r = s.execute("layer.new.artboard", json!({"rect": [-801, -1, 400, 300]})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    assert_eq!(size(&s), (2400, 1200));
    assert_eq!(board_rect(&s, id), Rect::new(799, 599, 1199, 899));
    assert_eq!(raster_bounds(&s, mark), Rect::new(1610, 620, 1630, 640));
    assert_eq!(s.active().unwrap().color_samplers, [[1605.0, 606.0]]);
    assert!(s.undo());
    assert_eq!(size(&s), (800, 600));
    assert_eq!(raster_bounds(&s, mark), Rect::new(10, 20, 30, 40));

    // Exact area limit: 1747x600 = 1,048,200 <= 1,048,576 -> S=1747 -> 3494 wide.
    let mut s = doc_session(1747, 600);
    s.execute("layer.new.artboard", json!({"rect": [1000, 0, 748, 600]})).unwrap();
    assert_eq!(size(&s), (3494, 600));

    // 1748x600 = 1,048,800 > 1,048,576 -> S=1024 -> 2772 wide.
    let mut s = doc_session(1748, 600);
    s.execute("layer.new.artboard", json!({"rect": [1000, 0, 749, 600]})).unwrap();
    assert_eq!(size(&s), (2772, 600));

    // Shape does not matter: 2000x400 = 800,000 <= 1,048,576 -> S=2000 -> 4000 wide.
    let mut s = doc_session(2000, 400);
    s.execute("layer.new.artboard", json!({"rect": [1000, 0, 1001, 400]})).unwrap();
    assert_eq!(size(&s), (4000, 400));

    // 3000x600 = 1,800,000 > 1,048,576 -> S=1024 -> 4024 wide.
    let mut s = doc_session(3000, 600);
    s.execute("layer.new.artboard", json!({"rect": [2000, 0, 1001, 600]})).unwrap();
    assert_eq!(size(&s), (4024, 600));

    // Artboard drawn 400..900 on 800x600 (without exactFit) -> 1600 wide.
    let mut s = doc_session(800, 600);
    s.execute("layer.new.artboard", json!({"rect": [400, 0, 500, 600]})).unwrap();
    assert_eq!(size(&s), (1600, 600));
}

#[test]
fn step_is_chosen_once_per_change_and_exact_edge_grows_nothing() {
    // 1000x1000 = 1,000,000 <= 1,048,576 -> S=1000 on both sides of one change.
    // Board -1..1001 sticks out 1 px on left (+1000) and 1 px on right (+1000) -> 3000 wide, shift +1000.
    let mut s = doc_session(1000, 1000);
    let mark = add_raster(&mut s, "Mark", Rect::new(50, 60, 70, 80));
    let r = s.execute("layer.new.artboard", json!({"rect": [-1, 0, 1002, 1000]})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    assert_eq!(size(&s), (3000, 1000));
    assert_eq!(board_rect(&s, id), Rect::new(999, 0, 2001, 1000));
    assert_eq!(raster_bounds(&s, mark), Rect::new(1050, 60, 1070, 80));

    // Board edge exactly on every canvas edge (over == 0) grows nothing.
    let mut s = doc_session(800, 600);
    let r = s.execute("layer.new.artboard", json!({"rect": [0, 0, 800, 600]})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    assert_eq!(size(&s), (800, 600));
    assert_eq!(board_rect(&s, id), Rect::new(0, 0, 800, 600));
}

#[test]
fn editing_and_moving_an_artboard_use_the_same_step_rule() {
    // Edit Artboard to right edge 801 on 800x600 -> 1600 wide, single undo restores.
    let mut s = doc_session(800, 600);
    let id = LayerId(s.execute("layer.new.artboard", json!({"rect": [100, 100, 400, 300]})).unwrap()["layer"].as_u64().unwrap());
    assert_eq!(size(&s), (800, 600));
    s.execute("layer.artboard.set", json!({"layer": id.0, "width": 701})).unwrap();
    assert_eq!(size(&s), (1600, 600));
    assert!(s.undo());
    assert_eq!(size(&s), (800, 600));

    // Multi-board `layers` resize uses the same rule.
    s.execute("layer.artboard.set", json!({"layers": [id.0], "width": 701, "resizeLayers": true})).unwrap();
    assert_eq!(size(&s), (1600, 600));
    assert!(s.undo());
    assert_eq!(size(&s), (800, 600));

    // Move Artboard at 400..600 by -500 -> -100..100, over_left=100 -> 1600 wide, content +800.
    let mut s = doc_session(800, 600);
    let mark = add_raster(&mut s, "Mark", Rect::new(10, 20, 30, 40));
    let id = LayerId(s.execute("layer.new.artboard", json!({"rect": [400, 100, 200, 200]})).unwrap()["layer"].as_u64().unwrap());
    s.execute("layer.translate", json!({"layer": id.0, "dx": -500, "dy": 0})).unwrap();
    assert_eq!(size(&s), (1600, 600));
    assert_eq!(board_rect(&s, id), Rect::new(700, 100, 900, 300));
    assert_eq!(raster_bounds(&s, mark), Rect::new(810, 20, 830, 40));
    assert!(s.undo());
    assert_eq!(size(&s), (800, 600));
    assert_eq!(board_rect(&s, id), Rect::new(400, 100, 600, 300));
    assert_eq!(raster_bounds(&s, mark), Rect::new(10, 20, 30, 40));
}

#[test]
fn from_group_and_from_layers_use_the_same_step_rule() {
    // Artboard from Group: 800x600 with group reaching 1600 -> 2400 wide.
    let mut s = doc_session(800, 600);
    let group = s
        .edit("group", |doc, active| {
            let fmt = doc.pixel_format();
            let mut l = Layer::raster("Layer 1", fmt);
            l.surface_mut().unwrap().fill_rect(Rect::new(100, 100, 1600, 400), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
            let id = doc.insert_above(None, Layer::group("Group 1", vec![l]));
            *active = Some(id);
            Ok(id)
        })
        .unwrap();
    s.execute("layer.new.artboardFromGroup", json!({"layer": group.0})).unwrap();
    assert_eq!(size(&s), (2400, 600));
    assert!(s.undo());
    assert_eq!(size(&s), (800, 600));

    // Artboard from Layers: 800x600 with layer at 600..801 -> 1600 wide, single undo restores.
    let mut s = doc_session(800, 600);
    let layer = add_raster(&mut s, "L1", Rect::new(600, 100, 801, 300));
    s.execute("layer.select", json!({"layer": layer.0})).unwrap();
    s.execute("layer.new.artboardFromLayers", json!({})).unwrap();
    assert_eq!(size(&s), (1600, 600));
    assert!(s.undo());
    assert_eq!(size(&s), (800, 600));

    // Artboard from Layers on 1748x600 (> 1,048,576 px) -> S=1024 -> 2772 wide.
    let mut s = doc_session(1748, 600);
    let layer = add_raster(&mut s, "L1", Rect::new(1500, 100, 1749, 300));
    s.execute("layer.select", json!({"layer": layer.0})).unwrap();
    s.execute("layer.new.artboardFromLayers", json!({})).unwrap();
    assert_eq!(size(&s), (2772, 600));
}

#[test]
fn add_beside_and_duplicate_in_same_doc_use_the_same_step_rule() {
    // `+` button right on 800x600 with board 0..800 -> new board 900..1700 (over=900, S=800 -> +1600 -> 2400).
    let mut s = doc_session(800, 600);
    let id = LayerId(s.execute("layer.new.artboard", json!({"rect": [0, 0, 800, 600]})).unwrap()["layer"].as_u64().unwrap());
    s.execute("layer.artboard.addBeside", json!({"layer": id.0, "side": "right"})).unwrap();
    assert_eq!(size(&s), (2400, 600));
    assert!(s.undo());
    assert_eq!(size(&s), (800, 600));

    // `+` button left on 800x600 with board 0..800 -> new board -900..-100 (over_left=900, S=800 -> +1600 -> 2400, shift +1600).
    let r = s.execute("layer.artboard.addBeside", json!({"layer": id.0, "side": "left"})).unwrap();
    let left_id = LayerId(r["layer"].as_u64().unwrap());
    assert_eq!(size(&s), (2400, 600));
    assert_eq!(board_rect(&s, left_id), Rect::new(700, 0, 1500, 600));
    assert_eq!(board_rect(&s, id), Rect::new(1600, 0, 2400, 600));
    assert_eq!(r["rect"], json!([700, 0, 800, 600]));
    assert!(s.undo());
    assert_eq!(size(&s), (800, 600));
    assert_eq!(board_rect(&s, id), Rect::new(0, 0, 800, 600));

    // `+` button with duplicate=true on right (800x600 -> 2400x600).
    s.execute("layer.artboard.addBeside", json!({"layer": id.0, "side": "right", "duplicate": true})).unwrap();
    assert_eq!(size(&s), (2400, 600));
    assert!(s.undo());
    assert_eq!(size(&s), (800, 600));

    // Duplicating a board in the same document (`layer.duplicate`): 800x600 with board 0..800 -> copy 900..1700 -> 2400 wide.
    s.execute("layer.select", json!({"layer": id.0})).unwrap();
    s.execute("layer.duplicate", json!({})).unwrap();
    assert_eq!(size(&s), (2400, 600));
    assert!(s.undo());
    assert_eq!(size(&s), (800, 600));

    // Duplicating on a large canvas (1748x600, S=1024): board 0..1748 -> copy 1848..3596 (over=1848 -> 2*1024=2048 -> 3796).
    let mut s = doc_session(1748, 600);
    let id = LayerId(s.execute("layer.new.artboard", json!({"rect": [0, 0, 1748, 600]})).unwrap()["layer"].as_u64().unwrap());
    s.execute("layer.select", json!({"layer": id.0})).unwrap();
    s.execute("layer.duplicate", json!({})).unwrap();
    assert_eq!(size(&s), (3796, 600));
}

#[test]
fn duplicating_left_keeps_pixels_the_canvas_shift_brings_back_in_range() {
    // A board child with a pixel 48 px above the coordinate limit. The copy goes 900 px left, which
    // alone would cut the pixel; the fit's shift of +1600 first puts it in range, as before #30863.
    let mut s = doc_session(800, 600);
    let id = LayerId(s.execute("layer.new.artboard", json!({"rect": [0, 0, 800, 600]})).unwrap()["layer"].as_u64().unwrap());
    let low = i32::MIN + 48;
    let child = s
        .edit("add far pixel", |doc, _| {
            let fmt = doc.pixel_format();
            let mut l = Layer::raster("Far", fmt);
            l.surface_mut().unwrap().fill_rect(Rect::new(low, 10, low + 1, 11), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
            let cid = l.id;
            doc.layer_mut(id).unwrap().children_mut().unwrap().push(l);
            Ok(cid)
        })
        .unwrap();
    let r = s.execute("layer.artboard.addBeside", json!({"layer": id.0, "side": "left", "duplicate": true})).unwrap();
    let copy = LayerId(r["layer"].as_u64().unwrap());
    assert_eq!(size(&s), (2400, 600));
    assert_eq!(board_rect(&s, copy), Rect::new(700, 0, 1500, 600));
    assert_eq!(board_rect(&s, id), Rect::new(1600, 0, 2400, 600));
    // The original's pixel moved with the document; the copy's is 900 px left of it.
    assert_eq!(raster_bounds(&s, child), Rect::new(low + 1600, 10, low + 1601, 11));
    let copied = {
        let doc = &s.active().unwrap().doc;
        doc.layer(copy).unwrap().children().unwrap().iter().find(|c| c.name.starts_with("Far")).unwrap().surface().unwrap().content_bounds()
    };
    assert_eq!(copied, Rect::new(low + 700, 10, low + 701, 11));
}

#[test]
fn moving_several_selected_boards_grows_the_canvas_once_in_one_step() {
    // Boards 0..100 and 700..800 on 800x600, both moved right by 900: the move fits once from 800 wide (S=800) -> 2400.
    let mut s = doc_session(800, 600);
    let a = LayerId(s.execute("layer.new.artboard", json!({"rect": [0, 0, 100, 600]})).unwrap()["layer"].as_u64().unwrap());
    let b = LayerId(s.execute("layer.new.artboard", json!({"rect": [700, 0, 100, 600]})).unwrap()["layer"].as_u64().unwrap());
    let steps = s.active().unwrap().history.past_len();
    s.execute("layer.select", json!({"layers": [a.0, b.0]})).unwrap();
    s.execute("layer.translate", json!({"dx": 900, "dy": 0})).unwrap();
    assert_eq!(size(&s), (2400, 600));
    assert_eq!((board_rect(&s, a).x0, board_rect(&s, b).x0), (900, 1600));
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
    assert!(s.undo());
    assert_eq!(size(&s), (800, 600));
}

#[test]
fn moving_several_boards_by_artboard_set_ignores_lock_position_and_fits_once() {
    // As above, but through `layer.artboard.set` (the Artboard tool): a board with Lock Position still moves, as a
    // single board does, and the move is one undoable step that fits the canvas once.
    let mut s = doc_session(800, 600);
    let a = LayerId(s.execute("layer.new.artboard", json!({"rect": [0, 0, 100, 600]})).unwrap()["layer"].as_u64().unwrap());
    let b = LayerId(s.execute("layer.new.artboard", json!({"rect": [700, 0, 100, 600]})).unwrap()["layer"].as_u64().unwrap());
    s.execute("layer.select", json!({"layer": a.0})).unwrap();
    s.execute("layer.lockLayers", json!({"position": true})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    let moved = s.execute("layer.artboard.set", json!({"layers": [a.0, b.0], "dx": 900, "dy": 0, "historyName": "Move"})).unwrap();
    assert_eq!(moved, json!({"layers": [a.0, b.0]}));
    assert_eq!(size(&s), (2400, 600));
    assert_eq!((board_rect(&s, a).x0, board_rect(&s, b).x0), (900, 1600));
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
    assert!(s.undo());
    assert_eq!(size(&s), (800, 600));
    assert_eq!((board_rect(&s, a).x0, board_rect(&s, b).x0), (0, 700));
    // A board that would leave the 32-bit range refuses the whole move: none moves.
    let err = s.execute("layer.artboard.set", json!({"layers": [a.0, b.0], "dx": i32::MAX - 100, "dy": 0}));
    assert!(err.is_err());
    assert_eq!((board_rect(&s, a).x0, board_rect(&s, b).x0), (0, 700));
    // Other edits do not combine with a move.
    assert!(s.execute("layer.artboard.set", json!({"layers": [a.0, b.0], "dx": 5, "width": 60, "resizeLayers": true})).is_err());
}

#[test]
fn a_left_copy_keeps_its_width_when_the_fit_clamps_far_boards() {
    // An imported board far out right, and another one a pixel above the canvas. The fit's exact fallback shifts the
    // document down by one pixel, which clamps the far board's edges; the copy, placed left of it, is not clamped.
    let mut s = doc_session(800, 600);
    let far = LayerId(s.execute("layer.new.artboard", json!({"rect": [0, 0, 800, 600]})).unwrap()["layer"].as_u64().unwrap());
    let top = LayerId(s.execute("layer.new.artboard", json!({"rect": [0, 0, 1, 1]})).unwrap()["layer"].as_u64().unwrap());
    s.edit("place imported boards", |doc, _| {
        doc.layer_mut(far).and_then(Layer::artboard_mut).unwrap().rect = Rect::new(1_073_741_423, 0, 1_073_742_223, 600);
        doc.layer_mut(top).and_then(Layer::artboard_mut).unwrap().rect = Rect::new(0, -1, 1, 0);
        Ok(())
    })
    .unwrap();
    let r = s.execute("layer.artboard.addBeside", json!({"layer": far.0, "side": "left", "duplicate": true})).unwrap();
    let copy = LayerId(r["layer"].as_u64().unwrap());
    assert_eq!(board_rect(&s, copy).width(), 800, "the copy keeps the size of the board it was made from");
}

#[test]
fn growth_past_max_canvas_keeps_exact_fallback() {
    // 299,500 x 100 = 29,950,000 px > 1,048,576 -> S=1024.
    // Stepping by 1024 would reach 300,524 > MAX_DIMENSION (300,000), so fallback grows exactly to 299,600.
    let mut s = doc_session(299_500, 100);
    s.execute("layer.new.artboard", json!({"rect": [299_000, 0, 600, 100]})).unwrap();
    assert_eq!(size(&s), (299_600, 100));
}

#[test]
fn batch_duplicate_artboards_fits_canvas_once_from_original_size() {
    // 800x600 canvas with boards [0,0,300,300] and [400,0,400,300].
    // Duplicating both places copies at 900..1200 and 1300..1700.
    // One fit from the original 800x600 canvas uses S=800 -> width 2400 (not 3200 from two fits).
    let mut s = doc_session(800, 600);
    let b1 = LayerId(s.execute("layer.new.artboard", json!({"rect": [0, 0, 300, 300]})).unwrap()["layer"].as_u64().unwrap());
    let b2 = LayerId(s.execute("layer.new.artboard", json!({"rect": [400, 0, 400, 300]})).unwrap()["layer"].as_u64().unwrap());
    assert_eq!(size(&s), (800, 600));
    s.execute("layer.select", json!({"layers": [b1.0, b2.0]})).unwrap();
    let r = s.execute("layer.duplicate", json!({})).unwrap();
    let copies: Vec<LayerId> = r["layers"].as_array().unwrap().iter().map(|v| LayerId(v.as_u64().unwrap())).collect();
    assert_eq!(copies.len(), 2);
    assert_eq!(size(&s), (2400, 600));
    assert_eq!(board_rect(&s, copies[0]), Rect::new(900, 0, 1200, 300));
    assert_eq!(board_rect(&s, copies[1]), Rect::new(1300, 0, 1700, 300));
    assert!(s.undo());
    assert_eq!(size(&s), (800, 600));
}

#[test]
fn moving_mixed_board_and_loose_layer_fits_canvas_once_from_original_size() {
    // 800x600 canvas, board [0,0,100,100], loose raster [700,200,100,100].
    // Moving both by dx=+900 with nest=false puts board at 900..1000 and loose raster at 1600..1700.
    // One fit from 800x600 uses S=800 -> width 2400 (not 3200 from two fits).
    let mut s = doc_session(800, 600);
    let board = LayerId(s.execute("layer.new.artboard", json!({"rect": [0, 0, 100, 100]})).unwrap()["layer"].as_u64().unwrap());
    let loose = add_raster(&mut s, "Loose", Rect::new(700, 200, 800, 300));
    assert_eq!(size(&s), (800, 600));
    s.execute("layer.select", json!({"layers": [board.0, loose.0]})).unwrap();
    s.execute("layer.translate", json!({"dx": 900, "dy": 0, "nest": false})).unwrap();
    assert_eq!(size(&s), (2400, 600));
    assert_eq!(board_rect(&s, board), Rect::new(900, 0, 1000, 100));
    assert_eq!(raster_bounds(&s, loose), Rect::new(1600, 200, 1700, 300));
    assert!(s.undo());
    assert_eq!(size(&s), (800, 600));

    // Left overhang on a mixed selection also fits once with S=800 and shifts color samplers once.
    // Board [700,0,800,100] and loose raster [0,200,100,300] moved by dx=-900 -> board -200..-100,
    // loose -900..-800 -> over_left=900, S=800 -> +1600 -> width 2400, single shift +1600.
    let mut s = doc_session(800, 600);
    let board = LayerId(s.execute("layer.new.artboard", json!({"rect": [700, 0, 100, 100]})).unwrap()["layer"].as_u64().unwrap());
    let loose = add_raster(&mut s, "Loose", Rect::new(0, 200, 100, 300));
    s.active_mut().unwrap().color_samplers.push([50.0, 60.0]);
    s.execute("layer.select", json!({"layers": [board.0, loose.0]})).unwrap();
    s.execute("layer.translate", json!({"dx": -900, "dy": 0, "nest": false})).unwrap();
    assert_eq!(size(&s), (2400, 600));
    assert_eq!(board_rect(&s, board), Rect::new(1400, 0, 1500, 100));
    assert_eq!(raster_bounds(&s, loose), Rect::new(700, 200, 800, 300));
    assert_eq!(s.active().unwrap().color_samplers, [[1650.0, 60.0]]);
    assert!(s.undo());
    assert_eq!(size(&s), (800, 600));
    assert_eq!(s.active().unwrap().color_samplers, [[50.0, 60.0]]);
}
