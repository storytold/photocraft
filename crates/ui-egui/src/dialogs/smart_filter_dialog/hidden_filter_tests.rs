use std::sync::Arc;

use super::tests::{app, cancel, confirm, pass, set, smart};
use super::*;

#[test]
fn hidden_filter_previews_without_mutating_and_ok_is_one_reversible_edit() {
    let (mut app, layer) = app(8, "rgb");
    app.run("filter.other.offset", json!({"horizontal": 8, "undefinedAreas": "transparent"})).unwrap();
    app.run("layer.smartFilter.setVisible", json!({"index": 2, "visible": false})).unwrap();
    let before = app.session.active().unwrap().doc.clone();
    let steps = app.session.active().unwrap().history.past_len();
    let original = smart(&app, layer).smart_filters.clone();
    let id = open(&mut app, layer, 2).unwrap();
    set(&mut app, id, "opacity", json!(50));
    pass(&mut app);
    let ctx = app.ctx().clone();
    let idx = app.session.active_index().unwrap();
    assert!(crate::canvas::ensure_filter_preview(&mut app, idx, &ctx).is_some());
    let preview = app.filter_preview.as_ref().unwrap().result.clone().unwrap();
    let LayerContent::Smart(shown) = &preview.layer(layer).unwrap().content else { panic!("expected a Smart Object") };
    assert!(shown.smart_filters[2].visible);
    assert!((shown.smart_filters[2].opacity - 0.5).abs() < f32::EPSILON);
    assert!(!smart(&app, layer).smart_filters[2].visible);
    let pixels = shown.cache.as_ref().unwrap().read_region(before.bounds());
    assert_ne!(pixels, smart(&app, layer).cache.as_ref().unwrap().read_region(before.bounds()));
    cancel(&mut app, id);
    pass(&mut app);
    assert!(Arc::ptr_eq(&before, &app.session.active().unwrap().doc));
    assert_eq!(app.session.active().unwrap().history.past_len(), steps);

    let id = open(&mut app, layer, 2).unwrap();
    set(&mut app, id, "opacity", json!(50));
    confirm(&mut app, id);
    let history = &app.session.active().unwrap().history;
    assert_eq!(history.past_len(), steps + 1);
    assert_eq!(history.undo_label(), Some("Edit Filter Blending Options( Offset )"));
    let edited = smart(&app, layer);
    assert!(edited.smart_filters[2].visible);
    assert_eq!(edited.cache.as_ref().unwrap().read_region(before.bounds()), pixels);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(smart(&app, layer).smart_filters, original);
}

#[test]
fn a_hidden_imported_filter_keeps_its_blending_edit_without_becoming_visible() {
    let (mut app, layer) = app(8, "rgb");
    app.run("layer.smartFilter.setVisible", json!({"index": 0, "visible": false})).unwrap();
    let doc = Arc::make_mut(app.session.active_mut().unwrap().doc_mut());
    let LayerContent::Smart(sm) = &mut doc.layer_mut(layer).unwrap().content else { panic!("expected a Smart Object") };
    let filter = &mut sm.smart_filters[0];
    filter.command = photocraft_engine::smart_cmds::UNSUPPORTED_FILTER.into();
    filter.params = json!({"name": "Imported Filter"});
    let mut expected = filter.clone();
    expected.opacity = 0.25;

    let id = open(&mut app, layer, 0).unwrap();
    set(&mut app, id, "opacity", json!(25));
    pass(&mut app);
    let ctx = app.ctx().clone();
    let idx = app.session.active_index().unwrap();
    assert!(crate::canvas::ensure_filter_preview(&mut app, idx, &ctx).is_some());
    let preview = app.filter_preview.as_ref().unwrap().result.as_ref().unwrap();
    let LayerContent::Smart(shown) = &preview.layer(layer).unwrap().content else { panic!("expected a Smart Object") };
    assert_eq!(shown.smart_filters[0], expected);
    confirm(&mut app, id);
    assert_eq!(smart(&app, layer).smart_filters[0], expected);
}

#[test]
fn editing_a_disabled_stack_preserves_the_individual_filter_switch() {
    let (mut app, layer) = app(8, "rgb");
    app.run("layer.smartFilter.setVisible", json!({"index": 0, "visible": false})).unwrap();
    app.run("layer.smartFilter.disableSmartFilters", json!({"enabled": false})).unwrap();
    let id = open(&mut app, layer, 0).unwrap();
    set(&mut app, id, "opacity", json!(25));
    pass(&mut app);
    let ctx = app.ctx().clone();
    let idx = app.session.active_index().unwrap();
    assert!(crate::canvas::ensure_filter_preview(&mut app, idx, &ctx).is_some());
    let preview = app.filter_preview.as_ref().unwrap().result.as_ref().unwrap();
    let LayerContent::Smart(shown) = &preview.layer(layer).unwrap().content else { panic!("expected a Smart Object") };
    assert!(!shown.filters_enabled && !shown.smart_filters[0].visible);
    assert!((shown.smart_filters[0].opacity - 0.25).abs() < f32::EPSILON);

    confirm(&mut app, id);
    let stack = smart(&app, layer);
    assert!(!stack.filters_enabled && !stack.smart_filters[0].visible);
    assert!((stack.smart_filters[0].opacity - 0.25).abs() < f32::EPSILON);

    app.run("layer.smartFilter.disableSmartFilters", json!({"enabled": true})).unwrap();
    let enabled = smart(&app, layer);
    assert!(enabled.filters_enabled);
    assert!(!enabled.smart_filters[0].visible);
    assert!((enabled.smart_filters[0].opacity - 0.25).abs() < f32::EPSILON);
}

#[test]
fn explicit_visibility_dispatches_without_opening_blending_options() {
    let (mut app, layer) = app(8, "rgb");
    app.run("layer.smartFilter.setVisible", json!({"index": 1, "visible": false})).unwrap();
    let steps = app.session.active().unwrap().history.past_len();
    let ctx = app.ctx().clone();
    let filter = json!({"layer": layer.0, "index": 1});

    let mut direct = filter.clone();
    direct["showFilter"] = json!(true);
    let reply = crate::menus::invoke(&mut app, &ctx, COMMAND, direct).unwrap();
    assert!(reply.get("dialog").is_none());
    assert!(smart(&app, layer).smart_filters[1].visible);
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1);

    app.run("edit.undo", json!({})).unwrap();
    assert!(!smart(&app, layer).smart_filters[1].visible);
    let explicit_false = json!({"layer": layer.0, "index": 1, "showFilter": false});
    for params in [filter, explicit_false] {
        let reply = crate::menus::invoke(&mut app, &ctx, COMMAND, params).unwrap();
        assert!(reply["dialog"].is_string());
        assert!(!smart(&app, layer).smart_filters[1].visible);
        assert_eq!(app.session.active().unwrap().history.past_len(), steps);
        let id = super::tests::newest(&app);
        cancel(&mut app, id);
        pass(&mut app);
    }
}
