//! #18302: Copy CSS and Copy SVG in the Layers panel's ordinary layer row menu.

use craft::behavior::SelectionChange;
use craft::layers::ui::panel::{LayerSelect, LayersEvent, MenuTarget};
use craft::layers::ui::tree::{LayerPart, LayerRowKey, LayerTree as _};
use craft::ui::contract::Entry;
use photocraft_doc::LayerId;
use photocraft_engine::layer_css_cmds::ID as COPY_CSS;
use photocraft_engine::layer_svg_cmds::ID as COPY_SVG;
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

fn copy_entry<'a>(rows: &'a [Entry<String>], command: &str) -> Option<&'a Entry<String>> {
    rows.iter().find(|e| e.value().is_some_and(|id| id == command))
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
    let copies_at = rows.len() - 3;
    assert!(rows[..copies_at].iter().any(|entry| entry.value().map(String::as_str) == Some(RENAME)), "Rename precedes the copy block");
    let tail = &rows[copies_at..];
    assert!(tail[0].is_separator());
    for (entry, (command, label)) in tail[1..].iter().zip([(COPY_CSS, "Copy CSS"), (COPY_SVG, "Copy SVG")]) {
        assert_eq!(entry.value().map(String::as_str), Some(command));
        assert_eq!(entry.label().as_str(), label);
        assert!(entry.is_enabled());
    }
    assert!(!rows[copies_at - 1].is_separator(), "only one separator precedes the copy block");

    let mut thumbnail = target(shape);
    thumbnail.part = Some(LayerPart::Pixels);
    let thumbnail_rows = menu(&app, &thumbnail);

    app.run("layer.setProps", json!({"layer": shape.0, "visible": false})).unwrap();
    let hidden_rows = menu(&app, &target(shape));
    for command in [COPY_CSS, COPY_SVG] {
        assert!(!crate::menus::is_enabled(&app, command));
        assert!(!copy_entry(&hidden_rows, command).expect("the unavailable command is still listed").is_enabled());
    }

    app.run("layer.select", json!({"layer": background.0, "mode": "replace"})).unwrap();
    let background_rows = menu(&app, &target(background));
    let mut multi = target(shape);
    multi.on_selection = true;
    let multi_rows = menu(&app, &multi);
    for excluded in [&thumbnail_rows, &background_rows, &multi_rows] {
        for command in [COPY_CSS, COPY_SVG] {
            assert!(copy_entry(excluded, command).is_none());
        }
    }
}

#[test]
fn choosing_copy_css_copies_the_clicked_nested_layer_using_the_existing_command() {
    let mut app = app();
    let background = app.session.active().unwrap().doc.background().unwrap().id;
    app.run("layer.new.group", json!({"name": "Parent"})).unwrap();
    let group = active(&app);
    let group_rows = menu(&app, &target(group));
    assert!(copy_entry(&group_rows, COPY_CSS).is_none(), "the empty group menu keeps its rows");
    assert!(copy_entry(&group_rows, COPY_SVG).is_none(), "the empty group menu keeps its rows");
    app.run("layer.new.layer", json!({"name": "Nested Box"})).unwrap();
    let child = active(&app);
    assert!(app.session.active().unwrap().doc.layer(group).unwrap().children().unwrap().iter().any(|layer| layer.id == child));
    app.session
        .edit("Paint fixture", |doc, _| {
            doc.layer_mut(child).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(4, 5, 12, 14), &[0.1, 0.4, 0.7, 1.0]);
            Ok(())
        })
        .unwrap();
    assert_copies_clicked_layer(&mut app, child, background, COPY_CSS, "css");
}

#[test]
fn choosing_copy_svg_copies_the_clicked_nested_shape_using_the_existing_command() {
    let mut app = app();
    let background = app.session.active().unwrap().doc.background().unwrap().id;
    app.run("layer.new.group", json!({"name": "Parent"})).unwrap();
    let group = active(&app);
    app.run("layer.setExpanded", json!({"layer": group.0, "expanded": true})).unwrap();
    app.run("shape.create", json!({"kind": "rect", "rect": [10, 10, 15, 12], "fill": "#00ff00"})).unwrap();
    let shape = active(&app);
    assert!(app.session.active().unwrap().doc.layer(group).unwrap().children().unwrap().iter().any(|layer| layer.id == shape));

    assert_copies_clicked_layer(&mut app, shape, background, COPY_SVG, "svg");
}

fn assert_copies_clicked_layer(app: &mut PhotocraftApp, child: LayerId, background: LayerId, command: &str, result: &str) {
    let rows = menu(app, &target(child));
    let picked = copy_entry(&rows, command).expect("the nested layer offers the copy command").value().unwrap();
    let expected = app.session.execute(command, json!({"layer": child.0})).unwrap()[result].as_str().unwrap().to_owned();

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
        apply_layers_events(app, ui.ctx(), vec![select, LayersEvent::menu(target(child), picked.as_str())]);
    });
    output.textures_delta.clear();
    assert_eq!(output.platform_output.commands, [egui::OutputCommand::CopyText(expected)]);
    assert_eq!(active(app), child);
    let st = app.session.active().unwrap();
    assert_eq!(st.doc, document, "copying and selecting leave the document contents alone");
    assert_eq!(st.history.past_len(), history_steps, "copying adds no History step");
    assert!(!st.is_dirty(), "copying and selecting keep the document clean");
}
