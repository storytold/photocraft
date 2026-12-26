//! #19634: Layer › AI Blend into Scene (the reference application's Harmonize) is live exactly by
//! the measured rule, sits in the Layer menu and the layer-row menu where the reference has it, and
//! with no AI service set up says so and leaves the document as it was.
//!
//! The reference was measured on an 800x600 canvas; these documents are a tenth of that, with every
//! layer size and position scaled the same way.

use photocraft_doc::LayerId;
use photocraft_engine::Session;
use photocraft_engine::layer_menu_cmds::blend_into_scene::ID;
use serde_json::{Value, json};

use crate::PhotocraftApp;

fn doc(mode: &str, depth: u32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(Session::new(), Default::default());
    app.run("file.new", json!({"width": 80, "height": 60, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    app
}

fn active(app: &PhotocraftApp) -> LayerId {
    app.session.active().unwrap().active_layer.unwrap()
}

/// A new pixel layer holding a filled `w`x`h` box at `x`,`y` (which may lie partly off the canvas).
fn pixel_layer(app: &mut PhotocraftApp, x: i32, y: i32, w: u32, h: u32) -> LayerId {
    app.run("layer.new.layer", json!({})).unwrap();
    let (ox, oy) = (x.max(0), y.max(0));
    app.run("select.rect", json!({"x": ox, "y": oy, "width": w, "height": h})).unwrap();
    app.run("edit.fill", json!({"color": "#3070c0"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    if (ox, oy) != (x, y) {
        app.run("layer.translate", json!({"dx": x - ox, "dy": y - oy})).unwrap();
    }
    active(app)
}

fn small(mode: &str, depth: u32) -> (Box<PhotocraftApp>, LayerId) {
    let mut app = doc(mode, depth);
    let id = pixel_layer(&mut app, 20, 20, 20, 20);
    (app, id)
}

fn live(app: &PhotocraftApp) -> bool {
    crate::menus::is_enabled(app, ID)
}

#[test]
fn a_visible_pixel_layer_smaller_than_the_canvas_is_live_with_a_selection_hidden_layers_below_a_lock_and_a_mask() {
    let (mut app, layer) = small("rgb", 8);
    assert!(live(&app), "a small pixel layer");
    app.run("select.all", json!({})).unwrap();
    assert!(live(&app), "with a selection");
    app.run("select.deselect", json!({})).unwrap();
    let background = app.session.active().unwrap().doc.background().unwrap().id;
    app.run("layer.setProps", json!({"layer": background, "visible": false})).unwrap();
    assert!(live(&app), "the layers below it hidden");
    app.run("layer.setProps", json!({"layer": background, "visible": true})).unwrap();
    app.run("layer.setProps", json!({"layer": layer, "locks": {"all": true}})).unwrap();
    assert!(live(&app), "fully locked");
    app.run("layer.setProps", json!({"layer": layer, "locks": {"all": false}})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    assert!(live(&app), "with a layer mask");
}

#[test]
fn a_hidden_or_empty_layer_the_background_a_group_and_a_type_layer_are_greyed() {
    let (mut app, layer) = small("rgb", 8);
    app.run("layer.setProps", json!({"layer": layer, "visible": false})).unwrap();
    assert!(!live(&app), "hidden");

    let mut app = doc("rgb", 8);
    app.run("layer.new.layer", json!({})).unwrap();
    assert!(!live(&app), "an empty pixel layer");

    let app = doc("rgb", 8);
    assert!(!live(&app), "the Background");

    let (mut app, _) = small("rgb", 8);
    app.run("layer.new.group", json!({})).unwrap();
    assert!(!live(&app), "a group");

    let (mut app, _) = small("rgb", 8);
    app.run("type.create", json!({"x": 10, "y": 30, "text": "Hi", "size": 12})).unwrap();
    assert!(!live(&app), "a type layer");
}

#[test]
fn a_layer_whose_bounds_cover_the_whole_canvas_is_greyed_one_short_in_either_direction_is_live() {
    // (x, y, w, h, live): the reference's rows at a tenth of their size.
    let rows: [(i32, i32, u32, u32, bool); 8] = [
        (0, 0, 80, 60, false),
        (0, 0, 40, 30, true),
        (0, 0, 70, 52, true),
        (0, 0, 78, 59, true),
        (0, 0, 79, 60, true),
        (0, 0, 80, 59, true),
        // Sticks out on the left only.
        (-25, 10, 90, 40, true),
        (20, 20, 20, 20, true),
    ];
    for (x, y, w, h, want) in rows {
        let mut app = doc("rgb", 8);
        pixel_layer(&mut app, x, y, w, h);
        assert_eq!(live(&app), want, "a pixel layer of {w}x{h} at {x},{y}");
    }
    // Larger than the canvas on every side: a fill is clipped to the canvas, so fill, move, fill again and move
    // back until the pixels reach past every edge (bounds -8,-6 to 88,66).
    let mut app = doc("rgb", 8);
    pixel_layer(&mut app, 0, 0, 80, 60);
    app.run("layer.translate", json!({"dx": 16, "dy": 12})).unwrap();
    app.run("select.all", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#3070c0"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.translate", json!({"dx": -8, "dy": -6})).unwrap();
    assert!(!live(&app), "a pixel layer larger than the canvas");
    // A full layer with a small hole at a corner still spans the canvas; so does one at the top of a stack.
    let mut app = doc("rgb", 8);
    pixel_layer(&mut app, 0, 0, 80, 60);
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 1, "height": 1})).unwrap();
    app.run("edit.clear", json!({})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    assert!(!live(&app), "a full layer with a hole at a corner");
    let full = active(&app);
    pixel_layer(&mut app, 20, 20, 10, 10);
    app.run("layer.select", json!({"layer": full})).unwrap();
    app.run("layer.arrange.bringToFront", json!({})).unwrap();
    assert!(!live(&app), "a full layer at the top of the stack");
}

#[test]
fn a_small_smart_object_is_live_one_filling_the_canvas_is_greyed() {
    let (mut app, _) = small("rgb", 8);
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    assert!(live(&app), "a small smart object");
    let mut app = doc("rgb", 8);
    pixel_layer(&mut app, 0, 0, 80, 60);
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    assert!(!live(&app), "a smart object filling the canvas");
}

#[test]
fn two_selected_layers_or_none_are_greyed() {
    let (mut app, top) = small("rgb", 8);
    let other = pixel_layer(&mut app, 50, 10, 10, 10);
    app.run("layer.select", json!({"layers": [top, other]})).unwrap();
    assert!(!live(&app), "two layers selected");
    app.run("layer.select", json!({"layer": other})).unwrap();
    assert!(live(&app), "one of them alone");
    app.run("select.deselectLayers", json!({})).unwrap();
    assert!(!live(&app), "no layer selected");
}

#[test]
fn rgb_cmyk_and_lab_at_8_and_16_bits_are_live_32_bit_and_grayscale_are_greyed() {
    for (mode, depth, want) in [("rgb", 8, true), ("rgb", 16, true), ("cmyk", 8, true), ("lab", 8, true), ("rgb", 32, false), ("grayscale", 8, false)] {
        let (app, _) = small(mode, depth);
        assert_eq!(live(&app), want, "{mode} {depth}-bit");
    }
}

#[test]
fn the_entry_sits_in_the_layer_menu_before_layer_content_options_and_after_blending_options_in_the_row_menu() {
    let layer_menu: Vec<&str> = crate::menu_catalog::CATALOG.iter().filter(|m| m.0 == ["Layer"]).map(|m| m.3).collect();
    let at = layer_menu.iter().position(|id| *id == ID).expect("listed in the Layer menu");
    assert_eq!(layer_menu.get(at + 1), Some(&"layer.layerContentOptions"), "{layer_menu:?}");
    let item = crate::menu_catalog::CATALOG.iter().find(|m| m.3 == ID).unwrap();
    assert!(item.2.is_none() && !item.1.ends_with('…'), "no shortcut, no ellipsis: {item:?}");

    let (app, layer) = small("rgb", 8);
    let st = app.session.active().unwrap();
    let rows: Vec<&str> = crate::layer_menu_ui::entries(st.doc.layer(layer).unwrap(), false, false).into_iter().flatten().map(|e| e.1).collect();
    let blending = rows.iter().position(|id| *id == "layer.layerStyle.blendingOptions").unwrap();
    assert_eq!(rows.get(blending + 1), Some(&ID), "{rows:?}");
}

fn row_menu_offers(app: &PhotocraftApp, multi: bool) -> bool {
    let st = app.session.active().unwrap();
    let l = st.doc.layer(st.active_layer.unwrap()).unwrap();
    crate::layer_menu_ui::entries(l, multi, false).into_iter().flatten().any(|e| e.1 == ID)
}

fn panel_menu_offers(app: &PhotocraftApp) -> bool {
    crate::layers_panel_ui::panel_rows(app).iter().any(|row| crate::panels::panel_docking::panel_row_command(row).is_some_and(|c| c.id == ID))
}

/// The reference lists Harmonize in the Layers panel menu and the row menu for one pixel layer or smart object only.
#[test]
fn the_panel_and_row_menus_offer_it_for_one_pixel_layer_or_smart_object_only() {
    let (mut app, top) = small("rgb", 8);
    crate::layers_panel_nodes::full_layer_menus(&mut app);
    assert!(panel_menu_offers(&app) && row_menu_offers(&app, false), "a pixel layer");
    let other = pixel_layer(&mut app, 50, 10, 10, 10);
    app.run("layer.select", json!({"layers": [top, other]})).unwrap();
    assert!(!panel_menu_offers(&app) && !row_menu_offers(&app, true), "two layers");
    app.run("layer.select", json!({"layer": other})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    assert!(panel_menu_offers(&app) && row_menu_offers(&app, false), "a smart object");

    let mut app = doc("rgb", 8);
    crate::layers_panel_nodes::full_layer_menus(&mut app);
    assert!(!panel_menu_offers(&app), "the Background");

    let (mut app, _) = small("rgb", 8);
    crate::layers_panel_nodes::full_layer_menus(&mut app);
    app.run("type.create", json!({"x": 10, "y": 30, "text": "Hi", "size": 12})).unwrap();
    assert!(!panel_menu_offers(&app) && !row_menu_offers(&app, false), "a type layer");

    let (mut app, _) = small("rgb", 8);
    crate::layers_panel_nodes::full_layer_menus(&mut app);
    app.run("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    assert!(!panel_menu_offers(&app) && !row_menu_offers(&app, false), "an adjustment layer");
}

/// Without a provider for the blend the command fails, says why in the status bar, and the
/// document keeps its history, layers and active layer.
#[test]
fn with_no_ai_service_set_up_the_command_says_so_and_leaves_the_document_unchanged() {
    let (mut app, layer) = small("rgb", 8);
    assert!(live(&app));
    let before = app.session.active().unwrap();
    let (history, layers, pixels) = (before.history.past_len(), before.doc.layers.len(), before.doc.layer(layer).unwrap().surface().unwrap().content_bounds());
    let ctx = app.ctx().clone();
    let result: Result<Value, String> = crate::menus::invoke(&mut app, &ctx, ID, json!({}));
    let error = result.expect_err("no success without an AI service");
    assert!(error.contains("no AI service"), "{error}");
    assert!(app.ui.status_error && app.ui.status.contains("no AI service"), "the status bar says why: {}", app.ui.status);
    let after = app.session.active().unwrap();
    assert_eq!(after.history.past_len(), history, "no history state");
    assert_eq!(after.doc.layers.len(), layers, "no layer added or removed");
    assert_eq!(after.active_layer, Some(layer), "the same active layer");
    assert_eq!(after.doc.layer(layer).unwrap().surface().unwrap().content_bounds(), pixels, "the layer's pixels stay");
    // The automation path reports the same failure.
    let automation = app.session.execute(ID, json!({})).expect_err("the engine refuses too");
    assert!(automation.to_string().contains("no AI service"), "{automation}");
}

/// A layer whose pixels were all erased is empty even where the eraser kept their colour at zero
/// alpha, and clear pixels around a small box do not make it span the canvas.
#[test]
fn clear_pixels_count_as_empty_whatever_colour_they_keep() {
    let (mut app, layer) = small("rgb", 8);
    app.run("paint.pencil", json!({"points": [[30.0, 30.0]], "size": 400, "erase": true})).unwrap();
    let surface = app.session.active().unwrap().doc.layer(layer).unwrap().surface().unwrap();
    assert!(surface.covered_bounds().is_empty(), "the Eraser cleared every pixel");
    assert!(!live(&app), "a pixel layer erased to nothing");

    let mut app = doc("rgb", 8);
    pixel_layer(&mut app, 0, 0, 80, 60);
    app.run("select.rect", json!({"x": 20, "y": 20, "width": 20, "height": 20})).unwrap();
    app.run("select.inverse", json!({})).unwrap();
    app.run("paint.pencil", json!({"points": [[0.0, 0.0], [79.0, 0.0], [79.0, 59.0], [0.0, 59.0], [0.0, 0.0]], "size": 30, "erase": true})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    assert!(live(&app), "a full layer erased down to a small box");
}

/// Refusing for want of an AI service leaves a floating selection floating, with no History step.
#[test]
fn with_no_ai_service_set_up_a_floating_selection_stays_floating() {
    let (mut app, layer) = small("rgb", 8);
    app.run("select.rect", json!({"x": 22, "y": 22, "width": 8, "height": 8})).unwrap();
    app.run("select.float", json!({"dx": 4, "dy": 0})).unwrap();
    let state = app.session.active().unwrap();
    let (document, history) = (state.doc.clone(), state.history.past_len());
    let piece = photocraft_engine::float_cmds::floating(state).expect("the piece floats").clone();
    assert!(live(&app), "the command is offered over a floating piece");

    app.session.execute(ID, json!({})).expect_err("no success without an AI service");

    let state = app.session.active().unwrap();
    let remaining = photocraft_engine::float_cmds::floating(state).expect("the piece still floats");
    assert_eq!((remaining.layer, remaining.offset), (Some(layer), piece.offset), "the same piece at the same place");
    assert!(std::sync::Arc::ptr_eq(&state.doc, &document), "the document is untouched");
    assert_eq!(state.history.past_len(), history, "no History step");
}
