//! Scale, Rotate, Skew, Distort and Perspective on a smart object show the same options bar as Free Transform there: no skew
//! fields, no Interpolation menu and a greyed Anti-alias box (#25394), from Edit > Transform and from the box's menu.

use craft::behavior::geometry::TransformMode;
use craft::draw::ui::transform::TransformEdit;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const SKEW: &str = "Horizontal skew";
const INTERPOLATION: &str = "Interpolation";
const ANTI_ALIAS: &str = "Anti-alias";
const MODES: [&str; 5] = ["edit.transform.scale", "edit.transform.rotate", "edit.transform.skew", "edit.transform.distort", "edit.transform.perspective"];

fn harness(smart: bool) -> AppHarness {
    let mut h = Harness::builder().with_size(egui::vec2(2400.0, 1000.0)).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        app.run("shape.create", json!({"kind": "rect", "rect": [100, 100, 100, 80], "fill": "#ff0000"})).unwrap();
        if smart {
            app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        }
        app
    });
    // The Properties panel of a smart object has its own Interpolation menu (#12802); these tests look at the options bar.
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(false)).unwrap();
    h.run_steps(4);
    h
}

fn open(h: &mut AppHarness, id: &str) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, id, json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.transform.is_some(), "{id} opens a transform box");
}

fn shown(h: &AppHarness, label: &str) -> bool {
    h.query_all_by_label_contains(label).next().is_some()
}

#[test]
fn every_box_mode_gives_a_smart_object_the_free_transform_bar() {
    for id in MODES {
        let mut smart = harness(true);
        open(&mut smart, id);
        assert!(!shown(&smart, SKEW) && !shown(&smart, INTERPOLATION), "{id}: no skew fields and no Interpolation menu");
        let anti_alias = smart.get_by_role_and_label(Role::CheckBox, ANTI_ALIAS);
        assert!(anti_alias.accesskit_node().is_disabled(), "{id}: the Anti-alias box is greyed");
    }
}

#[test]
fn every_box_mode_keeps_a_pixel_layers_bar() {
    for id in MODES {
        let mut pixels = harness(false);
        open(&mut pixels, id);
        assert!(shown(&pixels, SKEW) && shown(&pixels, INTERPOLATION), "{id}: a shape layer keeps the skew fields and the Interpolation menu");
        assert!(!shown(&pixels, ANTI_ALIAS), "{id}: no Anti-alias box on a shape layer");
    }
}

#[test]
fn a_mode_picked_from_the_box_menu_keeps_a_smart_objects_free_transform_bar() {
    let mut smart = harness(true);
    open(&mut smart, "edit.freeTransform");
    for mode in [TransformMode::Scale, TransformMode::Rotate, TransformMode::Skew, TransformMode::Distort, TransformMode::Perspective] {
        let now = smart.ctx.input(|i| i.time);
        smart.state_mut().ui.transform.as_mut().unwrap().session.apply(TransformEdit::Mode(mode), now);
        smart.run_steps(4);
        assert_eq!(smart.state().ui.transform.as_ref().unwrap().session.current_mode(), mode);
        assert!(!shown(&smart, SKEW) && !shown(&smart, INTERPOLATION), "{mode:?}: no skew fields and no Interpolation menu");
        let anti_alias = smart.get_by_role_and_label(Role::CheckBox, ANTI_ALIAS);
        assert!(anti_alias.accesskit_node().is_disabled(), "{mode:?}: the Anti-alias box is greyed");
    }
}
