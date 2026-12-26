//! Free Transform on a smart object: the options bar has no skew fields and no Interpolation menu, and shows a
//! greyed Anti-alias box in their place (#17883).

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const SKEW: &str = "Horizontal skew";
const INTERPOLATION: &str = "Interpolation";
const ANTI_ALIAS: &str = "Anti-alias";

fn harness() -> AppHarness {
    let mut h = Harness::builder().with_size(egui::vec2(2400.0, 1000.0)).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        app.run("shape.create", json!({"kind": "rect", "rect": [100, 100, 100, 80], "fill": "#ff0000"})).unwrap();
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
fn a_smart_object_gets_the_smart_object_bar_warped_or_not_while_a_shape_and_a_mask_do_not() {
    let mut h = harness();
    open(&mut h, "edit.freeTransform");
    assert!(shown(&h, SKEW) && shown(&h, INTERPOLATION), "a shape layer keeps the skew fields and the Interpolation menu");
    assert!(!shown(&h, ANTI_ALIAS));
    crate::transform_tool::cancel(h.state_mut());

    h.state_mut().run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    for warped in [false, true] {
        if warped {
            h.state_mut().run("edit.transform.warp", json!({"style": "arc", "bend": 30})).unwrap();
            h.run_steps(2);
        }
        open(&mut h, "edit.freeTransform");
        let placed = h.state().ui.transform.as_ref().unwrap().placed.is_some();
        assert_eq!(placed, !warped, "only a stored warp opens without a placed box");
        assert!(!shown(&h, SKEW) && !shown(&h, INTERPOLATION), "warped: {warped}");
        let anti_alias = h.get_by_role_and_label(Role::CheckBox, ANTI_ALIAS);
        assert!(anti_alias.accesskit_node().is_disabled(), "the Anti-alias box is greyed, warped: {warped}");
        crate::transform_tool::cancel(h.state_mut());
    }

    // Transforming an unlinked layer mask on that smart object keeps the ordinary pixel/mask bar.
    h.state_mut().run("layer.layerMask.revealAll", json!({})).unwrap();
    h.state_mut().run("layer.layerMask.linked", json!({"linked": false})).unwrap();
    h.state_mut().ui.mask_target = true;
    open(&mut h, "edit.freeTransform");
    assert!(shown(&h, SKEW) && shown(&h, INTERPOLATION));
    assert!(!shown(&h, ANTI_ALIAS));
}
