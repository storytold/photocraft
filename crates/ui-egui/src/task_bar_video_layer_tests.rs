// #19743: a video layer gets the image layer's contextual task bar through the real canvas: the
// empty-layer variant while its current frame is empty, the full bar once the frame has pixels,
// and Free Transform greyed (only that) under Lock All or while the layer is hidden.

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const REMOVE_BACKGROUND: &str = "Remove background";
const SELECT_SUBJECT: &str = "Select Subject";
const FREE_TRANSFORM: &str = "Free Transform";
const ADD_IMAGE: &str = "Add image";
const ADD_FROM_DEVICE: &str = "Add from device";
const MORE: &str = "More options";

/// The full bar's controls, left to right, before the ••• button.
const FULL_BAR: [&str; 4] = [REMOVE_BACKGROUND, SELECT_SUBJECT, FREE_TRANSFORM, ADD_IMAGE];

/// A 400 x 300 document with the task bar on, drawn at zoom 1 and centred.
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

fn document() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.extras.rulers = false;
    app.ui.panels.context_task_bar = true;
    app
}

/// A document whose active layer is a new blank video layer.
fn blank_video() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = document();
    let id = app.run("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap()["layer"].as_u64().unwrap();
    app.sync_views();
    (app, LayerId(id))
}

/// A document whose active layer is a video layer with a filled current frame.
fn filled_video() -> (Box<PhotocraftApp>, LayerId) {
    let (mut app, id) = blank_video();
    app.run("edit.fill", json!({"color": "#3070c0"})).unwrap();
    app.sync_views();
    // The displayed surface is the current frame; the engine writes it back into the stack when the
    // playhead moves.
    let layer = app.session.active().unwrap().doc.layer(id).unwrap();
    assert!(layer.video.is_some(), "still a video layer");
    assert!(!layer.surface().unwrap().content_bounds().is_empty(), "the fill lands on the current frame");
    (app, id)
}

/// A document whose active layer is a plain pixel layer with pixels.
fn filled_pixel_layer() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = document();
    let id = app.run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    app.run("edit.fill", json!({"color": "#3070c0"})).unwrap();
    app.sync_views();
    assert!(app.session.active().unwrap().doc.layer(LayerId(id)).unwrap().video.is_none());
    (app, LayerId(id))
}

/// Whether the task bar shows a control named `label`.
fn shows(h: &AppHarness, label: &str) -> bool {
    h.query_by_label(label).is_some()
}

/// Whether the task bar's control named `label` is greyed.
fn greyed(h: &AppHarness, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().is_disabled()
}

/// The greyed state of every control of the full bar.
fn states(h: &AppHarness) -> Vec<bool> {
    FULL_BAR.iter().map(|label| greyed(h, label)).collect()
}

fn left(h: &AppHarness, label: &str) -> f32 {
    h.get_by_label(label).rect().min.x
}

fn set_props(h: &mut AppHarness, id: LayerId, props: serde_json::Value) {
    let mut params = props;
    params["layer"] = json!(id.0);
    h.state_mut().run("layer.setProps", params).unwrap();
    h.state_mut().sync_views();
    h.run_steps(4);
}

#[test]
fn a_blank_video_layer_shows_the_empty_layer_bar() {
    let (app, _) = blank_video();
    assert!(crate::tools::place_action_bar::eligible(&app), "a blank video layer gets the image layer's bar");
    let h = harness(app);
    assert!(shows(&h, ADD_FROM_DEVICE), "its empty frame shows Add from device as a text button");
    assert!(!greyed(&h, ADD_FROM_DEVICE));
    for label in FULL_BAR {
        assert!(!shows(&h, label), "the empty-layer bar has no {label}");
    }
    assert!(shows(&h, MORE), "the ••• button stays");
}

#[test]
fn a_video_layer_with_pixels_shows_the_full_bar_in_order() {
    let (app, _) = filled_video();
    let h = harness(app);
    assert!(!shows(&h, ADD_FROM_DEVICE), "Add from device moves into the Add image menu");
    let order = [REMOVE_BACKGROUND, SELECT_SUBJECT, FREE_TRANSFORM, ADD_IMAGE, MORE];
    let xs: Vec<f32> = order.iter().map(|label| left(&h, label)).collect();
    assert!(xs.windows(2).all(|w| w[0] < w[1]), "left to right {order:?}: {xs:?}");
    assert_eq!(states(&h), vec![false; FULL_BAR.len()], "every control of {FULL_BAR:?} is live");
}

#[test]
fn lock_all_or_hidden_greys_only_free_transform_on_a_video_layer() {
    for props in [json!({"locks": {"all": true}}), json!({"visible": false})] {
        let (app, id) = filled_video();
        let mut h = harness(app);
        let before = states(&h);
        assert!(!greyed(&h, FREE_TRANSFORM), "Free Transform starts live");
        set_props(&mut h, id, props.clone());

        assert!(greyed(&h, FREE_TRANSFORM), "{props}: Free Transform greys");
        for label in [SELECT_SUBJECT, ADD_IMAGE] {
            let i = FULL_BAR.iter().position(|l| *l == label).unwrap();
            assert_eq!(greyed(&h, label), before[i], "{props}: {label} keeps its state");
        }
        // Remove background follows its command, which refuses locked pixels on any layer.
        let removable = crate::menus::is_enabled(h.state(), "layer.removeBackground");
        assert_eq!(greyed(&h, REMOVE_BACKGROUND), !removable, "{props}: Remove background follows its command");
    }
}

#[test]
fn lock_all_or_hidden_leaves_free_transform_live_on_a_plain_pixel_layer() {
    for props in [json!({"locks": {"all": true}}), json!({"visible": false})] {
        let (app, id) = filled_pixel_layer();
        let mut h = harness(app);
        set_props(&mut h, id, props.clone());
        assert!(!greyed(&h, FREE_TRANSFORM), "{props}: a plain pixel layer keeps Free Transform");
    }
}

/// The open "convert to a smart object" question that Edit › Free Transform asks on a video layer.
fn convert_question(app: &PhotocraftApp) -> Option<craft::ui::dialog::DialogId> {
    crate::dialogs::alerts::prompt_tagged::<crate::dialogs::video_transform_prompt::VideoTransform>(app)
}

/// Answers the conversion question with Convert, leaving the warning on for next time.
fn convert(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let id = convert_question(app).expect("the conversion question is open");
    app.framework.dialogs.set_json_field(ctx, id, "choice", json!("proceed")).unwrap();
    app.framework.dialogs.set_json_field(ctx, id, "skip", json!(false)).unwrap();
    crate::dialogs::confirm(app, ctx, id).unwrap();
}

#[test]
fn free_transform_from_the_bar_takes_the_same_path_as_the_edit_menu() {
    let (app, _) = filled_video();
    let mut h = harness(app);
    h.get_by_label(FREE_TRANSFORM).click();
    h.run_steps(4);
    assert!(convert_question(h.state()).is_some(), "the bar asks to convert the video layer, as Edit › Free Transform does");
    assert!(h.state().ui.transform.is_none(), "no box before the answer");

    let (mut twin, _) = filled_video();
    let twin_ctx = twin.ctx().clone();
    crate::menus::invoke(&mut twin, &twin_ctx, "edit.freeTransform", json!({})).unwrap();
    assert!(convert_question(&twin).is_some(), "Edit › Free Transform asks first");

    let ctx = h.ctx.clone();
    convert(h.state_mut(), &ctx);
    convert(&mut twin, &twin_ctx);
    h.run_steps(4);

    let bar = h.state().ui.transform.as_ref().expect("Convert from the bar opens a box");
    let menu = twin.ui.transform.as_ref().expect("Convert from the menu opens a box");
    // Layer ids are unique across documents, so each box is checked against its own active layer.
    let active = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
        (layer.id.0, layer.video.is_some(), matches!(layer.content, photocraft_doc::LayerContent::Smart(_)))
    };
    let (bar_layer, menu_layer) = (active(h.state()), active(&twin));
    assert_eq!((bar.layer, false, true), bar_layer, "the bar's box moves the converted smart object");
    assert_eq!((menu.layer, false, true), menu_layer, "and so does the menu's");
    assert_eq!(bar.layers, menu.layers);
    assert_eq!(bar.selection, menu.selection);
    assert_eq!(bar.target, menu.target);
    assert_eq!(bar.placed.is_some(), menu.placed.is_some(), "the same kind of box");
    assert_eq!(bar.session.quad(), menu.session.quad(), "the same box");

    assert!(!crate::tools::place_action_bar::eligible(h.state()), "the image layer's bar gives way");
    assert!(crate::tools::transform_task_bar::eligible(h.state()), "to the transform's bar");
}
