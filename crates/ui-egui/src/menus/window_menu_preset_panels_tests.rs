//! Window › Gradients and the other registered panels' items that were greyed are enabled, and checked while their
//! panel shows (#17721). So are the Glyphs and Styles entries of Type › Panels (#30296).

use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply};

/// The issue's six, then the other registered panels that were greyed for the same reason.
const PANELS: [&str; 10] =
    ["gradients", "patterns", "styles", "shapes", "toolPresets", "cloneSource", "glyphs", "characterStyles", "paragraphStyles", "timeline"];

fn app(doc: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    if doc {
        app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        app.sync_views();
    }
    app
}

/// The Type › Panels entries that toggle like their Window item (#30296).
const TYPE_PANELS: [&str; 3] = ["glyphs", "characterStyles", "paragraphStyles"];

/// The menu items as `ui.menu.list` reports them.
fn menu_items(app: &mut PhotocraftApp) -> Vec<Value> {
    let ctx = app.ctx().clone();
    let (req, _rx) = ControlRequest::new("ui.menu.list", json!({}));
    let Reply::Done(listed) = crate::control::handle(app, &ctx, &req) else { panic!("ui.menu.list: expected an immediate reply") };
    listed["result"].as_array().unwrap().clone()
}

fn item(app: &mut PhotocraftApp, id: &str) -> Value {
    menu_items(app).into_iter().find(|it| it["id"] == id).unwrap_or_else(|| panic!("{id} is in the menus"))
}

/// Every tested menu id with the panel it toggles.
fn ids() -> impl Iterator<Item = (String, &'static str)> {
    let window = PANELS.into_iter().map(|panel| (format!("window.panel.{panel}"), panel));
    window.chain(TYPE_PANELS.into_iter().map(|panel| (format!("type.panels.{panel}"), panel)))
}

#[test]
fn panel_items_are_enabled_and_checked_while_their_panel_shows() {
    for doc in [false, true] {
        let mut a = app(doc);
        for (id, panel) in ids() {
            let it = item(&mut a, &id);
            assert_eq!(it["enabled"], true, "{id}, document {doc}: {it}");
            assert_eq!(it["checked"], crate::panel_docking::window_menu_checked(&a, panel), "{id}, document {doc}: {it}");
        }
    }
}

#[test]
fn choosing_a_panel_item_shows_it_when_hidden_and_hides_it_when_shown() {
    let mut a = app(true);
    for (id, panel) in ids() {
        crate::panel_docking::show_panel(&mut a, panel, Some(false)).unwrap();
        assert_eq!(item(&mut a, &id)["checked"], false, "{id} starts hidden");
        let ctx = a.ctx().clone();
        crate::menus::invoke(&mut a, &ctx, &id, json!({})).unwrap();
        assert!(crate::panel_docking::is_front(&a, panel), "{id} shows");
        assert_eq!(item(&mut a, &id)["checked"], true, "{id}: checked while it shows");
        crate::menus::invoke(&mut a, &ctx, &id, json!({})).unwrap();
        // Glyphs (#30298) and Clone Source (#27623) keep their icon; the others leave the layout.
        assert!(!crate::panel_docking::is_front(&a, panel), "{id} hides");
        assert_eq!(crate::panel_docking::is_shown(&a, panel), ["glyphs", "cloneSource"].contains(&panel), "{id} in the layout");
        assert_eq!(item(&mut a, &id)["checked"], false, "{id}: unchecked once hidden");
    }
}
