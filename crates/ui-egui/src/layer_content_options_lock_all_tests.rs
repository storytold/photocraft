//! #27154: Layer > Layer Content Options... is greyed for a fill or shape layer with its own Lock All, as measured on a
//! Solid Color fill. The other locks keep it live, and a double-click on the thumbnail of a locked layer does what it did.

use craft::color_ui::ui::ColorPickerDialog;
use craft::layers::ui::panel::{ActivateOn, LayersEvent};
use craft::layers::ui::tree::{LayerPart, LayerRowKey};
use craft::ui::dialog::HostedAlert;
use photocraft_doc::{Fill, LayerContent, LayerId};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::panels::layers_events::apply_layers_events;

const CMD: &str = "layer.layerContentOptions";
const SOLID: &str = "layer.newFillLayer.solidColor";
const GRADIENT: &str = "layer.newFillLayer.gradient";
const PATTERN: &str = photocraft_engine::pattern_fill_cmds::CREATE;
const SHAPE: &str = "shape.create";

/// A document whose active layer is made by `create`.
fn app(create: &str) -> (Box<PhotocraftApp>, LayerId) {
    let params = match create {
        SOLID => json!({"color": "#336699"}),
        PATTERN => json!({"pattern": "Checkerboard"}),
        SHAPE => json!({"kind": "rect", "rect": [4, 4, 12, 8], "fill": "#00ff00"}),
        _ => json!({}),
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 24})).unwrap();
    app.run(create, params).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    (app, id)
}

fn lock(app: &mut PhotocraftApp, id: LayerId, locks: Value) {
    app.run("layer.setProps", json!({"layer": id.0, "locks": locks})).unwrap();
}

fn live(app: &PhotocraftApp) -> bool {
    crate::menus::is_enabled(app, CMD)
}

#[test]
fn lock_all_greys_the_entry_for_every_fill_and_for_a_shape() {
    for create in [SOLID, GRADIENT, PATTERN, SHAPE] {
        let (mut app, id) = app(create);
        assert!(live(&app), "{create}: live without a lock");
        lock(&mut app, id, json!({"all": true}));
        assert!(!live(&app), "{create}: greyed with Lock All");
        lock(&mut app, id, json!({"all": false}));
        assert!(live(&app), "{create}: live again");
    }
}

#[test]
fn a_position_transparency_or_pixel_lock_alone_keeps_the_entry_live() {
    for create in [SOLID, GRADIENT, PATTERN, SHAPE] {
        for key in ["position", "transparency", "pixels"] {
            let (mut app, id) = app(create);
            lock(&mut app, id, json!({key: true}));
            assert!(live(&app), "{create}: {key}");
        }
    }
}

#[test]
fn ok_still_applies_with_only_the_position_or_the_transparency_locked() {
    for key in ["position", "transparency"] {
        let (mut app, id) = app(SOLID);
        lock(&mut app, id, json!({key: true}));
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, CMD, json!({})).unwrap();
        let picker = crate::color_picker_ui::top(&app).expect("the Color Picker opens");
        crate::color_picker_ui::testing::set_color(&mut app, picker, "#ff8800");
        crate::dialogs::testing::confirm(&mut app, picker).unwrap();
        let LayerContent::Fill(Fill::Solid(color)) = app.session.active().unwrap().doc.layer(id).unwrap().content else { panic!("a Solid Color fill") };
        assert_eq!(color.to_rgba8()[..3], [255, 136, 0], "{key}");
    }
}

/// Not measured, so as before: Lock All on the group around the layer.
#[test]
fn lock_all_on_the_group_around_the_layer_keeps_the_entry_live() {
    let (mut app, id) = app(SOLID);
    app.run("layer.groupLayers", json!({})).unwrap();
    let group = app.session.active().unwrap().active_layer.unwrap();
    lock(&mut app, group, json!({"all": true}));
    app.run("layer.select", json!({"layer": id.0})).unwrap();
    assert!(live(&app));
}

/// A double-click on the thumbnail of a layer with Lock All: the lock alert for a Solid Color or Pattern fill, Properties
/// for a Gradient fill and the Color Picker for a shape.
#[test]
fn double_clicking_the_thumbnail_of_a_locked_layer_works_as_before() {
    for create in [SOLID, GRADIENT, PATTERN, SHAPE] {
        let (mut app, id) = app(create);
        lock(&mut app, id, json!({"all": true}));
        crate::panel_docking::show_panel(&mut app, "properties", Some(false)).unwrap();
        let ctx = app.ctx().clone();
        apply_layers_events(&mut app, &ctx, vec![LayersEvent::activate(LayerRowKey::Layer(id), ActivateOn::Thumbnail(LayerPart::Pixels))]);

        let alert = app.framework.dialogs.get::<HostedAlert>().is_some();
        let picker = app.framework.dialogs.get::<ColorPickerDialog>().is_some();
        let properties = crate::panel_docking::is_shown(&app, "properties");
        let want = match create {
            GRADIENT => (false, false, true),
            SHAPE => (false, true, false),
            _ => (true, false, false),
        };
        assert_eq!((alert, picker, properties), want, "{create}: (lock alert, Color Picker, Properties)");
        assert!(!app.ui.status_error, "{create}: {}", app.ui.status);
    }
}

/// While the entry is greyed the Layers panel's request gets the reply the command would give, and an earlier failure's
/// message goes. A parameter the command does not document is refused, and Properties stays closed.
#[test]
fn the_request_answers_like_the_command_while_the_entry_is_greyed() {
    let (mut app, id) = app(GRADIENT);
    lock(&mut app, id, json!({"all": true}));
    let ctx = app.ctx().clone();
    crate::panel_docking::show_panel(&mut app, "properties", Some(false)).unwrap();
    let error = crate::menus::invoke(&mut app, &ctx, CMD, json!({"junk": 1})).unwrap_err();
    assert!(error.contains("unknown parameter `junk`"), "{error}");
    assert!(!crate::panel_docking::is_shown(&app, "properties"));
    (app.ui.status, app.ui.status_error) = ("an earlier failure".into(), true);
    let reply = crate::menus::invoke(&mut app, &ctx, CMD, json!({})).unwrap();
    assert_eq!(reply, json!({"layer": id.0, "editor": "fill"}));
    assert!(crate::panel_docking::is_front(&app, "properties"));
    assert!(!app.ui.status_error, "{}", app.ui.status);
}
