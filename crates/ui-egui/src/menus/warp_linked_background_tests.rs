//! #28320: a layer linked to the Background doesn't warp, as one linked to any other layer doesn't: Edit › Transform's
//! Warp entries are greyed and the command is refused, though a box over the layer leaves the Background out.

use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;

const WARP: &str = "edit.transform.warp";
const SPLITS: [&str; 4] =
    ["edit.transform.splitWarpCrosswise", "edit.transform.splitWarpHorizontally", "edit.transform.splitWarpVertically", "edit.transform.removeWarpSplit"];

/// A white Background and a pixel layer holding a red block, active.
fn app() -> (Box<PhotocraftApp>, LayerId, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 100, "height": 70, "background": "white"})).unwrap();
    app.sync_views();
    let background = app.session.active().unwrap().doc.layers[0].id;
    let a = LayerId(app.run("layer.new.layer", json!({"name": "A"})).unwrap()["layer"].as_u64().unwrap());
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    (app, background, a)
}

/// Links the layer to the Background, or unlinks them, and leaves the layer selected alone.
fn link(app: &mut PhotocraftApp, background: LayerId, a: LayerId, linked: bool) {
    app.run("layer.select", json!({"layers": [background.0, a.0]})).unwrap();
    app.run("layer.linkLayers", json!({"linked": linked})).unwrap();
    app.run("layer.select", json!({"layer": a.0})).unwrap();
    let st = app.session.active().unwrap();
    assert_eq!((st.active_layer, st.selected_layers().len()), (Some(a), 1), "only the layer is selected");
}

fn enabled(app: &PhotocraftApp, id: &str) -> bool {
    let rows = crate::menus::menu_rows(app);
    crate::menus::items::row(&rows, id).unwrap_or_else(|| panic!("{id} is in the menu")).enabled
}

fn past_len(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn the_menu_greys_warp_while_the_layer_is_linked_to_the_background() {
    let (mut app, background, a) = app();
    assert!(enabled(&app, WARP), "a layer with no links warps");
    link(&mut app, background, a, true);
    for id in SPLITS.into_iter().chain([WARP]) {
        assert!(!enabled(&app, id), "{id} is greyed");
    }
    for id in ["edit.freeTransform", "edit.transform.scale", "edit.transform.rotate", "edit.transform.distort"] {
        assert!(enabled(&app, id), "{id} stays enabled");
    }
    link(&mut app, background, a, false);
    assert!(enabled(&app, WARP), "unlinked again, it warps");
}

#[test]
fn the_background_link_does_not_block_an_isolated_colour_warp() {
    let (mut app, background, a) = app();
    link(&mut app, background, a, true);
    app.run("channel.target", json!({"channel":"red"})).unwrap();
    let before = app.session.active().unwrap().doc.clone();
    let ctx = app.ctx().clone();
    assert!(enabled(&app, WARP));
    crate::transform_tool::begin(&mut app, &ctx).unwrap();
    assert!(enabled(&app, WARP));
    crate::transform_tool::enter_warp(&mut app, &ctx).unwrap();
    let t = app.ui.transform.as_ref().unwrap();
    assert_eq!(t.target, Some(json!({"color":0})));
    assert!(t.session.warp().is_some());
    crate::transform_tool::cancel(&mut app);
    assert_eq!(app.session.active().unwrap().doc.layers, before.layers);
}

#[test]
fn the_command_is_refused_and_changes_nothing() {
    let (mut app, background, a) = app();
    link(&mut app, background, a, true);
    let (doc, steps) = (app.session.active().unwrap().doc.clone(), past_len(&app));
    let arc = json!({"style": "arc", "bend": 50});
    let error = app.run(WARP, arc.clone()).unwrap_err();
    assert!(error.contains("one layer"), "{error}");
    assert!(std::sync::Arc::ptr_eq(&doc, &app.session.active().unwrap().doc), "no layer changed");
    assert_eq!(past_len(&app), steps, "no History step");

    link(&mut app, background, a, false);
    let steps = past_len(&app);
    app.run(WARP, arc).unwrap();
    assert_eq!(past_len(&app), steps + 1, "a layer with no links keeps warping");
}

/// Transform Selection moves the outline alone, so the layer's link doesn't matter to it.
#[test]
fn a_transform_selection_box_still_warps() {
    let (mut app, background, a) = app();
    link(&mut app, background, a, true);
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    let ctx = app.ctx().clone();
    crate::transform_tool::begin_selection(&mut app, &ctx).unwrap();
    crate::transform_tool::enter_warp(&mut app, &ctx).unwrap();
    assert!(app.ui.transform.as_ref().unwrap().session.warp().is_some(), "the outline warps");
    for id in ["edit.transform.splitWarpCrosswise", "edit.transform.splitWarpHorizontally", "edit.transform.splitWarpVertically"] {
        assert!(enabled(&app, id), "{id} is enabled over the outline");
    }
}

/// A Warp the box offered could not be committed, so a box already open doesn't switch to Warp either.
#[test]
fn an_open_box_over_the_layer_does_not_switch_to_warp() {
    for smart in [false, true] {
        let (mut app, background, a) = app();
        if smart {
            app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        }
        let a = if smart { app.session.active().unwrap().active_layer.unwrap() } else { a };
        link(&mut app, background, a, true);
        let ctx = app.ctx().clone();
        assert!(crate::transform_tool::begin_warp(&mut app, &ctx).is_err());
        assert!(app.ui.transform.is_none(), "no box is left open");

        crate::menus::invoke(&mut app, &ctx, "edit.transform.rotate", json!({})).unwrap();
        let allows = |app: &PhotocraftApp| app.ui.transform.as_ref().unwrap().session.allows().warp;
        assert!(!allows(&app), "smart {smart}: the box's own menu greys Warp");
        assert!(!enabled(&app, WARP), "smart {smart}: the menu greys Warp over the open box");
        assert!(crate::transform_tool::begin_warp(&mut app, &ctx).is_err());
        crate::transform_tool::enter_warp(&mut app, &ctx).unwrap();
        assert!(app.ui.transform.as_ref().unwrap().session.warp().is_none(), "smart {smart}: the box stays a box");
        crate::transform_tool::cancel(&mut app);

        link(&mut app, background, a, false);
        crate::transform_tool::begin(&mut app, &ctx).unwrap();
        assert!(allows(&app), "smart {smart}: with no links the box warps");
        crate::transform_tool::cancel(&mut app);
    }
}
