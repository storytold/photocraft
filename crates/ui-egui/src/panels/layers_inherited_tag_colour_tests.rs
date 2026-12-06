//! An untagged Layers row draws in its nearest tagged ancestor group's colour (#18280).

use craft::layers::ui::tree::LayerTree;
use photocraft_doc::LabelColor;
use photocraft_engine::Session;
use serde_json::json;

use crate::PhotocraftApp;
use crate::panels::layers_tree::{PhotoLayers, ui_label};

fn setup() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
    app
}

fn drawn_label(app: &PhotocraftApp, id: photocraft_doc::LayerId) -> Option<craft::theme::LabelColor> {
    let st = app.session.active().unwrap();
    let tree = PhotoLayers::new(app, st, &Default::default(), false, None);
    tree.info(&id).label
}

fn set_group_label_only(app: &mut PhotocraftApp, id: photocraft_doc::LayerId, color: LabelColor) {
    app.session
        .edit("tag group only", |doc, _| {
            doc.layer_mut(id).unwrap().label = color;
            Ok(())
        })
        .unwrap();
}

#[test]
fn an_untagged_child_draws_its_nearest_tagged_ancestor_colour() {
    let mut app = setup();
    // New Group with a colour tags only the group itself (#18279); a layer made inside stays none.
    app.run("layer.new.group", json!({"name": "Outer", "color": "red"})).unwrap();
    let outer = app.session.active().and_then(|st| st.active_layer).unwrap();
    app.run("layer.new.layer", json!({"name": "Inner"})).unwrap();
    let inner = app.session.active().and_then(|st| st.active_layer).unwrap();
    assert_eq!(app.session.active().unwrap().doc.layer(inner).unwrap().label, LabelColor::None);
    assert_eq!(app.session.active().unwrap().doc.layer(outer).unwrap().label, LabelColor::Red);
    assert_eq!(drawn_label(&app, inner), ui_label(LabelColor::Red));
    assert_eq!(drawn_label(&app, outer), ui_label(LabelColor::Red));
}

#[test]
fn a_row_with_its_own_tag_keeps_it_inside_a_differently_tagged_group() {
    let mut app = setup();
    app.run("layer.new.group", json!({"name": "G"})).unwrap();
    let group = app.session.active().and_then(|st| st.active_layer).unwrap();
    set_group_label_only(&mut app, group, LabelColor::Red);
    app.run("layer.new.layer", json!({"name": "Ink"})).unwrap();
    let ink = app.session.active().and_then(|st| st.active_layer).unwrap();
    app.run("layer.setLabelColor", json!({"layer": ink.0, "color": "blue"})).unwrap();
    assert_eq!(drawn_label(&app, ink), ui_label(LabelColor::Blue));
}

#[test]
fn with_no_tagged_ancestor_an_untagged_row_stays_uncoloured() {
    let mut app = setup();
    app.run("layer.new.layer", json!({"name": "Ink"})).unwrap();
    let ink = app.session.active().and_then(|st| st.active_layer).unwrap();
    app.run("layer.groupLayers", json!({"name": "G"})).unwrap();
    assert_eq!(drawn_label(&app, ink), None);
}

#[test]
fn the_colour_filter_lists_only_layers_with_that_tag_not_rows_drawn_in_it() {
    use craft::layers::ui::filter::{FilterBy, LayerFilter};
    let mut app = setup();
    app.run("layer.new.group", json!({"name": "Outer", "color": "red"})).unwrap();
    let outer = app.session.active().and_then(|st| st.active_layer).unwrap();
    app.run("layer.new.layer", json!({"name": "Inner"})).unwrap();
    let inner = app.session.active().and_then(|st| st.active_layer).unwrap();
    let mut filter = LayerFilter::default();
    filter.by = FilterBy::Color;
    filter.color = ui_label(LabelColor::Red);
    let st = app.session.active().unwrap();
    let tree = PhotoLayers::new(&app, st, &filter, false, None);
    assert_eq!(drawn_label(&app, inner), ui_label(LabelColor::Red), "the row is drawn in the group's colour");
    assert!(tree.listed(&outer, &filter), "the tagged group is listed");
    assert!(!tree.listed(&inner, &filter), "an untagged row drawn in red is not listed as red");
    filter.color = None;
    let tree = PhotoLayers::new(&app, st, &filter, false, None);
    assert!(tree.listed(&inner, &filter), "the None filter still lists the untagged row");
}
