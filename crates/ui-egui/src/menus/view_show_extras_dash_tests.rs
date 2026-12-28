//! View › Show: the mark a Show item carries, by its on/off state and Extras on/off (#18536).
//!
//! With Extras off, an item that is on but hidden draws the dash in place of its check, and an
//! item that is off shows nothing. With Extras on, the marks are as before: a check while on, a
//! clear check item while off. `ui.menu.list` reports the dash as `mixed`, so it reads apart from
//! both a check and a clear check item.

use craft::menu::ItemKind;
use serde_json::{Value, json};

use super::*;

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
    let mut app = app_with(true, true);
    let ctx = app.ctx().clone();
    for (extras, on) in [(true, true), (true, false), (false, true), (false, false)] {
        app.ui.view.extras = extras;
        app.ui.view.show.layer_edges = on;
        let dash = on && !extras;
        assert_eq!(kind(&app), Some(if dash { ItemKind::Mixed } else { ItemKind::Check(on) }), "extras {extras}, item on: {on}");
        let entry = listed(&mut app, &ctx);
        assert_eq!(entry.get("mixed"), dash.then_some(&json!(true)), "extras {extras}, item on: {on}: listed as a dash");
        assert_eq!(entry["checked"], json!(on), "extras {extras}, item on: {on}");
    }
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
