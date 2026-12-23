//! #27088: the menu bar greys Fill, Stroke, Cut, Clear and the filters while the active layer is hidden,
//! and an invoked one changes nothing. A layer hidden only by its group keeps them, as measured.

use serde_json::json;

use crate::PhotocraftApp;

const EDITS: [&str; 6] = ["edit.fill", "edit.stroke", "edit.cut", "edit.clear", "filter.blur.gaussianBlur", "filter.liquify"];

/// The rows of [`EDITS`] and Copy the menu bar shows live.
fn live(app: &PhotocraftApp) -> Vec<&'static str> {
    let rows = crate::menus::menu_rows(app);
    EDITS.into_iter().chain(["edit.copy"]).filter(|id| crate::menus::items::row(&rows, id).unwrap_or_else(|| panic!("{id} is in the menu")).enabled).collect()
}

/// A painted pixel layer "Paint", active, with a selection.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 40, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Paint"})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.rect", json!({"x": 5, "y": 5, "width": 20, "height": 20})).unwrap();
    app.sync_views();
    app
}

#[test]
fn a_hidden_layer_greys_the_edits_and_opens_nothing() {
    let mut app = app();
    let all = live(&app);
    assert_eq!(all.len(), EDITS.len() + 1, "a visible layer takes them all: {all:?}");

    app.run("layer.hideLayers", json!({})).unwrap();
    assert_eq!(live(&app), ["edit.copy"], "only Copy stays");
    let steps = app.session.active().unwrap().history.entries().len();
    let ctx = app.ctx().clone();
    for id in ["edit.cut", "edit.clear", "edit.fillForeground", "filter.blur.blurMore"] {
        let why = crate::menus::invoke(&mut app, &ctx, id, json!({})).unwrap_err();
        assert!(why.contains("target layer is hidden"), "{id}: {why}");
    }
    assert_eq!(app.session.active().unwrap().history.entries().len(), steps);

    app.run("layer.setProps", json!({"visible": true})).unwrap();
    assert_eq!(live(&app), all, "shown again");
}

#[test]
fn a_targeted_alpha_channel_keeps_fill_and_the_filters() {
    let mut app = app();
    app.run("layer.hideLayers", json!({})).unwrap();
    app.run("channel.new", json!({})).unwrap();
    app.run("channel.target", json!({"channel": 0})).unwrap();
    let live = live(&app);
    assert!(["edit.fill", "edit.clear", "filter.blur.gaussianBlur"].iter().all(|id| live.contains(id)), "{live:?}");
}

#[test]
fn a_layer_hidden_by_its_group_keeps_the_edits() {
    let mut app = app();
    let all = live(&app);
    app.run("layer.groupLayers", json!({"name": "G"})).unwrap();
    app.run("layer.hideLayers", json!({})).unwrap();
    app.run("layer.select", json!({"layer": "Paint"})).unwrap();
    assert_eq!(live(&app), all);
}

/// The status bar shows the refusal in the interface language; the command's own error stays English.
#[test]
fn the_refusal_is_translated_in_the_status_bar() {
    let mut app = app();
    app.run("layer.hideLayers", json!({})).unwrap();
    let hidden = photocraft_engine::hidden_target::HIDDEN;
    let catalog: &'static str = format!("\t{hidden}\tLe calque cible est masqué\n").leak();
    let error = crate::i18n::with_language(crate::i18n::fixture_lang("fr", catalog), || app.run("edit.cut", json!({}))).unwrap_err();
    assert_eq!(error, hidden);
    assert_eq!(app.ui.status, "Le calque cible est masqué");
}

/// Last Filter would run on a new layer here, but no prompt offers to rasterize the hidden type layer for it.
#[test]
fn last_filter_on_a_hidden_type_layer_asks_nothing() {
    let mut app = app();
    app.run("filter.render.pictureFrame", json!({"frame": 13, "newLayer": true})).unwrap();
    app.run("type.create", json!({"text": "Hi", "x": 5, "y": 20})).unwrap();
    assert!(crate::dialogs::rasterize_prompt::filter_needs(&app, "filter.lastFilter").is_some(), "a shown one asks");
    app.run("layer.setProps", json!({"visible": false})).unwrap();
    assert!(crate::dialogs::rasterize_prompt::filter_needs(&app, "filter.lastFilter").is_none());
}
