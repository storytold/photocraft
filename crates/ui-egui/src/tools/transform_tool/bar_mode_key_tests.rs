//! #22318: a mode picked from the box's right-click menu is a session edit, not a command, so the options bar's
//! content and layout keys must hold the mode: on a smart object, Free Transform's bar has no skew fields and a greyed
//! Anti-alias box, and Scale's bar has the skew fields back.

use std::sync::Arc;

use craft::behavior::geometry::TransformMode;
use craft::behavior::kurbo::Vec2;
use craft::behavior::{EditEvent, Mixed};
use craft::draw::ui::transform::{TransformChoice, TransformEdit, TransformMenuWords};
use craft::ui::runtime::env::Words;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::transform_tool::{bar_key, bar_layout_key};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const SKEW: &str = "Horizontal skew";
const INTERPOLATION: &str = "Interpolation";
const ANTI_ALIAS: &str = "Anti-alias";

fn smart_object_in_free_transform() -> AppHarness {
    let mut h = Harness::builder().with_size(egui::vec2(2400.0, 1000.0)).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        app.run("shape.create", json!({"kind": "rect", "rect": [100, 100, 100, 80], "fill": "#ff0000"})).unwrap();
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        app
    });
    // The Properties panel of a smart object has its own Interpolation menu (#12802); these tests look at the options bar.
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(false)).unwrap();
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.transform.is_some(), "Free Transform opens a box");
    h
}

fn shown(h: &AppHarness, label: &str) -> bool {
    h.query_all_by_label_contains(label).next().is_some()
}

/// Picks `mode` the way the box's right-click menu does: the menu's own entry, applied to the open session. A smart
/// object's placement menu has no Free Transform row (#16732), so Free goes through the same session edit unlisted.
fn pick_from_box_menu(h: &mut AppHarness, mode: TransformMode) {
    let now = h.ctx.input(|i| i.time);
    let t = h.state_mut().ui.transform.as_mut().unwrap();
    let words = Words::english();
    let entry = t.session.menu(&words.set::<TransformMenuWords>()).into_iter().find(|e| e.value() == Some(&TransformChoice::Mode(mode)));
    if mode == TransformMode::Free {
        assert!(entry.is_none(), "the placement menu lists no Free Transform row");
    } else {
        assert!(entry.is_some_and(|e| e.is_enabled()), "the box menu offers {mode:?}");
    }
    t.session.apply(TransformEdit::Mode(mode), now);
    h.run_steps(4);
    assert_eq!(h.state().ui.transform.as_ref().unwrap().session.current_mode(), mode);
}

#[test]
fn a_box_menu_mode_pick_updates_a_smart_objects_bar_both_ways() {
    let mut h = smart_object_in_free_transform();
    assert!(!shown(&h, SKEW) && !shown(&h, INTERPOLATION) && shown(&h, ANTI_ALIAS), "Free Transform's smart object bar");

    pick_from_box_menu(&mut h, TransformMode::Scale);
    assert!(shown(&h, SKEW) && shown(&h, INTERPOLATION), "Scale brings the skew fields and Interpolation back without a drag");
    assert!(!shown(&h, ANTI_ALIAS), "and drops the greyed Anti-alias box");

    pick_from_box_menu(&mut h, TransformMode::Free);
    assert!(!shown(&h, SKEW) && !shown(&h, INTERPOLATION), "back to Free Transform hides them again");
    assert!(shown(&h, ANTI_ALIAS));
}

#[test]
fn both_bar_keys_hold_the_mode_and_a_drag_keeps_the_layout_key() {
    let mut h = smart_object_in_free_transform();
    let (free, free_layout) = (bar_key(h.state()), bar_layout_key(h.state()));

    pick_from_box_menu(&mut h, TransformMode::Skew);
    let (skew, skew_layout) = (bar_key(h.state()), bar_layout_key(h.state()));
    assert_ne!(skew, free, "the content key moves with the mode");
    assert_ne!(skew_layout, free_layout, "the layout key moves with the mode");

    pick_from_box_menu(&mut h, TransformMode::Free);
    assert_eq!((bar_key(h.state()), bar_layout_key(h.state())), (free, free_layout), "the same mode on the same box gives the same keys");

    // A geometry-only move changes the content key but not the layout key (#21698).
    let now = h.ctx.input(|i| i.time);
    let t = h.state_mut().ui.transform.as_mut().unwrap();
    let before = *t.session.state();
    let after = before.moved(Vec2::new(10.0, 0.0));
    t.session.apply(TransformEdit::Box(EditEvent::set(Mixed::Same(before), after, Arc::from("Move"), None)), now);
    assert_ne!(bar_key(h.state()), free, "a move changes the fields' values");
    assert_eq!(bar_layout_key(h.state()), free_layout, "and keeps the layout");
}
