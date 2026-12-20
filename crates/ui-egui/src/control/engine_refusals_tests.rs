//! #26504: over the control port, what the GUI greys is refused too: `engine.execute` of Free Transform (a menu-only
//! id) on a smart object locked in place, and `ui.set {gradientBlendMode}` with a mode the Gradient tool's Mode list
//! greys for the document.

use super::*;

fn call(app: &mut PhotocraftApp, ctx: &egui::Context, method: &str, params: Value) -> Value {
    let (req, _rx) = ControlRequest::new(method, params);
    match handle(app, ctx, &req) {
        Reply::Done(v) => v,
        _ => panic!("{method}: expected an immediate reply"),
    }
}

/// A red block on a layer turned into a smart object, with `lock`.
fn smart_object(lock: Value) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 100, "height": 100, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 30, "height": 30})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("layer.lockLayers", lock).unwrap();
    app
}

#[test]
fn free_transform_over_engine_execute_refuses_a_smart_object_locked_in_place() {
    for method in ["engine.execute", "ui.menu.invoke"] {
        for lock in [json!({"position": true}), json!({"all": true})] {
            let mut app = smart_object(lock.clone());
            let ctx = app.ctx().clone();
            let r = call(&mut app, &ctx, method, json!({"command": "edit.freeTransform"}));
            assert_eq!(r["ok"], false, "{method} {lock}: {r}");
            assert_eq!(r["errorCode"], "command_disabled", "{method} {lock}: {r}");
            assert!(app.ui.transform.is_none(), "{method} {lock}: no box opens");
            assert!(!app.dialog_open(), "{method} {lock}: no alert opens");
        }
        // Params don't skip the refusal of a menu-only id over `engine.execute` (#26504).
        if method == "engine.execute" {
            let mut app = smart_object(json!({"position": true}));
            let ctx = app.ctx().clone();
            let r = call(&mut app, &ctx, method, json!({"command": "edit.freeTransform", "params": {"x": 1}}));
            assert_eq!(r["errorCode"], "command_disabled", "{r}");
            assert!(app.ui.transform.is_none(), "no box opens");
            assert!(!app.dialog_open(), "no alert opens");
        }
        // Lock image pixels alone keeps Free Transform, as the menu does: the box opens.
        let mut app = smart_object(json!({"pixels": true}));
        let ctx = app.ctx().clone();
        let r = call(&mut app, &ctx, method, json!({"command": "edit.freeTransform"}));
        assert_eq!(r["ok"], true, "{method}: {r}");
        assert!(app.ui.transform.is_some(), "{method}: the box opens");
    }
}

#[test]
fn ui_set_refuses_a_gradient_mode_the_mode_list_greys() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 64, "height": 64, "mode": "grayscale", "depth": 32})).unwrap();
    assert!(crate::gradient_ui::mode_greyed(&app, photocraft_color::BlendMode::Overlay, None, false, None), "the Mode list greys Overlay in Gray 32-bit");
    let r = call(&mut app, &ctx, "ui.set", json!({"gradientBlendMode": "overlay"}));
    assert_eq!(r["ok"], false, "{r}");
    assert_eq!(app.ui.tool_options.gradient_blend_mode, photocraft_color::BlendMode::Normal, "the mode is unchanged");
    // A mode the list keeps is set.
    let r = call(&mut app, &ctx, "ui.set", json!({"gradientBlendMode": "multiply"}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(app.ui.tool_options.gradient_blend_mode, photocraft_color::BlendMode::Multiply);

    // In RGB 8-bit Overlay is on the list and is set.
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    let r = call(&mut app, &ctx, "ui.set", json!({"gradientBlendMode": "overlay"}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(app.ui.tool_options.gradient_blend_mode, photocraft_color::BlendMode::Overlay);
}

/// The Mode check reads the target the request leaves: a `maskTarget` in the same `ui.set` applies after the mode.
#[test]
fn ui_set_checks_a_gradient_mode_against_the_mask_target_it_sets() {
    use photocraft_color::BlendMode;
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    assert_eq!(call(&mut app, &ctx, "ui.set", json!({"maskTarget": true}))["ok"], true);
    assert_eq!(crate::canvas::paint_target(&app), json!("mask"));
    assert!(crate::gradient_ui::mode_greyed(&app, BlendMode::Hue, None, false, None), "the list greys Hue on the mask");

    // Leaving the mask for the pixels takes Hue in the same request.
    let r = call(&mut app, &ctx, "ui.set", json!({"maskTarget": false, "gradientBlendMode": "hue"}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(app.ui.tool_options.gradient_blend_mode, BlendMode::Hue);
    assert_eq!(crate::canvas::paint_target(&app), json!("pixels"));

    // Targeting the mask in the same request refuses a mode its list greys, and changes nothing.
    let r = call(&mut app, &ctx, "ui.set", json!({"maskTarget": true, "gradientBlendMode": "luminosity"}));
    assert_eq!(r["ok"], false, "{r}");
    assert_eq!(app.ui.tool_options.gradient_blend_mode, BlendMode::Hue, "the mode is unchanged");
    assert_eq!(crate::canvas::paint_target(&app), json!("pixels"), "the target is unchanged");

    // Keeping the mask target keeps the refusal.
    assert_eq!(call(&mut app, &ctx, "ui.set", json!({"maskTarget": true}))["ok"], true);
    let r = call(&mut app, &ctx, "ui.set", json!({"maskTarget": true, "gradientBlendMode": "saturation"}));
    assert_eq!(r["ok"], false, "{r}");
    assert_ne!(app.ui.tool_options.gradient_blend_mode, BlendMode::Saturation);
}

/// Targeting the filter mask in the same request takes the target off the smart object's layer mask (also the Channels
/// panel's), so the Mode check reads the filter mask, whose list keeps Hue; without it the layer mask still greys Hue.
#[test]
fn ui_set_checks_a_gradient_mode_against_a_filter_mask_target_it_sets() {
    use photocraft_color::BlendMode;
    use photocraft_engine::channel_cmds::ChannelTarget;
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    let target_layer_mask = |app: &mut PhotocraftApp| {
        app.session.active_mut().unwrap().channel_view.target = ChannelTarget::LayerMask;
        app.sync_mask_targets();
        assert_eq!(crate::canvas::paint_target(app), json!("mask"));
    };
    target_layer_mask(&mut app);

    // Without the filter mask the layer mask stays the target and Hue is refused.
    for keep in [json!({"gradientBlendMode": "hue"}), json!({"filterMaskTarget": false, "gradientBlendMode": "hue"})] {
        let r = call(&mut app, &ctx, "ui.set", keep.clone());
        assert_eq!(r["ok"], false, "{keep}: {r}");
        assert_ne!(app.ui.tool_options.gradient_blend_mode, BlendMode::Hue, "{keep}");
    }

    let r = call(&mut app, &ctx, "ui.set", json!({"filterMaskTarget": true, "gradientBlendMode": "hue"}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(app.ui.tool_options.gradient_blend_mode, BlendMode::Hue);
    assert_eq!(crate::canvas::paint_target(&app), json!("filterMask"), "the filter mask is the target the mode was checked on");
}

/// Selecting a frame in the same request makes the frame or its content active and untargets the layer mask, so the
/// Mode check reads that layer's pixels; a `maskTarget` in the request targets the mask again and keeps the refusal
/// where that layer has one.
#[test]
fn ui_set_checks_a_gradient_mode_against_the_frame_selection_it_makes() {
    use photocraft_color::BlendMode;
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    let image = app.session.active().unwrap().active_layer.unwrap();
    let frame = app.run("layer.new.frame", json!({"x": 8, "y": 8, "width": 16, "height": 16, "layer": image.0})).unwrap();
    let frame = photocraft_doc::LayerId(frame["layer"].as_u64().unwrap());
    crate::frame_tool::select(&mut app, frame, crate::frame_tool::Target::Content);
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    assert_eq!(call(&mut app, &ctx, "ui.set", json!({"maskTarget": true}))["ok"], true);
    assert_eq!(crate::canvas::paint_target(&app), json!("mask"));

    let r = call(&mut app, &ctx, "ui.set", json!({"frameTarget": "content", "maskTarget": true, "gradientBlendMode": "hue"}));
    assert_eq!(r["ok"], false, "{r}");
    assert_ne!(app.ui.tool_options.gradient_blend_mode, BlendMode::Hue);

    // The frame itself has no mask: targeting a mask there leaves its pixels, so Hue is taken.
    let r = call(&mut app, &ctx, "ui.set", json!({"frameTarget": "frame", "maskTarget": true, "gradientBlendMode": "hue"}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(app.ui.tool_options.gradient_blend_mode, BlendMode::Hue);
    assert_eq!(crate::canvas::paint_target(&app), json!("pixels"));

    // Back on the content with its mask targeted.
    assert_eq!(call(&mut app, &ctx, "ui.set", json!({"frameTarget": "content", "maskTarget": true, "gradientBlendMode": "normal"}))["ok"], true);
    assert_eq!(crate::canvas::paint_target(&app), json!("mask"));
    let r = call(&mut app, &ctx, "ui.set", json!({"frameTarget": "content", "gradientBlendMode": "hue"}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(app.ui.tool_options.gradient_blend_mode, BlendMode::Hue);
    assert_eq!(crate::canvas::paint_target(&app), json!("pixels"), "the frame selection left the pixels targeted");
}
