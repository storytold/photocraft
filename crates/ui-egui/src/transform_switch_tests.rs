//! Free Transform with the whole app: picking another tool or layer, or New Layer, while the box
//! is open applies the transform as it stands, as Photoshop does (#5441, #5665, #5667).

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;

/// The app with a 400 × 300 document: a red 100 × 60 rectangle at (100, 100) on its own layer
/// above the Background.
fn app() -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 60})).unwrap();
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        app
    });
    h.run_steps(6);
    h
}

/// Open Free Transform and move the box 50 px right, 40 px down.
fn transform_and_move(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(2);
    let t = h.state_mut().ui.transform.as_mut().expect("Free Transform is open");
    t.edit_box(|b| *b = b.moved((50.0, 40.0).into()));
    h.run_steps(2);
}

/// Clicks the toolbar's Eyedropper Tool: a tool that stays in view at 900 pt, where the tool
/// column scrolls and its last tools (Hand, Zoom) lie past its end.
fn pick_another_tool(h: &Harness<'static, Box<PhotocraftApp>>) {
    // The framework names a toolbar button on its node and on its child: the first node is the button itself.
    h.get_all_by_label_contains("Eyedropper Tool").next().expect("the toolbar's Eyedropper Tool").click();
}

fn red_bounds(h: &Harness<'static, Box<PhotocraftApp>>) -> photocraft_geom::Rect {
    let st = h.state().session.active().unwrap();
    let top = st.doc.layers.last().unwrap();
    top.surface().unwrap().content_bounds()
}

#[test]
fn picking_another_tool_in_the_toolbar_applies_the_transform() {
    let mut h = app();
    transform_and_move(&mut h);
    pick_another_tool(&h);
    h.run_steps(4);
    assert!(h.state().ui.transform.is_none(), "the box closed");
    assert_eq!(red_bounds(&h), photocraft_geom::Rect::new(150, 140, 250, 200), "the move was applied, not cancelled");
}

/// The app with the red rectangle on a layer the last step made (Layer via Copy, which deselects in
/// the same step), as Place Embedded leaves it for the box `begin_placed` opens: cancelling the
/// place takes that step back.
fn placed_app() -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
        app.run("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 60})).unwrap();
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        app.run("layer.new.layerViaCopy", json!({})).unwrap();
        app
    });
    h.run_steps(6);
    assert!(h.state().session.active().unwrap().doc.selection.is_none(), "Layer via Copy deselects in its own step");
    h
}

fn history(h: &Harness<'static, Box<PhotocraftApp>>) -> Vec<String> {
    h.state().session.active().unwrap().history.entries().to_vec()
}

/// The box on a just-placed layer (a file dropped on the canvas), moved.
fn placed_and_moved(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    let ctx = h.ctx.clone();
    crate::transform_tool::begin_placed(h.state_mut(), &ctx).unwrap();
    h.run_steps(2);
    let t = h.state_mut().ui.transform.as_mut().expect("Free Transform is open");
    t.edit_box(|b| *b = b.moved((50.0, 40.0).into()));
    h.run_steps(2);
}

#[test]
fn a_placed_image_is_applied_when_another_tool_is_picked() {
    let mut h = placed_app();
    placed_and_moved(&mut h);
    pick_another_tool(&h);
    h.run_steps(4);
    assert!(h.state().ui.transform.is_none());
    assert_eq!(h.state().session.active().unwrap().doc.layers.len(), 2, "the placed layer stays");
    assert_eq!(red_bounds(&h), photocraft_geom::Rect::new(150, 140, 250, 200));
}

#[test]
fn picking_another_layer_in_the_panel_applies_the_transform() {
    for placed in [false, true] {
        let mut h = if placed { placed_app() } else { app() };
        if placed {
            placed_and_moved(&mut h);
        } else {
            transform_and_move(&mut h);
        }
        let at = crate::layers_panel_nodes::row(&h, "Background").center();
        crate::layers_panel_nodes::click(&mut h, at, egui::Modifiers::NONE);
        h.run_steps(4);
        assert!(h.state().ui.transform.is_none(), "placed {placed}");
        assert_eq!(h.state().session.active().unwrap().doc.layers.len(), 2, "placed {placed}");
        assert_eq!(red_bounds(&h), photocraft_geom::Rect::new(150, 140, 250, 200), "placed {placed}");
    }
}

#[test]
fn new_layer_applies_the_transform_first() {
    for placed in [false, true] {
        let mut h = if placed { placed_app() } else { app() };
        let before = history(&h);
        if placed {
            placed_and_moved(&mut h);
        } else {
            transform_and_move(&mut h);
        }
        // The Layers panel's New Layer button (the menu item opens the New Layer dialog).
        h.get_by_label("Create a new layer").click();
        h.run_steps(4);
        assert!(h.state().ui.transform.is_none(), "placed {placed}");
        let st = h.state().session.active().unwrap();
        assert_eq!(st.doc.layers.len(), 3, "placed {placed}");
        let red = st.doc.layers[1].surface().unwrap().content_bounds();
        assert_eq!(red, photocraft_geom::Rect::new(150, 140, 250, 200), "placed {placed}: the moved image, not the original");
        // History: the transform (folded into the place for a placed layer: Place Image, as the placed
        // layer is a pixel layer), then New Layer.
        let after = history(&h);
        let added: Vec<&str> = after.iter().skip(before.len().saturating_sub(usize::from(placed))).map(String::as_str).collect();
        let first = if placed { photocraft_engine::file_cmds::PLACE_IMAGE } else { "Free Transform" };
        assert_eq!(added, [first, "New Layer"], "placed {placed}: {after:?}");
    }
}

#[test]
fn an_untouched_placed_image_stays_when_another_tool_or_layer_is_picked() {
    for via_layer in [false, true] {
        let mut h = placed_app();
        let ctx = h.ctx.clone();
        crate::transform_tool::begin_placed(h.state_mut(), &ctx).unwrap();
        h.run_steps(2);
        if via_layer {
            let bg = h.state().session.active().unwrap().doc.layers[0].id;
            h.state_mut().run("layer.select", json!({"layer": bg.0})).unwrap();
        } else {
            pick_another_tool(&h);
        }
        h.run_steps(4);
        let st = h.state().session.active().unwrap();
        assert_eq!(st.doc.layers.len(), 2, "via layer {via_layer}: the placed image stays");
        assert_eq!(red_bounds(&h), photocraft_geom::Rect::new(100, 100, 200, 160));
    }
}

/// The placed fixture is a real place: cancelling the box takes the layer back, so the tests
/// above would see a switch that cancelled it.
#[test]
fn cancelling_the_placed_fixture_removes_its_layer() {
    let mut h = placed_app();
    placed_and_moved(&mut h);
    crate::transform_tool::cancel(h.state_mut());
    h.run_steps(2);
    assert_eq!(h.state().session.active().unwrap().doc.layers.len(), 1);
}

/// A new-layer command that can't run (Artboard from Group with a pixel layer active, asked without params as the
/// greyed menu entry is; a script's `{}` is a silent no-op since #14560) leaves the box and the placed layer as they
/// were.
#[test]
fn a_new_layer_command_that_cant_run_leaves_the_box_open() {
    let mut h = placed_app();
    placed_and_moved(&mut h);
    let before = history(&h);
    assert!(h.state_mut().run("layer.new.artboardFromGroup", serde_json::Value::Null).is_err());
    h.run_steps(2);
    assert!(h.state().ui.transform.is_some(), "the box stays open");
    assert_eq!(h.state().session.active().unwrap().doc.layers.len(), 2, "the placed layer stays");
    assert_eq!(history(&h), before);
}

/// A transform the engine refuses (a result far over the pixel budget, #3773) keeps the box open
/// with the placed layer, and the new layer isn't made: the refusal comes back.
#[test]
fn a_refused_transform_keeps_the_placed_layer_and_refuses_the_new_layer() {
    let mut h = placed_app();
    placed_and_moved(&mut h);
    let t = h.state_mut().ui.transform.as_mut().unwrap();
    t.edit_box(|b| b.quad = [[0.0, 0.0], [4.0e6, 0.0], [4.0e6, 4.0e6], [0.0, 4.0e6]].map(|[x, y]: [f64; 2]| (x, y).into()));
    h.run_steps(2);
    let before = history(&h);
    let r = h.state_mut().run("layer.new.layer", json!({}));
    h.run_steps(2);
    assert!(r.is_err(), "{r:?}");
    assert!(h.state().ui.transform.is_some(), "the box stays open");
    assert_eq!(h.state().session.active().unwrap().doc.layers.len(), 2, "the placed layer stays, no new layer");
    assert_eq!(history(&h), before);
}

/// New Layer with bad params, while a moved box is open, is refused before the transform is
/// applied: the box, the layer and History stay as they were.
#[test]
fn new_layer_with_bad_params_leaves_the_box_open() {
    for bad in [json!({"mode": "Bogus"}), json!({"fillNeutral": true}), json!({"position": "x"}), json!([1])] {
        let mut h = app();
        transform_and_move(&mut h);
        let before = history(&h);
        assert!(h.state_mut().run("layer.new.layer", bad.clone()).is_err(), "{bad}");
        h.run_steps(2);
        assert!(h.state().ui.transform.is_some(), "{bad}: the box stays open");
        assert_eq!(history(&h), before, "{bad}: nothing applied");
        assert_eq!(red_bounds(&h), photocraft_geom::Rect::new(100, 100, 200, 160), "{bad}");
    }
}

/// Open Free Transform and scale the box to twice its size about its centre: the red rectangle
/// (100, 100)-(200, 160) becomes (50, 70)-(250, 190).
fn transform_and_scale(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(2);
    let t = h.state_mut().ui.transform.as_mut().expect("Free Transform is open");
    let q = t.quad_array();
    let c = [(q[0][0] + q[2][0]) / 2.0, (q[0][1] + q[2][1]) / 2.0];
    t.edit_box(|b| {
        for p in &mut b.quad {
            p.x = c[0] + (p.x - c[0]) * 2.0;
            p.y = c[1] + (p.y - c[1]) * 2.0;
        }
    });
    h.run_steps(2);
}

/// The reference application greys Cut, Copy and Copy Merged while a Free Transform box is open,
/// and the shortcuts do nothing: the box stays as it is, nothing is applied and the clipboard
/// keeps what it held (#12876). Committing the box to serve the copy would write a History step
/// the user did not ask for.
#[test]
fn the_clipboard_commands_are_disabled_and_do_nothing_while_the_box_is_open() {
    for id in ["edit.copy", "edit.cut", "edit.copyMerged"] {
        let mut h = app();
        transform_and_scale(&mut h);
        assert!(!crate::menus::is_enabled(h.state(), id), "{id} is greyed while the box is open");
        h.state_mut().run(id, json!({})).unwrap();
        assert!(h.state().session.clipboard.is_none(), "{id} leaves the clipboard as it was");
        assert_eq!(red_bounds(&h), photocraft_geom::Rect::new(100, 100, 200, 160), "{id} applies nothing");
        assert!(h.state().ui.transform.is_some(), "{id} leaves the box open");
    }
}

/// A control request sees no greyed menu item: it is refused, not told that something was copied.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_control_request_to_copy_while_the_box_is_open_is_refused() {
    let mut h = app();
    transform_and_scale(&mut h);
    let ctx = h.ctx.clone();
    for id in ["edit.copy", "edit.cut", "edit.copyMerged"] {
        for method in ["engine.execute", "ui.menu.invoke"] {
            let (request, _receiver) = crate::control::ControlRequest::new(method, json!({"command": id}));
            let crate::control::Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &request) else {
                panic!("{method} {id}: expected an immediate reply")
            };
            assert_eq!(reply["ok"], false, "{method} {id}: {reply}");
            assert!(reply["error"].as_str().is_some_and(|error| !error.is_empty()), "{method} {id}: {reply}");
        }
        assert!(h.state().session.clipboard.is_none(), "{id} leaves the clipboard as it was");
        assert!(h.state().ui.transform.is_some(), "{id} leaves the box open");
    }
}

/// Once the box is committed, a copy holds the pixels as the box left them.
#[test]
fn a_copy_after_the_commit_holds_the_scaled_pixels() {
    let mut h = app();
    transform_and_scale(&mut h);
    crate::transform_tool::commit(h.state_mut());
    h.run_steps(2);
    assert!(h.state().ui.transform.is_none(), "the box is committed");
    h.state_mut().run("edit.copy", json!({})).unwrap();
    let clip = h.state().session.clipboard.as_ref().expect("the clipboard holds the copy");
    assert_eq!(clip.bounds, photocraft_geom::Rect::new(50, 70, 250, 190), "the copy holds the scaled pixels");
}

/// #9735: a placed image whose box is still open when File › New makes another document stays
/// in its own document, moved as the box left it, and the new document gets nothing.
#[test]
fn a_placed_image_stays_when_a_new_document_opens() {
    let mut h = placed_app();
    let before = history(&h);
    placed_and_moved(&mut h);
    h.state_mut().run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.transform.is_none(), "the box closed");
    let fresh = h.state().session.active().unwrap();
    assert_eq!((fresh.doc.layers.len(), fresh.doc.size.width), (1, 200), "the new document is active and untouched");
    h.state_mut().run("document.activate", json!({"document": 0})).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().session.active().unwrap().doc.layers.len(), 2, "the placed layer stays");
    assert_eq!(red_bounds(&h), photocraft_geom::Rect::new(150, 140, 250, 200), "moved as the box left it");
    assert_eq!(history(&h).len(), before.len(), "the move folds into the place's step");
}

/// The box applied in its own document on File › New is not a switch back to it: the new document
/// keeps Crop's Content-Aware Fill, as any new document does (#10894).
#[test]
fn applying_the_box_on_a_new_document_keeps_crops_fill() {
    use craft::draw::ui::crop::CropFill;
    let mut h = placed_app();
    placed_and_moved(&mut h);
    h.state_mut().ui.tool_options.crop.fill = CropFill::ContentAware;
    h.state_mut().run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.transform.is_none(), "the box closed");
    assert_eq!(h.state().session.active_index(), Some(1), "the new document is active");
    assert_eq!(h.state().ui.tool_options.crop.fill, CropFill::ContentAware, "the new document keeps it");
}

/// A step inside a running command isn't a key press either: it hears that nothing was copied (#27059).
#[test]
fn a_copy_step_of_another_command_is_refused_while_the_box_is_open() {
    let mut h = app();
    transform_and_scale(&mut h);
    h.state_mut().run_depth = 1;
    let step = h.state_mut().run("edit.copy", json!({}));
    h.state_mut().run_depth = 0;
    assert!(step.is_err(), "{step:?}");
    assert!(h.state().session.clipboard.is_none());
}

/// While the commit runs in the background the document still has the old pixels: the commands stay
/// greyed there, but a copy in another tab goes through (#27059).
#[test]
fn a_transform_being_applied_holds_the_clipboard_commands_of_its_own_document_only() {
    let mut h = app();
    h.state_mut().run("file.new", json!({"width": 20, "height": 10, "background": "white"})).unwrap();
    assert!(h.state_mut().session.set_active(0));
    h.run_steps(2);
    transform_and_scale(&mut h);
    let app = h.state_mut();
    app.background_jobs = true;
    crate::transform_tool::commit(app);
    assert!(crate::transform_tool::committing(app).is_some(), "the commit runs in the background");
    for id in ["edit.copy", "edit.cut", "edit.copyMerged"] {
        assert!(!crate::menus::is_enabled(app, id), "{id}");
        app.run(id, json!({})).unwrap();
        assert!(app.session.clipboard.is_none(), "{id}");
    }
    assert!(app.session.set_active(1));
    assert!(crate::menus::is_enabled(app, "edit.copyMerged"));
    app.background_jobs = false;
    app.run("select.all", json!({})).unwrap();
    app.run("edit.copyMerged", json!({})).unwrap();
    assert_eq!(app.session.clipboard.as_ref().map(|clip| clip.bounds), Some(photocraft_geom::Rect::new(0, 0, 20, 10)), "the other document's copy");
}
