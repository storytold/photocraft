//! View › Show: the mark a Show item carries, by its on/off state and Extras on/off (#18536).
//!
//! With Extras off, an item that is on but hidden draws the dash in place of its check, and an
//! item that is off shows nothing. With Extras on, the marks are as before: a check while on, a
//! clear check item while off. `ui.menu.list` reports the dash as `mixed`, so it reads apart from
//! both a check and a clear check item.

use craft::menu::ItemKind;
use egui::accesskit::{Role, Toggled};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::*;
use crate::shortcut_dispatch::tests::app_harness;

const ID: &str = "view.show.layerEdges";

/// The kind of the item's menu row: what the menu bar draws.
fn kind(app: &PhotocraftApp) -> Option<ItemKind> {
    row(&menu_rows(app), ID).map(|r| r.kind)
}

/// The item's entry in `ui.menu.list`.
fn listed(app: &mut PhotocraftApp, ctx: &egui::Context) -> Value {
    let (req, _rx) = crate::control::ControlRequest::new("ui.menu.list", json!({}));
    let reply = match crate::control::handle(app, ctx, &req) {
        crate::control::Reply::Done(v) => v,
        _ => panic!("ui.menu.list: expected an immediate reply"),
    };
    reply["result"].as_array().expect("ui.menu.list returns an array").iter().find(|it| it["id"] == json!(ID)).cloned().unwrap_or(Value::Null)
}

fn app_with(extras: bool, on: bool) -> Box<PhotocraftApp> {
    let _english = crate::i18n::language_scope(crate::i18n::Lang::from_code("en").expect("English is a language"));
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.sync_views();
    app.ui.view.extras = extras;
    app.ui.view.show.layer_edges = on;
    app
}

/// #18536: the four states of a Show item's mark in the menu model and the automation listing.
#[test]
fn show_item_mark_is_a_dash_when_on_but_hidden_by_extras() {
    // Extras on: a check while on, a clear check item while off; neither is mixed.
    for on in [true, false] {
        let mut app = app_with(true, on);
        let ctx = app.ctx().clone();
        assert_eq!(kind(&app), Some(ItemKind::Check(on)), "extras on, item on: {on}");
        let entry = listed(&mut app, &ctx);
        assert_eq!(entry["checked"], json!(on), "extras on, item on: {on}");
        assert!(entry.get("mixed").is_none(), "extras on, item on: {on}: no dash");
    }

    // Extras off, item on: the dash, listed as mixed.
    let mut app = app_with(false, true);
    let ctx = app.ctx().clone();
    assert_eq!(kind(&app), Some(ItemKind::Mixed), "extras off, item on: the dash");
    let dash = listed(&mut app, &ctx);
    assert_eq!(dash["mixed"], json!(true), "the listing tells the dash apart");

    // Extras off, item off: nothing, and not mixed.
    let mut app = app_with(false, false);
    let ctx = app.ctx().clone();
    assert_eq!(kind(&app), Some(ItemKind::Check(false)), "extras off, item off: a clear check item, no dash");
    let off = listed(&mut app, &ctx);
    assert!(off.get("mixed").is_none(), "extras off, item off: not listed as a dash");
    assert_eq!(off["checked"], json!(false), "extras off, item off: listed as unchecked");
}

/// The toggled state the open View › Show submenu gives Layer Edges' menu item.
fn drawn_mark(extras: bool, on: bool) -> Option<Toggled> {
    let _english = crate::i18n::language_scope(crate::i18n::Lang::from_code("en").expect("English is a language"));
    let app = app_with(extras, on);
    crate::canvas::testing::not_a_mac(app.ctx());
    let mut h = app_harness(app);
    h.get_by_role_and_label(Role::MenuItem, "View").click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::MenuItem, "Show").click();
    h.run_steps(4);
    h.query_by_label("Layer Edges").expect("View › Show lists Layer Edges").accesskit_node().toggled()
}

/// #18536: the menu bar draws the dash (a mixed check) for an on-but-hidden item, a check with Extras on.
#[test]
fn the_menu_draws_the_dash_for_an_on_item_extras_hides() {
    assert_eq!(drawn_mark(false, true), Some(Toggled::Mixed), "extras off, item on: the dash");
    assert_eq!(drawn_mark(true, true), Some(Toggled::True), "extras on, item on: a check");
    assert_ne!(drawn_mark(false, false), Some(Toggled::Mixed), "extras off, item off: no dash");
}

/// #18536: in a document without guides, Guides keeps its check with Extras off, while Canvas
/// Guides draws the dash. With a guide both draw it: `view_show_guides_dash_tests` (#31972).
#[test]
fn without_a_guide_guides_keeps_its_check_while_canvas_guides_draws_the_dash() {
    let mut app = app_with(false, false);
    app.set_show_guide_kinds(true, false);
    let rows = menu_rows(&app);
    let kind_of = |id: &str| row(&rows, id).map(|r| r.kind);
    assert_eq!(kind_of("view.show.guides"), Some(ItemKind::Check(true)), "Guides: its check");
    assert_eq!(kind_of("view.show.canvasGuides"), Some(ItemKind::Mixed), "Canvas Guides: the dash");
}
