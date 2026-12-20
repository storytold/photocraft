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
fn editing_a_disabled_stack_preserves_the_individual_filter_switch() {
    let (mut app, layer) = app(8, "rgb");
    app.run("layer.smartFilter.setVisible", json!({"index": 0, "visible": false})).unwrap();
    app.run("layer.smartFilter.disableSmartFilters", json!({})).unwrap();
    let id = open(&mut app, layer, 0).unwrap();
    set(&mut app, id, "opacity", json!(25));
    confirm(&mut app, id);
    let stack = smart(&app, layer);
    assert!(!stack.filters_enabled && !stack.smart_filters[0].visible);
    assert!((stack.smart_filters[0].opacity - 0.25).abs() < f32::EPSILON);
}
