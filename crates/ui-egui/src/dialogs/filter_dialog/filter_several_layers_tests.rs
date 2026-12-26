//! A filter dialog opened with one layer selected keeps to that layer when others are selected before OK, where the
//! engine refuses a filter that names no layer (#30202).

use photocraft_doc::{Layer, LayerId};
use serde_json::{Value, json};

use crate::PhotocraftApp;

const MOSAIC: &str = "filter.pixelate.mosaic";

/// Fills the active layer, its corner darker, and gives its id.
fn draw_corner(app: &mut PhotocraftApp) -> LayerId {
    app.run("edit.fill", json!({"color": "#c08040"})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 13, "height": 13})).unwrap();
    app.run("edit.fill", json!({"color": "#102030"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.session.active().unwrap().active_layer.unwrap()
}

/// Two pixel layers with a dark corner each; the lower one is active and alone selected.
fn two_layers() -> (Box<PhotocraftApp>, LayerId, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 32, "background": "transparent"})).unwrap();
    let own = draw_corner(&mut app);
    app.run("layer.new.layer", json!({"name": "Other"})).unwrap();
    let other = draw_corner(&mut app);
    app.session.select_layer(own).unwrap();
    (app, own, other)
}

/// Selects `other` as well, which makes it the active one, through the host's session: the open dialog blocks the menus.
fn add(app: &mut PhotocraftApp, layer: LayerId) {
    app.session.execute("layer.select", json!({"layer": layer.0, "mode": "add"})).unwrap();
    assert_eq!(app.session.active().unwrap().selected_layers().len(), 2);
}

fn layer(app: &PhotocraftApp, id: LayerId) -> Layer {
    app.session.active().unwrap().doc.layer(id).unwrap().clone()
}

/// The params of the last run of `command`.
fn last_run(app: &PhotocraftApp, command: &str) -> Value {
    app.session.journal.iter().rev().find(|(id, _)| id == command).unwrap().1.clone()
}

#[test]
fn the_preview_and_ok_keep_to_the_layer_the_dialog_was_opened_on() {
    for own_is_active in [true, false] {
        let (mut app, own, other) = two_layers();
        let ctx = app.ctx().clone();
        let dialog = crate::filter_dialog::open(&mut app, MOSAIC).unwrap();
        add(&mut app, other);
        if own_is_active {
            add(&mut app, own);
        }
        let before = (layer(&app, own), layer(&app, other));
        crate::canvas::ensure_filter_preview(&mut app, 0, &ctx).expect("a preview");
        let preview = app.filter_preview.as_ref().unwrap().result.clone().unwrap();
        crate::dialogs::confirm(&mut app, &ctx, dialog).unwrap();
        assert!(!app.ui.status_error, "{}", app.ui.status);
        assert!(layer(&app, own) != before.0, "own active: {own_is_active}");
        assert!(layer(&app, other) == before.1, "own active: {own_is_active}");
        assert!(preview.layer(own).unwrap().surface() == layer(&app, own).surface(), "the preview shows what OK does");
        assert!(preview.layer(other).unwrap().surface() == before.1.surface());
    }
}

/// A dialog that needs no layer names none, so a recorded step stays portable; one opened with several layers selected
/// has no layer of its own and stays refused.
#[test]
fn only_a_dialog_with_a_layer_of_its_own_names_it() {
    let (mut app, _, other) = two_layers();
    let ctx = app.ctx().clone();
    let dialog = crate::filter_dialog::open(&mut app, MOSAIC).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, dialog).unwrap();
    assert_eq!(last_run(&app, MOSAIC).get("layer"), None);

    add(&mut app, other);
    let before = app.session.active().unwrap().doc.clone();
    let dialog = crate::filter_dialog::open(&mut app, MOSAIC).unwrap();
    let _ = crate::dialogs::confirm(&mut app, &ctx, dialog);
    assert!(app.ui.status.contains("several layers"), "{}", app.ui.status);
    assert!(app.session.active().unwrap().doc == before);
}

/// Every filter with a dialog of rows takes the layer it is given, whichever layer is active.
#[test]
fn every_filter_dialog_leaves_the_other_selected_layer_alone() {
    let ids = photocraft_engine::command_specs().iter().map(|spec| spec.id);
    let filters: Vec<&str> = ids.filter(|id| id.starts_with("filter.") && crate::filter_dialog::has_dialog(id)).collect();
    assert!(filters.contains(&MOSAIC));
    for id in filters {
        let (mut app, _, other) = two_layers();
        let ctx = app.ctx().clone();
        let dialog = crate::filter_dialog::open(&mut app, id).unwrap();
        add(&mut app, other);
        let before = layer(&app, other);
        let _ = crate::dialogs::confirm(&mut app, &ctx, dialog);
        assert!(!app.ui.status.contains("several layers"), "{id}: {}", app.ui.status);
        assert!(layer(&app, other) == before, "{id}");
    }
}
