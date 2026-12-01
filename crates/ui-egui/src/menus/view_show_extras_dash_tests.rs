//! View › Show: the mark a Show item carries, by its on/off state and Extras on/off (#18536).
//!
//! With Extras off, the menu keeps a plain check for an item that is on (a dash is not yet
//! drawable) and an item that is off shows nothing; the automation menu listing (`ui.menu.list`)
//! exposes the dash state (a not-checked mark) for an on-but-hidden item, telling it apart from
//! an off item. With Extras on, the marks are as today: a plain check while on, a not-checked
//! mark while off.

use serde_json::json;

use super::*;

/// The mark a Show item carries in the menu model: `Some(true)` a check, `Some(false)` a not-checked
/// mark (today's off mark), `None` nothing.
fn mark(app: &PhotocraftApp, id: &str) -> Option<bool> {
    row(&menu_rows(app), id).and_then(|r| r.kind.checked())
}

/// The `checked` field `ui.menu.list` reports for `id`: `Some(true)`, `Some(false)`, or `None`.
fn listed(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str) -> Option<bool> {
    let (req, _rx) = crate::control::ControlRequest::new("ui.menu.list", json!({}));
    let reply = match crate::control::handle(app, ctx, &req) {
        crate::control::Reply::Done(v) => v,
        _ => panic!("ui.menu.list: expected an immediate reply"),
    };
    reply["result"]
        .as_array()
        .expect("ui.menu.list returns an array")
        .iter()
        .find(|it| it["id"] == json!(id))
        .and_then(|it| it["checked"].as_bool())
}

/// #18536: the four states of a Show item's mark, by its on/off state and Extras on/off.
#[test]
fn show_item_mark_is_a_dash_when_on_but_hidden_by_extras() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    let id = "view.show.layerEdges";

    // Extras on: a plain check while on, today's not-checked mark while off.
    app.ui.view.extras = true;
    app.ui.view.show.layer_edges = true;
    assert_eq!(mark(&app, id), Some(true), "extras on, on: a plain check");
    assert_eq!(listed(&mut app, &ctx, id), Some(true), "extras on, on: the listing says checked");
    app.ui.view.show.layer_edges = false;
    assert_eq!(mark(&app, id), Some(false), "extras on, off: today's not-checked mark");
    assert_eq!(listed(&mut app, &ctx, id), Some(false), "extras on, off: the listing says not checked");

    // Extras off: the menu keeps the check while on (a dash is not yet drawable); the listing
    // exposes the dash state (a not-checked mark) while on, and nothing while off.
    app.ui.view.extras = false;
    app.ui.view.show.layer_edges = true;
    assert_eq!(mark(&app, id), Some(true), "extras off, on: the menu keeps the check");
    assert_eq!(listed(&mut app, &ctx, id), Some(false), "extras off, on: the listing says not checked (a dash)");
    app.ui.view.show.layer_edges = false;
    assert_eq!(mark(&app, id), None, "extras off, off: nothing");
    assert_eq!(listed(&mut app, &ctx, id), None, "extras off, off: the listing says nothing");

    // The listing tells the two extras-off states apart: a dash (not checked) vs nothing.
    app.ui.view.show.layer_edges = true;
    let dash = listed(&mut app, &ctx, id);
    app.ui.view.show.layer_edges = false;
    let nothing = listed(&mut app, &ctx, id);
    assert_ne!(dash, nothing, "the automation listing tells on-but-hidden (dash) from off (nothing)");
}
