//! #19743: a video layer's contextual task bar, through the real canvas. A video layer has no bar of its own: it gets
//! the image layer's bar, the empty-layer variant while its current frame is empty and the full bar once the frame has
//! pixels. With the layer hidden or Lock All on, only Free Transform greys, and Remove background still runs (#23448).
//! A group around the layer locks or hides it as well, and a targeted Quick Mask or unlocked, unlinked mask keeps Free Transform
//! live. Free Transform on the bar takes the same path as Edit › Free Transform. A plain pixel layer or smart object
//! locked in place or hidden greys it too (#29037).

use craft::behavior::kurbo::Point;
use craft::ui::dialog::DialogId;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{LayerContent, LayerId};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::dialogs::{alerts, video_transform_prompt};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const REMOVE_BACKGROUND: &str = "Remove background";
const SELECT_SUBJECT: &str = "Select Subject";
const FREE_TRANSFORM: &str = "Free Transform";
const ADD_IMAGE: &str = "Add image";
const ADD_FROM_DEVICE: &str = "Add from device";
const MORE: &str = "More options";

/// The full bar's controls before the ••• button, left to right.
const FULL_BAR: [&str; 4] = [REMOVE_BACKGROUND, SELECT_SUBJECT, FREE_TRANSFORM, ADD_IMAGE];

/// Every control either variant of the bar can show.
const ALL_CONTROLS: [&str; 6] = [REMOVE_BACKGROUND, SELECT_SUBJECT, FREE_TRANSFORM, ADD_IMAGE, ADD_FROM_DEVICE, MORE];

/// A 400 x 300 document with Window › Contextual Task Bar on.
fn document() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.extras.rulers = false;
    app.ui.panels.context_task_bar = true;
    app
}

/// Adds a blank video layer, made active; with `filled`, its current frame is filled.
fn add_video(app: &mut PhotocraftApp, filled: bool) -> LayerId {
    let id = LayerId(app.run("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap()["layer"].as_u64().unwrap());
    if filled {
        app.run("edit.fill", json!({"color": "#2f6fb5"})).unwrap();
    }
    app.sync_views();
    let state = app.session.active().unwrap();
    assert_eq!(state.active_layer, Some(id), "the new video layer is active");
    let layer = state.doc.layer(id).unwrap();
    assert!(layer.video.is_some(), "a video layer");
    assert_eq!(layer.surface().unwrap().content_bounds().is_empty(), !filled, "the current frame is shown on the layer");
    id
}

/// Adds a plain pixel layer filled with colour, made active.
fn add_pixels(app: &mut PhotocraftApp) -> LayerId {
    let id = LayerId(app.run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    app.run("edit.fill", json!({"color": "#b5552f"})).unwrap();
    app.sync_views();
    assert!(app.session.active().unwrap().doc.layer(id).unwrap().video.is_none(), "a plain pixel layer");
    id
}

/// The document area at zoom 1, centred.
fn harness(app: Box<PhotocraftApp>) -> AppHarness {
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1200.0, 700.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = 1.0;
    v.center = [200.0, 150.0];
    v.clear_pending();
    h.run_steps(4);
    h
}

/// Runs `command` on the harness's app and draws the result.
fn run(h: &mut AppHarness, command: &str, params: Value) {
    h.state_mut().run(command, params).unwrap();
    h.state_mut().sync_views();
    h.run_steps(4);
}

/// Sets `props` on `layer` through `layer.setProps`.
fn set_props(h: &mut AppHarness, layer: LayerId, props: &Value) {
    let mut params = props.clone();
    params["layer"] = json!(layer.0);
    run(h, "layer.setProps", params);
}

fn shows(h: &AppHarness, label: &str) -> bool {
    h.query_by_label(label).is_some()
}

/// The controls the bar shows, in [`ALL_CONTROLS`] order.
fn shown(h: &AppHarness) -> Vec<&'static str> {
    ALL_CONTROLS.into_iter().filter(|label| shows(h, label)).collect()
}

fn greyed(h: &AppHarness, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().is_disabled()
}

fn left(h: &AppHarness, label: &str) -> f32 {
    h.get_by_label(label).rect().min.x
}

fn inspect_task_bar(h: &mut AppHarness) -> Value {
    let ctx = h.ctx.clone();
    let (request, _reply) = crate::control::ControlRequest::new("ui.inspect", json!({}));
    let crate::control::Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &request) else { panic!("ui.inspect replies at once") };
    reply["result"]["taskBar"].clone()
}

#[test]
fn a_blank_video_layer_shows_the_empty_layer_bar() {
    let mut app = document();
    add_video(&mut app, false);
    assert!(super::eligible(&app), "a blank video layer gets the image layer's bar");
    let h = harness(app);
    assert_eq!(shown(&h), vec![ADD_FROM_DEVICE, MORE], "the empty-layer variant: Add from device as a text button, then •••");
    assert!(!greyed(&h, ADD_FROM_DEVICE), "Add from device is live");
    assert!(left(&h, ADD_FROM_DEVICE) < left(&h, MORE), "Add from device comes before •••");
}

#[test]
fn a_video_layer_with_pixels_shows_the_pixel_layer_bar_in_order() {
    let mut app = document();
    let pixels = add_pixels(&mut app);
    add_video(&mut app, true);
    let mut h = harness(app);
    let video_controls = shown(&h);
    assert!(!video_controls.contains(&ADD_FROM_DEVICE), "with pixels, Add from device moves into the Add image menu");
    let order = [REMOVE_BACKGROUND, SELECT_SUBJECT, FREE_TRANSFORM, ADD_IMAGE, MORE];
    let xs: Vec<f32> = order.iter().map(|label| left(&h, label)).collect();
    assert!(xs.windows(2).all(|w| w[0] < w[1]), "left to right {order:?}: {xs:?}");
    for label in FULL_BAR {
        assert!(!greyed(&h, label), "{label} is live on an unlocked, shown video layer");
    }

    // A plain pixel layer in the same document shows the same bar.
    run(&mut h, "layer.select", json!({"layer": pixels.0}));
    assert_eq!(h.state().session.active().unwrap().active_layer, Some(pixels));
    assert_eq!(shown(&h), video_controls, "the video layer's bar is the pixel layer's bar");
}

#[test]
fn the_bar_sits_centred_under_the_canvas_on_a_video_layer() {
    let mut app = document();
    add_video(&mut app, true);
    let mut h = harness(app);
    let bar = inspect_task_bar(&mut h);
    assert_eq!(bar["visible"], json!(true), "a video layer shows the task bar: {bar}");
    let rect: Vec<f32> = bar["rect"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap() as f32).collect();
    let view = crate::canvas::testing::view(h.state()).unwrap();
    let bottom = view.to_screen(Point::new(200.0, 300.0));
    assert!(rect[1] > bottom.y, "below the canvas: bar top {} vs canvas bottom {}", rect[1], bottom.y);
    assert!(((rect[0] + rect[2]) / 2.0 - bottom.x).abs() < 1.5, "centred under the canvas: {rect:?} around {}", bottom.x);
}

#[test]
fn lock_all_or_hiding_a_video_layer_greys_free_transform_alone() {
    for (held, released) in [(json!({"locks": {"all": true}}), json!({"locks": {"all": false}})), (json!({"visible": false}), json!({"visible": true}))] {
        let mut app = document();
        let video = add_video(&mut app, true);
        let mut h = harness(app);
        let before: Vec<bool> = FULL_BAR.iter().map(|label| greyed(&h, label)).collect();
        assert!(!greyed(&h, FREE_TRANSFORM), "Free Transform starts live");

        set_props(&mut h, video, &held);
        assert!(super::eligible(h.state()), "{held}: the bar stays");
        assert_eq!(shown(&h), [REMOVE_BACKGROUND, SELECT_SUBJECT, FREE_TRANSFORM, ADD_IMAGE, MORE], "{held}: the same controls");
        assert!(greyed(&h, FREE_TRANSFORM), "{held}: Free Transform greys");
        for label in [REMOVE_BACKGROUND, SELECT_SUBJECT, ADD_IMAGE] {
            let i = FULL_BAR.iter().position(|l| *l == label).unwrap();
            assert_eq!(greyed(&h, label), before[i], "{held}: {label} keeps its state");
        }

        set_props(&mut h, video, &released);
        assert!(!greyed(&h, FREE_TRANSFORM), "{released}: Free Transform is live again");
    }
}

#[test]
fn a_group_that_locks_or_hides_a_video_layer_greys_free_transform() {
    for (held, released) in [(json!({"locks": {"all": true}}), json!({"locks": {"all": false}})), (json!({"visible": false}), json!({"visible": true}))] {
        let mut app = document();
        let video = add_video(&mut app, true);
        app.run("layer.new.groupFromLayers", json!({})).unwrap();
        let group = app.session.active().unwrap().active_layer.unwrap();
        assert_ne!(group, video, "the new group is active");
        app.run("layer.select", json!({"layer": video.0})).unwrap();
        app.sync_views();
        let mut h = harness(app);
        assert!(!greyed(&h, FREE_TRANSFORM), "Free Transform starts live in a group");

        set_props(&mut h, group, &held);
        assert_eq!(h.state().session.active().unwrap().active_layer, Some(video));
        assert!(greyed(&h, FREE_TRANSFORM), "{held} on the group: Free Transform greys");
        assert!(!greyed(&h, REMOVE_BACKGROUND), "{held} on the group: Remove background stays live");

        set_props(&mut h, group, &released);
        assert!(!greyed(&h, FREE_TRANSFORM), "{released} on the group: Free Transform is live again");
    }
}

#[test]
fn remove_background_on_the_bar_masks_a_locked_video_layer() {
    let mut app = document();
    let video = add_video(&mut app, false);
    app.run("select.rect", json!({"x": 120, "y": 90, "width": 100, "height": 80})).unwrap();
    app.run("edit.fill", json!({"color": "#c02020"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.sync_views();
    let mut h = harness(app);
    set_props(&mut h, video, &json!({"locks": {"all": true}}));
    h.get_by_label(REMOVE_BACKGROUND).click();
    h.run_steps(4);
    for _ in 0..2000 {
        if h.state().session.active().unwrap().doc.layer(video).unwrap().mask.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.run_steps(1);
    }
    let layer = h.state().session.active().unwrap().doc.layer(video).unwrap();
    let mask = layer.mask.as_ref().expect("a layer mask");
    assert!(mask.value(170, 130) > 0.5 && mask.value(20, 20) < 0.5, "the mask keeps the object");
    assert!(layer.locks.all && layer.video.is_some(), "still a locked video layer");
}

#[test]
fn a_held_video_layer_keeps_free_transform_for_the_quick_mask() {
    for held in [json!({"locks": {"all": true}}), json!({"visible": false})] {
        let mut app = document();
        let video = add_video(&mut app, true);
        let mut h = harness(app);
        set_props(&mut h, video, &held);
        assert!(greyed(&h, FREE_TRANSFORM), "{held}: Free Transform greys for the layer itself");

        run(&mut h, "select.editInQuickMaskMode", json!({"on": true}));
        assert_eq!(crate::canvas::paint_target(h.state()), json!("quickMask"));
        assert!(!greyed(&h, FREE_TRANSFORM), "{held}: Free Transform moves the Quick Mask alone");
    }
}

#[test]
fn an_unlinked_video_mask_can_transform_while_hidden_but_not_while_locked() {
    for held in [json!({"locks": {"all": true}}), json!({"visible": false})] {
        for linked in [false, true] {
            let mut app = document();
            let video = add_video(&mut app, true);
            app.run("select.rect", json!({"x": 20, "y": 30, "width": 40, "height": 50})).unwrap();
            app.run("layer.layerMask.revealSelection", json!({})).unwrap();
            app.run("layer.layerMask.linked", json!({"linked": linked})).unwrap();
            let mut h = harness(app);
            set_props(&mut h, video, &held);
            h.state_mut().ui.mask_target = true;
            h.run_steps(4);
            assert_eq!(crate::canvas::paint_target(h.state()), json!("mask"));
            let grey_preview = !linked && held["visible"] == false;
            assert_eq!(greyed(&h, FREE_TRANSFORM), !grey_preview, "{held}, linked {linked}");
            if linked {
                run(&mut h, "view.layerMask", json!({"mode": "gray"}));
                assert!(greyed(&h, FREE_TRANSFORM), "viewing a linked mask does not release its host");
                set_props(&mut h, video, &json!({"locks":{"all":false}, "visible":true}));
                h.get_by_label(FREE_TRANSFORM).click();
                h.run_steps(4);
                assert!(conversion_question(h.state()).is_some(), "the linked mask moves with the video layer");
                assert!(h.state().ui.transform.is_none());
                continue;
            }
            let ctx = h.ctx.clone();
            if grey_preview {
                h.get_by_label(FREE_TRANSFORM).click();
                h.run_steps(4);
                assert!(conversion_question(h.state()).is_none());
                assert_eq!(h.state().ui.transform.as_ref().and_then(|t| t.target.as_ref()), Some(&json!("mask")));
                assert!(!h.state().session.active().unwrap().doc.layer(video).unwrap().visible);
                // Leave the button before it returns so its tooltip doesn't duplicate its accessible label.
                h.event(egui::Event::PointerGone);
                crate::transform_tool::cancel(h.state_mut());
            } else {
                assert!(crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).is_err());
            }
            assert!(h.state().ui.transform.is_none());

            run(&mut h, "view.layerMask", json!({"mode": "gray"}));
            assert!(greyed(&h, FREE_TRANSFORM), "viewing the mask does not show or unlock its host");
            assert!(crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).is_err());
            assert!(h.state().ui.transform.is_none());
            set_props(&mut h, video, &json!({"locks":{"all":false}, "visible":true}));
            assert!(!greyed(&h, FREE_TRANSFORM));
            h.get_by_label(FREE_TRANSFORM).click();
            h.run_steps(4);
            assert!(conversion_question(h.state()).is_none());
            assert_eq!(h.state().ui.transform.as_ref().and_then(|t| t.target.as_ref()), Some(&json!("mask")));
        }
    }
}

/// #29037: a plain pixel layer or a smart object, locked in place or hidden, greys Free Transform alone.
#[test]
fn a_lock_in_place_or_hiding_a_plain_layer_greys_free_transform_alone() {
    for smart in [false, true] {
        for held in [json!({"locks": {"all": true}}), json!({"locks": {"position": true}}), json!({"visible": false})] {
            let mut app = document();
            add_pixels(&mut app);
            if smart {
                app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
                app.sync_views();
            }
            let state = app.session.active().unwrap();
            let layer = state.active_layer.unwrap();
            assert_eq!(matches!(state.doc.layer(layer).unwrap().content, LayerContent::Smart(_)), smart);
            let mut h = harness(app);
            assert!(!greyed(&h, FREE_TRANSFORM), "smart {smart}: Free Transform starts live");

            set_props(&mut h, layer, &held);
            assert!(greyed(&h, FREE_TRANSFORM), "smart {smart}, {held}: Free Transform greys");
            for label in [REMOVE_BACKGROUND, SELECT_SUBJECT, ADD_IMAGE] {
                assert!(!greyed(&h, label), "smart {smart}, {held}: {label} stays live");
            }
            h.get_by_label(FREE_TRANSFORM).click();
            h.run_steps(4);
            assert!(h.state().ui.transform.is_none(), "smart {smart}, {held}: a click opens no box");
        }
    }
}

#[test]
fn locking_image_pixels_alone_keeps_free_transform() {
    let mut app = document();
    let pixels = add_pixels(&mut app);
    let mut h = harness(app);
    set_props(&mut h, pixels, &json!({"locks": {"pixels": true}}));
    assert!(!greyed(&h, FREE_TRANSFORM));
}

/// A locked group holds the layers in it. A plain layer that only its group hides was not measured: it keeps the control.
#[test]
fn a_locked_group_greys_free_transform_on_a_plain_pixel_layer() {
    for (held, greys) in [(json!({"locks": {"all": true}}), true), (json!({"visible": false}), false)] {
        let mut app = document();
        let pixels = add_pixels(&mut app);
        app.run("layer.new.groupFromLayers", json!({})).unwrap();
        let group = app.session.active().unwrap().active_layer.unwrap();
        assert_ne!(group, pixels, "the new group is active");
        app.run("layer.select", json!({"layer": pixels.0})).unwrap();
        app.sync_views();
        let mut h = harness(app);
        set_props(&mut h, group, &held);
        assert_eq!(h.state().session.active().unwrap().active_layer, Some(pixels));
        assert_eq!(greyed(&h, FREE_TRANSFORM), greys, "{held} on the group");
        if greys {
            run(&mut h, "channel.new", json!({"name":"Alpha 1","fill":"white"}));
            run(&mut h, "channel.target", json!({"channel":0}));
            assert!(!greyed(&h, FREE_TRANSFORM), "a saved channel belongs to the document");
        }
    }
}

/// The open "convert to a smart object" question Free Transform asks on a video layer.
fn conversion_question(app: &PhotocraftApp) -> Option<DialogId> {
    alerts::prompt_tagged::<video_transform_prompt::VideoTransform>(app)
}

/// Answers the conversion question with Convert, keeping the warning for next time.
fn convert(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    let id = conversion_question(app).expect("the conversion question is open");
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!("proceed")).unwrap();
    app.framework.dialogs.set_json_field(&ctx, id, "skip", json!(false)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

fn history(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn free_transform_on_the_bar_takes_the_edit_menu_path() {
    let mut app = document();
    add_video(&mut app, true);
    let mut h = harness(app);
    let before = history(h.state());
    h.get_by_label(FREE_TRANSFORM).click();
    h.run_steps(4);
    assert!(conversion_question(h.state()).is_some(), "the bar asks to convert the video layer first");
    assert!(h.state().ui.transform.is_none(), "no box before the answer");
    assert_eq!(history(h.state()), before, "asking changes nothing");

    // The same document through Edit › Free Transform.
    let mut menu = document();
    add_video(&mut menu, true);
    let ctx = menu.ctx().clone();
    crate::menus::invoke(&mut menu, &ctx, "edit.freeTransform", json!({})).unwrap();
    assert!(conversion_question(&menu).is_some(), "Edit › Free Transform asks the same question");

    convert(h.state_mut());
    convert(&mut menu);
    h.run_steps(4);
    assert_eq!(history(h.state()), history(&menu), "both took the same History steps");
    for app in [&**h.state(), &*menu] {
        let state = app.session.active().unwrap();
        let active = state.doc.layer(state.active_layer.unwrap()).unwrap();
        assert!(matches!(active.content, LayerContent::Smart(_)), "Convert made a smart object");
        assert_eq!(app.ui.transform.as_ref().map(|t| t.layer), Some(active.id.0), "the box moves the converted layer");
    }
    let (bar, edit) = (h.state().ui.transform.as_ref().unwrap(), menu.ui.transform.as_ref().unwrap());
    assert_eq!((&bar.layers, bar.selection, &bar.target, bar.placed.is_some()), (&edit.layers, edit.selection, &edit.target, edit.placed.is_some()));
    assert_eq!(bar.quad_array(), edit.quad_array(), "the same box");

    assert!(!super::eligible(h.state()), "the image layer's bar gives way");
    assert!(crate::tools::transform_task_bar::eligible(h.state()), "to the transform's bar");
}
