//! #18302 and #19220: Copy CSS in the Layers panel's row menus.

use craft::behavior::SelectionChange;
use craft::layers::ui::panel::{LayerSelect, LayersEvent, MenuTarget};
use craft::layers::ui::tree::{LayerPart, LayerRowKey, LayerTree as _};
use craft::ui::contract::Entry;
use photocraft_doc::LayerId;
use photocraft_engine::layer_css_cmds::ID as COPY_CSS;
use serde_json::json;

use super::{PhotoLayers, row_menu};
use crate::PhotocraftApp;
use crate::panels::layers_events::apply_layers_events;


fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    app
}

fn active(app: &PhotocraftApp) -> LayerId {
    app.session.active().unwrap().active_layer.unwrap()
}

fn target(id: LayerId) -> MenuTarget<LayerId> {
    MenuTarget::new(Some(LayerRowKey::Layer(id)))
}

fn menu(app: &PhotocraftApp, target: &MenuTarget<LayerId>) -> Vec<Entry<String>> {
    let tree = PhotoLayers::new(app, app.session.active().unwrap(), &Default::default(), false, None);
    assert!(tree.label_colors_in_menu(target), "this row keeps the panel's Label Color submenu");
    row_menu(app, &tree, target)
}

/// A Background's name menu has no Label Color rows on main (#18482), so it cannot use `menu`.
fn menu_without_colors(app: &PhotocraftApp, target: &MenuTarget<LayerId>) -> Vec<Entry<String>> {
    let tree = PhotoLayers::new(app, app.session.active().unwrap(), &Default::default(), false, None);
    row_menu(app, &tree, target)
}

fn copy_css(rows: &[Entry<String>]) -> Option<&Entry<String>> {
    rows.iter().find(|e| e.value().is_some_and(|id| id == COPY_CSS))
}

#[test]
fn copy_css_follows_the_clicked_layer_kind() {
    let mut app = app();
    app.run("layer.new.layer", json!({"name": "Pixels"})).unwrap();
    let pixel = active(&app);
    app.run("type.create", json!({"text": "Hi", "size": 12, "x": 8, "y": 20})).unwrap();
    let text = active(&app);
    app.run("layer.new.layer", json!({"name": "To Embed"})).unwrap();
    app.run("paint.stroke", json!({"points": [[12, 12]], "size": 8})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let smart = active(&app);
    app.run("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    let adjustment = active(&app);

    for id in [pixel, text] {
        assert!(copy_css(&menu(&app, &target(id))).is_some());
    }
    for id in [smart, adjustment] {
        assert!(copy_css(&menu(&app, &target(id))).is_none());
    }
}

#[test]
fn visible_nonempty_group_offers_and_runs_copy_css_after_update_all() {
    let mut app = app();
    let background = app.session.active().unwrap().doc.background().unwrap().id;
    app.run("layer.new.group", json!({"name": "Group"})).unwrap();
    let group = active(&app);
    assert!(copy_css(&menu(&app, &target(group))).is_none());
    app.run("shape.create", json!({"kind": "rect", "rect": [10, 10, 15, 12], "fill": "#00ff00"})).unwrap();
    let child = active(&app);
    assert!(app.session.active().unwrap().doc.layer(group).unwrap().children().unwrap().iter().any(|layer| layer.id == child));
    app.run("layer.select", json!({"layer": group.0, "mode": "replace"})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();

    let rows = menu(&app, &target(group));
    let copies = rows.iter().position(|entry| entry.value().is_some_and(|id| id == COPY_CSS)).expect("visible group offers Copy CSS");
    assert!(rows[copies].is_enabled());
    assert!(rows[copies - 1].is_separator());
    assert_eq!(copies + 1, rows.len(), "Copy CSS ends the group menu");
    for before_css in ["layer.layerMask.enabled"] {
        assert!(rows[..copies - 1].iter().any(|entry| entry.value().is_some_and(|id| id == before_css)));
    }

    let expected = app.session.execute(COPY_CSS, json!({"layer": group.0})).unwrap()["css"].as_str().unwrap().to_owned();
    app.run("layer.select", json!({"layer": background.0, "mode": "replace"})).unwrap();
    let history = app.session.active().unwrap().history.past_len();
    let row = LayerRowKey::Layer(group);
    let mut output = app.ctx().clone().run_ui(egui::RawInput::default(), |ui| {
        let select = LayersEvent::Select(LayerSelect::new(SelectionChange::Set(vec![group]), None).on_row(&row));
        apply_layers_events(&mut app, ui.ctx(), vec![select, LayersEvent::menu(target(group), COPY_CSS)]);
    });
    output.textures_delta.clear();
    assert_eq!(output.platform_output.commands, [egui::OutputCommand::CopyText(expected)]);
    assert_eq!(active(&app), group);
    assert_eq!(app.session.active().unwrap().history.past_len(), history, "Copy CSS adds no History state");

    app.run("layer.setProps", json!({"layer": group.0, "visible": false})).unwrap();
    assert!(copy_css(&menu(&app, &target(group))).is_none());
}

#[test]
fn the_copy_css_block_sits_after_rename_and_follows_the_layer_menu_state() {
    let mut app = app();
    let background = app.session.active().unwrap().doc.background().unwrap().id;
    app.run("shape.create", json!({"kind": "rect", "rect": [10, 10, 15, 12], "fill": "#00ff00"})).unwrap();
    let shape = active(&app);

    let rows = menu(&app, &target(shape));
    let copy = rows.iter().position(|entry| entry.value().is_some_and(|id| id == COPY_CSS)).expect("a shape offers Copy CSS");
    assert!(rows[copy - 2].is_item(), "a layer-menu entry precedes the Copy CSS block");
    assert!(rows[copy - 1].is_separator());
    assert_eq!(rows[copy].label().as_str(), "Copy CSS");
    assert!(rows[copy].is_enabled());
    assert_eq!(copy + 1, rows.len(), "Copy CSS ends the name menu; a menu never ends in a separator");

    let mut thumbnail = target(shape);
    thumbnail.part = Some(LayerPart::Pixels);
    assert!(copy_css(&menu(&app, &thumbnail)).is_none());

    app.run("layer.setProps", json!({"layer": shape.0, "visible": false})).unwrap();
    assert!(!crate::menus::is_enabled(&app, COPY_CSS));
    assert!(!copy_css(&menu(&app, &target(shape))).expect("the unavailable command is still listed").is_enabled());

    app.run("layer.select", json!({"layer": background.0, "mode": "replace"})).unwrap();
    assert!(copy_css(&menu_without_colors(&app, &target(background))).is_none());
    let mut multi = target(shape);
    multi.on_selection = true;
    assert!(copy_css(&menu(&app, &multi)).is_none());
}

#[test]
fn choosing_copy_css_copies_the_clicked_nested_layer_using_the_existing_command() {
    let mut app = app();
    let background = app.session.active().unwrap().doc.background().unwrap().id;
    app.run("layer.new.group", json!({"name": "Parent"})).unwrap();
    let group = active(&app);
    assert!(copy_css(&menu(&app, &target(group))).is_none(), "the separate group menu keeps its rows");
    app.run("layer.new.layer", json!({"name": "Nested Box"})).unwrap();
    let child = active(&app);
    assert!(app.session.active().unwrap().doc.layer(group).unwrap().children().unwrap().iter().any(|layer| layer.id == child));
    app.session
        .edit("Paint fixture", |doc, _| {
            doc.layer_mut(child).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(4, 5, 12, 14), &[0.1, 0.4, 0.7, 1.0]);
            Ok(())
        })
        .unwrap();
    let rows = menu(&app, &target(child));
    let picked = copy_css(&rows).expect("the nested layer offers Copy CSS").value().unwrap();
    let expected = app.session.execute(COPY_CSS, json!({"layer": child.0})).unwrap()["css"].as_str().unwrap().to_owned();

    app.run("layer.select", json!({"layer": background.0, "mode": "replace"})).unwrap();
    let st = app.session.active_mut().unwrap();
    st.saved_revision = st.revision;
    let document = st.doc.clone();
    let history_steps = st.history.past_len();
    let row = LayerRowKey::Layer(child);
    let ctx = app.ctx().clone();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        // The panel selects an inactive row on right-click before handing off its menu choice.
        let select = LayersEvent::Select(LayerSelect::new(SelectionChange::Set(vec![child]), None).on_row(&row));
        apply_layers_events(&mut app, ui.ctx(), vec![select, LayersEvent::menu(target(child), picked.as_str())]);
    });
    output.textures_delta.clear();
    assert_eq!(output.platform_output.commands, [egui::OutputCommand::CopyText(expected)]);
    assert_eq!(active(&app), child);
    let st = app.session.active().unwrap();
    assert_eq!(st.doc, document, "copying and selecting leave the document contents alone");
    assert_eq!(st.history.past_len(), history_steps, "copying adds no History step");
    assert!(!st.is_dirty(), "copying and selecting keep the document clean");
}
