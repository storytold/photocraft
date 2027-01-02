//! #31687: above Density, the layer mask section shows the mask's thumbnail and name, a button that targets the layer mask and
//! one that adds or targets the vector mask.

use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::{PhotocraftApp, Services};

type H = Harness<'static, Box<PhotocraftApp>>;

const THUMBNAIL: &str = "Layer mask thumbnail";
const SELECT: &str = "Select the layer mask";
const ADD: &str = "Add a vector mask";
const SELECT_VECTOR: &str = "Select the vector mask";

/// The Properties panel of a layer made by `command`, with a white, targeted layer mask.
fn harness(command: &str) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 80, "height": 60})).unwrap();
    app.run(command, json!({})).unwrap();
    if app.session.active().is_some_and(|st| st.doc.layer(st.active_layer.unwrap()).unwrap().mask.is_none()) {
        app.run("layer.layerMask.revealAll", json!({})).unwrap();
    }
    app.ui.mask_target = true;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(500.0, 900.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
            app.sync_mask_targets();
            super::super::properties::panel(app, ui)
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn click(h: &mut H, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(4);
}

/// Whether the button `label` is pressed in; `None` when it is not shown.
fn pressed(h: &H, label: &str) -> Option<bool> {
    let node = h.query_by_label(label)?;
    let node = node.accesskit_node();
    Some(node.toggled() == Some(Toggled::True) || node.is_selected() == Some(true))
}

fn steps(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

/// The pictures that drawing the row hands to the screen, each as the gray at the left and at the right of its middle row. The
/// harness takes the pictures itself, so this draws without it.
fn new_pictures(app: &mut PhotocraftApp) -> Vec<[u8; 2]> {
    let ctx = app.ctx().clone();
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap().clone();
    let mut new = Vec::new();
    for _ in 0..4 {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| super::properties(app, ui, &layer));
        for delta in output.textures_delta.set.values().flatten() {
            let egui::ImageData::Color(image) = &delta.image;
            let [width, height] = image.size;
            new.push([width / 4, width * 3 / 4].map(|x| image[(x, height / 2)].r()));
        }
        output.textures_delta.clear();
    }
    new
}

#[test]
fn the_row_stands_above_density_and_its_picture_follows_the_mask() {
    let mut h = harness("layer.new.layer");
    let density = h.query_all_by_role(Role::SpinButton).map(|n| n.rect().min.y).fold(f32::INFINITY, f32::min);
    for label in [THUMBNAIL, SELECT, ADD] {
        assert!(h.get_by_label(label).rect().max.y <= density, "{label}");
    }
    new_pictures(h.state_mut());
    assert_eq!(new_pictures(h.state_mut()).len(), 0, "nothing changes by itself");
    h.state_mut().run("select.rect", json!({"x": 0, "y": 0, "width": 40, "height": 60})).unwrap();
    h.state_mut().run("edit.fill", json!({"color": "#000000", "target": "mask"})).unwrap();
    assert_eq!(new_pictures(h.state_mut()), [[0, 255]], "black at the left, white at the right");
}

#[test]
fn the_vector_button_adds_an_empty_mask_once_and_then_selects_it() {
    let mut h = harness("layer.new.layer");
    let before = steps(&h);
    assert_eq!((pressed(&h, SELECT), pressed(&h, ADD)), (Some(true), Some(false)));
    click(&mut h, ADD);
    let state = |h: &H| (h.state().ui.mask_target, h.state().ui.vector_mask_target);
    assert_eq!((state(&h), steps(&h)), ((false, true), before + 1), "{}", h.state().ui.status);
    let st = h.state().session.active().unwrap();
    let mask = st.doc.layer(st.active_layer.unwrap()).unwrap().vector_mask.clone().unwrap();
    assert!(mask.path.subpaths.is_empty() && !mask.path.inverted, "reveals all");

    // Back on the layer mask, the button targets the mask that is there. Neither adds a step.
    h.state_mut().ui.vector_mask_target = false;
    h.state_mut().ui.mask_target = true;
    h.run_steps(4);
    assert_eq!(pressed(&h, ADD), None);
    click(&mut h, SELECT_VECTOR);
    assert_eq!((state(&h), steps(&h)), ((false, true), before + 1));
}

/// The mask page of an Invert layer shows the row also while its mask is not the target.
#[test]
fn the_first_button_targets_the_layer_mask() {
    let mut h = harness("layer.newAdjustmentLayer.invert");
    let id = h.state().session.active().unwrap().active_layer.unwrap();
    h.state_mut().ui.mask_target = false;
    let before = steps(&h);
    let layer = h.state().session.active().unwrap().doc.layer(id).unwrap().clone();
    let mut h = {
        let app = h.into_state();
        Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(500.0, 400.0)).build_ui_state(
            move |ui, app: &mut Box<PhotocraftApp>| {
                let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
                super::properties(app, ui, &layer);
            },
            app,
        )
    };
    h.run_steps(4);
    assert_eq!(pressed(&h, SELECT), Some(false));
    click(&mut h, SELECT);
    assert!(h.state().ui.mask_target && h.state().ui.properties_layer.is_none());
    assert_eq!((pressed(&h, SELECT), steps(&h)), (Some(true), before));
}

/// The Channels panel can hold the layer mask as its target, and an Invert layer's page its settings: the vector mask becomes
/// the target and the page all the same, new or already there.
#[test]
fn the_vector_button_takes_the_target_from_the_channels_panel() {
    use photocraft_engine::channel_cmds::ChannelTarget;
    let mut h = harness("layer.newAdjustmentLayer.invert");
    for label in [ADD, SELECT_VECTOR] {
        let app = h.state_mut();
        let st = app.session.active_mut().unwrap();
        let id = st.active_layer.unwrap();
        st.channel_view.target = ChannelTarget::LayerMask;
        let layer = st.doc.layer(id).unwrap().clone();
        app.sync_mask_targets();
        assert!(app.ui.mask_target);
        app.ui.properties_layer = Some(id.0);
        let ctx = app.ctx().clone();
        super::pick_mask(app, &ctx, &layer, super::MaskKind::Vector);
        app.sync_mask_targets();
        assert_eq!((app.ui.mask_target, app.ui.vector_mask_target, app.ui.properties_layer), (false, true, None), "{label}");
    }
}

/// A shape layer's own path is the vector mask the app knows: a further one, as a file can hold, cannot be picked here.
#[test]
fn a_shape_layer_offers_no_vector_mask() {
    let mut h = harness("layer.newAdjustmentLayer.invert");
    h.state_mut().run("shape.create", json!({"rect": [10, 10, 30, 20], "fill": "#336699"})).unwrap();
    h.state_mut().run("layer.layerMask.revealAll", json!({})).unwrap();
    h.state_mut()
        .session
        .edit("Vector mask", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().vector_mask = Some(photocraft_doc::VectorMask::new(Default::default()));
            Ok(())
        })
        .unwrap();
    h.state_mut().ui.mask_target = true;
    h.run_steps(4);
    assert!(h.query_by_label(SELECT_VECTOR).is_none());
    assert!(h.get_by_label(ADD).accesskit_node().is_disabled());
}

/// So it does from a layer mask shown on the canvas, and the first button takes it from the vector mask.
#[test]
fn both_buttons_take_the_target_from_the_other_mask() {
    use photocraft_engine::channel_cmds::ChannelTarget;
    let mut h = harness("layer.newAdjustmentLayer.invert");
    let app = h.state_mut();
    let ctx = app.ctx().clone();
    app.run("layer.vectorMask.revealAll", json!({})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    app.run(photocraft_engine::mask_view_cmds::ID, json!({"layer": id.0, "mode": "gray", "mask": "layer"})).unwrap();
    let layer = app.session.active().unwrap().doc.layer(id).unwrap().clone();
    app.sync_mask_targets();
    assert!(app.ui.mask_target, "the view targets the layer mask");
    super::pick_mask(app, &ctx, &layer, super::MaskKind::Vector);
    app.sync_mask_targets();
    assert_eq!((app.ui.mask_target, app.ui.vector_mask_target), (false, true));

    app.session.active_mut().unwrap().channel_view.target = ChannelTarget::VectorMask;
    super::pick_mask(app, &ctx, &layer, super::MaskKind::Pixel);
    app.sync_mask_targets();
    assert_eq!((app.ui.mask_target, app.ui.vector_mask_target), (true, false));
}

#[test]
fn a_right_click_on_the_thumbnail_opens_no_menu() {
    let mut h = harness("layer.new.layer");
    h.get_by_label(THUMBNAIL).click_secondary();
    h.run_steps(4);
    assert_eq!(h.query_all_by_role(Role::MenuItem).count(), 0);
}
