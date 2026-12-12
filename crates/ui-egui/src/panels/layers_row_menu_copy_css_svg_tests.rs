//! #18302: Copy CSS in the Layers panel's ordinary layer row menu.

use craft::behavior::SelectionChange;
use craft::layers::ui::panel::{LayerSelect, LayersEvent, MenuTarget};
use craft::layers::ui::tree::{LayerPart, LayerRowKey, LayerTree as _};
use craft::ui::contract::Entry;
use photocraft_doc::LayerId;
use photocraft_engine::layer_css_cmds::ID as COPY_CSS;
use serde_json::json;

use super::{PhotoLayers, RENAME, row_menu};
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
    row_menu(app, &tree, target)
}

fn copy_css(rows: &[Entry<String>]) -> Option<&Entry<String>> {
    rows.iter().find(|e| e.value().is_some_and(|id| id == COPY_CSS))
}

#[test]
fn the_copy_css_block_sits_after_rename_and_follows_the_layer_menu_state() {
    let mut app = app();
    let background = app.session.active().unwrap().doc.background().unwrap().id;
    app.run("shape.create", json!({"kind": "rect", "rect": [10, 10, 15, 12], "fill": "#00ff00"})).unwrap();
    let shape = active(&app);

    let tree = PhotoLayers::new(&app, app.session.active().unwrap(), &Default::default(), false, None);
    let shape_row = target(shape);
    assert!(tree.label_colors_in_menu(&shape_row), "the shape keeps the panel's Label Color submenu");
    assert!(!tree.label_colors_in_menu(&target(background)), "the Background name row omits Label Color");
    let rows = row_menu(&app, &tree, &shape_row);
    let copies_at = rows.len() - 2;
    assert!(rows[..copies_at].iter().any(|entry| entry.value().map(String::as_str) == Some(RENAME)), "Rename precedes the Copy CSS block");
    let tail = &rows[copies_at..];
    assert!(tail[0].is_separator());
    assert_eq!(tail[1].value().map(String::as_str), Some(COPY_CSS));
    assert_eq!(tail[1].label().as_str(), "Copy CSS");
    assert!(tail[1].is_enabled());
    assert!(!rows[copies_at - 1].is_separator(), "only one separator precedes Copy CSS");

    let mut thumbnail = target(shape);
    thumbnail.part = Some(LayerPart::Pixels);
    assert!(copy_css(&menu(&app, &thumbnail)).is_none());

    app.run("layer.setProps", json!({"layer": shape.0, "visible": false})).unwrap();
    assert!(!crate::menus::is_enabled(&app, COPY_CSS));
    assert!(!copy_css(&menu(&app, &target(shape))).expect("the unavailable command is still listed").is_enabled());

    app.run("layer.select", json!({"layer": background.0, "mode": "replace"})).unwrap();
    assert!(copy_css(&menu(&app, &target(background))).is_none());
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
