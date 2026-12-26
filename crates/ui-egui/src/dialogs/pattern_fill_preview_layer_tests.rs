//! #25825: while the Pattern Fill dialog for a new layer is open, the Layers panel lists the new layer (name, mask
//! thumbnail) above the active layer, selected, and Properties shows it, as in the reference application. Cancel
//! leaves the layers, selection, active layer and history as they were; OK leaves one "New Pattern Fill Layer" step.

use craft::layers::ui::filter::LayerFilter;
use craft::layers::ui::tree::{LayerKind, LayerPart, LayerTree};
use egui_kittest::kittest::Queryable;
use photocraft_doc::{Fill, LayerContent, LayerId};
use serde_json::json;

use super::*;
use crate::panels::layers_tree::PhotoLayers;

/// A document with a filled pixel layer "Red" above the Background, active, as in the issue's test document.
fn app_with_red() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "depth": 8})).unwrap();
    let red = app.run("layer.new.layer", json!({"name": "Red"})).unwrap()["layer"].as_u64().unwrap();
    app.run("select.all", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    (app, LayerId(red))
}

/// Layer › New Fill Layer › Pattern…, as the menu runs it: the dialog opens and no command runs yet.
fn open_create(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, cmds::CREATE, json!({})).unwrap();
    app.framework.dialogs.open_dialogs().iter().find(|d| d.key.as_deref() == Some("patternFill")).unwrap().id
}

/// The Layers panel's model of the active document.
fn panel(app: &PhotocraftApp) -> PhotoLayers {
    PhotoLayers::new(app, app.session.active().unwrap(), &LayerFilter::default(), false, None)
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

/// The top-level rows the panel lists, bottom to top as the document stores them.
fn rows(tree: &PhotoLayers) -> Vec<LayerId> {
    tree.doc().layers.iter().map(|l| l.id).collect()
}

#[test]
fn the_layers_panel_lists_the_new_pattern_fill_selected_above_the_active_layer_while_the_dialog_is_open() {
    let (mut app, red) = app_with_red();
    let before = rows(&panel(&app));
    open_create(&mut app);
    let tree = panel(&app);
    let listed = rows(&tree);
    assert_eq!(listed.len(), before.len() + 1, "one row more while the dialog is open");
    let new = *listed.iter().find(|id| !before.contains(id)).expect("the new layer is listed");
    let (at_new, at_red) = (listed.iter().position(|id| *id == new).unwrap(), listed.iter().position(|id| *id == red).unwrap());
    assert_eq!(at_new, at_red + 1, "the new layer sits directly above the active layer");
    let info = tree.info(&new);
    assert!(info.name.starts_with("Pattern Fill"), "the row is named as the command names it: {:?}", info.name);
    assert_eq!(info.kind, LayerKind::Fill);
    assert!(info.masks.iter().any(|m| m.part == LayerPart::LayerMask), "the row shows the new layer's mask thumbnail");
    let selection = tree.selection();
    assert_eq!((selection.active, selection.layers), (Some(new), vec![new]), "the new layer is the one selected and active");
}

#[test]
fn the_listing_follows_the_dialog_values_and_the_session_is_untouched() {
    let (mut app, red) = app_with_red();
    let doc = app.session.active().unwrap().doc.clone();
    let count = steps(&app);
    let dialog = open_create(&mut app);
    let scale_of = |app: &PhotocraftApp| {
        let l = listed(app).expect("listed while the dialog is open");
        let LayerContent::Fill(Fill::Pattern { scale, .. }) = &l.doc.layer(l.layer).unwrap().content else { panic!("no pattern fill listed") };
        *scale
    };
    let first = scale_of(&app);
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, dialog, "scale", json!(250.0)).unwrap();
    crate::dialogs::take_results(&mut app, &ctx);
    assert!(scale_of(&app) > first, "a larger scale typed in the dialog reaches the listed layer");
    let st = app.session.active().unwrap();
    assert!(Arc::ptr_eq(&doc, &st.doc), "listing the layer does not edit the document");
    assert_eq!((st.active_layer, steps(&app)), (Some(red), count), "nor the active layer or the history");
}

#[test]
fn cancel_leaves_layers_selection_and_history_as_before() {
    let (mut app, red) = app_with_red();
    let doc = app.session.active().unwrap().doc.clone();
    let (before, count) = (rows(&panel(&app)), steps(&app));
    let dialog = open_create(&mut app);
    assert_ne!(rows(&panel(&app)), before, "the dialog lists its layer");
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();
    let tree = panel(&app);
    assert_eq!(rows(&tree), before, "Cancel removes the listed layer");
    let selection = tree.selection();
    assert_eq!((selection.active, selection.layers), (Some(red), vec![red]), "the panel selects the layer active before");
    let st = app.session.active().unwrap();
    assert!(Arc::ptr_eq(&doc, &st.doc) && st.active_layer == Some(red), "the document and its active layer are as before");
    assert_eq!(steps(&app), count, "Cancel adds no history state");
    assert!(listed(&app).is_none());
}

#[test]
fn ok_leaves_one_new_pattern_fill_layer_step_and_the_listed_layer() {
    let (mut app, red) = app_with_red();
    let count = steps(&app);
    let dialog = open_create(&mut app);
    let l = listed(&app).unwrap();
    let shown = l.doc.layer(l.layer).unwrap().clone();
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, dialog).unwrap();
    let st = app.session.active().unwrap();
    assert_eq!(steps(&app), count + 1, "OK is one history state");
    assert_eq!(st.history.entries().last().map(String::as_str), Some("New Pattern Fill Layer"));
    let made = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert_ne!(made.id, red, "OK makes the new layer active");
    assert_eq!((&made.name, &made.content, made.mask.is_some()), (&shown.name, &shown.content, shown.mask.is_some()), "OK makes the layer that was listed");
    assert!(listed(&app).is_none(), "the listing ends with the dialog");
}

#[test]
fn properties_shows_the_new_layer_while_the_dialog_is_open() {
    let (mut app, _) = app_with_red();
    open_create(&mut app);
    let name = listed(&app).map(|l| l.doc.layer(l.layer).unwrap().name.clone()).unwrap();
    let body = crate::panels::registry::entry("properties").unwrap().body;
    let mut h = egui_kittest::Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(560.0, 700.0)).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            if !ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            app.frame += 1;
            body(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    assert!(h.query_all_by_label_contains(&name).next().is_some(), "Properties is headed by {name:?}");
    assert!(h.query_all_by_label_contains("Red").next().is_none(), "not by the layer active before");
}
