//! #30929: appending the default shapes, or defining a custom shape of the chosen shape's name, gives that name a second
//! shape. The Custom Shape tool keeps its shape: the options bar's Shape field still shows it and a drag still draws it.
//! Two shapes of one name can still be chosen separately, and a Shapes panel move or delete of the chosen shape behaves
//! as before.

use egui::vec2;
use egui_kittest::{Harness, kittest::Queryable};
use photocraft_engine::presets::shapes::{CUSTOM_GROUP, all_groups, has_custom_shapes};
use serde_json::json;

use super::{PresetEvent, PresetKey, SHAPES, apply, chosen_shape, finish_custom_shape, shape_keys, shape_picker};
use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const SHAPE: &str = "Diamond";

/// The options bar's Shape picker over an app with a document, the Custom Shape tool and `SHAPE` chosen by its key, as
/// a pick in the picker sets it while it is the only shape of that name.
fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = Tool::CustomShape;
    let (gi, ii) = places(&app)[0];
    app.ui.presets_ui.custom_shape = key(&app, (gi, ii));
    assert_eq!(app.ui.presets_ui.custom_shape, SHAPE, "a name only one shape has is its key");
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(600.0, 200.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| shape_picker(app, ui), app);
    h.run_steps(4);
    assert_eq!(field(&h), SHAPE, "the field shows the chosen shape before the append");
    h
}

/// Where the shapes named `SHAPE` are in `all_groups`, in list order.
fn places(app: &PhotocraftApp) -> Vec<(usize, usize)> {
    let groups = all_groups(&app.session);
    groups.iter().enumerate().flat_map(|(gi, g)| g.items.iter().enumerate().filter(|(_, s)| s.name == SHAPE).map(move |(ii, _)| (gi, ii))).collect()
}

/// The panel and picker key ([`shape_keys`]) of the shape at `at`.
fn key(app: &PhotocraftApp, (gi, ii): (usize, usize)) -> String {
    let groups = all_groups(&app.session);
    shape_keys(&groups, has_custom_shapes(&app.session))[gi][ii].clone()
}

/// The Shape field's value: the name of the shape it shows, or its placeholder.
fn field(h: &H) -> String {
    h.get_by_label("Shape").value().unwrap_or_default()
}

/// Where the shape the Custom Shape tool draws is, by its path and name among the shapes named `SHAPE`.
fn chosen_at(app: &PhotocraftApp) -> Option<(usize, usize)> {
    let chosen = chosen_shape(app)?;
    let groups = all_groups(&app.session);
    let has_custom = has_custom_shapes(&app.session);
    super::shape_at(&groups, has_custom, &app.ui.presets_ui.custom_shape).filter(|&(gi, ii)| groups[gi].items[ii].path == chosen.path)
}

fn knots(path: &photocraft_doc::Path) -> usize {
    path.subpaths.iter().map(|sp| sp.knots.len()).sum()
}

/// Drags the Custom Shape tool and returns the knot count of the shape layer it made, with the layer's name.
fn draw(app: &mut PhotocraftApp) -> (usize, String) {
    finish_custom_shape(app, [20.0, 20.0, 100.0, 100.0], true, json!(null), json!(null), None);
    assert!(!app.ui.status_error, "the drag draws: {}", app.ui.status);
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    match &layer.content {
        photocraft_doc::LayerContent::Shape(sh) => (knots(&sh.path), layer.name.clone()),
        other => panic!("not a shape layer: {other:?}"),
    }
}

#[test]
fn appending_the_default_shapes_keeps_the_chosen_shape() {
    let mut h = harness();
    h.state_mut().run("shape.presets.reset", json!({"append": true})).unwrap();
    h.run_steps(4);
    let app = h.state();
    let found = places(app);
    assert_eq!(found.len(), 2, "the append adds a second {SHAPE}: {found:?}");
    assert_eq!(field(&h), SHAPE, "the field still shows the chosen shape after the append");
    assert_eq!(chosen_at(h.state()), Some(found[0]), "the tool still draws the first {SHAPE}");
    let (n, name) = draw(h.state_mut());
    assert_eq!((n, name.as_str()), (4, "Diamond 1"), "a drag draws the diamond");
}

#[test]
fn defining_a_custom_shape_of_the_chosen_name_keeps_the_chosen_shape() {
    let mut h = harness();
    let app = h.state_mut();
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[10, 10], [90, 10], [50, 80]]}]}})).unwrap();
    app.run("edit.defineCustomShape", json!({"name": SHAPE})).unwrap();
    h.run_steps(4);
    let found = places(h.state());
    assert_eq!(found.len(), 2, "Define Custom Shape adds a second {SHAPE}: {found:?}");
    assert_eq!(all_groups(&h.state().session)[found[1].0].name, CUSTOM_GROUP);
    assert_eq!(field(&h), SHAPE, "the field still shows the chosen shape");
    assert_eq!(chosen_at(h.state()), Some(found[0]), "the tool still draws the library {SHAPE}");
    assert_eq!(draw(h.state_mut()).0, 4, "a drag draws the diamond, not the triangle defined with its name");
}

#[test]
fn two_shapes_of_one_name_are_still_chosen_separately() {
    let mut h = harness();
    h.state_mut().run("shape.presets.reset", json!({"append": true})).unwrap();
    let found = places(h.state());
    for at in [found[1], found[0], found[1]] {
        let k = key(h.state(), at);
        assert!(k != SHAPE, "a shared name keys each shape by its group and position: {k}");
        h.state_mut().ui.presets_ui.custom_shape = k.clone();
        h.run_steps(4);
        assert_eq!(h.state().ui.presets_ui.custom_shape, k, "showing the field changes no choice");
        assert_eq!(field(&h), SHAPE);
        assert_eq!(chosen_at(h.state()), Some(at), "the tool draws the {SHAPE} at {at:?}");
    }
}

/// A Shapes panel move of the chosen shape into the appended group keeps the tool on it, as before.
#[test]
fn moving_the_chosen_shape_after_the_append_keeps_it_chosen() {
    let mut h = harness();
    h.state_mut().run("shape.presets.reset", json!({"append": true})).unwrap();
    let found = places(h.state());
    let to = all_groups(&h.state().session)[found[1].0].name.clone();
    let first = key(h.state(), found[0]);
    let ctx = egui::Context::default();
    apply(h.state_mut(), &ctx, SHAPES, &[], &[], vec![PresetEvent::move_to(PresetKey::Item(first), PresetKey::Group(to))]);
    h.run_steps(4);
    let app = h.state();
    let groups = all_groups(&app.session);
    let (gi, ii) = (found[1].0, groups[found[1].0].items.len() - 1);
    assert_eq!(groups[gi].items[ii].name, SHAPE, "the move put the first {SHAPE} at the end of the appended group");
    assert_eq!(app.ui.presets_ui.custom_shape, key(app, (gi, ii)), "the tool follows the moved shape");
    assert_eq!(chosen_at(app), Some((gi, ii)));
    assert_eq!(field(&h), SHAPE);
}

/// A Shapes panel delete of the chosen shape leaves the tool on its default shape, as before.
#[test]
fn deleting_the_chosen_shape_after_the_append_clears_the_choice() {
    let mut h = harness();
    h.state_mut().run("shape.presets.reset", json!({"append": true})).unwrap();
    let found = places(h.state());
    let first = key(h.state(), found[0]);
    let ctx = egui::Context::default();
    apply(h.state_mut(), &ctx, SHAPES, &[], &[], vec![PresetEvent::Delete(PresetKey::Item(first))]);
    h.run_steps(4);
    assert_eq!(places(h.state()).len(), 1, "one {SHAPE} is left");
    assert_eq!(h.state().ui.presets_ui.custom_shape, "", "the tool's choice is cleared");
    assert_eq!(h.state().ui.presets_ui.shape(), "Heart");
}
