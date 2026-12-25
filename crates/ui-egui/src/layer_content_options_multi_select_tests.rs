//! #27155: Layer > Layer Content Options... is greyed while several layers are selected, as measured on a Solid Color and
//! a Gradient fill. A double-click on a thumbnail and Edit Adjustment... still open the active layer's content then.

use craft::color_ui::ui::ColorPickerDialog;
use craft::layers::ui::panel::{ActivateOn, LayersEvent, MenuTarget};
use craft::layers::ui::tree::{LayerPart, LayerRowKey};
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::panels::layers_events::apply_layers_events;
use crate::panels::layers_tree::{PhotoLayers, row_menu};

const CMD: &str = "layer.layerContentOptions";

/// A document with a Solid Color fill, a Gradient fill and a Levels layer, bottom to top; Properties is closed.
fn app() -> (Box<PhotocraftApp>, [LayerId; 3]) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 24})).unwrap();
    let ids = ["layer.newFillLayer.solidColor", "layer.newFillLayer.gradient", "layer.newAdjustmentLayer.levels"].map(|create| {
        app.run(create, json!({})).unwrap();
        app.session.active().unwrap().active_layer.unwrap()
    });
    crate::panel_docking::show_panel(&mut app, "properties", Some(false)).unwrap();
    (app, ids)
}

/// Selects both layers, `active` being the active one.
fn select_both(app: &mut PhotocraftApp, other: LayerId, active: LayerId) {
    app.run("layer.select", json!({"layer": other.0, "mode": "replace"})).unwrap();
    app.run("layer.select", json!({"layer": active.0, "mode": "add"})).unwrap();
    let st = app.session.active().unwrap();
    assert_eq!((st.selected_layers().len(), st.active_layer), (2, Some(active)));
}

fn double_click(app: &mut PhotocraftApp, id: LayerId) {
    let ctx = app.ctx().clone();
    apply_layers_events(app, &ctx, vec![LayersEvent::activate(LayerRowKey::Layer(id), ActivateOn::Thumbnail(LayerPart::Pixels))]);
}

#[test]
fn two_selected_layers_grey_the_entry_whichever_is_active_and_one_makes_it_live_again() {
    let (mut app, [solid, gradient, _]) = app();
    for (other, active) in [(gradient, solid), (solid, gradient)] {
        select_both(&mut app, other, active);
        assert!(!crate::menus::is_enabled(&app, CMD), "greyed with two layers selected");
        app.run("layer.select", json!({"layer": active.0, "mode": "replace"})).unwrap();
        assert!(crate::menus::is_enabled(&app, CMD), "live again with one layer selected");
    }
}

#[test]
fn double_clicking_a_thumbnail_with_two_layers_selected_works_as_before() {
    let (mut app, [solid, gradient, _]) = app();
    select_both(&mut app, gradient, solid);
    double_click(&mut app, solid);
    assert!(app.framework.dialogs.get::<ColorPickerDialog>().is_some(), "a Solid Color fill opens the Color Picker");

    let (mut app, [solid, gradient, _]) = self::app();
    select_both(&mut app, solid, gradient);
    double_click(&mut app, gradient);
    assert!(crate::panel_docking::is_front(&app, "properties"), "a Gradient fill shows Properties");
    assert!(!app.ui.status_error, "{}", app.ui.status);
}

#[test]
fn a_request_with_undocumented_parameters_is_refused_while_two_layers_are_selected() {
    let (mut app, [solid, gradient, _]) = app();
    select_both(&mut app, solid, gradient);
    let ctx = app.ctx().clone();
    let error = crate::menus::invoke(&mut app, &ctx, CMD, json!({"junk": 1})).unwrap_err();
    assert!(error.contains("unknown parameter `junk`"), "{error}");
    assert!(!crate::panel_docking::is_front(&app, "properties"), "Properties stays closed");
    for params in [json!([1]), json!("junk"), json!(1), json!(true)] {
        let error = crate::menus::invoke(&mut app, &ctx, CMD, params.clone()).unwrap_err();
        assert!(error.contains("params must be a JSON object"), "{params}: {error}");
        assert!(!crate::panel_docking::is_front(&app, "properties"), "{params}: Properties stays closed");
    }
}

#[test]
fn showing_properties_for_two_selected_layers_clears_an_earlier_error_from_the_status_bar() {
    let (mut app, [solid, gradient, _]) = app();
    select_both(&mut app, solid, gradient);
    app.ui.status = "An earlier command failed".into();
    app.ui.status_error = true;
    double_click(&mut app, gradient);
    assert!(crate::panel_docking::is_front(&app, "properties"), "a Gradient fill shows Properties");
    assert!(!app.ui.status_error, "{}", app.ui.status);
}

/// The name's menu has no Edit Adjustment... for several layers, the thumbnail's has.
#[test]
fn edit_adjustment_with_two_layers_selected_works_as_before() {
    let (mut app, [solid, _, levels]) = app();
    select_both(&mut app, solid, levels);
    let ctx = app.ctx().clone();
    let mut target = MenuTarget::new(Some(LayerRowKey::Layer(levels)));
    target.part = Some(LayerPart::Pixels);
    target.on_selection = true;
    let picked = {
        let st = app.session.active().unwrap();
        let tree = PhotoLayers::new(&app, st, &Default::default(), false, None);
        let menu = row_menu(&app, &tree, &target);
        let entry = menu.iter().find(|entry| entry.label().as_str() == "Edit Adjustment…").expect("the menu lists Edit Adjustment…");
        assert!(entry.is_enabled(), "Edit Adjustment… is live");
        entry.value().cloned().unwrap()
    };
    apply_layers_events(&mut app, &ctx, vec![LayersEvent::menu(target, picked)]);
    assert!(crate::panel_docking::is_front(&app, "properties"), "Properties is shown");
    assert!(!app.ui.status_error, "{}", app.ui.status);
}

/// While the entry is greyed the Layers panel's request gets the reply the command would give, and an earlier failure's
/// message goes.
#[test]
fn the_request_answers_like_the_command_while_two_layers_are_selected() {
    let (mut app, [solid, gradient, _]) = app();
    select_both(&mut app, solid, gradient);
    let ctx = app.ctx().clone();
    (app.ui.status, app.ui.status_error) = ("an earlier failure".into(), true);
    let reply = crate::menus::invoke(&mut app, &ctx, CMD, json!({})).unwrap();
    assert_eq!(reply, json!({"layer": gradient.0, "editor": "fill"}));
    assert!(crate::panel_docking::is_front(&app, "properties"));
    assert!(!app.ui.status_error, "{}", app.ui.status);
}
