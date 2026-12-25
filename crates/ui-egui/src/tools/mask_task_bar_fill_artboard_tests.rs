//! The mask bar for the layer mask of a pattern fill layer, an artboard (#28375) and a plain group (#28518),
//! through the real canvas and commands.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::{LayerId, LayerMask};
use photocraft_engine::mask_view_cmds::MaskViewMode;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// The active layer of the test document.
#[derive(Clone, Copy, Debug)]
enum Kind {
    PatternFill,
    SolidFill,
    GradientFill,
    Artboard,
    Group,
    /// An ellipse: a top-level rectangle frame has a bar of its own, which would hide the mask bar anyway.
    Frame,
    SmartObject,
}

const MEASURED: [Kind; 3] = [Kind::PatternFill, Kind::Artboard, Kind::Group];

/// An 800 x 600 document whose active layer is of `kind` and has no mask, with no selection and the Move tool.
fn harness(kind: Kind) -> (AppHarness, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 150})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let (command, params) = match kind {
        Kind::PatternFill => ("layer.newFillLayer.pattern", json!({"pattern": "Checkerboard"})),
        Kind::SolidFill => ("layer.newFillLayer.solidColor", json!({"color": "#00ff00"})),
        Kind::GradientFill => ("layer.newFillLayer.gradient", json!({})),
        Kind::Artboard => ("layer.new.artboardFromLayers", json!({})),
        Kind::Group => ("layer.groupLayers", json!({})),
        Kind::Frame => ("layer.new.frame", json!({"x": 100, "y": 100, "width": 200, "height": 150, "shape": "ellipse"})),
        Kind::SmartObject => ("layer.smartObjects.convertToSmartObject", json!({})),
    };
    app.run(command, params).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    // A new fill layer may come with a mask of its own.
    if app.session.active().unwrap().doc.layer(id).unwrap().mask.is_some() {
        app.run("layer.layerMask.delete", json!({})).unwrap();
    }
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.panels.context_task_bar = true;
    app.ui.tool = Tool::Move;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1200.0, 900.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = 1.0;
    v.center = [400.0, 300.0];
    v.clear_pending();
    h.run_steps(4);
    (h, id)
}

fn run(h: &mut AppHarness, command: &str, params: serde_json::Value) {
    h.state_mut().run(command, params).unwrap();
    h.run_steps(4);
}

fn mask(h: &AppHarness, id: LayerId) -> Option<LayerMask> {
    h.state().session.active().unwrap().doc.layer(id).unwrap().mask.clone()
}

fn history(h: &AppHarness) -> (usize, Option<String>) {
    let history = &h.state().session.active().unwrap().history;
    (history.past_len(), history.undo_label().map(str::to_owned))
}

fn shows_mask_bar(h: &AppHarness) -> bool {
    let shown = h.query_by_label("Subtract from mask").is_some();
    assert_eq!(shown, super::eligible(h.state()), "`ui.inspect` and the canvas agree on the bar");
    shown
}

#[test]
fn a_targeted_mask_shows_the_bar_centred_under_the_canvas() {
    for kind in MEASURED {
        let (mut h, _) = harness(kind);
        assert!(!shows_mask_bar(&h), "{kind:?}: no bar without a mask");
        run(&mut h, "layer.layerMask.revealAll", json!({}));
        assert!(shows_mask_bar(&h), "{kind:?}");
        for label in ["Add to mask", "Mask properties", "Disable mask", "Mask view", "More options"] {
            assert!(h.query_by_label(label).is_some(), "{kind:?}: the bar has {label}");
        }
        // Under the 800 x 600 canvas, not under the board, which is off the canvas's centre.
        let rect = h.state().ui.task_bar_shown.expect("the bar reports where it shows");
        let bottom = crate::canvas::testing::view(h.state()).unwrap().to_screen(craft::behavior::kurbo::Point::new(400.0, 600.0));
        assert!(rect[1] > bottom.y, "{kind:?}: bar top {} below the canvas bottom {}", rect[1], bottom.y);
        assert!(((rect[0] + rect[2]) / 2.0 - bottom.x).abs() < 1.5, "{kind:?}: {rect:?} centred on {}", bottom.x);
    }
}

#[test]
fn the_controls_act_on_that_mask() {
    for kind in MEASURED {
        let (mut h, id) = harness(kind);
        run(&mut h, "layer.layerMask.revealAll", json!({}));

        h.get_by_label("Subtract from mask").click();
        h.run_steps(4);
        assert_eq!(h.state().ui.tool, Tool::Brush, "{kind:?}");
        assert_eq!(crate::canvas::paint_target(h.state()), json!("mask"), "{kind:?}: the brush paints the mask");

        h.get_by_label("Disable mask").click();
        h.run_steps(4);
        assert!(!mask(&h, id).unwrap().enabled, "{kind:?}: the mask is off");
        h.get_by_label("Enable mask").click();
        h.run_steps(4);
        assert!(mask(&h, id).unwrap().enabled, "{kind:?}: the mask is on again");

        h.get_by_label("Mask view").click();
        h.run_steps(4);
        h.get_by_label("Black and White").click();
        h.run_steps(4);
        let view = photocraft_engine::mask_view_cmds::current(h.state().session.active().unwrap());
        assert!(view.is_some_and(|v| v.layer == id && v.mode == MaskViewMode::Gray), "{kind:?}: the mask shows on the canvas");
        run(&mut h, "view.layerMask", json!({"layer": id.0, "mode": "off"}));

        h.get_by_label("More options").click();
        h.run_steps(4);
        h.get_by_label("Invert Mask").click();
        h.run_steps(4);
        assert!(mask(&h, id).unwrap().surface.sample_channel(150, 150, 0) < 0.01, "{kind:?}: the white mask is black");
        assert!(!h.state().ui.status_error, "{kind:?}: {}", h.state().ui.status);
    }
}

#[test]
fn create_mask_from_selection_hands_over_to_the_mask_bar() {
    for kind in MEASURED {
        let (mut h, id) = harness(kind);
        run(&mut h, "select.rect", json!({"x": 250, "y": 200, "width": 200, "height": 150}));
        assert!(!shows_mask_bar(&h), "{kind:?}: the selection has its own bar");
        let before = history(&h).0;
        h.get_by_label("Create mask from selection").click();
        h.run_steps(6);
        assert_eq!(history(&h), (before + 1, Some("Add Layer Mask".to_owned())), "{kind:?}");
        let mask = mask(&h, id).expect("the layer has a mask");
        let (inside, outside) = (mask.surface.sample_channel(350, 275, 0), mask.surface.sample_channel(150, 150, 0));
        assert!(inside > 0.99 && outside < 0.01, "{kind:?}: a mask of the selection: {inside} / {outside}");
        assert!(shows_mask_bar(&h), "{kind:?}: the mask bar follows");
        assert!(h.query_by_label("Modify selection").is_none(), "{kind:?}: the selection bar is gone");
    }
}

#[test]
fn with_the_content_targeted_there_is_no_bar() {
    for kind in MEASURED {
        let (mut h, _) = harness(kind);
        run(&mut h, "layer.layerMask.revealAll", json!({}));
        run(&mut h, "channel.target.composite", json!({}));
        assert!(!shows_mask_bar(&h), "{kind:?}: no mask bar");
        assert_eq!(h.state().ui.task_bar_shown, None, "{kind:?}: and no other");
    }
}

/// Not measured in the reference, so these keep having no mask bar.
#[test]
fn other_kinds_have_no_mask_bar() {
    for kind in [Kind::SolidFill, Kind::GradientFill, Kind::Frame, Kind::SmartObject] {
        let (mut h, _) = harness(kind);
        run(&mut h, "layer.layerMask.revealAll", json!({}));
        assert!(h.state().ui.mask_target && h.state().layer_mask_targeted(), "{kind:?}: the mask is targeted");
        assert!(!shows_mask_bar(&h), "{kind:?}");
    }
}
