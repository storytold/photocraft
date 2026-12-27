//! #30939: the Content-Aware Scale box's right-click menu lists Content-Aware Scale and Puppet Warp, greyed, as their own
//! group between Toggle Guides and Rotate Object, as Free Transform's menu does.

use craft::draw::ui::transform::{TransformChoice, TransformMenuWords};
use craft::i18n::WordSet;
use egui::Modifiers;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::*;
use crate::PhotocraftApp;
use crate::canvas::testing::to_screen;
use crate::canvas_tool_menu::tests::{harness, right_click};

fn cas_box() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#c03020"})).unwrap();
    app.sync_views();
    begin(&mut app, &ctx).unwrap();
    app
}

#[test]
fn the_two_rows_stand_in_their_own_greyed_group_before_rotate_object() {
    let app = cas_box();
    let t = app.ui.transform.as_ref().unwrap();
    let entries = context_menu(&t.session, &TransformMenuWords::english());
    let at = entries.iter().position(|e| e.value() == Some(&TransformChoice::RotateObject)).expect("Rotate Object row");
    let label = |e: &craft::ui::contract::Entry<TransformChoice>| if e.is_separator() { "---".to_string() } else { e.label().as_str().to_string() };
    let group: Vec<_> = entries[at - 4..=at].iter().map(label).collect();
    assert_eq!(group[..4], ["---", "Content-Aware Scale", "Puppet Warp", "---"], "{group:?}");
    for row in &entries[at - 3..at - 1] {
        assert!(row.is_item() && !row.is_enabled(), "{} is greyed", row.label().as_str());
    }
    // Toggle Guides is the row before the group's opening separator.
    let before = entries[..at - 4].iter().rev().find(|e| e.is_item()).map(label);
    assert_eq!(before.as_deref(), Some("Toggle Guides"), "{group:?}");
}

#[test]
fn a_right_click_lists_both_rows_greyed() {
    let mut h = harness(cas_box());
    let at = to_screen(h.state(), [32.0, 24.0]);
    right_click(&mut h, at, Modifiers::NONE);
    h.run_steps(2);
    let mut items: Vec<(String, bool)> = Vec::new();
    for role in [Role::MenuItem, Role::MenuItemCheckBox, Role::MenuItemRadio] {
        items.extend(h.query_all_by_role(role).filter_map(|n| {
            let node = n.accesskit_node();
            Some((node.label()?.to_string(), node.is_disabled()))
        }));
    }
    for name in ["Content-Aware Scale", "Puppet Warp"] {
        let row = items.iter().find(|(l, _)| l == name);
        assert!(row.is_some_and(|(_, disabled)| *disabled), "{name} is listed and greyed: {items:?}");
    }
}
