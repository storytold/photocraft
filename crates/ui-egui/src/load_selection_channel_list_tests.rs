//! #30737: the Channel list of Select › Load Selection shows the active layer's entries by name first (its mask, then
//! its transparency), a separator, then the alpha channels, with no composite, colour channels or Selection, and opens
//! on the first entry. Apply Image and Calculations keep their lists (`calculations_channel_list_tests`).

use craft::ui::patterns::form_dialogs::{Param, ParamKind};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable, by};
use serde_json::json;

use super::channel_form;
use crate::PhotocraftApp;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 24})).unwrap();
    app
}

fn rows(app: &mut PhotocraftApp) -> Vec<Param> {
    app.sync_views();
    crate::i18n::with_language(crate::i18n::Lang::EN, || channel_form(app, "select.loadSelection").expect("the command has a form").0)
}

/// The Channel row's `(id, label)` pairs and the id it opens on.
fn channel(app: &mut PhotocraftApp) -> (Vec<(String, String)>, Option<String>) {
    let rows = rows(app);
    match &rows.iter().find(|p| p.key == "channel").expect("a Channel row").kind {
        ParamKind::Choice { options, default, .. } => (options.iter().map(|(id, l)| (id.clone(), l.as_str().to_owned())).collect(), default.clone()),
        other => panic!("not a choice: {other:?}"),
    }
}

fn ids(app: &mut PhotocraftApp) -> Vec<String> {
    channel(app).0.into_iter().map(|(id, _)| id).collect()
}

fn labels(app: &mut PhotocraftApp) -> Vec<String> {
    channel(app).0.into_iter().map(|(_, l)| l).collect()
}

fn alpha(app: &mut PhotocraftApp, name: &str) {
    app.run("channel.new", json!({"name": name, "fill": "white"})).unwrap();
}

#[test]
fn a_pixel_layer_with_a_mask_offers_its_mask_then_its_transparency_and_opens_on_the_mask() {
    let mut app = app();
    app.run("layer.new.layer", json!({"name": "Layer 1"})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    alpha(&mut app, "Alpha 1");
    assert_eq!(labels(&mut app), ["Layer 1 Mask", "Layer 1 Transparency", "Alpha 1"]);
    assert_eq!(ids(&mut app), ["mask", "transparency", "Alpha 1"], "the values stay for the command");
    assert_eq!(channel(&mut app).1.as_deref(), Some("mask"));
}

#[test]
fn a_pixel_layer_without_a_mask_offers_its_transparency_and_opens_on_it() {
    let mut app = app();
    app.run("layer.new.layer", json!({"name": "Layer 2"})).unwrap();
    alpha(&mut app, "Alpha 1");
    assert_eq!(labels(&mut app), ["Layer 2 Transparency", "Alpha 1"]);
    assert_eq!(channel(&mut app).1.as_deref(), Some("transparency"));
}

#[test]
fn the_background_has_no_layer_entry_and_opens_on_the_first_alpha_channel() {
    let mut app = app();
    alpha(&mut app, "Alpha 1");
    alpha(&mut app, "Alpha 2");
    assert_eq!(ids(&mut app), ["Alpha 1", "Alpha 2"]);
    assert_eq!(channel(&mut app).1.as_deref(), Some("Alpha 1"));
}

#[test]
fn a_text_layer_offers_its_transparency() {
    let mut app = app();
    app.run("type.create", json!({"x": 2, "y": 20, "text": "Hello", "size": 12})).unwrap();
    assert_eq!(labels(&mut app), ["Hello Transparency"]);
}

#[test]
fn a_group_offers_its_mask_only() {
    let mut app = app();
    app.run("layer.new.layer", json!({"name": "Inside"})).unwrap();
    app.run("layer.new.group", json!({"name": "Group 1"})).unwrap();
    assert!(ids(&mut app).is_empty(), "a group without a mask has nothing of its own");
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    assert_eq!(labels(&mut app), ["Group 1 Mask"]);
}

#[test]
fn a_shape_layer_has_no_layer_entry() {
    let mut app = app();
    app.run("shape.create", json!({"kind": "rect", "rect": [2, 2, 10, 8], "fill": "#ff0000"})).unwrap();
    alpha(&mut app, "Alpha 1");
    assert_eq!(ids(&mut app), ["Alpha 1"]);
}

#[test]
fn rgb_and_cmyk_documents_offer_no_composite_colour_channel_or_selection() {
    let mut app = app();
    app.run("layer.new.layer", json!({"name": "Layer 1"})).unwrap();
    alpha(&mut app, "Alpha 1");
    app.run("image.mode.cmyk", json!({})).unwrap();
    let list = ids(&mut app);
    for gone in ["CMYK", "Cyan", "Magenta", "Yellow", "Black", "RGB", "Red", "Green", "Blue", "selection"] {
        assert!(!list.contains(&gone.to_owned()), "{gone} is not offered: {list:?}");
    }
    assert_eq!(list, ["transparency", "Alpha 1"]);
}

#[test]
fn a_grayscale_document_offers_gray_with_the_layer_entries_before_the_separator() {
    let mut app = app();
    app.run("image.mode.grayscale", json!({"intent": "relative", "bpc": false})).unwrap();
    alpha(&mut app, "Alpha 1");
    assert_eq!(labels(&mut app), ["Gray", "Alpha 1"]);
    assert_eq!(channel(&mut app).1.as_deref(), Some("Gray"));
}

/// The open Channel list as the user sees it, with `―` where a separator sits.
fn drawn(app: Box<PhotocraftApp>, shown: &str) -> Vec<String> {
    let mut h = egui_kittest::Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 700.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "select.loadSelection", json!({})).unwrap();
    h.run_steps(4);
    h.query_all_by_role(Role::ComboBox).find(|node| node.value().as_deref() == Some(shown)).expect("the Channel list at its default").click();
    h.run_steps(3);
    h.query_all(by().predicate(|n| n.role() == Role::ListBoxOption || (n.role() == Role::ListItem && n.is_hidden())))
        .map(|n| if n.accesskit_node().role() == Role::ListBoxOption { n.accesskit_node().label().unwrap_or_default() } else { "―".into() })
        .collect()
}

#[test]
fn a_separator_sits_between_the_layer_entries_and_the_alpha_channels_only_when_both_exist() {
    let mut with_both = app();
    with_both.run("layer.new.layer", json!({"name": "Layer 1"})).unwrap();
    alpha(&mut with_both, "Alpha 1");
    assert_eq!(drawn(with_both, "Layer 1 Transparency"), ["Layer 1 Transparency", "―", "Alpha 1"]);

    let mut layer_only = app();
    layer_only.run("layer.new.layer", json!({"name": "Layer 1"})).unwrap();
    assert_eq!(drawn(layer_only, "Layer 1 Transparency"), ["Layer 1 Transparency"]);

    let mut alphas_only = app();
    alpha(&mut alphas_only, "Alpha 1");
    assert_eq!(drawn(alphas_only, "Alpha 1"), ["Alpha 1"]);
}

/// Indexed Color, Multichannel, Bitmap and Duotone documents were not measured and keep the list from before, with the
/// composite and Selection, although their layers store RGB or Gray pixels.
#[test]
fn indexed_multichannel_bitmap_and_duotone_documents_keep_the_old_list() {
    let ink = json!({"name": "Red", "color": "#ff0000"});
    let steps: [(&str, Vec<(&str, serde_json::Value)>); 4] = [
        ("Indexed Color", vec![("image.mode.indexedColor", json!({}))]),
        ("Multichannel", vec![("image.mode.multichannel", json!({}))]),
        ("Bitmap", vec![("image.mode.grayscale", json!({})), ("image.mode.bitmap", json!({"method": "threshold"}))]),
        ("Duotone", vec![("image.mode.grayscale", json!({})), ("image.mode.duotone", json!({"type": "monotone", "inks": [ink]}))]),
    ];
    for (name, commands) in steps {
        let mut app = app();
        for (command, params) in commands {
            app.run(command, params).unwrap();
        }
        alpha(&mut app, "Alpha 1");
        let list = ids(&mut app);
        assert!(list.contains(&"selection".to_owned()), "{name}: the old list ends with Selection: {list:?}");
        assert!(list.len() > 2, "{name}: the composite comes first, as before: {list:?}");
    }
}
