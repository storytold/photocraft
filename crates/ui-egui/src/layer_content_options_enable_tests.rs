//! #27151: Layer > Layer Content Options... is greyed for adjustment, type and smart object layers, as measured, and
//! stays live for fill, shape and filter layers. The Layers panel's own ways to an adjustment's settings, a double-click
//! on its thumbnail and Edit Adjustment..., don't depend on that entry.

use craft::behavior::{geometry::CropBox, kurbo::Rect};
use craft::layers::ui::panel::{ActivateOn, LayersEvent, MenuTarget};
use craft::layers::ui::tree::{LayerPart, LayerRowKey};
use photocraft_doc::LayerId;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::panels::layers_events::apply_layers_events;
use crate::panels::layers_tree::{PhotoLayers, row_menu};

const CMD: &str = "layer.layerContentOptions";

/// A document with a white Background and one layer made by `create`, which is active.
fn app(create: &str, params: Value) -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
    app.run(create, params).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    (app, id)
}

fn smart() -> (Box<PhotocraftApp>, LayerId) {
    let (mut app, _) = app("layer.new.layer", json!({}));
    app.run("edit.fill", json!({"color": "#336699"})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    (app, id)
}

fn typed() -> (Box<PhotocraftApp>, LayerId) {
    app("type.create", json!({"text": "Hi", "size": 12, "x": 4, "y": 16}))
}

fn live(app: &PhotocraftApp) -> bool {
    let row = crate::menus::menu_rows(app).into_iter().find(|row| row.command.id == CMD).expect("the Layer menu lists the entry");
    assert_eq!(row.enabled, crate::menus::is_enabled(app, CMD), "the menu row follows the command");
    row.enabled
}

#[test]
fn the_entry_is_greyed_for_adjustment_type_and_smart_object_layers_with_the_content_or_the_mask_targeted() {
    let adjustment = |kind: &str| app(&format!("layer.newAdjustmentLayer.{kind}"), json!({}));
    let cases = [
        ("Levels", adjustment("levels")),
        ("Curves", adjustment("curves")),
        ("Hue/Saturation", adjustment("hueSaturation")),
        ("Black & White", adjustment("blackWhite")),
        ("type", typed()),
        ("smart object", smart()),
    ];
    for (case, (mut app, id)) in cases {
        if app.session.active().unwrap().doc.layer(id).unwrap().mask.is_none() {
            app.run("layer.layerMask.revealAll", json!({})).unwrap();
        }
        for channel in ["composite", "mask"] {
            app.run("channel.target", json!({"channel": channel})).unwrap();
            assert_eq!(app.ui.mask_target, channel == "mask", "{case}: the {channel} is targeted");
            assert!(!live(&app), "{case}: greyed with the {channel} targeted");
        }
    }
}

#[test]
fn the_entry_stays_live_for_fill_shape_and_filter_layers_and_greyed_for_layers_without_content() {
    let cases = [
        ("Solid Color fill", "layer.newFillLayer.solidColor", json!({"color": "#336699"}), true),
        ("Gradient fill", "layer.newFillLayer.gradient", json!({}), true),
        ("Pattern fill", photocraft_engine::pattern_fill_cmds::CREATE, json!({"pattern": "Checkerboard"}), true),
        ("shape", "shape.create", json!({"kind": "rect", "rect": [4, 4, 12, 8], "fill": "#00ff00"}), true),
        ("filter layer", "layer.newFilterLayer.blur.gaussianBlur", json!({"radius": 2}), true),
        ("pixel layer", "layer.new.layer", json!({}), false),
        ("group", "layer.new.group", json!({}), false),
    ];
    for (case, create, params, want) in cases {
        let (app, _) = app(create, params);
        assert_eq!(live(&app), want, "{case}");
    }
    let (mut app, _) = app("layer.new.layer", json!({}));
    let background = app.session.active().unwrap().doc.background().unwrap().id;
    app.run("layer.select", json!({"layer": background.0})).unwrap();
    assert!(!live(&app), "the Background");
}

/// Edit Adjustment... in the thumbnail's and in the name's right-click menu is live and shows the closed Properties.
#[test]
fn edit_adjustment_in_both_menus_stays_live_and_shows_properties() {
    for part in [Some(LayerPart::Pixels), None] {
        let (mut app, id) = app("layer.newAdjustmentLayer.levels", json!({}));
        let ctx = app.ctx().clone();
        crate::panel_docking::show_panel(&mut app, "properties", Some(false)).unwrap();
        let mut target = MenuTarget::new(Some(LayerRowKey::Layer(id)));
        target.part = part;
        let picked = {
            let st = app.session.active().unwrap();
            let tree = PhotoLayers::new(&app, st, &Default::default(), false, None);
            let menu = row_menu(&app, &tree, &target);
            let entry = menu.iter().find(|entry| entry.label().as_str() == "Edit Adjustment…").expect("the menu lists Edit Adjustment…");
            assert!(entry.is_enabled(), "{part:?}: Edit Adjustment… is live");
            entry.value().cloned().unwrap()
        };
        assert!(!crate::panel_docking::is_shown(&app, "properties"), "{part:?}: Properties starts closed");
        apply_layers_events(&mut app, &ctx, vec![LayersEvent::menu(target, picked)]);
        assert!(crate::panel_docking::is_front(&app, "properties"), "{part:?}: Properties is shown");
        assert!(!app.ui.status_error, "{part:?}: {}", app.ui.status);
    }
}

fn double_click(app: &mut PhotocraftApp, id: LayerId) {
    let ctx = app.ctx().clone();
    apply_layers_events(app, &ctx, vec![LayersEvent::activate(LayerRowKey::Layer(id), ActivateOn::Thumbnail(LayerPart::Pixels))]);
}

#[test]
fn double_clicking_a_type_or_smart_object_thumbnail_works_as_before() {
    let (mut app, id) = typed();
    double_click(&mut app, id);
    assert_eq!(app.ui.text_edit.as_ref().map(|edit| edit.layer), Some(id.0), "the type is edited");

    let (mut app, id) = smart();
    double_click(&mut app, id);
    assert_eq!(app.session.documents().len(), 2, "the smart object's contents open");
}

/// A pending crop greys every way to the layer's settings, as before.
#[test]
fn a_pending_crop_still_stops_the_double_click() {
    let (mut app, id) = app("layer.newAdjustmentLayer.levels", json!({}));
    crate::panel_docking::show_panel(&mut app, "properties", Some(false)).unwrap();
    app.ui.tool = crate::state::Tool::Crop;
    crate::canvas::testing::frame(&mut app);
    assert!(app.canvas_tools.crop.tool.crop_to(CropBox::new(Rect::new(2.0, 2.0, 20.0, 16.0), 0.0)).is_some());
    assert!(crate::crop_ui::pending(&app));
    double_click(&mut app, id);
    assert!(!crate::panel_docking::is_shown(&app, "properties"));
}

/// While the entry is greyed the Layers panel's request gets the reply the command would give, and an earlier failure's
/// message goes. A parameter the command does not document is refused, and Properties stays closed.
#[test]
fn the_request_answers_like_the_command_while_the_entry_is_greyed() {
    let (mut app, id) = app("layer.newAdjustmentLayer.levels", json!({}));
    let ctx = app.ctx().clone();
    crate::panel_docking::show_panel(&mut app, "properties", Some(false)).unwrap();
    let error = crate::menus::invoke(&mut app, &ctx, CMD, json!({"junk": 1})).unwrap_err();
    assert!(error.contains("unknown parameter `junk`"), "{error}");
    assert!(!crate::panel_docking::is_shown(&app, "properties"));
    (app.ui.status, app.ui.status_error) = ("an earlier failure".into(), true);
    let reply = crate::menus::invoke(&mut app, &ctx, CMD, json!({})).unwrap();
    assert_eq!(reply, json!({"layer": id.0, "editor": "adjustment:levels"}));
    assert!(crate::panel_docking::is_front(&app, "properties"));
    assert!(!app.ui.status_error, "{}", app.ui.status);
}
