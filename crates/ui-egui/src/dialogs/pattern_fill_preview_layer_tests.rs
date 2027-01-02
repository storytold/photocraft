//! #25825: while the Pattern Fill dialog for a new layer is open, the Layers panel lists the new layer (name, mask
//! thumbnail) above the active layer, selected, and Properties shows it, as in the reference application. Cancel
//! leaves the layers, selection, active layer and history as they were; OK leaves one "New Pattern Fill Layer" step.

use craft::layers::ui::filter::{FilterBy, LayerAttribute, LayerFilter};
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

/// Layer › New Fill Layer › Pattern…, as the menu runs it, with its New Layer step confirmed as it opens: the Pattern
/// Fill dialog opens and no command runs yet.
fn open_create(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, cmds::CREATE, json!({})).unwrap();
    let new_layer = crate::new_layer_ui::testing::top(app);
    crate::dialogs::confirm(app, &ctx, new_layer).unwrap();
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

/// The registry's panel `id`, drawn as the dock draws it.
fn drawn(app: Box<PhotocraftApp>, id: &str) -> egui_kittest::Harness<'static, Box<PhotocraftApp>> {
    let body = crate::panels::registry::entry(id).unwrap().body;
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
    h
}

#[test]
fn the_drawn_layers_panel_has_a_row_for_the_new_layer_while_the_dialog_is_open() {
    let (mut app, _) = app_with_red();
    open_create(&mut app);
    let name = listed(&app).map(|l| l.doc.layer(l.layer).unwrap().name.clone()).unwrap();
    let h = drawn(app, "layers");
    assert!(h.query_all_by_label_contains(&name).next().is_some(), "the Layers panel draws a row named {name:?}");
    assert!(h.query_all_by_label_contains("Red").next().is_some(), "above the rows it had");
}

#[test]
fn properties_shows_the_new_layer_while_the_dialog_is_open() {
    let (mut app, _) = app_with_red();
    open_create(&mut app);
    let name = listed(&app).map(|l| l.doc.layer(l.layer).unwrap().name.clone()).unwrap();
    let h = drawn(app, "properties");
    assert!(h.query_all_by_label_contains(&name).next().is_some(), "Properties is headed by {name:?}");
    assert!(h.query_all_by_label_contains("Red").next().is_none(), "not by the layer active before");
}

/// The docked panels replay their last picture while their version holds, and the dialog runs no command.
#[test]
fn the_docked_layers_and_properties_panels_redraw_when_the_listing_changes_or_ends() {
    use crate::panels::region_versions::panel as version;
    let versions = |app: &PhotocraftApp| (version(app, "layers"), version(app, "properties"));
    let (mut app, _) = app_with_red();
    let dialog = open_create(&mut app);
    let ctx = app.ctx().clone();
    let opened = versions(&app);
    app.framework.dialogs.set_json_field(&ctx, dialog, "scale", json!(250.0)).unwrap();
    crate::dialogs::take_results(&mut app, &ctx);
    let scaled = versions(&app);
    assert!(scaled.0 != opened.0 && scaled.1 != opened.1, "a value typed in the dialog redraws the listed row and header");
    crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();
    let closed = versions(&app);
    assert!(closed.0 != scaled.0 && closed.1 != scaled.1, "Cancel redraws both panels without the listed layer");
}

#[test]
fn a_smart_filter_row_picked_before_is_not_selected_beside_the_listed_layer() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    let smart = app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap();
    app.run("filter.blur.gaussianBlur", json!({"radius": 1})).unwrap();
    let document = app.session.active().unwrap().doc.id;
    crate::smart_ui::pick(&mut app.smart_filter_picks, document, (smart, Some(0)));
    let tree_of = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        let picked = crate::smart_ui::selected(&app.smart_filter_picks, &st.doc, st.active_layer);
        PhotoLayers::new(app, st, &LayerFilter::default(), false, picked)
    };
    assert_eq!(tree_of(&app).selected_filter(), Some((smart, Some(0))), "the filter row is selected before the dialog opens");
    let dialog = open_create(&mut app);
    assert_eq!(tree_of(&app).selected_filter(), None, "the new layer is the only row selected while it is listed");
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();
    assert_eq!(tree_of(&app).selected_filter(), Some((smart, Some(0))), "Cancel leaves the pick as it was");
}

#[test]
fn values_the_command_refuses_list_no_layer_until_they_are_valid_again() {
    let (mut app, _) = app_with_red();
    open_create(&mut app);
    let ctx = app.ctx().clone();
    let set_phase = |app: &mut PhotocraftApp, x: f64| app.framework.dialogs.get_mut::<PatternFillDialog>().unwrap().set_phase([x, 0.0]);
    set_phase(&mut app, MAX_PHASE * 2.0);
    crate::dialogs::take_results(&mut app, &ctx);
    assert!(listed(&app).is_none(), "a phase the command refuses lists no layer");
    crate::dialogs::take_results(&mut app, &ctx);
    assert!(listed(&app).is_none(), "nor on a later pass");
    set_phase(&mut app, 3.0);
    crate::dialogs::take_results(&mut app, &ctx);
    assert!(listed(&app).is_some(), "a valid phase lists the layer again");
}

/// The filter's Attribute type with `attribute`.
fn by(attribute: LayerAttribute) -> LayerFilter {
    let mut filter = LayerFilter::default();
    (filter.by, filter.attribute) = (FilterBy::Attribute, attribute);
    filter
}

/// The panel's model under `filter`, as the panel builds it.
fn filtered(app: &PhotocraftApp, filter: &LayerFilter) -> PhotoLayers {
    PhotoLayers::new(app, app.session.active().unwrap(), filter, false, None)
}

#[test]
fn the_selected_filter_lists_the_new_layer_with_the_isolated_ones() {
    let (mut app, red) = app_with_red();
    app.run(crate::layer_filter_ui::selected::ISOLATE, json!({"on": true})).unwrap();
    let filter = crate::layer_filter_ui::listing(&app.ui).clone();
    assert_eq!(filter.by, FilterBy::Selected);
    let before = app.session.active().unwrap().isolated_layers.clone();
    open_create(&mut app);
    let new = listed(&app).unwrap().layer;
    let tree = filtered(&app, &filter);
    assert!(tree.listed(&new, &filter), "the new layer is listed beside the isolated ones");
    assert!(tree.listed(&red, &filter), "which stay listed");
    assert_eq!(app.session.active().unwrap().isolated_layers, before, "the session's set is as it was before OK");
}

#[test]
fn an_empty_layer_the_fill_takes_over_is_listed_as_not_empty() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "depth": 8})).unwrap();
    let empty = LayerId(app.run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    let (is_empty, not_empty) = (by(LayerAttribute::Empty), by(LayerAttribute::NotEmpty));
    assert!(filtered(&app, &is_empty).listed(&empty, &is_empty), "the layer is empty before the dialog opens");
    open_create(&mut app);
    assert_eq!(listed(&app).unwrap().layer, empty, "the fill takes over the empty layer");
    assert!(filtered(&app, &not_empty).listed(&empty, &not_empty), "the listed Pattern Fill is not empty");
    assert!(!filtered(&app, &is_empty).listed(&empty, &is_empty), "and Empty no longer lists it");
}

#[test]
fn a_filter_change_while_the_layer_is_listed_keeps_a_smart_filter_pick_that_stays_listed() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    let smart = app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap();
    app.run("filter.blur.gaussianBlur", json!({"radius": 1})).unwrap();
    let document = app.session.active().unwrap().doc.id;
    crate::smart_ui::pick(&mut app.smart_filter_picks, document, (smart, Some(0)));
    let stored = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        crate::smart_ui::selected(&app.smart_filter_picks, &st.doc, st.active_layer)
    };
    let selection = app.session.active().unwrap().selected_layers().to_vec();
    let dialog = open_create(&mut app);
    // Visible lists the smart object, so its filter row stays listed.
    crate::layer_filter_ui::apply(&mut app, by(LayerAttribute::Visible)).unwrap();
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();
    assert_eq!(stored(&app), Some((smart, Some(0))), "the pick outlives a filter change made while the dialog was open");
    assert_eq!(app.session.active().unwrap().selected_layers(), selection, "and so does the selection");
}

#[test]
fn values_that_failed_for_a_missing_pattern_are_tried_again_when_the_library_has_it() {
    let (mut app, _) = app_with_red();
    open_create(&mut app);
    let ctx = app.ctx().clone();
    let id = app.framework.dialogs.get::<PatternFillDialog>().unwrap().current().pattern.clone();
    let at = app.session.patterns.items.iter().position(|p| p.id == id).unwrap();
    let pattern = app.session.patterns.items.remove(at);
    app.framework.dialogs.get_mut::<PatternFillDialog>().unwrap().set_phase([3.0, 0.0]);
    crate::dialogs::take_results(&mut app, &ctx);
    assert!(listed(&app).is_none(), "a pattern the library does not hold lists no layer");
    app.session.patterns.upsert(pattern);
    crate::dialogs::take_results(&mut app, &ctx);
    assert!(listed(&app).is_some(), "the same values list the layer once the library holds the pattern");
}

/// #34791: changing phase after the host pass (as a drag in a floating document window does) keeps
/// listing the new layer until the next pass rebuilds it.
#[test]
fn set_phase_after_take_keeps_the_new_layer_listed_until_the_next_pass() {
    let (mut app, _) = app_with_red();
    open_create(&mut app);
    let ctx = app.ctx().clone();
    crate::dialogs::take_results(&mut app, &ctx);
    let before_rows = rows(&panel(&app));
    let new = listed(&app).expect("listed after open").layer;
    let before_key = panel_key(&app);

    app.framework.dialogs.get_mut::<PatternFillDialog>().unwrap().set_phase([12.0, -5.0]);
    let tree = panel(&app);
    assert_eq!(rows(&tree), before_rows, "the new layer stays listed before the next pass");
    assert_eq!(tree.selection().active, Some(new), "and stays active");
    assert_eq!(panel_key(&app), before_key);

    crate::dialogs::take_results(&mut app, &ctx);
    let updated = listed(&app).expect("rebuilt after next pass");
    assert_ne!(updated.layer, LayerId(0));
    let LayerContent::Fill(Fill::Pattern { phase, .. }) = &updated.doc.layer(updated.layer).unwrap().content else {
        panic!("expected pattern fill layer");
    };
    assert_eq!(*phase, (12.0, -5.0));
    assert_ne!(panel_key(&app), before_key, "rebuilding changes panel_key so panels redraw");
}
