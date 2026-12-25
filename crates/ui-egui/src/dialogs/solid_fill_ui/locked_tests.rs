//! #18346: a fill layer whose pixels are locked is refused when its content is opened (the
//! thumbnail, Layer › Layer Content Options…), with the alert OK used to give, instead of opening
//! the Color Picker or the Pattern Fill dialog and refusing only at OK. Lock Image Pixels alone
//! doesn't refuse a Solid Color fill (#27159).

use std::sync::Arc;

use craft::color_ui::ui::ColorPickerDialog;
use craft::draw::ui::pattern::PatternFillDialog;
use craft::ui::dialog::{HostedAlert, StackDialog};
use photocraft_color::Color;
use photocraft_doc::{Fill, LayerContent};
use photocraft_engine::solid_fill_cmds as solid_cmds;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const LOCKED: &str = "Could not complete your request because the layer";

/// A document whose active layer is a new fill made by `create` with `params`, then locked with `lock`.
fn app_with_locked_fill(create: &str, params: Value, lock: Option<Value>) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app.run(create, params).unwrap();
    if let Some(lock) = lock {
        app.run("layer.lockLayers", lock).unwrap();
    }
    app
}

/// Opens the active layer's content the way its thumbnail does.
fn open_content(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "layer.layerContentOptions", json!({})).unwrap();
}

fn alert(app: &PhotocraftApp) -> Option<String> {
    let fields = app.framework.dialogs.get::<HostedAlert>()?.json_fields()?;
    fields.get("message").and_then(Value::as_str).map(str::to_owned)
}

fn solid(lock: Option<Value>) -> Box<PhotocraftApp> {
    app_with_locked_fill("layer.newFillLayer.solidColor", json!({"color": "#336699"}), lock)
}

#[test]
fn a_solid_fill_with_locked_pixels_alerts_instead_of_opening_the_picker() {
    for (lock, opens) in [(json!({"pixels": true}), true), (json!({"all": true}), false)] {
        // A translucent fill, made before the lock, so the picker has an alpha to keep.
        let mut app = solid(None);
        let id = app.session.active().unwrap().active_layer.unwrap();
        app.run(solid_cmds::SET, json!({"layer": id.0, "color": Color::rgba(0.2, 0.4, 0.6, 0.5)})).unwrap();
        app.run("layer.lockLayers", lock.clone()).unwrap();
        let before = app.session.active().unwrap().doc.clone();
        let steps = app.session.active().unwrap().history.entries().len();
        open_content(&mut app);
        assert_eq!(app.framework.dialogs.get::<ColorPickerDialog>().is_some(), opens, "{lock}: only Lock All keeps the Color Picker closed");
        assert!(Arc::ptr_eq(&before, &app.session.active().unwrap().doc), "{lock}: the document is unchanged");
        if opens {
            assert_eq!(alert(&app), None, "{lock}: no alert");
            let picker = crate::color_picker_ui::top(&app).unwrap();
            crate::color_picker_ui::testing::set_color(&mut app, picker, "#ff8800");
            crate::dialogs::testing::confirm(&mut app, picker).unwrap();
            let st = app.session.active().unwrap();
            let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
            let LayerContent::Fill(Fill::Solid(color)) = layer.content else { panic!("a Solid Color fill") };
            assert_eq!(color.to_rgba8()[..3], [255, 136, 0], "{lock}: OK stores the colour");
            assert_eq!(color.alpha, 0.5, "{lock}: the fill keeps its opacity");
            assert_eq!(st.history.entries().len(), steps + 1, "{lock}: OK is one history step");
            assert_eq!(st.history.undo_label(), Some("Modify Color Fill Layer"), "{lock}");
            assert!(layer.locks.pixels, "{lock}: the lock stays");
        } else {
            let message = alert(&app).unwrap_or_else(|| panic!("{lock}: the lock alert is shown"));
            assert!(message.starts_with(LOCKED) && message.ends_with("is locked"), "{lock}: {message}");
        }
    }
}

#[test]
fn a_solid_fill_locked_through_its_group_alerts_too() {
    let mut app = solid(None);
    app.run("layer.groupLayers", json!({})).unwrap();
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    let st = app.session.active().unwrap();
    let fill = st.doc.layer(st.active_layer.unwrap()).unwrap().children().unwrap()[0].id;
    app.run("layer.select", json!({"layer": fill.0})).unwrap();
    open_content(&mut app);
    assert!(app.framework.dialogs.get::<ColorPickerDialog>().is_none());
    // The engine words a lock inherited from a group either with the layer's name or, where it
    // distinguishes them, as the group being locked.
    let refused = |m: &str| m.starts_with(LOCKED) || m == "Could not complete your request because its group is locked";
    assert!(alert(&app).is_some_and(|m| refused(&m)), "the lock alert is shown");
}

#[test]
fn an_unlocked_or_transparency_locked_solid_fill_still_opens_the_picker() {
    for lock in [None, Some(json!({"transparency": true})), Some(json!({"position": true}))] {
        let mut app = solid(lock.clone());
        open_content(&mut app);
        assert!(app.framework.dialogs.get::<ColorPickerDialog>().is_some(), "{lock:?}: the picker opens");
        assert!(alert(&app).is_none(), "{lock:?}: no alert");
    }
}

#[test]
fn a_pattern_fill_with_locked_pixels_alerts_instead_of_opening_its_dialog() {
    let create = photocraft_engine::pattern_fill_cmds::CREATE;
    for lock in [json!({"pixels": true}), json!({"all": true})] {
        let mut app = app_with_locked_fill(create, json!({"pattern": "Checkerboard"}), Some(lock.clone()));
        open_content(&mut app);
        assert!(app.framework.dialogs.get::<PatternFillDialog>().is_none(), "{lock}: no Pattern Fill dialog for a locked fill");
        assert!(alert(&app).is_some_and(|m| m.starts_with(LOCKED)), "{lock}: the lock alert is shown");
    }
    let mut app = app_with_locked_fill(create, json!({"pattern": "Checkerboard"}), None);
    open_content(&mut app);
    assert!(app.framework.dialogs.get::<PatternFillDialog>().is_some(), "an unlocked pattern fill opens its dialog");
}
