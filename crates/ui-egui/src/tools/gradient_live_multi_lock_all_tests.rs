use serde_json::json;

use super::gradient_live_lock_all_tests::{ALERT, END, START, app, drag, lock_all, new_layer, refused, select, snapshot};
use crate::tools::brush_refusal::brush_refusal_alert_tests::alerts;

#[test]
fn any_lock_all_in_a_live_gradient_selection_refuses_including_an_enclosing_group() {
    let mut with_type = app();
    let locked = new_layer(&mut with_type, "layer.new.layer", json!({}));
    let text = new_layer(&mut with_type, "type.create", json!({"x": 20, "y": 20, "text": "Top"}));
    lock_all(&mut with_type, locked);
    select(&mut with_type, &[locked, text]);
    refused(&mut with_type);

    let mut with_partial = app();
    let position_locked = new_layer(&mut with_partial, "layer.new.layer", json!({}));
    let locked = new_layer(&mut with_partial, "layer.new.layer", json!({}));
    with_partial.run("layer.setProps", json!({"layer": position_locked, "locks": {"position": true}})).unwrap();
    lock_all(&mut with_partial, locked);
    select(&mut with_partial, &[position_locked, locked]);
    refused(&mut with_partial);
    with_partial.run("layer.setProps", json!({"layer": locked, "locks": {"all": false}})).unwrap();
    let before = snapshot(&with_partial);
    drag(&mut with_partial);
    assert!(alerts(&with_partial).is_empty());
    assert_eq!(snapshot(&with_partial), (before.0 + 1, before.1 + 1));

    let mut with_group = app();
    let base = with_group.session.active().unwrap().active_layer.unwrap().0;
    let mut children = Vec::new();
    for name in ["Locked branch", "Open branch"] {
        select(&mut with_group, &[base]);
        let layer = new_layer(&mut with_group, "layer.new.layer", json!({}));
        let group = new_layer(&mut with_group, "layer.groupLayers", json!({"name": name}));
        children.push(layer);
        if name == "Locked branch" {
            lock_all(&mut with_group, group);
        }
    }
    select(&mut with_group, &children);
    refused(&mut with_group);
}

#[test]
fn a_vector_mask_keeps_its_contents_and_live_gradient_refuses_only_lock_all() {
    let mut app = app();
    let layer = new_layer(&mut app, "layer.new.layer", json!({}));
    app.run("layer.vectorMask.revealAll", json!({"layer": layer})).unwrap();
    app.run("channel.target", json!({"channel": "vectorMask"})).unwrap();
    assert!(app.ui.vector_mask_target);
    lock_all(&mut app, layer);
    refused(&mut app);

    app.run("layer.setProps", json!({"layer": layer, "locks": {"all": false}})).unwrap();
    let before = snapshot(&app);
    let id = photocraft_doc::LayerId(layer);
    let mask = app.session.active().unwrap().doc.layer(id).unwrap().vector_mask.clone().unwrap();
    drag(&mut app);
    assert!(alerts(&app).is_empty());
    assert_eq!(snapshot(&app), (before.0 + 1, before.1 + 1));
    assert_eq!(app.session.active().unwrap().doc.layer(id).unwrap().vector_mask.as_ref(), Some(&mask));
}

#[test]
fn refusing_live_gradient_does_not_drop_a_floating_selection() {
    let mut app = app();
    let locked = new_layer(&mut app, "layer.new.layer", json!({}));
    let editable = new_layer(&mut app, "layer.new.layer", json!({}));
    app.session.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    lock_all(&mut app, locked);
    select(&mut app, &[locked, editable]);
    // The floating piece's contextual task bar sits over the drag's start in this small window: Window › Contextual
    // Task Bar off, as the other canvas tests that drag near a selection turn it off.
    app.ui.panels.context_task_bar = false;
    app.session.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    app.session.execute("select.float", json!({"dx": 12, "dy": 0})).unwrap();
    let floating_offset = |app: &crate::PhotocraftApp| photocraft_engine::float_cmds::floating(app.session.active().unwrap()).map(|f| f.offset);
    let before = snapshot(&app);
    let doc = app.session.active().unwrap().doc.clone();
    let displayed = |app: &crate::PhotocraftApp| photocraft_engine::float_cmds::displayed(app.session.active().unwrap(), (0, 0));
    let preview = displayed(&app).expect("the moved floating selection has a preview");
    assert_eq!(floating_offset(&app), Some((12, 0)));
    assert_eq!(app.session.active().unwrap().selected_layers().len(), 2);

    let error = app.session.precheck("gradient.fill.create", &json!({"from": START, "to": END, "respectTargetLocks": true})).unwrap_err();
    assert_eq!(error.to_string(), ALERT);
    assert_eq!(floating_offset(&app), Some((12, 0)), "precheck leaves the piece floating");

    refused(&mut app);
    assert_eq!(snapshot(&app), before);
    assert_eq!(floating_offset(&app), Some((12, 0)));
    assert_eq!(app.session.active().unwrap().doc, doc);
    assert_eq!(displayed(&app).as_ref(), Some(&preview), "the floating appearance stays unchanged");

    let fill = new_layer(&mut app, "gradient.fill.create", json!({"from": START, "to": END}));
    assert_eq!(floating_offset(&app), None, "ordinary automation still drops the floating selection");
    assert_eq!(snapshot(&app), (before.0 + 2, before.1 + 1), "the move and gradient are separate History entries");
    let st = app.session.active().unwrap();
    assert_eq!(st.active_layer, Some(photocraft_doc::LayerId(fill)));
    assert_eq!(st.history.undo_label(), Some("New Gradient Fill Layer"));
}
