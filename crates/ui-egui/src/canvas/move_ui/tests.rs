use craft::behavior::CanvasView;
use craft::behavior::kurbo::Point;
use photocraft_engine::color_cmds::ColorExt;
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::ToolEvent;
use crate::state::Tool;

#[test]
fn dragging_a_layer_larger_than_the_canvas_redraws_what_comes_in_from_beyond_the_edge() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.sync_views();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, a| {
            doc.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(-32, -32, 96, 96), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    app.ui.tool = Tool::Move;
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    let m = egui::Modifiers::NONE;
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 32.0, y: 32.0, pressure: 1.0 }, m);
    let mut keys = Vec::new();
    for x in [42.0, 52.0] {
        crate::canvas::tool_event(&mut app, ToolEvent::Move { x, y: 32.0, pressure: 1.0 }, m);
        keys.push(super::display_doc(&mut app, 0).unwrap().1);
    }
    let st = app.session.active().unwrap();
    // From +10 to +20 the strip x 0..10 shows pixels that were off the canvas a frame ago.
    let r = super::damage(&app, st.doc.id, st.revision, keys[0], keys[1]).unwrap();
    assert_eq!(r, Rect::new(0, 0, 64, 64));
}

/// The Move tool shows how far it has moved the layer, ΔX/ΔY in whole pixels, as Photoshop
/// and Free Transform do (#5727): once the pointer moves, until the release.
#[test]
fn a_move_drag_reads_out_the_offset_it_will_commit() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.sync_views();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, a| {
            doc.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(16, 16, 32, 32), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    app.ui.tool = Tool::Move;
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    let m = egui::Modifiers::NONE;
    let rows = |r: craft::ui::canvas::ToolHostResponse| r.readout.map(|r| r.rows.into_iter().map(|(_, v)| v).collect::<Vec<_>>());
    // Pressed on the red square (16..32): with Auto-Select (on by default) an empty spot would
    // start the layer marquee instead of a move.
    let r = crate::canvas::tool_event_response(&mut app, ToolEvent::Down { x: 24.0, y: 24.0, pressure: 1.0 }, m);
    assert_eq!(rows(r), None, "pressed, not moved yet");
    let r = crate::canvas::tool_event_response(&mut app, ToolEvent::Move { x: 34.4, y: 20.8, pressure: 1.0 }, m);
    assert_eq!(rows(r), Some(vec!["10 px".to_string(), "3 px".to_string()]));
    let r = crate::canvas::tool_event_response(&mut app, ToolEvent::Up { x: 34.4, y: 20.8 }, m);
    assert_eq!(rows(r), None, "released");
}

/// A release past the ±10,000,000 px the preview and the readout show commits the offset they
/// showed, not the raw pointer distance.
#[test]
fn a_release_commits_the_offset_the_readout_caps_at() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 64, "height": 64, "background": "transparent"})).unwrap();
    app.sync_views();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session.execute("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
    app.session.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.session.execute("select.deselect", json!({})).unwrap();
    super::finish(&mut app, 2.5e7, -2.5e7);
    let st = app.session.active().unwrap();
    let s = st.active_layer.and_then(|id| st.doc.layer(id)).and_then(|l| l.surface()).unwrap();
    assert!(s.pixel(16 + 10_000_000, 16 - 10_000_000)[3] > 0.5, "moved by the capped offset");
}

/// A shape reaching past the canvas edge renders cut at the canvas, but its path goes on: a
/// drag frame must redraw where the rest of it was, or the cut edge stays behind (#3946).
#[test]
fn dragging_a_shape_past_the_canvas_edge_leaves_no_trail() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 64, "height": 64, "background": "transparent"})).unwrap();
    app.sync_views();
    let id = app.session.execute("shape.create", json!({"kind": "rect", "rect": [40, 16, 50, 32], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
    let id = photocraft_doc::LayerId(id);
    app.ui.tool = Tool::Move;
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    let m = egui::Modifiers::NONE;
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 50.0, y: 32.0, pressure: 1.0 }, m);
    let mut frames = Vec::new();
    for x in [40.0, 10.0] {
        crate::canvas::tool_event(&mut app, ToolEvent::Move { x, y: 32.0, pressure: 1.0 }, m);
        frames.push(super::display_doc(&mut app, 0).unwrap());
    }
    let st = app.session.active().unwrap();
    let r = super::damage(&app, st.doc.id, st.revision, frames[0].1, frames[1].1).unwrap();
    let alpha = |d: &photocraft_doc::Document, x, y| d.layer(id).and_then(|l| l.surface()).map_or(0.0, |s| s.pixel(x, y)[3]);
    for y in 0..64 {
        for x in 0..64 {
            if alpha(&frames[0].0, x, y) != alpha(&frames[1].0, x, y) {
                assert!(r.contains(x, y), "({x}, {y}) changed outside the redrawn {r:?}");
            }
        }
    }
}

/// #9329: an adjustment's mask slides over layers that stay put, so a Move drag of it changes
/// pixels away from where its bound in place sits. Every pixel that differs between two drag
/// frames' full composites must be inside the preview's damage (`None` redraws everything).
#[test]
fn dragging_a_masked_adjustment_redraws_the_layers_its_mask_slides_over() {
    for depth in [8, 32] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.session.execute("file.new", json!({"width": 64, "height": 64, "background": "transparent", "depth": depth})).unwrap();
        app.sync_views();
        // A small static layer at (8..16)², and an Invert masked to x 24..56, clear of it.
        app.session.execute("layer.new.layer", json!({})).unwrap();
        app.session.execute("select.rect", json!({"x": 8, "y": 8, "width": 8, "height": 8})).unwrap();
        app.session.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        app.session.execute("select.rect", json!({"x": 24, "y": 0, "width": 32, "height": 64})).unwrap();
        // Invert is refused in RGB 32-bit, so there a Black & White layer (red turns grey) takes its place.
        let kind = if depth == 32 { "blackWhite" } else { "invert" };
        app.session.execute(&format!("layer.newAdjustmentLayer.{kind}"), json!({})).unwrap();
        app.ui.tool = Tool::Move;
        app.ui.tool_options.move_auto_select = false;
        app.ui.extras.snap = false;
        app.ui.view.show.smart_guides = false;
        let m = egui::Modifiers::NONE;
        crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 40.0, y: 32.0, pressure: 1.0 }, m);
        let mut frames = Vec::new();
        // At -2 the mask (22..54) misses the small layer; at -20 (4..36) it covers it.
        for x in [38.0, 20.0] {
            crate::canvas::tool_event(&mut app, ToolEvent::Move { x, y: 32.0, pressure: 1.0 }, m);
            frames.push(super::display_doc(&mut app, 0).unwrap());
        }
        let st = app.session.active().unwrap();
        let r = super::damage(&app, st.doc.id, st.revision, frames[0].1, frames[1].1);
        let canvas = st.doc.bounds();
        let (a, b) = (photocraft_compose::render(&frames[0].0, canvas), photocraft_compose::render(&frames[1].0, canvas));
        let w = canvas.width() as usize;
        let mut changed = 0;
        for (i, (pa, pb)) in a.px.iter().zip(&b.px).enumerate() {
            if pa != pb {
                changed += 1;
                let (x, y) = (canvas.x0 + (i % w) as i32, canvas.y0 + (i / w) as i32);
                assert!(r.is_none_or(|r| r.contains(x, y)), "{depth}-bit: ({x}, {y}) changed outside the redrawn {r:?}");
            }
        }
        assert!(changed > 0, "{depth}-bit: the mask sliding over the small layer changes pixels");
    }
}

/// Dragging with an unlinked mask targeted moves the mask alone, shown live and committed;
/// with the mask linked (or the pixels targeted) the layer moves.
#[test]
fn dragging_with_an_unlinked_mask_targeted_moves_the_mask_alone() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for (linked, mask_target) in [(false, true), (false, false), (true, true)] {
        app.session.execute("file.new", json!({"width": 64, "height": 64, "background": "transparent"})).unwrap();
        app.sync_views();
        app.session.execute("layer.new.layer", json!({})).unwrap();
        app.session.execute("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
        app.session.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        app.session.execute("select.deselect", json!({})).unwrap();
        app.session.execute("layer.layerMask.revealAll", json!({})).unwrap();
        app.session.execute("layer.layerMask.linked", json!({"linked": linked})).unwrap();
        app.ui.mask_target = mask_target;
        app.ui.tool = Tool::Move;
        app.ui.extras.snap = false;
        app.ui.view.show.smart_guides = false;
        let m = egui::Modifiers::NONE;
        crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 16.0, y: 16.0, pressure: 1.0 }, m);
        crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 36.0, y: 16.0, pressure: 1.0 }, m);
        let shown = shown(&mut app).unwrap().0;
        let id = app.session.active().unwrap().active_layer.unwrap();
        let layer_moved = |d: &photocraft_doc::Document| d.layer(id).and_then(|l| l.surface()).is_some_and(|s| s.pixel(28, 16)[3] > 0.5);
        let alone = !linked && mask_target;
        assert_eq!(layer_moved(&shown), !alone, "preview, linked {linked} mask target {mask_target}");
        crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 36.0, y: 16.0 }, m);
        let d = &app.session.active().unwrap().doc;
        assert_eq!(layer_moved(d), !alone, "commit, linked {linked} mask target {mask_target}");
    }
}

/// Mid-drag on a painted layer: is the layer shown at the pointer?
fn live(outline: bool) -> bool {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.sync_views();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session.execute("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
    app.session.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.session.execute("select.deselect", json!({})).unwrap();
    app.session.edit_prefs(|p| p.interface.show_bounding_box_when_dragging_layer = outline);
    app.ui.tool = Tool::Move;
    let m = egui::Modifiers::NONE;
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 16.0, y: 16.0, pressure: 1.0 }, m);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 30.0, y: 20.0, pressure: 1.0 }, m);
    let shown = super::display_doc(&mut app, 0).is_some();
    assert_eq!(shown, super::showing(&app));
    shown
}

/// Plates stored as solid ink hold no tiles, but clearing the strip a drag uncovers writes some along its whole length:
/// on a very tall canvas that is past the limit. Empty plates write nothing (#25413).
#[test]
fn clearing_solid_ink_plates_counts_toward_the_limit() {
    use photocraft_color::{ColorMode, PixelFormat, SampleType};
    let over = |density: f32| {
        let mut doc = photocraft_doc::Document::new("inks", photocraft_geom::Size::new(1024, 300_000), ColorMode::Multichannel, SampleType::F32);
        let mut background = photocraft_doc::Layer::raster("Background", doc.pixel_format());
        background.locks.transparency = true;
        background.locks.position = true;
        let id = background.id;
        doc.layers = vec![background].into();
        let plate = photocraft_raster::Surface::with_default(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false), &[density]);
        let ink = photocraft_doc::AlphaChannel { spot: Some((photocraft_color::Color::BLACK, 0.0)), ..photocraft_doc::AlphaChannel::new("Ink", plate) };
        doc.channels = vec![ink; 3];
        super::exceeds(&doc, &[id], super::LIVE_LIMIT, false)
    };
    assert!(over(1.0), "solid plates");
    assert!(!over(0.0), "empty plates");
}

/// A layer past the pixel-memory limit isn't copied for each frame of a drag (#6114, #6163).
#[test]
fn layers_over_the_limit_are_not_followed_live() {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    session.execute("layer.new.layer", json!({})).unwrap();
    session.execute("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
    session.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    let st = session.active().unwrap();
    let id = st.active_layer.unwrap();
    let one_tile = u64::from(photocraft_geom::TILE_SIZE.unsigned_abs()).pow(2) * 4;
    assert!(super::exceeds(&st.doc, &[id], one_tile - 1, false), "a tile of pixels is over a limit below its size");
    assert!(super::exceeds(&st.doc, &[id], one_tile * 4 - 1, false), "a shift can write four tiles for each stored one");
    assert!(!super::exceeds(&st.doc, &[id], u64::MAX, false), "nothing is over an unlimited drag");
    assert!(!super::exceeds(&st.doc, &[], 0, false), "no layers hold no pixels");
    assert!(!super::exceeds(&st.doc, &[id], super::LIVE_LIMIT, false), "an ordinary layer follows the pointer");
}

/// A drag whose layers are past the limit shows no live copy (the outline and arrow stay), and
/// the release still moves the layer once (#6114, #6163).
#[test]
fn a_drag_over_the_limit_shows_no_live_copy_and_still_commits() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.sync_views();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session.execute("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
    app.session.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.session.execute("select.deselect", json!({})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    // Enough stored tiles, all sharing one allocation, to be past the limit before the drag starts.
    let step = photocraft_geom::TILE_SIZE;
    app.session
        .edit("paint", |doc, a| {
            let surface = doc.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap();
            let tile_bytes = u64::from(step.unsigned_abs()).pow(2) * surface.format().bytes_per_pixel() as u64;
            let count = (super::LIVE_LIMIT / (tile_bytes * 2) + 2) as i32; // a row writes about (n + 1) x 2 tiles
            let tile = surface.solid_tile(&[1.0, 0.0, 0.0, 1.0]);
            surface.put_tiles((0..count).map(|x| (photocraft_geom::TileCoord::new(x, 0), tile.clone())));
            Ok(())
        })
        .unwrap();
    app.ui.tool = Tool::Move;
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    let m = egui::Modifiers::NONE;
    let to = 16.0 + f64::from(step); // a whole tile, so the release shares the tiles too
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 16.0, y: 16.0, pressure: 1.0 }, m);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: to, y: 16.0, pressure: 1.0 }, m);
    // A layer over the limit isn't copied for the frame: the canvas shows the document as it was, or, once the
    // drag's snapshot has arrived from its thread (whenever that is), with the moving layer hidden under it.
    match super::display_doc(&mut app, 0) {
        Some((shown, _)) => assert!(!shown.layer(id).unwrap().visible, "a layer over the limit isn't copied for the frame"),
        None => assert!(!super::showing(&app)),
    }
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: to, y: 16.0 }, m);
    let d = &app.session.active().unwrap().doc;
    assert!(d.layer(id).and_then(|l| l.surface()).is_some_and(|s| s.pixel(to as i32, 16)[3] > 0.5), "the release moved the layer");
}

/// What a live drag frame writes is the tiles the content can reach, not four per stored tile for
/// every layer: a dense photo stays live, isolated tiles (each straddles four) don't (#6114).
#[test]
fn the_estimate_counts_reachable_target_tiles_and_what_moved_target_copies() {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 64, "height": 64, "background": "transparent"})).unwrap();
    session.execute("layer.new.layer", json!({})).unwrap();
    let step = photocraft_geom::TILE_SIZE;
    let tile_bytes = u64::from(step.unsigned_abs()).pow(2) * 4;
    let tiles_over_limit = (super::LIVE_LIMIT / tile_bytes + 1) as i32;
    // A dense block of the same number of stored tiles as the sparse one below.
    let side = (f64::from(tiles_over_limit / 4)).sqrt() as i32;
    session
        .edit("paint", |doc, a| {
            let surface = doc.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap();
            let tile = surface.solid_tile(&[1.0, 0.0, 0.0, 1.0]);
            surface.put_tiles((0..side * side).map(|i| (photocraft_geom::TileCoord::new(i % side, i / side), tile.clone())));
            Ok(())
        })
        .unwrap();
    let st = session.active().unwrap();
    let id = st.active_layer.unwrap();
    assert!(!super::exceeds(&st.doc, &[id], super::LIVE_LIMIT, false), "a dense layer writes about as many tiles as it stores");
    // The same count of isolated tiles: each straddles four target tiles.
    let sparse = tiles_over_limit / 4 + 1;
    session
        .edit("paint", |doc, a| {
            let surface = doc.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap();
            let tile = surface.solid_tile(&[1.0, 0.0, 0.0, 1.0]);
            surface.put_tiles((0..sparse).map(|i| (photocraft_geom::TileCoord::new(i * 10, i * 10 + 1000), tile.clone())));
            Ok(())
        })
        .unwrap();
    let st = session.active().unwrap();
    assert!(super::exceeds(&st.doc, &[id], super::LIVE_LIMIT, false), "isolated tiles each write up to four");
    // Only the mask is copied when an unlinked mask is dragged alone: the huge content isn't charged.
    session.execute("layer.layerMask.revealAll", json!({})).unwrap();
    session.execute("layer.layerMask.linked", json!({"linked": false})).unwrap();
    let st = session.active().unwrap();
    assert!(super::exceeds(&st.doc, &[id], 1, false), "dragging the layer copies its content");
    assert!(!super::exceeds(&st.doc, &[id], super::LIVE_LIMIT / 4, true), "dragging the unlinked mask alone copies the mask only");
}

/// Layers moving whole and masks moving alone spend one budget between them.
#[test]
fn whole_layers_and_lone_masks_share_the_live_limit() {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    session.execute("layer.new.layer", json!({})).unwrap();
    session.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    let whole = session.active().unwrap().active_layer.unwrap();
    session.execute("layer.new.layer", json!({})).unwrap();
    session.execute("layer.layerMask.hideAll", json!({})).unwrap();
    session.execute("layer.layerMask.linked", json!({"linked": false})).unwrap();
    let alone = session.active().unwrap().active_layer.unwrap();
    session
        .edit("mask", |doc, _| {
            doc.layer_mut(alone).unwrap().mask.as_mut().unwrap().surface.fill_rect(Rect::new(8, 8, 16, 16), &[1.0]);
            Ok(())
        })
        .unwrap();
    let doc = &session.active().unwrap().doc;
    let aim = super::MoveAim::Mask;
    // The smallest limit each group fits in on its own.
    let fits = |w: &[_], a: &[_]| (0..64).map(|p| 1u64 << p).find(|&l| !super::over_live_limit(doc, w, a, aim, l)).unwrap();
    let larger = fits(&[whole], &[]).max(fits(&[], &[alone]));
    assert!(fits(&[], &[alone]) > 1, "the mask costs something");
    assert!(super::over_live_limit(doc, &[whole], &[alone], aim, larger), "together they are over what either fits in");
}

/// A group moves its contents whole; a group's unlinked mask dragged alone leaves them where they are.
#[test]
fn the_estimate_follows_a_group_into_its_contents() {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 64, "height": 64, "background": "transparent"})).unwrap();
    session.execute("layer.new.layer", json!({})).unwrap();
    let inner = session.active().unwrap().active_layer.unwrap();
    session
        .edit("paint", |doc, a| {
            let surface = doc.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap();
            let tile = surface.solid_tile(&[1.0, 0.0, 0.0, 1.0]);
            surface.put_tiles((0..600).map(|i| (photocraft_geom::TileCoord::new(i * 10, i * 10), tile.clone())));
            Ok(())
        })
        .unwrap();
    let group = session.execute("layer.new.group", json!({})).unwrap()["layer"].as_u64().unwrap();
    session.execute("layer.moveTo", json!({"layer": inner.0, "target": group, "position": "into"})).unwrap();
    let group = photocraft_doc::LayerId(group);
    let st = session.active().unwrap();
    assert!(super::exceeds(&st.doc, &[group], super::LIVE_LIMIT, false), "the group's contents are shifted with it");
    session.execute("layer.layerMask.revealAll", json!({"layer": group.0})).unwrap();
    session.execute("layer.layerMask.linked", json!({"layer": group.0, "linked": false})).unwrap();
    let st = session.active().unwrap();
    assert!(st.doc.layer(group).is_some_and(|l| l.mask.as_ref().is_some_and(|m| !m.linked)), "the group has an unlinked mask");
    assert!(!super::exceeds(&st.doc, &[group], super::LIVE_LIMIT, true), "an unlinked group mask dragged alone leaves the contents");
}

/// A surface of `columns` × `rows` whole tiles, taking turns among `colors` tiles of one colour each.
fn tiled(columns: i32, rows: i32, colors: i32, sample: photocraft_color::SampleType) -> photocraft_raster::Surface {
    let mut s = photocraft_raster::Surface::new(photocraft_color::PixelFormat::new(photocraft_color::ColorMode::Rgb, sample, true));
    let tiles: Vec<_> = (0..colors).map(|i| s.solid_tile(&[i as f32 / colors as f32, 1.0, 0.5, 1.0])).collect();
    // Uneven steps, so blocks of neighbours hardly repeat.
    let pick = |x: i32, y: i32| tiles[((x * x * 7 + y * y * 11 + x * y * 5) % colors) as usize].clone();
    s.put_tiles((0..rows).flat_map(|y| (0..columns).map(move |x| (x, y))).map(|(x, y)| (photocraft_geom::TileCoord::new(x, y), pick(x, y))));
    s
}

/// The estimate is about what a shift writes. A photo, whose tiles all differ, costs its tiles plus one edge row and
/// column, not four for each stored one; the inside of a solid fill is one shared tile before and after, so only its
/// edge counts.
#[test]
fn the_estimate_is_about_what_a_shift_writes() {
    use photocraft_color::SampleType;
    let t = photocraft_geom::TILE_SIZE;
    let mut photo = tiled(0, 0, 1, SampleType::U8);
    for (i, c) in Rect::new(0, 0, 5 * t, 4 * t).tiles().enumerate() {
        photo.fill_rect(c.rect(), &[i as f32 / 20.0, 1.0, 0.5, 1.0]);
    }
    let mut solid = tiled(0, 0, 1, SampleType::U16);
    solid.fill_rect(Rect::new(0, 0, 8 * t, 8 * t), &[1.0, 0.0, 0.0, 1.0]);
    for (what, s) in [("an 8-bit photo", photo), ("a solid 16-bit fill", solid)] {
        let moved = s.translated(100, 50, photocraft_compose::bounds::content_bounds(&s));
        let written = moved.tiles().map(|(_, tile)| std::sync::Arc::as_ptr(tile)).collect::<std::collections::HashSet<_>>().len() as u64;
        let estimate = super::shift_bytes(&s) / (u64::from(t.unsigned_abs()).pow(2) * s.format().bytes_per_pixel() as u64);
        assert!(written <= estimate && 2 * estimate <= 3 * written, "{what}: {estimate} tiles estimated, {written} written");
    }
}

/// Ordinary photos and large solid layers keep the live drag (#6114).
#[test]
fn photos_and_large_solid_layers_are_within_the_live_limit() {
    use photocraft_color::SampleType;
    for (what, s) in [
        ("a 36 MP 8-bit photo", tiled(29, 20, 97, SampleType::U8)),
        ("a 24 MP 16-bit photo", tiled(24, 16, 97, SampleType::U16)),
        ("a filled 12000 × 12000 16-bit layer", tiled(47, 47, 1, SampleType::U16)),
    ] {
        let size = photocraft_geom::Size::new(12_000, 12_000);
        let mut doc = photocraft_doc::Document::new("large", size, photocraft_color::ColorMode::Rgb, s.format().sample);
        let mut layer = photocraft_doc::Layer::raster("Large", s.format());
        *layer.surface_mut().unwrap() = s;
        let id = layer.id;
        doc.layers = vec![layer].into();
        assert!(!super::exceeds(&doc, &[id], super::LIVE_LIMIT, false), "{what}");
    }
}

/// Content off the tile grid: the 2 × 2 blocks round its stored tiles reach a column and a row
/// past what a shift writes, which is at most the tiles the content can reach.
#[test]
fn the_estimate_is_capped_by_what_the_content_reaches() {
    let format = photocraft_color::PixelFormat::RGBA8;
    let mut s = photocraft_raster::Surface::new(format);
    s.fill_rect(Rect::new(128, 128, 384, 384), &[1.0, 0.0, 0.0, 1.0]);
    let tile = u64::from(photocraft_geom::TILE_SIZE.unsigned_abs()).pow(2) * format.bytes_per_pixel() as u64;
    assert_eq!(s.tile_count(), 4, "a tile-sized square straddles four tiles");
    assert_eq!(super::shift_bytes(&s), 4 * tile, "it reaches (1 + 1) × (1 + 1) target tiles, not the nine blocks round its tiles");
}

/// `shift_smart` shifts a smart object's filter mask with it: the estimate counts it.
#[test]
fn the_estimate_counts_a_smart_filter_mask() {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 64, "height": 64, "background": "transparent"})).unwrap();
    session.execute("layer.new.layer", json!({})).unwrap();
    session.execute("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
    session.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    session.execute("select.deselect", json!({})).unwrap();
    session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let id = session.active().unwrap().active_layer.unwrap();
    assert!(!super::exceeds(&session.active().unwrap().doc, &[id], super::LIVE_LIMIT, false), "a small smart object");
    session
        .edit("paint", |doc, a| {
            let photocraft_doc::LayerContent::Smart(sm) = &mut doc.layer_mut(a.unwrap()).unwrap().content else { panic!("not a smart object") };
            let mut mask = photocraft_doc::LayerMask::hide_all();
            // Isolated tiles, each written as four by a shift: past the limit at one byte a pixel.
            let tile = mask.surface.solid_tile(&[1.0]);
            let count = (super::LIVE_LIMIT / (1 << 16) / 4 + 1) as i32;
            mask.surface.put_tiles((0..count).map(|i| (photocraft_geom::TileCoord::new(i * 10, 0), tile.clone())));
            sm.filter_mask = Some(mask);
            Ok(())
        })
        .unwrap();
    assert!(super::exceeds(&session.active().unwrap().doc, &[id], super::LIVE_LIMIT, false), "the filter mask moves with it");
}

#[test]
fn bounding_box_preference_turns_the_live_drag_off() {
    assert!(live(false), "by default the layer follows the pointer");
    assert!(!live(true), "with the preference on, only the outline and arrow move");
}

/// A `depth`-bit transparent document whose layer holds a red square (8..24)² and a blue one
/// (40..56)×(8..24), the red one selected; the Move tool with Auto-Select on.
fn selected_pixels(depth: u32) -> (Box<PhotocraftApp>, photocraft_doc::LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let id = add_selected_pixels(&mut app, depth);
    (app, id)
}

/// Opens [`selected_pixels`]'s document in `app`.
fn add_selected_pixels(app: &mut PhotocraftApp, depth: u32) -> photocraft_doc::LayerId {
    app.session.execute("file.new", json!({"width": 64, "height": 64, "background": "transparent", "depth": depth})).unwrap();
    app.sync_views();
    for (x, color) in [(40, "#0000ff"), (8, "#ff0000")] {
        app.session.execute("select.rect", json!({"x": x, "y": 8, "width": 16, "height": 16})).unwrap();
        app.session.execute("edit.fill", json!({"color": color})).unwrap();
    }
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = true;
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    // The selection's contextual task bar (#16752) hangs under the selection and would take the presses below.
    app.ui.panels.context_task_bar = false;
    app.session.active().unwrap().active_layer.unwrap()
}

fn alpha(app: &PhotocraftApp, id: photocraft_doc::LayerId, x: i32, y: i32) -> f32 {
    app.session.active().unwrap().doc.layer(id).unwrap().surface().unwrap().rgba(x, y)[3]
}

fn offset(app: &PhotocraftApp) -> Option<(i32, i32)> {
    photocraft_engine::float_cmds::floating(app.session.active().unwrap()).map(|f| f.offset)
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], m: egui::Modifiers) {
    crate::canvas::tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, m);
    crate::canvas::tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, m);
    crate::canvas::tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, m);
}

/// ↩ through the app's key handling.
fn enter(app: &mut PhotocraftApp) {
    crate::canvas::testing::key(app, egui::Key::Enter, egui::Modifiers::NONE);
}

/// #578: a Move drag that starts inside the selection drags the selected pixels (without an
/// Auto-Select pick), not the layer; ↩ drops them as one "Move" step that one undo takes back.
#[test]
fn with_a_selection_the_move_tool_moves_only_the_selected_pixels() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for depth in [8, 16, 32] {
        let id = add_selected_pixels(&mut app, depth);
        let steps = app.session.active().unwrap().history.past_len();
        drag(&mut app, [16.0, 16.0], [26.0, 21.0], egui::Modifiers::NONE);
        assert_eq!(offset(&app), Some((10, 5)), "{depth}-bit: floating");
        let shown = shown(&mut app).unwrap().0;
        let shown_alpha = |x, y| shown.layer(id).unwrap().surface().unwrap().rgba(x, y)[3];
        assert!(shown_alpha(10, 10) == 0.0 && shown_alpha(30, 25) == 1.0, "{depth}-bit: shown moved");
        enter(&mut app);
        assert_eq!(offset(&app), None, "{depth}-bit: ↩ dropped it");
        assert_eq!(alpha(&app, id, 10, 10), 0.0, "{depth}-bit: the hole is transparent");
        assert_eq!(alpha(&app, id, 30, 25), 1.0, "{depth}-bit: the red square moved");
        assert_eq!(alpha(&app, id, 48, 16), 1.0, "{depth}-bit: the unselected blue one stayed");
        let st = app.session.active().unwrap();
        assert_eq!(st.doc.selection.as_ref().unwrap().content_bounds(), Rect::new(18, 13, 34, 29), "{depth}-bit");
        assert_eq!((st.history.past_len(), st.history.undo_label()), (steps + 1, Some("Move")), "{depth}-bit");
        assert!(app.session.undo());
        assert!(alpha(&app, id, 10, 10) == 1.0 && alpha(&app, id, 30, 25) == 0.0, "{depth}-bit: undone");
    }
}

/// ⌥ copies the selected pixels (no layer copy), ⇧ locks the drag to multiples of 45°.
#[test]
fn alt_copies_and_shift_constrains_the_selected_pixels() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for depth in [8, 16, 32] {
        let id = add_selected_pixels(&mut app, depth);
        let layers = app.session.active().unwrap().doc.layers.len();
        drag(&mut app, [16.0, 16.0], [30.0, 28.0], egui::Modifiers::ALT | egui::Modifiers::SHIFT);
        assert_eq!(offset(&app), Some((13, 13)), "{depth}-bit: 45°");
        app.run("select.drop", json!({})).unwrap();
        assert_eq!(app.session.active().unwrap().doc.layers.len(), layers, "{depth}-bit: no layer copy");
        assert!(alpha(&app, id, 10, 10) == 1.0 && alpha(&app, id, 35, 35) == 1.0, "{depth}-bit: original and copy");
        assert!(app.session.undo());
        assert_eq!(alpha(&app, id, 35, 35), 0.0, "{depth}-bit: undone");
    }
}

/// #7538: a loose marquee round the red square shrinks to it as the drag starts: the canvas
/// outlines the moved pixels while they float, and the dropped selection is theirs. Alt-drag
/// (a copy) too.
#[test]
fn dragging_selected_pixels_shrinks_the_ants_to_them() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for (depth, m) in [8, 16, 32].into_iter().flat_map(|depth| [(depth, egui::Modifiers::NONE), (depth, egui::Modifiers::ALT)]) {
        add_selected_pixels(&mut app, depth);
        let active = app.session.active_index().unwrap();
        app.session.execute("select.rect", json!({"x": 2, "y": 2, "width": 30, "height": 30})).unwrap();
        drag(&mut app, [16.0, 16.0], [26.0, 21.0], m);
        assert_eq!(offset(&app), Some((10, 5)), "{depth}-bit, {m:?}: floating");
        let ants = crate::canvas::floating_outline(&app, active).map(|s| s.content_bounds());
        assert_eq!(ants, Some(Rect::new(8, 8, 24, 24)), "{depth}-bit, {m:?}: the ants hug the red square");
        assert!(crate::canvas::floating_outline(&app, active + 1).is_none(), "only the active document's");
        app.run("select.drop", json!({})).unwrap();
        let sel = app.session.active().unwrap().doc.selection.as_ref().map(|s| s.content_bounds());
        assert_eq!(sel, Some(Rect::new(18, 13, 34, 29)), "{depth}-bit, {m:?}: dropped");
        assert!(crate::canvas::floating_outline(&app, active).is_none(), "nothing floats");
    }
}

/// ⌘-drag with a painting tool, from inside the selection, drags the selected pixels as the Move tool does, also when
/// ⌘ comes with the event (control channel, MCP) rather than as the held-key override.
#[test]
fn command_drag_with_a_painting_tool_moves_only_the_selected_pixels() {
    let (mut app, id) = selected_pixels(8);
    app.ui.tool = Tool::Brush;
    app.ui.tool_options.move_auto_select = false;
    let cmd = egui::Modifiers { mac_cmd: true, command: true, ..Default::default() };
    drag(&mut app, [16.0, 16.0], [26.0, 21.0], cmd);
    assert_eq!(offset(&app), Some((10, 5)), "the selected pixels float");
    // The piece now shows at (18..34, 13..29): a press there is inside the selection.
    drag(&mut app, [26.0, 21.0], [36.0, 26.0], cmd);
    assert_eq!(offset(&app), Some((20, 10)), "a second drag moves the same floating piece");
    app.run("select.drop", json!({})).unwrap();
    assert!(alpha(&app, id, 10, 10) == 0.0 && alpha(&app, id, 40, 30) == 1.0, "the red square moved");
    assert_eq!(alpha(&app, id, 48, 16), 1.0, "the unselected blue one stayed");
}

/// A click moves nothing and leaves nothing floating (Undo isn't spent putting it back).
#[test]
fn a_click_with_a_selection_moves_nothing() {
    let (mut app, id) = selected_pixels(8);
    let steps = app.session.active().unwrap().history.past_len();
    drag(&mut app, [16.0, 16.0], [16.0, 16.0], egui::Modifiers::NONE);
    assert_eq!(offset(&app), None);
    assert_eq!(app.session.active().unwrap().history.past_len(), steps);
    assert!(alpha(&app, id, 10, 10) == 1.0 && alpha(&app, id, 48, 16) == 1.0);
}

#[test]
fn arrow_keys_nudge_the_selected_pixels() {
    let (mut app, id) = selected_pixels(16);
    crate::move_mods::nudge(&mut app, 10.0, 0.0, false);
    crate::move_mods::nudge(&mut app, 0.0, 1.0, false);
    assert_eq!(offset(&app), Some((10, 1)));
    // ⌥ leaves the piece where it is and nudges a copy of it.
    crate::move_mods::nudge(&mut app, 1.0, 0.0, true);
    assert_eq!(offset(&app), Some((1, 0)));
    app.run("select.drop", json!({})).unwrap();
    assert!(alpha(&app, id, 10, 10) == 0.0 && alpha(&app, id, 18, 20) == 1.0 && alpha(&app, id, 34, 20) == 1.0);
    assert_eq!(alpha(&app, id, 48, 16), 1.0, "the layer itself didn't move");
}

#[test]
fn floating_selection_does_not_snap_to_its_own_starting_outline_or_preview_at_zero() {
    let (mut app, _id) = selected_pixels(8);
    app.ui.extras.snap = true;
    app.ui.view.snap_to.document_bounds = false;
    let m = egui::Modifiers::NONE;
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 16.0, y: 16.0, pressure: 1.0 }, m);
    assert!(super::display_doc(&mut app, 0).is_none(), "no preview composite at offset (0, 0) before the pointer moves");
    // A small 2 px move within the snap radius must move immediately instead of snapping back to (0, 0).
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 18.0, y: 17.0, pressure: 1.0 }, m);
    assert_eq!(super::floating_offset(&app), Some((2, 1)), "small drag moves without snapping to own selection bounds");
    assert!(super::display_doc(&mut app, 0).is_some(), "preview is shown once offset is non-zero");
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 18.0, y: 17.0 }, m);
    assert_eq!(offset(&app), Some((2, 1)));
}

/// Board "A" at (10, 10, 50, 50) holding a red square at (10..30)², and an empty board "B" at
/// (200, 20, 240, 60); the red layer selected, no selection, the Move tool without Auto-Select.
fn two_boards() -> (Box<PhotocraftApp>, photocraft_doc::LayerId, photocraft_doc::LayerId, photocraft_doc::LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 300, "height": 100, "background": "transparent"})).unwrap();
    app.sync_views();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    app.session.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.session.execute("select.deselect", json!({})).unwrap();
    let red = app.session.active().unwrap().active_layer.unwrap();
    let id = |v: serde_json::Value| photocraft_doc::LayerId(v["layer"].as_u64().unwrap());
    let a = id(app.session.execute("layer.new.artboardFromLayers", json!({"name": "A"})).unwrap());
    app.session.execute("layer.artboard.set", json!({"width": 40, "height": 40})).unwrap();
    let b = id(app.session.execute("layer.new.artboard", json!({"rect": [200, 20, 40, 40], "name": "B"})).unwrap());
    app.session.execute("layer.select", json!({"layer": red.0})).unwrap();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = false;
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    (app, red, a, b)
}

#[test]
fn auto_select_click_between_artboards_clears_the_layer_but_a_drag_still_selects() {
    let (mut app, red, _, _) = two_boards();
    let gap = [110.0, 40.0];
    let steps = app.session.active().unwrap().history.past_len();
    drag(&mut app, gap, gap, egui::Modifiers::NONE);
    assert_eq!(app.session.active().unwrap().selected_layers(), vec![red], "Auto-Select off");
    app.ui.tool_options.move_auto_select = true;
    drag(&mut app, gap, gap, egui::Modifiers::SHIFT);
    assert_eq!(app.session.active().unwrap().selected_layers(), vec![red], "Shift keeps the selection");
    drag(&mut app, gap, gap, egui::Modifiers::NONE);
    let st = app.session.active().unwrap();
    assert!(st.selected_layers().is_empty() && st.active_layer.is_none());
    assert_eq!(app.ui.tool, Tool::Move);
    assert_eq!(st.history.past_len(), steps);

    drag(&mut app, gap, [15.0, 15.0], egui::Modifiers::NONE);
    assert_eq!(app.session.active().unwrap().selected_layers(), vec![red], "the marquee picks the square");
}

/// #10218: a layer dragged with the Move tool from one artboard onto another joins that board
/// (Photoshop's auto-nesting), so it shows there instead of staying in its old board, clipped away.
/// ⌥-dragging does the same for the copy and leaves the original where it was.
#[test]
fn move_tool_drag_onto_another_artboard_nests_the_layer_there() {
    let (mut app, red, a, b) = two_boards();
    let board = |app: &PhotocraftApp, id| app.session.active().unwrap().doc.artboard_of(id);
    drag(&mut app, [20.0, 20.0], [210.0, 30.0], egui::Modifiers::NONE);
    assert_eq!(board(&app, red), Some(b), "the layer joined board B");
    // ⌥-drag it back onto A: the copy joins A, the original stays on B.
    drag(&mut app, [210.0, 30.0], [20.0, 20.0], egui::Modifiers::ALT);
    let st = app.session.active().unwrap();
    let copy = st.active_layer.unwrap();
    assert_ne!(copy, red, "the copy is active");
    assert_eq!(board(&app, copy), Some(a), "the copy joined board A");
    assert_eq!(board(&app, red), Some(b), "the original stayed on board B");
}

/// What the canvas shows of the active document's drag.
fn shown(app: &mut PhotocraftApp) -> Option<(std::sync::Arc<photocraft_doc::Document>, u64)> {
    let active = app.session.active_index()?;
    super::display_doc(app, active)
}

thread_local! {
    /// What this test's thread divides the areas by from which a drag counts as large ([`super::large_px`]), so its
    /// documents can be as many times smaller.
    pub(super) static AREA_DIVISOR: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
}

/// Keeps the snapshot renders waiting until the returned sender is dropped: a small document's would otherwise arrive
/// in the middle of a test that sends a picture of its own.
fn hold_renders() -> std::sync::mpsc::Sender<()> {
    let (held, dropped) = std::sync::mpsc::channel::<()>();
    let dropped = std::sync::Mutex::new(dropped);
    super::snapshot_pool().expect("the render threads").spawn_broadcast(move |_| {
        let _ = dropped.lock().map(|rx| rx.recv());
    });
    held
}

/// Waits for the render an earlier case left running: one runs at a time.
fn wait_for_render() {
    let started = std::time::Instant::now();
    while super::SnapshotSlot::take().is_none() {
        assert!(started.elapsed().as_secs() < 120, "the earlier snapshot render never ended");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// A document costly to drag in, the Move tool picked: many layers, and on the active one two bands, top and bottom,
/// between which the white background shows unless it's hidden.
fn banded() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    add_banded(&mut app, 1024, 512);
    app
}

/// Opens [`banded`]'s document, `width` × `height`, in `app`.
fn add_banded(app: &mut PhotocraftApp, width: i32, height: i32) {
    wait_for_render();
    AREA_DIVISOR.set(32);
    app.session.execute("file.new", json!({"width": width, "height": height})).unwrap();
    app.sync_views();
    let mut top = None;
    app.session
        .edit("stack", |doc, _| {
            while doc.walk().len() < super::MANY_LAYERS {
                let layer = photocraft_doc::Layer::raster("Empty", doc.pixel_format());
                top = Some(layer.id);
                doc.layers.push(layer);
            }
            Ok(())
        })
        .unwrap();
    app.session.execute("layer.select", json!({"layer": top.unwrap().0})).unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, a| {
            let s = doc.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap();
            s.fill_rect(Rect::new(0, 0, width, 32), &[1.0, 0.0, 0.0, 1.0]);
            s.fill_rect(Rect::new(0, height - 32, width, height), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    app.ui.tool = Tool::Move;
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
}

/// Starts a costly drag of the band layer.
fn start_costly_drag(app: &mut PhotocraftApp) {
    let m = egui::Modifiers::NONE;
    crate::canvas::tool_event(app, ToolEvent::Down { x: 600.0, y: 16.0, pressure: 1.0 }, m);
    crate::canvas::tool_event(app, ToolEvent::Move { x: 650.0, y: 31.0, pressure: 1.0 }, m);
    let _ = shown(app);
}

/// Releases the drag of [`start_costly_drag`].
fn end_costly_drag(app: &mut PhotocraftApp) {
    crate::canvas::tool_event(app, ToolEvent::Up { x: 650.0, y: 31.0 }, egui::Modifiers::NONE);
}

/// A setup step of a costly-drag case.
type Setup = fn(&mut PhotocraftApp);

/// A new layer above the band, grey over the canvas's lower half (over the bottom band, away from
/// where the drag starts), set up by `f`, the band selected again.
fn layer_above_band(app: &mut PhotocraftApp, f: fn(&mut photocraft_doc::Layer)) {
    let band = app.session.active().unwrap().active_layer.unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("above", |doc, a| {
            let l = doc.layer_mut(a.unwrap()).unwrap();
            l.surface_mut().unwrap().fill_rect(Rect::new(0, 256, 1024, 512), &[0.5, 0.5, 0.5, 1.0]);
            f(l);
            Ok(())
        })
        .unwrap();
    app.session.execute("layer.select", json!({"layer": band.0})).unwrap();
}

/// Paints the layer below the band under the top band, so the band shows there, and Auto-Select
/// picks it, once it is clipped to that layer.
fn paint_layer_below_band(app: &mut PhotocraftApp) {
    app.session
        .edit("base", |doc, a| {
            let at = doc.layers.iter().position(|l| Some(l.id) == *a).unwrap();
            let below = doc.layers[at - 1].id;
            doc.layer_mut(below).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 1024, 32), &[0.0, 0.0, 1.0, 1.0]);
            Ok(())
        })
        .unwrap();
}

/// A snapshot is the layers rendered alone and drawn over the canvas with plain alpha, so it can't
/// show a Multiply layer darkening what lies under it, a clipped layer cut by its base, an
/// adjustment or a Multiply layer above it applying to it, or layers clipped to it (#16770): such
/// costly drags keep their outline and arrow rather than show the layers as they won't look once
/// dropped.
#[test]
fn a_costly_drag_of_a_layer_blending_with_the_layers_around_it_keeps_its_outline() {
    let cases: [(&str, Setup); 6] = [
        ("in Multiply", |app| {
            app.session
                .edit("blend", |doc, a| {
                    doc.layer_mut(a.unwrap()).unwrap().blend = photocraft_doc::BlendMode::Multiply;
                    Ok(())
                })
                .unwrap();
        }),
        ("clipped to the layer below", |app| {
            paint_layer_below_band(app);
            app.session
                .edit("clip", |doc, a| {
                    doc.layer_mut(a.unwrap()).unwrap().clipped = true;
                    Ok(())
                })
                .unwrap();
        }),
        ("under an adjustment layer", |app| {
            let band = app.session.active().unwrap().active_layer.unwrap();
            app.session.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
            app.session.execute("layer.select", json!({"layer": band.0})).unwrap();
        }),
        ("under a Multiply layer", |app| layer_above_band(app, |l| l.blend = photocraft_doc::BlendMode::Multiply)),
        ("the base of a layer clipped to it", |app| layer_above_band(app, |l| l.clipped = true)),
        ("in a group clipped to the layer below", |app| {
            paint_layer_below_band(app);
            let band = app.session.active().unwrap().active_layer.unwrap();
            app.session.execute("layer.groupLayers", json!({})).unwrap();
            app.session
                .edit("clip", |doc, _| {
                    let group = doc.walk().iter().find(|(_, _, l)| l.children().is_some_and(|c| c.iter().any(|c| c.id == band))).map(|(_, _, l)| l.id);
                    doc.layer_mut(group.unwrap()).unwrap().clipped = true;
                    Ok(())
                })
                .unwrap();
            app.session.execute("layer.select", json!({"layer": band.0})).unwrap();
        }),
    ];
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for (case, setup) in cases {
        add_banded(&mut app, 1024, 512);
        setup(&mut app);
        start_costly_drag(&mut app);
        assert!(app.move_preview.as_ref().is_some_and(|p| p.too_big), "{case}: too costly to follow live");
        assert!(!super::snapshot_drag(&app), "{case}: no snapshot that would show the layer as it won't look once dropped");
        end_costly_drag(&mut app);
    }
}

/// A mask that reveals all but a stripe down the band's middle (`linked` or not).
fn striped_mask(linked: bool) -> photocraft_doc::LayerMask {
    let mut mask = photocraft_doc::LayerMask::reveal_all();
    mask.surface.fill_rect(Rect::new(256, 0, 512, 512), &[0.0]);
    mask.linked = linked;
    mask
}

/// Puts the band in a new group with a mask (`linked` or not), the band selected again.
fn band_in_masked_group(app: &mut PhotocraftApp, linked: bool) {
    let band = app.session.active().unwrap().active_layer.unwrap();
    app.session.execute("layer.groupLayers", json!({})).unwrap();
    app.session
        .edit("mask", |doc, _| {
            let group = doc.walk().iter().find(|(_, _, l)| l.children().is_some_and(|c| c.iter().any(|c| c.id == band))).map(|(_, _, l)| l.id);
            doc.layer_mut(group.unwrap()).unwrap().mask = Some(striped_mask(linked));
            Ok(())
        })
        .unwrap();
    app.session.execute("layer.select", json!({"layer": band.0})).unwrap();
}

/// Gives the band a mask (`linked` or not).
fn masked_band(app: &mut PhotocraftApp, linked: bool) {
    app.session
        .edit("mask", |doc, a| {
            doc.layer_mut(a.unwrap()).unwrap().mask = Some(striped_mask(linked));
            Ok(())
        })
        .unwrap();
}

/// The drop leaves a mask that stays put cutting the moved layers where it is: a group's mask when
/// the layers in it move (the group stays, its mask with it, linked or not), or a moving layer's
/// unlinked mask. A snapshot of the layers cut by it would carry the mask along: such costly drags
/// keep their outline and arrow. A linked mask moves with its layer, and the snapshot shows both.
// Native only: the web build keeps the outline (no thread to render a snapshot on).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_costly_drag_under_a_mask_that_stays_put_keeps_its_outline() {
    let cases: [(&str, Setup, bool); 4] = [
        ("in a group with a linked mask", |app| band_in_masked_group(app, true), false),
        ("in a group with an unlinked mask", |app| band_in_masked_group(app, false), false),
        ("with an unlinked mask", |app| masked_band(app, false), false),
        ("with a linked mask", |app| masked_band(app, true), true),
    ];
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for (case, setup, snapshot) in cases {
        add_banded(&mut app, 1024, 512);
        setup(&mut app);
        start_costly_drag(&mut app);
        assert!(app.move_preview.as_ref().is_some_and(|p| p.too_big), "{case}: too costly to follow live");
        assert_eq!(super::snapshot_drag(&app), snapshot, "{case}: a snapshot only where the mask moves along");
        end_costly_drag(&mut app);
    }
}

/// A pass-through group composites its children straight onto the layers below it, so a visible
/// adjustment inside it changes layers that stay put: a snapshot of the group alone can't show that.
#[test]
fn a_snapshot_of_a_pass_through_group_holding_an_adjustment_is_refused() {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    session.execute("layer.new.layer", json!({})).unwrap();
    session.execute("layer.groupLayers", json!({})).unwrap();
    let group = session.active().unwrap().doc.walk().iter().find(|(_, _, l)| l.children().is_some()).map(|(_, _, l)| l.id).unwrap();
    let alike = |session: &photocraft_engine::Session| super::snapshot_composites_alike(&session.active().unwrap().doc, &[group], &[group]);
    assert!(alike(&session), "a group of plain layers blends normally");
    let mut adjustment_id = None;
    session
        .edit("adjust", |doc, _| {
            let adjustment = photocraft_doc::Layer::new("invert", photocraft_doc::LayerContent::Adjustment(photocraft_doc::Adjustment::Invert));
            adjustment_id = Some(adjustment.id);
            doc.layer_mut(group).unwrap().children_mut().unwrap().push(adjustment);
            Ok(())
        })
        .unwrap();
    assert!(!alike(&session), "the adjustment inside the group applies to the layers that stay put");
    session
        .edit("hide", |doc, _| {
            doc.layer_mut(adjustment_id.unwrap()).unwrap().visible = false;
            Ok(())
        })
        .unwrap();
    assert!(alike(&session), "a hidden adjustment applies to nothing");
}

/// A base with a run of clipped layers above it: a snapshot shows them as they'll look only when
/// every visible layer of the clipping group moves along, however deep in the run a stationary
/// clipped layer sits, and a layer just above the run isn't part of it.
#[test]
fn a_snapshot_needs_the_whole_clipping_group_to_move() {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    for _ in 0..5 {
        session.execute("layer.new.layer", json!({})).unwrap();
    }
    session
        .edit("clip", |doc, _| {
            // Background, base, three clipped layers, then an unclipped layer on top.
            let ids: Vec<_> = doc.walk().iter().map(|(_, _, l)| l.id).collect();
            for &id in &ids[2..5] {
                doc.layer_mut(id).unwrap().clipped = true;
            }
            Ok(())
        })
        .unwrap();
    let ids: Vec<_> = session.active().unwrap().doc.walk().iter().map(|(_, _, l)| l.id).collect();
    let alike = |session: &photocraft_engine::Session, moving: &[usize]| {
        let moving: Vec<_> = moving.iter().map(|&i| ids[i]).collect();
        super::snapshot_composites_alike(&session.active().unwrap().doc, &moving, &moving)
    };
    assert!(alike(&session, &[1, 2, 3, 4]), "the whole clipping group moves");
    assert!(!alike(&session, &[1, 2, 3]), "the top clipped layer stays put");
    assert!(!alike(&session, &[4]), "the top clipped layer's base, below two clipped layers, stays put");
    assert!(alike(&session, &[5]), "the layer above the run isn't clipped");
    assert!(alike(&session, &[0]), "the background isn't a base: the layer above it isn't clipped");
    session
        .edit("hide", |doc, _| {
            doc.layer_mut(ids[4]).unwrap().visible = false;
            Ok(())
        })
        .unwrap();
    assert!(alike(&session, &[1, 2, 3]), "the stationary clipped layer is hidden");
}

/// Pattern Preview tiles the canvas, which one picture can't follow: a costly drag there keeps its
/// outline and arrow, and the layers stay in every copy.
#[test]
fn a_costly_drag_under_pattern_preview_keeps_its_outline() {
    let mut app = banded();
    app.ui.view.pattern_preview = true;
    start_costly_drag(&mut app);
    assert!(app.move_preview.as_ref().is_some_and(|p| p.too_big), "too costly to follow live");
    assert!(!super::snapshot_drag(&app), "no snapshot: the outline and arrow");
}

/// One snapshot renders at a time: a costly drag started while another's render still runs keeps
/// its outline, and once that render is done the next drag gets its snapshot again.
// Native only: the web build keeps the outline (no thread to render a snapshot on).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_costly_drag_while_a_snapshot_renders_keeps_its_outline() {
    let mut app = banded();
    let held = super::SnapshotSlot::take().expect("no render running");
    start_costly_drag(&mut app);
    assert!(!super::snapshot_drag(&app), "another render runs: the outline and arrow");
    end_costly_drag(&mut app);
    drop(held);
    app.session.execute("edit.undo", json!({})).unwrap();
    start_costly_drag(&mut app);
    assert!(super::snapshot_drag(&app), "free again: a snapshot");
}

/// The picture arrives as straight alpha, converted for the canvas display like the canvas itself:
/// a half-opaque red texel uploads as half-bright premultiplied red, not full red over half alpha.
// Native only: the web build keeps the outline (no thread to render a snapshot on).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_snapshot_uploads_straight_alpha_the_way_the_canvas_does() {
    let _held = hold_renders();
    let mut app = banded();
    start_costly_drag(&mut app);
    let (tx, rx) = std::sync::mpsc::channel();
    app.move_preview.as_mut().and_then(|p| p.snapshot.as_mut()).expect("a snapshot").rx = Some(rx);
    let mut px = photocraft_raster::scratch::take(1, [0.0; 4]);
    px[0] = [1.0, 0.0, 0.0, 0.5];
    tx.send(photocraft_compose::Buffer { rect: Rect::new(0, 0, 1, 1), px }).unwrap();
    let ctx = egui::Context::default();
    let xf = CanvasView::new(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 800.0)), Point::new(512.0, 256.0), 0.4);
    super::collect_snapshot(&mut app, &ctx);
    let _ = super::snapshot_shapes(&mut app, &ctx, &xf, 0);
    let mut delta = ctx.tex_manager().write().take_delta();
    let texel = delta
        .set
        .values()
        .flatten()
        .find_map(|d| {
            let egui::ImageData::Color(img) = &d.image;
            (img.size == [1, 1]).then(|| img.pixels[0])
        })
        .expect("the snapshot uploaded");
    // Handled here, as a renderer would.
    delta.clear();
    assert!(texel.a().abs_diff(128) <= 1 && texel.r().abs_diff(128) <= 1, "premultiplied half red: {texel:?}");
}

/// Only a drag over a large area of a document with many layers is too costly to redraw live:
/// a storyboard's photo (#12841), not an ordinary photo or a small layer.
#[test]
fn only_large_moves_in_documents_with_many_layers_are_too_costly_to_redraw_live() {
    let costly = |layers: usize, side: u32, bounds: Option<Rect>| {
        use photocraft_color::{ColorMode, SampleType};
        let mut doc = photocraft_doc::Document::new("stack", photocraft_geom::Size::new(side, side), ColorMode::Rgb, SampleType::U8);
        let format = doc.pixel_format();
        doc.layers = (0..layers).map(|_| photocraft_doc::Layer::raster("Empty", format)).collect::<Vec<_>>().into();
        super::costly_to_redraw(&doc, bounds)
    };
    AREA_DIVISOR.set(1);
    let (many, full) = (super::MANY_LAYERS, Rect::new(0, 0, 4096, 4096));
    assert!(!costly(many - 1, 4096, Some(full)), "few layers");
    assert!(costly(many, 4096, Some(full)), "16 MP under many layers");
    assert!(!costly(many, 4096, Some(Rect::new(0, 0, 4096, 4095))), "under 16 MP");
    assert!(!costly(many, 4096, Some(Rect::new(-8192, 0, 1, 4096))), "the area on the canvas counts");
    assert!(costly(many, 4096, None), "an unbounded layer");
    assert!(!costly(many, 1024, None), "an unbounded layer on a small canvas");
}

/// A costly drag shows a reduced picture of the moving layers alone at the pointer, over the
/// canvas with them hidden; the drop redraws only where they landed, not where they were too.
// Native only: the web build keeps the outline (no thread to render a snapshot on).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_costly_drag_shows_a_snapshot_and_its_drop_redraws_where_the_layers_land() {
    let held = hold_renders();
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    // Wider than a snapshot's longest side, so the picture is a reduced one.
    add_banded(&mut app, 2100, 256);
    let moving = app.session.active().unwrap().active_layer.unwrap();
    let m = egui::Modifiers::NONE;
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 1050.0, y: 16.0, pressure: 1.0 }, m);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 1150.0, y: 46.0, pressure: 1.0 }, m);
    assert!(super::display_doc(&mut app, 0).is_none(), "the canvas is unchanged until the snapshot arrives");
    assert!(super::snapshot_drag(&app), "no arrow: a snapshot is on its way");

    drop(held);
    let s = app.move_preview.as_mut().and_then(|p| p.snapshot.as_mut()).expect("a snapshot");
    let rect = s.rect;
    let buf = s.rx.take().unwrap().recv_timeout(std::time::Duration::from_secs(120)).expect("the snapshot render");
    let (w, h) = (buf.rect.width() as usize, buf.rect.height() as usize);
    assert!(w <= super::SNAPSHOT_SIDE as usize && h <= super::SNAPSHOT_SIDE as usize, "reduced: {w}×{h}");
    assert!(w < rect.width() as usize, "reduced: {w}");
    let at = |x: i32, y: i32| {
        let bx = (x - rect.x0) as usize * w / rect.width() as usize;
        let by = (y - rect.y0) as usize * h / rect.height() as usize;
        buf.px[by * w + bx]
    };
    assert!(at(1050, 16)[3] > 0.99, "the moving layer's band");
    assert!(at(1050, 128)[3] < 0.01, "the background and the other layers aren't in it");
    // Arrived: the next frame hides the layers under it.
    s.picture = Some(buf);

    let (shown, key) = super::display_doc(&mut app, 0).expect("the canvas with the moving layers hidden");
    assert!(super::is_preview_key(key));
    assert!(!shown.layer(moving).unwrap().visible, "hidden while its snapshot follows the pointer");

    let before = app.session.active().unwrap().revision;
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 1150.0, y: 46.0 }, m);
    let st = app.session.active().unwrap();
    assert_eq!(st.revision, before + 1, "one move");
    let (hidden, landed) = app.move_drop.as_ref().and_then(|d| d.landed).expect("a snapshot drop");
    assert_eq!(hidden, key);
    let canvas = Rect::new(0, 0, 2100, 256);
    assert_eq!(landed, rect.translate(100, 30).inflate(1).intersect(&canvas), "where the layers landed");
    // The move's own damage: where the layers were and are.
    let both = Some(canvas);
    let r = crate::canvas::textures::damage_since(&app, 0, (before, key), (st.revision, 0), 0, (before, both));
    let reach = crate::canvas::textures::effect_reach(&st.doc.layers);
    assert_eq!(r, Some(landed.inflate(reach)));
}

// The 16x16 fill at (8, 8) moves by (80, 80) in the overshoot preview.
const OVERSHOOT_BOUNDS: Rect = Rect::new(88, 88, 104, 104);

fn overshooting_move() -> (Box<PhotocraftApp>, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 128, "height": 128})).unwrap();
    app.sync_views();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session.execute("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
    app.session.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.session.execute("select.deselect", json!({})).unwrap();
    app.ui.tool = Tool::Move;
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    let m = egui::Modifiers::NONE;
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 16.0, y: 16.0, pressure: 1.0 }, m);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 96.0, y: 96.0, pressure: 1.0 }, m);
    let (_, key) = super::display_doc(&mut app, 0).expect("a live drag");
    assert!(super::is_preview_key(key));
    (app, key)
}

/// A release after the canvas showed one of the drag's previews, but not its final offset,
/// redraws the move's own damage and where that preview drew the layers, not the whole canvas:
/// the pointer went past both places before coming back.
#[test]
fn a_release_after_an_overshooting_preview_redraws_the_move_and_that_preview() {
    let (mut app, key) = overshooting_move();
    let before = app.session.active().unwrap().revision;
    // Released at (20, 9), far from the (80, 80) the canvas showed.
    super::finish(&mut app, 20.0, 9.0);
    let st = app.session.active().unwrap();
    // Where the layer was and is.
    let moved = Rect::new(8, 8, 44, 33);
    let r = crate::canvas::textures::damage_since(&app, 0, (before, key), (st.revision, 0), 0, (before, Some(moved))).expect("bounded");
    assert_eq!(r.union(&moved), r, "where the layer was and is");
    assert_eq!(r.union(&OVERSHOOT_BOUNDS), r, "where the preview drew it");
    assert_ne!(r, Rect::new(0, 0, 128, 128), "not the whole canvas");
}

/// Even when the release offset was previewed, an output that still shows the overshoot must clear it.
#[test]
fn a_release_only_reuses_the_preview_that_matches_the_committed_move() {
    for saw_final_preview in [false, true] {
        let (mut app, overshoot_key) = overshooting_move();
        let m = egui::Modifiers::NONE;
        crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 36.0, y: 25.0, pressure: 1.0 }, m);
        let (_, final_key) = super::display_doc(&mut app, 0).expect("a preview at the release offset");
        assert_ne!(overshoot_key, final_key);

        let st = app.session.active().unwrap();
        let before = st.revision;
        let cache_id = (st.doc.id, crate::canvas::GPU_OUTPUT);
        let (display, _) = crate::canvas::display::canvas_display(&app, &st.doc, None);
        let display_key = crate::canvas::display::texture_key(display.as_deref(), &st.doc);
        let seen_key = if saw_final_preview { final_key } else { overshoot_key };
        app.canvases.insert(cache_id, crate::canvas::CanvasCache { revision: before, preview_key: seen_key ^ display_key, on_gpu: true });

        crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 36.0, y: 25.0 }, m);

        let st = app.session.active().unwrap();
        assert_eq!(st.revision, before + 1, "the release committed the move");
        let moved = st.last_damage.expect("the command's move damage");
        assert!(moved.intersect(&OVERSHOOT_BOUNDS).is_empty(), "the command alone cannot clear the overshoot");
        let cache = &app.canvases[&cache_id];
        let seen = (cache.revision, cache.preview_key);
        let redraw = crate::canvas::textures::damage_since(&app, 0, seen, (st.revision, 0), display_key, (st.damage_from(), Some(moved)))
            .expect("the release redraw stays bounded");
        if saw_final_preview {
            assert_eq!(seen.1, display_key, "the final preview is reusable");
            assert_eq!(redraw, moved);
        } else {
            assert_eq!(seen.1, overshoot_key ^ display_key, "the older preview keeps its identity");
            assert_eq!(redraw.union(&moved).union(&OVERSHOOT_BOUNDS), redraw, "redraw clears both the move and the overshoot");
            assert_ne!(redraw, st.doc.bounds(), "the whole canvas need not be redrawn");
        }
    }
}

/// A snapshot shows only what lies on the canvas, sampling the matching part of its texture.
#[test]
fn a_snapshot_is_cut_at_the_canvas() {
    let canvas = Rect::new(0, 0, 50, 50);
    let (r, uv) = super::snapshot_quad(Rect::new(-100, 0, 100, 100), canvas).unwrap();
    assert_eq!(r, canvas);
    assert_eq!(uv, [egui::pos2(0.5, 0.0), egui::pos2(0.75, 0.0), egui::pos2(0.75, 0.5), egui::pos2(0.5, 0.5)]);
    assert!(super::snapshot_quad(Rect::new(60, 0, 80, 20), canvas).is_none(), "off the canvas");
}

/// The band layer of [`banded`] put on an artboard over the canvas's left half, `boards` more
/// boards beside it on the right half (each with a layer of its own), the band selected again.
fn band_on_left_board(app: &mut PhotocraftApp, boards: usize) {
    let band = app.session.active().unwrap().active_layer.unwrap();
    app.session
        .edit("boards", move |doc, _| {
            let path = doc.path_of(band).unwrap();
            let layer = doc.layers.remove(path[0]);
            let mut left = photocraft_doc::Layer::group("Left", vec![layer]);
            if let photocraft_doc::LayerContent::Group(g) = &mut left.content {
                g.artboard = Some(photocraft_doc::Artboard::new(Rect::new(0, 0, 512, 512)));
            }
            doc.layers.push(left);
            for n in 0..boards {
                let y = 512 * n as i32 / boards as i32;
                let mut right = photocraft_doc::Layer::group("Right", vec![photocraft_doc::Layer::raster("On the right", doc.pixel_format())]);
                if let photocraft_doc::LayerContent::Group(g) = &mut right.content {
                    g.artboard = Some(photocraft_doc::Artboard::new(Rect::new(512, y, 1024, 512 * (n as i32 + 1) / boards as i32)));
                }
                doc.layers.push(right);
            }
            Ok(())
        })
        .unwrap();
    app.session.execute("layer.select", json!({"layer": band.0})).unwrap();
}

/// A costly drag of a layer on an artboard shows its snapshot only on that board: the board
/// stays put and clips the layer, as the document and a live drag do, so nothing of it shows
/// between the boards or over the board beside it (#13078).
// Native only: the web build keeps the outline (no thread to render a snapshot on).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_costly_drag_snapshot_stays_on_the_board_holding_the_layer() {
    let _held = hold_renders();
    let mut app = banded();
    band_on_left_board(&mut app, 1);
    // Pressed on the band on the board (Auto-Select picks what lies under the pointer).
    let m = egui::Modifiers::NONE;
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 250.0, y: 16.0, pressure: 1.0 }, m);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 350.0, y: 46.0, pressure: 1.0 }, m);
    let _ = super::display_doc(&mut app, 0);
    let (tx, rx) = std::sync::mpsc::channel();
    app.move_preview.as_mut().and_then(|p| p.snapshot.as_mut()).expect("a snapshot").rx = Some(rx);
    let px = photocraft_raster::scratch::take(1, [1.0, 0.0, 0.0, 1.0]);
    tx.send(photocraft_compose::Buffer { rect: Rect::new(0, 0, 1, 1), px }).unwrap();
    let ctx = egui::Context::default();
    let xf = CanvasView::new(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 800.0)), Point::new(512.0, 256.0), 0.4);
    super::collect_snapshot(&mut app, &ctx);
    let _ = super::snapshot_shapes(&mut app, &ctx, &xf, 0);
    // Arrived: the next frame hides the layers and draws it.
    let _ = super::display_doc(&mut app, 0);
    let shapes = super::snapshot_shapes(&mut app, &ctx, &xf, 0);
    ctx.tex_manager().write().take_delta().clear();
    let xs: Vec<f32> = shapes
        .iter()
        .flat_map(|s| match s {
            egui::Shape::Mesh(m) => m.vertices.iter().map(|v| v.pos.x).collect(),
            _ => Vec::new(),
        })
        .collect();
    assert!(!xs.is_empty(), "the snapshot is drawn");
    let edge = xf.to_screen(Point::new(512.0, 0.0)).x;
    let start = xf.to_screen(Point::new(100.0, 0.0)).x;
    assert!(xs.iter().all(|&x| x <= edge + 0.01), "nothing past the board's right edge: {xs:?}, edge {edge}");
    assert!(xs.iter().any(|&x| x < start + 0.01) && xs.iter().any(|&x| x > edge - 0.01), "the band spans the board up to its edge: {xs:?}");
}

/// Layers on two different boards are cut by different edges, which one picture can't follow:
/// such a costly drag keeps its outline. A board dragged itself is not cut by where it was.
#[test]
fn a_snapshot_is_cut_by_one_board_or_none() {
    let mut app = banded();
    band_on_left_board(&mut app, 2);
    let doc = app.session.active().unwrap().doc.clone();
    let canvas = doc.bounds();
    let boards = doc.artboards().into_iter().map(|(id, _, _)| id).collect::<Vec<_>>();
    let band = app.session.active().unwrap().active_layer.unwrap();
    let right = doc.layer(boards[1]).and_then(|l| l.children()).map(|c| c[0].id).unwrap();
    let other = doc.layer(boards[2]).and_then(|l| l.children()).map(|c| c[0].id).unwrap();
    assert_eq!(super::snapshot_clip(&doc, &[band], canvas), Some(Rect::new(0, 0, 512, 512)), "the left board");
    assert_eq!(super::snapshot_clip(&doc, &[band, right], canvas), None, "two boards");
    assert_eq!(super::snapshot_clip(&doc, &[right, other], canvas), None, "two boards on the right");
    assert_eq!(super::snapshot_clip(&doc, &[boards[0], band], canvas), Some(canvas), "the board moves with the layer");
    assert_eq!(super::snapshot_clip(&doc, &[boards[0], boards[1]], canvas), Some(canvas), "boards moving themselves");
}

/// View › Pattern Preview: dragging a block off the right edge shows it coming in on the left,
/// and the release commits that wrap (#10293).
#[test]
fn pattern_preview_drag_wraps_pixels_across_the_canvas_edge() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 32, "height": 16, "background": "transparent"})).unwrap();
    app.sync_views();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, a| {
            doc.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(28, 4, 32, 12), &[0.0, 0.0, 1.0, 1.0]);
            Ok(())
        })
        .unwrap();
    app.ui.view.pattern_preview = true;
    app.ui.tool = Tool::Move;
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    let m = egui::Modifiers::NONE;
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 30.0, y: 8.0, pressure: 1.0 }, m);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 36.0, y: 8.0, pressure: 1.0 }, m);
    let id = app.session.active().unwrap().active_layer.unwrap();
    let blue = |d: &photocraft_doc::Document, x: i32| d.layer(id).and_then(|l| l.surface()).is_some_and(|s| s.pixel(x, 6)[2] > 0.9);
    let (shown, wrapped_key) = super::display_doc(&mut app, 0).expect("a wrapped preview");
    let st = app.session.active().unwrap();
    let damage = super::damage(&app, st.doc.id, st.revision, 0, wrapped_key);
    assert!(damage.is_none_or(|r| r.contains(2, 6) && r.contains(30, 6)), "damage covers both changed edges");
    assert!(blue(&shown, 2), "the preview brings the block in on the left");
    assert!(!blue(&shown, 30), "the preview clears where the block was");
    app.ui.view.pattern_preview = false;
    let (shown, raw_key) = super::display_doc(&mut app, 0).expect("a rebuilt preview");
    assert_ne!(wrapped_key, raw_key, "the rebuilt preview does not reuse the wrapped cache key");
    let st = app.session.active().unwrap();
    assert!(super::damage(&app, st.doc.id, st.revision, wrapped_key, raw_key).is_none(), "old-mode keys force a full redraw");
    assert!(!blue(&shown, 2), "turning Pattern Preview off mid-drag stops wrapping");
    assert!(blue(&shown, 34), "the block sits at the raw offset");
    app.ui.view.pattern_preview = true;
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 36.0, y: 8.0 }, m);
    let committed = &app.session.active().unwrap().doc;
    assert!(blue(committed, 2) && !blue(committed, 30), "release commits the wrap");
}

/// Two views on monitors with different profiles each show the snapshot in their own colours,
/// and a profile changed mid-drag converts it again: the picture is kept, and each display gets a
/// texture of its own.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn each_display_converts_the_snapshot_itself() {
    let _held = hold_renders();
    let mut app = banded();
    start_costly_drag(&mut app);
    let (tx, rx) = std::sync::mpsc::channel();
    app.move_preview.as_mut().and_then(|p| p.snapshot.as_mut()).expect("a snapshot").rx = Some(rx);
    let mut px = photocraft_raster::scratch::take(1, [0.0; 4]);
    px[0] = [1.0, 0.0, 0.0, 1.0];
    tx.send(photocraft_compose::Buffer { rect: Rect::new(0, 0, 1, 1), px }).unwrap();
    let ctx = egui::Context::default();
    let xf = CanvasView::new(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 800.0)), Point::new(512.0, 256.0), 0.4);
    let keys = |app: &PhotocraftApp| {
        app.move_preview.as_ref().and_then(|p| p.snapshot.as_ref()).map(|s| s.textures.iter().map(|(k, _)| *k).collect::<Vec<_>>()).unwrap()
    };
    super::collect_snapshot(&mut app, &ctx);
    let _ = super::snapshot_shapes(&mut app, &ctx, &xf, 0);
    let first = keys(&app);
    assert_eq!(first.len(), 1, "the first display's texture");
    app.session.color_mut().settings.monitor_profile = "display-p3".into();
    let _ = super::snapshot_shapes(&mut app, &ctx, &xf, 0);
    let both = keys(&app);
    assert!(both.len() == 2 && both[1] != first[0], "the P3 monitor converts its own: {both:?}");
    assert!(app.move_preview.as_ref().and_then(|p| p.snapshot.as_ref()).is_some_and(|s| s.picture.is_some()), "the picture is kept for the next display");
    ctx.tex_manager().write().take_delta().clear();
}

/// A costly drag's snapshot reduced 4× or more is made from a proxy of the layers scaled down
/// first, so it arrives while the drag is still under way; it shows what the full reduction shows.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_reduced_drag_snapshot_comes_from_a_proxy_and_matches_the_full_reduction() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 2048, "height": 2048})).unwrap();
    s.execute("layer.new.layer", json!({"name": "paint"})).unwrap();
    s.execute("select.rect", json!({"x": 256, "y": 256, "width": 1024, "height": 512})).unwrap();
    s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    let doc = s.active().unwrap().doc.clone();
    let rect = Rect::new(256, 256, 1280, 768);
    let fast = super::snapshot_picture(&doc, rect, (64, 32), 8);
    let full = photocraft_compose::render_reduced_rect(&doc, rect, 64, 32);
    assert_eq!((fast.rect.width(), fast.rect.height()), (full.rect.width(), full.rect.height()));
    let worst = fast.px.iter().zip(&full.px).flat_map(|(a, b)| a.iter().zip(b).map(|(a, b)| (a - b).abs())).fold(0.0_f32, f32::max);
    assert!(worst < 0.02, "the proxy's snapshot differs by {worst}");
}

/// A snapshot made from a proxy covers the proxy's pixel grid exactly: its rect grows to that
/// grid, so the picture is drawn where the layers are, not up to a proxy pixel off.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_proxied_snapshot_lies_on_the_proxy_grid() {
    let rect = Rect::new(1003, 7, 41_011, 20_005);
    let (grid, w, h, proxy) = super::snapshot_plan(rect);
    assert_eq!(proxy, 10, "a 40 000 px area reduced 20×, from a proxy 10× smaller");
    let p = proxy as i32;
    assert!(grid.contains_rect(&rect), "{grid:?} holds {rect:?}");
    assert!([grid.x0, grid.y0, grid.x1, grid.y1].iter().all(|v| v.rem_euclid(p) == 0), "{grid:?} on the grid");
    assert!(grid.x0 > rect.x0 - p && grid.x1 < rect.x1 + p, "grown by less than a proxy pixel");
    assert!(w <= super::SNAPSHOT_SIDE && h <= super::SNAPSHOT_SIDE);
    // A small area isn't proxied, and keeps its rect.
    let small = Rect::new(3, 5, 1_000, 900);
    assert_eq!(super::snapshot_plan(small), (small, 1_000 - 3, 900 - 5, 0));
}

/// A drag snapshot of layers on an artboard is of the layers wherever they reach: the board
/// holding them doesn't clip them or paint its background into the picture. A board that moves
/// itself keeps both.
#[test]
fn a_drag_snapshot_of_layers_on_a_board_is_not_clipped_by_the_board() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 64, "height": 32})).unwrap();
    let board = photocraft_doc::LayerId(s.execute("layer.new.artboard", json!({"rect": [0, 0, 16, 16]})).unwrap()["layer"].as_u64().unwrap());
    let mut doc = (*s.active().unwrap().doc).clone();
    let mut layer = photocraft_doc::Layer::raster("half off the board", doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(Rect::new(8, 4, 24, 12), &[1.0, 0.0, 0.0, 1.0]);
    let id = layer.id;
    let Some(photocraft_doc::LayerContent::Group(g)) = doc.layer_mut(board).map(|l| &mut l.content) else { panic!("an artboard group") };
    g.children.push(layer);
    let only = super::snapshot_document(&doc, &[id]);
    let photocraft_doc::LayerContent::Group(g) = &only.layer(board).unwrap().content else { panic!() };
    assert!(g.artboard.is_none(), "the board holding the layer doesn't clip the picture");
    let off_board = photocraft_compose::render(&only, Rect::new(16, 4, 24, 12));
    assert!(off_board.px.iter().all(|p| p[3] > 0.99), "the layer's part beyond the board is in the picture");
    let with_board = super::snapshot_document(&doc, &[board, id]);
    let photocraft_doc::LayerContent::Group(g) = &with_board.layer(board).unwrap().content else { panic!() };
    assert!(g.artboard.is_some(), "a board that moves keeps its frame");
}

#[test]
fn a_targeted_vector_mask_moves_alone_only_when_unlinked() {
    for linked in [false, true] {
        let (mut app, path) = vector_masked(linked);
        let m = egui::Modifiers::NONE;
        let check = |d: &photocraft_doc::Document, id, dx: f64, dy: f64, what: &str| {
            let l: &photocraft_doc::Layer = d.layer(id).unwrap();
            assert_eq!(l.surface().unwrap().pixel(8, 8)[3] > 0.5, !linked, "{what} pixels, linked {linked}");
            let moved = path.transform(&photocraft_geom::Affine::translate(dx, dy));
            assert_eq!(l.vector_mask.as_ref().unwrap().path, moved, "{what} mask, linked {linked}");
        };
        let id = app.session.active().unwrap().active_layer.unwrap();
        crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 24.0, y: 24.0, pressure: 1.0 }, m);
        crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 34.0, y: 24.0, pressure: 1.0 }, m);
        check(&super::display_doc(&mut app, 0).unwrap().0, id, 10.0, 0.0, "preview");
        crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 34.0, y: 24.0 }, m);
        check(&app.session.active().unwrap().doc, id, 10.0, 0.0, "commit");
        crate::move_mods::nudge(&mut app, 0.0, 1.0, false);
        check(&app.session.active().unwrap().doc, id, 10.0, 1.0, "nudge");
    }
}

/// A mask dragged alone leaves linked layers where they are, in the preview as on release.
#[test]
fn a_mask_dragged_alone_leaves_linked_layers_in_the_preview() {
    let (mut app, _) = vector_masked(false);
    let masked = app.session.active().unwrap().active_layer.unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    let partner = app.session.active().unwrap().active_layer.unwrap();
    app.session
        .edit("paint", |doc, _| {
            doc.layer_mut(partner).unwrap().surface_mut().unwrap().fill_rect(Rect::new(8, 8, 16, 16), &[0.0, 1.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    app.session.execute("layer.select", json!({"layer": masked.0, "mode": "add"})).unwrap();
    app.session.execute("layer.linkLayers", json!({})).unwrap();
    app.session.execute("layer.select", json!({"layer": masked.0})).unwrap();
    app.ui.vector_mask_target = true;
    let m = egui::Modifiers::NONE;
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 20.0, pressure: 1.0 }, m);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 30.0, y: 20.0, pressure: 1.0 }, m);
    let shown = super::display_doc(&mut app, 0).unwrap().0;
    assert!(shown.layer(partner).unwrap().surface().unwrap().sample_channel(8, 8, 3) > 0.9, "the linked layer stays");
}

/// The layer under a mask dragged alone stays put, so the preview redraws it there however far the
/// mask has gone.
#[test]
fn a_mask_drag_redraws_where_the_layer_stays() {
    let (mut app, _) = vector_masked(false);
    let m = egui::Modifiers::NONE;
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 60.0, y: 20.0, pressure: 1.0 }, m);
    let mut keys = Vec::new();
    for x in [4.0, 3.0] {
        crate::canvas::tool_event(&mut app, ToolEvent::Move { x, y: 20.0, pressure: 1.0 }, m);
        keys.push(super::display_doc(&mut app, 0).unwrap().1);
    }
    let st = app.session.active().unwrap();
    let r = super::damage(&app, st.doc.id, st.revision, keys[0], keys[1]).unwrap();
    assert!(r.contains(40, 20), "{r:?}");
}

/// Targeting the mask mid-drag rebuilds the preview under a new key, so it shows what the release
/// will do and the canvas doesn't reuse what it drew before.
#[test]
fn targeting_the_mask_mid_drag_rebuilds_the_preview() {
    let (mut app, _) = vector_masked(false);
    app.ui.vector_mask_target = false;
    let m = egui::Modifiers::NONE;
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 20.0, pressure: 1.0 }, m);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 30.0, y: 20.0, pressure: 1.0 }, m);
    let (_, whole) = super::display_doc(&mut app, 0).unwrap();
    app.ui.vector_mask_target = true;
    let (shown, alone) = super::display_doc(&mut app, 0).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    assert!(shown.layer(id).unwrap().surface().unwrap().sample_channel(8, 8, 3) > 0.9, "the pixels stay");
    assert!(alone != whole && super::is_preview_key(alone), "{whole} {alone}");
}

/// With a selection, a targeted unlinked vector mask still moves alone: no pixels are cut.
#[test]
fn a_selection_does_not_turn_a_vector_mask_drag_into_a_pixel_move() {
    let (mut app, path) = vector_masked(false);
    app.session.execute("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
    app.ui.vector_mask_target = true;
    let m = egui::Modifiers::NONE;
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 20.0, pressure: 1.0 }, m);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 30.0, y: 20.0, pressure: 1.0 }, m);
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 30.0, y: 20.0 }, m);
    let st = app.session.active().unwrap();
    let l = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert!(l.surface().unwrap().sample_channel(8, 8, 3) > 0.9, "the pixels stay");
    assert!(l.vector_mask.as_ref().unwrap().path != path, "the mask moved");
}

/// A layer of red pixels (8..48)² under a targeted vector mask, with the Move tool on.
fn vector_masked(linked: bool) -> (Box<PhotocraftApp>, photocraft_doc::Path) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 64, "height": 64, "background": "transparent"})).unwrap();
    app.sync_views();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    let path = photocraft_vector::shapes::rect(16.0, 16.0, 16.0, 16.0);
    app.session
        .edit("mask", |doc, a| {
            let l = doc.layer_mut(a.unwrap()).unwrap();
            l.surface_mut().unwrap().fill_rect(Rect::new(8, 8, 48, 48), &[1.0, 0.0, 0.0, 1.0]);
            l.vector_mask = Some(photocraft_doc::VectorMask { linked, ..photocraft_doc::VectorMask::new(path.clone()) });
            Ok(())
        })
        .unwrap();
    app.ui.vector_mask_target = true;
    assert!(app.vector_mask_targeted());
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = false;
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    (app, path)
}

#[test]
fn selection_ctrl_drag_copies_and_moves_mask_on_adjustment_layer() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 100, "height": 80, "background": "white"})).unwrap();
    app.session.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    app.session
        .edit("paint mask", |doc, _| {
            doc.layer_mut(id).unwrap().mask.as_mut().unwrap().surface.fill_rect(Rect::new(10, 10, 30, 30), &[0.0]);
            Ok(())
        })
        .unwrap();
    app.session.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    app.sync_views();
    app.ui.mask_target = true;
    app.ui.tool = Tool::RectMarquee;
    app.ui.tool_options.move_auto_select = false;
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    assert!(super::moves_selected_pixels_with(&app, Tool::Move), "Move floats selected mask on adjustment layer");
    let mask_at = |doc: &photocraft_doc::Document, x, y| doc.layer(id).unwrap().mask.as_ref().unwrap().surface.sample_channel(x, y, 0);
    // Ctrl+Alt-drag inside the selection copies the selected mask patch instead of snapping back.
    let copy_mods = egui::Modifiers { command: true, mac_cmd: true, alt: true, ..Default::default() };
    drag(&mut app, [20.0, 20.0], [50.0, 20.0], copy_mods);
    assert_eq!(offset(&app), Some((30, 0)), "copied mask patch floats at dragged offset");
    let shown = super::display_doc(&mut app, 0).expect("live preview of floating mask").0;
    assert_eq!(mask_at(&shown, 15, 15), 0.0, "preview keeps original mask patch");
    assert_eq!(mask_at(&shown, 45, 15), 0.0, "preview shows copied mask patch at offset");
    app.run("select.drop", json!({})).unwrap();
    let st = app.session.active().unwrap();
    assert_eq!(mask_at(&st.doc, 15, 15), 0.0, "original mask patch kept");
    assert_eq!(mask_at(&st.doc, 45, 15), 0.0, "copied mask patch committed");
    assert_eq!(st.doc.selection.as_ref().unwrap().content_bounds(), Rect::new(40, 10, 60, 30), "selection moved with copy");
    // Ctrl-drag inside the selection moves (cuts) the selected mask patch cleanly.
    let cut_mods = egui::Modifiers { command: true, mac_cmd: true, ..Default::default() };
    drag(&mut app, [50.0, 20.0], [50.0, 45.0], cut_mods);
    assert_eq!(offset(&app), Some((0, 25)), "cut mask patch floats at dragged offset");
    app.run("select.drop", json!({})).unwrap();
    let st = app.session.active().unwrap();
    assert_eq!(mask_at(&st.doc, 45, 40), 0.0, "cut mask patch landed");
    assert_eq!(st.doc.selection.as_ref().unwrap().content_bounds(), Rect::new(40, 35, 60, 55), "selection moved with cut");
}

/// A picture large enough for a snapshot on its own layer over a white background, too few layers for a drag too costly
/// to show live, the Move tool picked.
fn large_layer_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    add_large_layer(&mut app);
    app
}

/// Opens [`large_layer_app`]'s document in `app`.
fn add_large_layer(app: &mut PhotocraftApp) {
    wait_for_render();
    AREA_DIVISOR.set(16);
    app.session.execute("file.new", json!({"width": 768, "height": 512})).unwrap();
    app.sync_views();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    edit_active(app, |l| l.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 768, 512), &[1.0, 0.0, 0.0, 1.0]));
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = true;
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    app.ui.view.pixel_art_preview = false;
}

/// Hides the Background, so the transparency checkerboard shows under the layers.
fn hide_background(app: &mut PhotocraftApp) {
    app.session
        .edit("hide", |doc, _| {
            doc.background_mut().unwrap().visible = false;
            Ok(())
        })
        .unwrap();
}

/// Edits the active layer.
fn edit_active(app: &mut PhotocraftApp, f: fn(&mut photocraft_doc::Layer)) {
    app.session
        .edit("setup", |doc, a| {
            f(doc.layer_mut(a.unwrap()).unwrap());
            Ok(())
        })
        .unwrap();
}

/// Adds a layer above the photo, set up by `f`, the photo selected again.
fn add_above(app: &mut PhotocraftApp, f: fn(&mut photocraft_doc::Layer)) {
    let photo = app.session.active().unwrap().active_layer.unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    edit_active(app, f);
    app.session.execute("layer.select", json!({"layer": photo.0})).unwrap();
}

/// Puts the active layer in a group set up by `f`, the layer selected again.
fn in_group(app: &mut PhotocraftApp, f: fn(&mut photocraft_doc::Layer)) {
    let layer = app.session.active().unwrap().active_layer.unwrap();
    app.session.execute("layer.groupLayers", json!({})).unwrap();
    app.session
        .edit("group", |doc, _| {
            let group = doc.walk().iter().find(|(_, _, l)| l.is_group()).map(|(_, _, l)| l.id).unwrap();
            f(doc.layer_mut(group).unwrap());
            Ok(())
        })
        .unwrap();
    app.session.execute("layer.select", json!({"layer": layer.0})).unwrap();
}

/// A large layer follows the pointer as a snapshot in a document of a few layers too, but only
/// where the snapshot looks as the live drag does; every other such drag stays live, never an
/// outline.
// Native only: the web build has no thread to render a snapshot on.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_large_layer_drags_as_a_snapshot_only_where_that_looks_like_the_live_drag() {
    let live: [(&str, Setup); 19] = [
        ("under a layer that stays put", |app| {
            add_above(app, |l| l.surface_mut().unwrap().fill_rect(Rect::new(9, 9, 99, 99), &[0.0, 0.0, 1.0, 1.0]));
        }),
        ("in Multiply", |app| edit_active(app, |l| l.blend = photocraft_doc::BlendMode::Multiply)),
        ("with a channel left out of blending", |app| edit_active(app, |l| l.excluded_channels = 1)),
        ("with an unlinked mask", |app| {
            edit_active(app, |l| {
                let mut mask = photocraft_doc::LayerMask::reveal_all();
                mask.linked = false;
                l.mask = Some(mask);
            });
        }),
        ("in a group with a mask", |app| in_group(app, |g| g.mask = Some(photocraft_doc::LayerMask::reveal_all()))),
        ("in a faded group", |app| in_group(app, |g| g.opacity = 0.5)),
        ("at 50 % over the checkerboard", |app| {
            hide_background(app);
            edit_active(app, |l| l.opacity = 0.5);
        }),
        ("at 50 % fill over the checkerboard", |app| {
            hide_background(app);
            edit_active(app, |l| l.fill_opacity = 0.5);
        }),
        ("with a mask at 50 % density over the checkerboard", |app| {
            hide_background(app);
            edit_active(app, |l| {
                let mut mask = photocraft_doc::LayerMask::reveal_all();
                mask.density = 0.5;
                l.mask = Some(mask);
            });
        }),
        ("a large type layer at 50 %", |app| {
            app.session.execute("type.create", json!({"text": "Ab", "x": 40, "y": 120})).unwrap();
            edit_active(app, |l| {
                l.opacity = 0.5;
                if let photocraft_doc::LayerContent::Text(t) = &mut l.content {
                    // Its pixels as large as the photo's, without a font that fills the canvas.
                    t.cache.as_mut().unwrap().fill_rect(Rect::new(0, 0, 768, 512), &[0.0, 0.0, 0.0, 1.0]);
                }
            });
        }),
        ("in Pixel Art Preview", |app| app.ui.view.pixel_art_preview = true),
        ("with Proof Colors on", |app| {
            app.session.execute("view.proofColors", json!({"on": true})).unwrap();
        }),
        ("with Gamut Warning on", |app| {
            app.session.execute("view.gamutWarning", json!({"on": true})).unwrap();
        }),
        ("a shape reaching past the canvas", |app| {
            app.session.execute("shape.create", json!({"kind": "rect", "rect": [-25, -25, 825, 575], "fill": "#0000ff"})).unwrap();
        }),
        ("a shape painted with an unlinked pattern", |app| {
            app.session.execute("shape.create", json!({"kind": "rect", "rect": [2, 2, 763, 508], "fill": "#0000ff"})).unwrap();
            edit_active(app, |l| {
                if let photocraft_doc::LayerContent::Shape(sh) = &mut l.content {
                    sh.fill =
                        Some(photocraft_doc::Fill::Pattern { name: "p".into(), scale: 1.0, id: String::new(), angle: 0.0, link: false, phase: (0.0, 0.0) });
                }
            });
        }),
        ("a shape painted with a gradient laid out on the canvas", |app| {
            app.session.execute("shape.create", json!({"kind": "rect", "rect": [2, 2, 763, 508], "fill": "#0000ff"})).unwrap();
            edit_active(app, |l| {
                if let photocraft_doc::LayerContent::Shape(sh) = &mut l.content {
                    let mut gradient = photocraft_doc::Fill::gradient(
                        vec![(0.0, photocraft_color::Color::BLACK), (1.0, photocraft_color::Color::WHITE)],
                        0.0,
                        1.0,
                        photocraft_doc::GradientStyle::Linear,
                        false,
                    );
                    if let photocraft_doc::Fill::Gradient { align, .. } = &mut gradient {
                        *align = false;
                    }
                    sh.fill = Some(gradient);
                }
            });
        }),
        ("an artboard holding a gradient fill layer", |app| {
            app.ui.tool_options.move_auto_select = false;
            let gradient = photocraft_doc::Fill::gradient(
                vec![(0.0, photocraft_color::Color::BLACK), (1.0, photocraft_color::Color::WHITE)],
                0.0,
                1.0,
                photocraft_doc::GradientStyle::Linear,
                false,
            );
            let fill = photocraft_doc::Layer::new("Gradient", photocraft_doc::LayerContent::Fill(gradient));
            let mut board = photocraft_doc::Layer::group("Board", vec![fill]);
            if let photocraft_doc::LayerContent::Group(g) = &mut board.content {
                g.artboard = Some(photocraft_doc::Artboard::new(Rect::new(0, 0, 768, 512)));
            }
            let id = board.id;
            app.session
                .edit("board", move |doc, _| {
                    doc.layers.push(board);
                    Ok(())
                })
                .unwrap();
            app.session.execute("layer.select", json!({"layer": id.0})).unwrap();
        }),
        ("with a feathered linked mask", |app| {
            edit_active(app, |l| {
                let mut mask = photocraft_doc::LayerMask::reveal_all();
                mask.feather = 4.0;
                l.mask = Some(mask);
            });
        }),
        ("holding three small patches far apart only", |app| {
            edit_active(app, |l| {
                let s = l.surface_mut().unwrap();
                *s = photocraft_raster::Surface::new(s.format());
                s.fill_rect(Rect::new(0, 0, 99, 99), &[1.0, 0.0, 0.0, 1.0]);
                // Where the drag starts.
                s.fill_rect(Rect::new(560, 0, 659, 99), &[1.0, 0.0, 0.0, 1.0]);
                s.fill_rect(Rect::new(669, 413, 768, 512), &[1.0, 0.0, 0.0, 1.0]);
            });
        }),
    ];
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for (case, setup) in live {
        add_large_layer(&mut app);
        setup(&mut app);
        let moving = app.session.active().unwrap().active_layer.unwrap();
        start_costly_drag(&mut app);
        assert!(!super::snapshot_drag(&app), "{case}: no snapshot");
        let (shown, _) = shown(&mut app).unwrap_or_else(|| panic!("{case}: not shown live"));
        assert!(shown.layer(moving).unwrap().visible, "{case}: the canvas shows the layer itself");
        end_costly_drag(&mut app);
    }

    // Another drag's snapshot still renders.
    add_large_layer(&mut app);
    let held = super::SnapshotSlot::take().expect("no render running");
    start_costly_drag(&mut app);
    assert!(!super::snapshot_drag(&app) && super::showing(&app), "live meanwhile");
    end_costly_drag(&mut app);
    drop(held);

    add_large_layer(&mut app);
    edit_active(&mut app, |l| {
        l.mask = Some(photocraft_doc::LayerMask::reveal_all());
        l.opacity = 0.5;
    });
    in_group(&mut app, |_| {});
    add_above(&mut app, |_| {});
    start_costly_drag(&mut app);
    assert!(super::snapshot_drag(&app), "a linked mask and the opacity move along, the group is plain, the layer above empty");
    end_costly_drag(&mut app);

    // A shape that stays inside the canvas keeps the picture: its stored pixels are all there is of it.
    add_large_layer(&mut app);
    app.session.execute("shape.create", json!({"kind": "rect", "rect": [2, 2, 763, 508], "fill": "#0000ff"})).unwrap();
    start_costly_drag(&mut app);
    assert!(super::snapshot_drag(&app), "a shape strictly inside the canvas");
}

/// Zoomed in, the snapshot would be soft: also in another view of the document, and where the pixel aspect ratio widens
/// the pixels.
#[test]
fn a_snapshot_suits_only_views_that_show_it_sharp() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.sync_views();
    let doc = app.session.active().unwrap().doc.clone();
    // Layers half as large again as a snapshot's longest side: the picture is reduced by half.
    let suits = |app: &PhotocraftApp| super::views_suit_snapshot(app, 0, &doc, Rect::new(0, 0, 3072, 2048));
    let zoom_front = |app: &mut PhotocraftApp, zoom| app.ui.views[0].zoom = zoom;
    zoom_front(&mut app, 4.0);
    assert!(!suits(&app), "zoomed in");
    zoom_front(&mut app, 0.75);
    assert!(suits(&app));
    app.ui.view.pixel_aspect = "custom:2:wide".into();
    app.ui.view.pixel_aspect_correction = true;
    assert!(app.ui.view.display_aspect() > 1.5 && !suits(&app), "pixels shown twice as wide");
    app.ui.view.pixel_aspect_correction = false;
    let first = super::super::document_windows::front_key(&app, 0).unwrap();
    crate::menus::invoke(&mut app, &egui::Context::default(), "window.arrange.newWindowForDocument", json!({})).unwrap();
    zoom_front(&mut app, 0.25);
    super::super::document_windows::view_mut(&mut app, first).unwrap().zoom = 0.25;
    assert!(suits(&app), "two views zoomed out");
    super::super::document_windows::view_mut(&mut app, first).unwrap().zoom = 4.0;
    assert!(!suits(&app), "the other view zoomed in");
}

/// See-through pixels are known only from the picture: once it has arrived, a drag over the transparency
/// checkerboard goes on live. Opaque pixels keep the picture, as do see-through ones over a Background.
#[test]
fn a_picture_that_arrives_see_through_over_the_checkerboard_sends_the_drag_on_live() {
    let cases: [(&str, Setup, f32, bool); 3] = [
        ("see-through over the checkerboard", hide_background, 0.5, true),
        ("opaque over the checkerboard", hide_background, 1.0, false),
        ("see-through over the Background", |_| {}, 0.5, false),
    ];
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for (case, setup, alpha, live) in cases {
        add_large_layer(&mut app);
        let held = hold_renders();
        setup(&mut app);
        let moving = app.session.active().unwrap().active_layer.unwrap();
        app.session
            .edit("paint", |doc, a| {
                doc.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 768, 512), &[1.0, 0.0, 0.0, alpha]);
                Ok(())
            })
            .unwrap();
        start_costly_drag(&mut app);
        assert!(super::snapshot_drag(&app), "{case}: the press starts the render");
        drop(held);
        let ctx = egui::Context::default();
        while app.move_preview.as_ref().and_then(|p| p.snapshot.as_ref()).is_some_and(|s| s.rx.is_some()) {
            super::collect_snapshot(&mut app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let (shown, _) = shown(&mut app).unwrap_or_else(|| panic!("{case}: nothing shown"));
        assert_eq!(!super::snapshot_drag(&app), live, "{case}");
        assert_eq!(shown.layer(moving).unwrap().visible, live, "{case}: the layer itself, or hidden under its picture");
        end_costly_drag(&mut app);
    }
}

/// A snapshot that arrives while the pointer still rests where it pressed is not drawn over the
/// layer the canvas goes on showing there (a faded layer would look denser); once the pointer
/// moves, it is drawn and the canvas hides the layer.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_snapshot_never_shows_over_the_layer_it_stands_for() {
    let _held = hold_renders();
    let mut app = large_layer_app();
    let moving = app.session.active().unwrap().active_layer.unwrap();
    let m = egui::Modifiers::NONE;
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 600.0, y: 16.0, pressure: 1.0 }, m);
    assert!(super::display_doc(&mut app, 0).is_none(), "the canvas shows the document");
    let arrived = photocraft_compose::Buffer { rect: Rect::new(0, 0, 1, 1), px: vec![[1.0, 0.0, 0.0, 1.0]] };
    app.move_preview.as_mut().and_then(|p| p.snapshot.as_mut()).expect("a snapshot from the press on").picture = Some(arrived);
    let ctx = egui::Context::default();
    let xf = CanvasView::new(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 800.0)), Point::new(384.0, 256.0), 0.4);
    assert!(super::display_doc(&mut app, 0).is_none(), "at rest the canvas still shows the layer");
    assert!(super::snapshot_shapes(&mut app, &ctx, &xf, 0).is_empty(), "and nothing over it");
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 650.0, y: 31.0, pressure: 1.0 }, m);
    let (shown, _) = super::display_doc(&mut app, 0).expect("the canvas without the layer");
    assert!(!shown.layer(moving).unwrap().visible);
    assert!(!super::snapshot_shapes(&mut app, &ctx, &xf, 0).is_empty(), "the snapshot in its place");
    ctx.tex_manager().write().take_delta().clear();
}

/// An ⌥-drag copies the layers once the pointer has moved a little, which makes a new revision: the
/// preview is built for the copy, not for the original layers (whose snapshot render would hold the
/// only slot, leaving the copy's drag live to its end).
#[test]
fn an_alt_drag_builds_its_snapshot_for_the_copy() {
    let mut app = large_layer_app();
    let alt = egui::Modifiers { alt: true, ..Default::default() };
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 600.0, y: 16.0, pressure: 1.0 }, alt);
    assert!(super::display_doc(&mut app, 0).is_none(), "the canvas shows the document");
    assert!(app.move_preview.is_none(), "nothing is built for the layers about to be copied");
    drop(super::SnapshotSlot::take().expect("no render of the original holds the slot"));
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 650.0, y: 31.0, pressure: 1.0 }, alt);
    assert!(crate::move_mods::duplicated(&app), "the copy is made");
    let _ = super::display_doc(&mut app, 0);
    assert!(super::snapshot_drag(&app), "the copy's drag follows the pointer as a snapshot");
}

/// A click makes a preview too, and its render holds the only slot until it ends: a drag pressed on the same
/// layers soon after takes that render over instead of staying live to its end.
#[test]
fn a_drag_pressed_right_after_a_click_takes_over_the_clicks_render() {
    let mut app = large_layer_app();
    let m = egui::Modifiers::NONE;
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 600.0, y: 16.0, pressure: 1.0 }, m);
    assert!(super::display_doc(&mut app, 0).is_none(), "the canvas shows the document");
    assert!(super::snapshot_drag(&app), "the press starts the render");
    // Its render is still running (the real one may end any time: the channel is the test's own).
    let (_running, rx) = std::sync::mpsc::channel();
    app.move_preview.as_mut().and_then(|p| p.snapshot.as_mut()).unwrap().rx = Some(rx);
    // Marks the render the click started.
    let marker = photocraft_compose::Buffer { rect: Rect::new(0, 0, 1, 1), px: vec![[0.0, 1.0, 0.0, 1.0]] };
    app.move_preview.as_mut().and_then(|p| p.snapshot.as_mut()).unwrap().picture = Some(marker);
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 600.0, y: 16.0 }, m);
    assert!(app.move_preview.is_none() && app.move_spare.is_some(), "the click leaves its render running");

    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 600.0, y: 16.0, pressure: 1.0 }, m);
    let _ = super::display_doc(&mut app, 0);
    assert!(super::snapshot_drag(&app), "the drag has a picture, though the click's render may still hold the slot");
    assert!(app.move_spare.is_none(), "the render is spent");
    let picture = app.move_preview.as_ref().and_then(|p| p.snapshot.as_ref()).and_then(|s| s.picture.as_ref());
    assert!(picture.is_some_and(|b| b.px == [[0.0, 1.0, 0.0, 1.0]]), "it is the click's render, not a new one");
}

/// A spare render of other layers (or another revision) is not taken over.
#[test]
fn a_spare_render_of_other_layers_is_not_taken_over() {
    let _held = hold_renders();
    let mut app = large_layer_app();
    let m = egui::Modifiers::NONE;
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 600.0, y: 16.0, pressure: 1.0 }, m);
    let _ = super::display_doc(&mut app, 0);
    let (_running, rx) = std::sync::mpsc::channel();
    app.move_preview.as_mut().and_then(|p| p.snapshot.as_mut()).unwrap().rx = Some(rx);
    app.move_preview.as_mut().and_then(|p| p.snapshot.as_mut()).unwrap().picture =
        Some(photocraft_compose::Buffer { rect: Rect::new(0, 0, 1, 1), px: vec![[0.0, 1.0, 0.0, 1.0]] });
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 600.0, y: 16.0 }, m);
    assert!(app.move_spare.is_some());
    // The document changed meanwhile (its snapshot is another one).
    app.move_spare.as_mut().unwrap().source = std::sync::Weak::new();
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 600.0, y: 16.0, pressure: 1.0 }, m);
    let _ = super::display_doc(&mut app, 0);
    assert!(app.move_spare.is_none(), "spent either way");
    assert!(app.move_preview.as_ref().and_then(|p| p.snapshot.as_ref()).is_none_or(|s| s.picture.is_none()), "no picture of the other document");
}

/// The render of a snapshot is taken once, at the start of the frame (`each_pass`), not by the view
/// that draws it: a view prepared earlier in the frame than the one that took it would show the
/// layers hidden (the views share the canvas's texture) without the picture.
#[test]
fn a_snapshot_render_is_taken_at_the_start_of_the_frame_for_every_view() {
    let _held = hold_renders();
    let mut app = banded();
    start_costly_drag(&mut app);
    let (tx, rx) = std::sync::mpsc::channel();
    app.move_preview.as_mut().and_then(|p| p.snapshot.as_mut()).expect("a snapshot").rx = Some(rx);
    let px = photocraft_raster::scratch::take(1, [1.0, 0.0, 0.0, 1.0]);
    tx.send(photocraft_compose::Buffer { rect: Rect::new(0, 0, 1, 1), px }).unwrap();
    let ctx = egui::Context::default();
    let xf = CanvasView::new(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 800.0)), Point::new(512.0, 256.0), 0.4);
    let picture = |app: &PhotocraftApp| app.move_preview.as_ref().and_then(|p| p.snapshot.as_ref()).is_some_and(|s| s.picture.is_some());
    let _ = super::snapshot_shapes(&mut app, &ctx, &xf, 0);
    assert!(!picture(&app), "drawing a view takes nothing");
    super::super::document_area::each_pass(&mut app, &ctx);
    assert!(picture(&app), "the frame's start took it");
    ctx.tex_manager().write().take_delta().clear();
}

/// The Navigator draws the snapshot where the canvas does, over the document in its preview box.
#[test]
fn a_snapshot_is_placed_in_the_navigator_box_like_on_the_canvas() {
    let _held = hold_renders();
    let mut app = banded();
    start_costly_drag(&mut app);
    let px = photocraft_raster::scratch::take(1, [1.0, 0.0, 0.0, 1.0]);
    app.move_preview.as_mut().and_then(|p| p.snapshot.as_mut()).expect("a snapshot").picture =
        Some(photocraft_compose::Buffer { rect: Rect::new(0, 0, 1, 1), px });
    let ctx = egui::Context::default();
    let doc = app.session.active().unwrap().doc.size;
    let navigator = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(200.0, 200.0));
    let (w, h) = (f64::from(doc.width), f64::from(doc.height));
    let to_box = |p: Point| egui::pos2(navigator.min.x + (p.x / w) as f32 * navigator.width(), navigator.min.y + (p.y / h) as f32 * navigator.height());
    assert!(super::snapshot_mesh(&mut app, &ctx, 0, to_box).is_none(), "not while the canvas still shows the layers");
    let _ = super::display_doc(&mut app, 0).expect("the canvas hides the layers");
    let Some(egui::Shape::Mesh(mesh)) = super::snapshot_mesh(&mut app, &ctx, 0, to_box) else { panic!("the Navigator draws the snapshot") };
    ctx.tex_manager().write().take_delta().clear();
    assert!(mesh.vertices.iter().all(|v| navigator.expand(0.01).contains(v.pos)), "inside the box: {:?}", mesh.vertices);
    let (left, right) = (mesh.vertices[0].pos.x, mesh.vertices[1].pos.x);
    assert!((right - left) > navigator.width() * 0.9, "the band spans the document: {left}..{right}");
}

/// The Navigator's body is a memoized view: while a drag's picture is drawn over it, its version holds the picture's
/// state (it appears, its texture, the offset) so the body runs and draws it at the pointer; a plain hover and a drag
/// with no picture shown leave the version alone.
#[test]
fn the_navigator_version_follows_the_drag_picture() {
    let nav = |app: &PhotocraftApp| crate::panels::region_versions::panel(app, "navigator");
    let m = egui::Modifiers::NONE;
    let _held = hold_renders();
    let mut app = banded();
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 600.0, y: 16.0, pressure: 1.0 }, m);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 650.0, y: 31.0, pressure: 1.0 }, m);
    let _ = super::display_doc(&mut app, 0);
    assert!(app.move_preview.as_ref().is_some_and(|p| p.snapshot.is_some()), "a snapshot drag");
    let before = nav(&app);
    assert!(super::picture_key(&app).is_none(), "its render has not arrived");
    // The pointer moves with no picture to show: the Navigator replays.
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 660.0, y: 31.0, pressure: 1.0 }, m);
    assert_eq!(nav(&app), before, "no picture, no change");
    // The picture appears.
    let px = photocraft_raster::scratch::take(1, [1.0, 0.0, 0.0, 1.0]);
    app.move_preview.as_mut().and_then(|p| p.snapshot.as_mut()).expect("a snapshot").picture =
        Some(photocraft_compose::Buffer { rect: Rect::new(0, 0, 1, 1), px });
    // The panels run before the canvas: until the canvas hides the layers there is nothing to draw, though the texture
    // is made and the pointer has moved. A version that changed here would stay the same once they are hidden.
    let ctx = egui::Context::default();
    let to_box = |p: Point| egui::pos2(p.x as f32 / 5.0, p.y as f32 / 5.0);
    assert!(super::snapshot_mesh(&mut app, &ctx, 0, to_box).is_none(), "the canvas still shows the layers");
    ctx.tex_manager().write().take_delta().clear();
    assert_eq!(nav(&app), before, "nothing to draw yet");
    let _ = super::display_doc(&mut app, 0).expect("the canvas hides the layers");
    let textured = nav(&app);
    assert_ne!(textured, before, "the layers are hidden: the Navigator runs again");
    assert!(super::snapshot_mesh(&mut app, &ctx, 0, to_box).is_some(), "and draws the picture");
    assert_eq!(nav(&app), textured, "the same state settles");
    // The offset changes.
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 700.0, y: 60.0, pressure: 1.0 }, m);
    let moved = nav(&app);
    assert_ne!(moved, textured, "the picture follows the pointer");
    // A plain hover.
    app.hover_doc = Some([10.0, 20.0]);
    assert_eq!(nav(&app), moved, "a hover runs no Navigator");
    // The drag ends.
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 700.0, y: 60.0 }, m);
    assert!(super::picture_key(&app).is_none(), "no picture once the drag ends");
    assert_ne!(nav(&app), moved, "the end of the drag");
}

/// In the running window, every frame of a drag shows the layer once: the frame that hides it on the
/// canvas draws the snapshot, whether that arrives while the pointer rests at the press or later.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_frame_that_hides_the_layer_draws_its_snapshot() {
    fn draws(shape: &egui::Shape, textures: &[egui::TextureId]) -> bool {
        match shape {
            egui::Shape::Mesh(mesh) => textures.contains(&mesh.texture_id),
            egui::Shape::Vec(shapes) => shapes.iter().any(|s| draws(s, textures)),
            egui::Shape::PaintChunk(shapes) => shapes.iter().any(|s| draws(&s.shape, textures)),
            _ => false,
        }
    }
    for arrives_at_rest in [true, false] {
        wait_for_render();
        let held = hold_renders();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
            app.background_jobs = false;
            crate::panel_docking::probe::only_documents(&mut app);
            add_large_layer(&mut app);
            app
        });
        h.run_steps(4);
        let view = &mut h.state_mut().ui.views[0];
        view.zoom = 0.2;
        view.clear_pending();
        h.run_steps(3);
        let at = h.state().last_canvas_rect.center();
        h.event(egui::Event::PointerMoved(at));
        h.run_steps(2);
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
        // Its render arrives when the test says so.
        let (tx, rx) = std::sync::mpsc::channel();
        h.state_mut().move_preview.as_mut().and_then(|p| p.snapshot.as_mut()).expect("a snapshot from the press on").rx = Some(rx);
        let arrived = photocraft_compose::Buffer { rect: Rect::new(0, 0, 1, 1), px: vec![[1.0, 0.0, 0.0, 1.0]] };
        let mut hidden = Vec::new();
        let mut frame = |h: &mut egui_kittest::Harness<'_, Box<PhotocraftApp>>| {
            h.run_steps(1);
            let p = h.state().move_preview.as_ref().expect("the drag goes on");
            let textures: Vec<_> = p.snapshot.iter().flat_map(|s| &s.textures).map(|(_, t)| t.id()).collect();
            let drawn = h.output().shapes.iter().any(|s| draws(&s.shape, &textures));
            assert_eq!(p.shown.is_some(), drawn, "arrives at rest {arrives_at_rest}, frame {}: hidden and drawn together", hidden.len());
            hidden.push(drawn);
        };
        if arrives_at_rest {
            tx.send(arrived).unwrap();
            frame(&mut h);
            frame(&mut h);
            h.event(egui::Event::PointerMoved(at + egui::vec2(60.0, 20.0)));
        } else {
            h.event(egui::Event::PointerMoved(at + egui::vec2(60.0, 20.0)));
            frame(&mut h);
            frame(&mut h);
            tx.send(arrived).unwrap();
        }
        for _ in 0..3 {
            frame(&mut h);
        }
        assert_eq!((hidden[1], hidden[4]), (false, true), "the layer, then its snapshot");
        drop(held);
    }
}

/// A view that stops suiting the snapshot mid-drag (zoomed in, Pixel Art Preview) sends the drag
/// on live, under a key that tells the canvas to redraw where the layer was hidden and where it is.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_snapshot_drag_goes_on_live_once_the_view_no_longer_suits_it() {
    let changes: [(&str, Setup); 4] = [
        ("zoomed in", |app| {
            let active = app.session.active_index().unwrap();
            app.ui.views[active].zoom = 4.0;
        }),
        ("in Pixel Art Preview", |app| app.ui.view.pixel_art_preview = true),
        ("with Proof Colors", |app| {
            app.session.execute("view.proofColors", json!({"on": true})).unwrap();
        }),
        ("with Gamut Warning", |app| {
            app.session.execute("view.gamutWarning", json!({"on": true})).unwrap();
        }),
    ];
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for (case, change) in changes {
        add_large_layer(&mut app);
        let _held = hold_renders();
        let active = app.session.active_index().unwrap();
        app.ui.views[active].zoom = 0.25;
        start_costly_drag(&mut app);
        // Its render has arrived: the canvas hides the layer under the picture.
        let arrived = photocraft_compose::Buffer { rect: Rect::new(0, 0, 1, 1), px: vec![[1.0, 0.0, 0.0, 1.0]] };
        app.move_preview.as_mut().unwrap().snapshot.as_mut().unwrap().picture = Some(arrived);
        let moving = app.session.active().unwrap().active_layer.unwrap();
        let (hidden, before) = shown(&mut app).unwrap();
        assert!(!hidden.layer(moving).unwrap().visible, "{case}: hidden under the picture");
        change(&mut app);
        let (shown, now) = shown(&mut app).unwrap();
        assert!(!super::snapshot_drag(&app) && shown.layer(moving).unwrap().visible, "{case}: live");
        let st = app.session.active().unwrap();
        let (doc, revision, canvas) = (st.doc.id, st.revision, st.doc.bounds());
        assert_eq!(super::damage(&app, doc, revision, before, now), Some(canvas), "{case}: the canvas redraws the layer");
        end_costly_drag(&mut app);
    }
}

/// A drag with a selection on every kind of layer without pixels of its own (#27066): a targeted mask gives up its
/// selected part, and with the layer itself targeted the layer moves whole, its linked mask with it.
#[test]
fn a_selection_drag_moves_part_of_the_mask_only_when_the_mask_is_targeted() {
    let ctrl = egui::Modifiers { command: true, mac_cmd: true, ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for kind in ["adjustment", "fill", "type", "shape", "smart"] {
        app.ui.mask_target = false;
        let id = add_masked_layer_without_pixels(&mut app, kind);
        // One undo puts everything back for the next way to drag.
        let ways = [(true, Tool::Move, egui::Modifiers::NONE), (false, Tool::Move, egui::Modifiers::NONE), (true, Tool::RectMarquee, ctrl)];
        for (mask_target, tool, mods) in ways {
            let what = format!("{kind}, mask targeted: {mask_target}, {tool:?}");
            app.ui.mask_target = mask_target;
            // Targeting a mask brings back its own swatches; the area a patch leaves takes the background colour.
            app.sync_mask_targets();
            app.session.tools.background = [1.0; 4];
            app.ui.tool = tool;
            let steps = app.session.active().unwrap().history.past_len();
            let mask = |app: &PhotocraftApp, x, y| app.session.active().unwrap().doc.layer(id).unwrap().mask.as_ref().unwrap().surface.sample_channel(x, y, 0);
            drag(&mut app, [20.0, 20.0], [50.0, 20.0], mods);
            assert_eq!(offset(&app).is_some(), mask_target, "{what}: a piece floats");
            if mask_target {
                app.run("select.drop", json!({})).unwrap();
                let selection = app.session.active().unwrap().doc.selection.as_ref().unwrap().content_bounds();
                assert_eq!(selection, Rect::new(40, 10, 60, 30), "{what}: the outline goes with it");
            }
            assert_eq!(mask(&app, 45, 15), 0.0, "{what}: the selected patch moved");
            assert!(mask(&app, 15, 15) > 0.5, "{what}: and left its place");
            let (stays, lands) = (mask(&app, 15, 55), mask(&app, 45, 55));
            assert_eq!((stays, lands), if mask_target { (0.0, 1.0) } else { (1.0, 0.0) }, "{what}: the patch outside the selection");
            assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1, "{what}: one step");
            app.run("edit.undo", json!({})).unwrap();
            assert_eq!((mask(&app, 15, 15), mask(&app, 45, 15), mask(&app, 15, 55)), (0.0, 1.0, 0.0), "{what}: one undo puts the mask back");
        }
    }
}

/// #29255: at 100% zoom the selection tool counts the column right of a solid rectangle as inside. The Ctrl press it hands
/// to Move keeps that decision, so Auto-Select does not pick the opaque layer below and only the adjustment and the
/// selection move.
#[test]
fn a_ctrl_drag_from_the_shifted_edge_keeps_the_adjustment_despite_auto_select() {
    let ctrl = egui::Modifiers { command: true, mac_cmd: true, ..Default::default() };
    // The first pixel beyond the selection's right edge, then its bottom edge.
    for (from, to) in [([30.5, 20.0], [60.5, 20.0]), ([20.0, 30.5], [20.0, 60.5])] {
        let (mut app, id) = masked_layer_without_pixels("adjustment");
        // The Background made an ordinary, unlocked and opaque layer: Auto-Select can pick it.
        let below = app.session.active().unwrap().doc.layers[0].id;
        app.session
            .edit("unlock", |doc, _| {
                let layer = doc.layer_mut(below).unwrap();
                layer.locks = Default::default();
                layer.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 100, 80), &[1.0, 0.0, 0.0, 1.0]);
                Ok(())
            })
            .unwrap();
        assert!(!app.session.active().unwrap().doc.is_background(below));
        app.ui.mask_target = false;
        app.sync_mask_targets();
        app.ui.tool = Tool::RectMarquee;
        app.ui.tool_options.move_auto_select = true;
        let i = app.session.active_index().unwrap();
        app.ui.views[i].zoom = 1.0;
        let (dx, dy) = ((to[0] - from[0]) as i32, (to[1] - from[1]) as i32);
        let selection = |app: &PhotocraftApp| app.session.active().unwrap().doc.selection.as_ref().unwrap().content_bounds();
        let steps = app.session.active().unwrap().history.past_len();
        crate::canvas::tool_event(&mut app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, ctrl);
        crate::canvas::tool_event(&mut app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, ctrl);
        crate::canvas::tool_event(&mut app, ToolEvent::Up { x: to[0], y: to[1] }, ctrl);
        let st = app.session.active().unwrap();
        assert_eq!(st.active_layer, Some(id), "{from:?}: the adjustment stays the active layer");
        assert_eq!(selection(&app), Rect::new(10 + dx, 10 + dy, 30 + dx, 30 + dy), "{from:?}: the selection moved");
        let mask = |x, y| st.doc.layer(id).unwrap().mask.as_ref().unwrap().surface.sample_channel(x, y, 0);
        assert_eq!(mask(10 + dx, 10 + dy), 0.0, "{from:?}: the adjustment's mask moved");
        let lower = st.doc.layer(below).unwrap().surface().unwrap();
        assert_eq!([(5, 5), (95, 5), (5, 75), (95, 75)].map(|(x, y)| lower.sample_channel(x, y, 3)), [1.0; 4], "{from:?}: the layer below did not move");
        assert_eq!(st.history.past_len(), steps + 1, "{from:?}: one step");
    }
}

/// An adjustment layer's unlinked mask stays put, in the preview and after the release, when the layer itself is dragged
/// with a selection; targeted, the mask gives up its selected part (#27066).
#[test]
fn a_selection_drag_of_an_adjustment_layer_leaves_its_unlinked_mask_in_place() {
    for mask_target in [false, true] {
        let (mut app, id) = masked_layer_without_pixels("adjustment");
        app.run("layer.layerMask.linked", json!({"linked": false})).unwrap();
        app.ui.mask_target = mask_target;
        app.ui.tool = Tool::Move;
        let landed = |doc: &photocraft_doc::Document| doc.layer(id).unwrap().mask.as_ref().unwrap().surface.sample_channel(45, 15, 0) == 0.0;
        let m = egui::Modifiers::NONE;
        crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 20.0, pressure: 1.0 }, m);
        crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 50.0, y: 20.0, pressure: 1.0 }, m);
        let shown = super::display_doc(&mut app, 0).expect("a live preview").0;
        assert_eq!(landed(&shown), mask_target, "preview, mask targeted: {mask_target}");
        crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 50.0, y: 20.0 }, m);
        assert_eq!(offset(&app).is_some(), mask_target, "mask targeted: {mask_target}: a piece floats");
        if mask_target {
            app.run("select.drop", json!({})).unwrap();
        }
        assert_eq!(landed(&app.session.active().unwrap().doc), mask_target, "release, mask targeted: {mask_target}");
    }
}

/// A 100 × 80 document whose active layer is of `kind`, with a linked white mask holding two black patches,
/// (10..30)² and one 40 px below it, and the upper one selected.
fn masked_layer_without_pixels(kind: &str) -> (Box<PhotocraftApp>, photocraft_doc::LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let id = add_masked_layer_without_pixels(&mut app, kind);
    (app, id)
}

/// Opens [`masked_layer_without_pixels`]'s document in `app`.
fn add_masked_layer_without_pixels(app: &mut PhotocraftApp, kind: &str) -> photocraft_doc::LayerId {
    app.session.execute("file.new", json!({"width": 100, "height": 80, "background": "white"})).unwrap();
    app.sync_views();
    let (command, params) = match kind {
        "adjustment" => ("layer.newAdjustmentLayer.invert", json!({})),
        "fill" => ("layer.newFillLayer.solidColor", json!({"color": "#00ff00"})),
        "type" => ("type.create", json!({"text": "Hi", "x": 10, "y": 60})),
        "shape" => ("shape.create", json!({"kind": "rect", "rect": [5, 5, 60, 70], "fill": "#ff0000"})),
        _ => ("layer.new.layer", json!({})),
    };
    app.session.execute(command, params).unwrap();
    if kind == "smart" {
        app.session.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        app.session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    }
    let id = app.session.active().unwrap().active_layer.unwrap();
    app.session
        .edit("mask", |doc, _| {
            let mut mask = photocraft_doc::LayerMask::reveal_all();
            mask.surface.fill_rect(Rect::new(10, 10, 30, 30), &[0.0]);
            mask.surface.fill_rect(Rect::new(10, 50, 30, 70), &[0.0]);
            doc.layer_mut(id).unwrap().mask = Some(mask);
            Ok(())
        })
        .unwrap();
    app.session.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    app.sync_views();
    app.ui.tool_options.move_auto_select = false;
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    id
}

/// #29255: the linked mask and the outline move together even though the layer has no pixels to float.
#[test]
fn dragging_an_adjustment_or_fill_carries_the_selection_from_preview_through_undo() {
    let ctrl = egui::Modifiers { command: true, mac_cmd: true, ..Default::default() };
    for (kind, tool, mods) in
        [("adjustment", Tool::Move, egui::Modifiers::NONE), ("fill", Tool::Move, egui::Modifiers::NONE), ("adjustment", Tool::RectMarquee, ctrl)]
    {
        let (mut app, id) = masked_layer_without_pixels(kind);
        app.ui.mask_target = false;
        app.sync_mask_targets();
        app.ui.tool = tool;
        let selection = |app: &PhotocraftApp| app.session.active().unwrap().doc.selection.as_ref().unwrap().content_bounds();
        let lower_patch = |app: &PhotocraftApp, x| app.session.active().unwrap().doc.layer(id).unwrap().mask.as_ref().unwrap().surface.sample_channel(x, 55, 0);
        let before = selection(&app);
        let steps = app.session.active().unwrap().history.past_len();
        crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 20.0, pressure: 1.0 }, mods);
        crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 50.0, y: 20.0, pressure: 1.0 }, mods);
        assert_eq!(crate::canvas::tools::selection::shown_offset(&app), Some((30, 0)), "{kind}, {tool:?} preview");
        crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 50.0, y: 20.0 }, mods);
        assert_eq!(selection(&app), Rect::new(40, 10, 60, 30), "{kind}, {tool:?} release");
        assert_eq!((lower_patch(&app, 15), lower_patch(&app, 45)), (1.0, 0.0));
        assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1);
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(selection(&app), before);
        assert_eq!((lower_patch(&app, 15), lower_patch(&app, 45)), (0.0, 1.0));
    }
}
