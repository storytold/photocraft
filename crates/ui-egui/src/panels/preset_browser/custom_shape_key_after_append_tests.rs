//! #30929: appending the default shapes, or defining a custom shape of the chosen shape's name, gives that name a second
//! shape. The Custom Shape tool keeps its shape: the options bar's Shape field still shows it and a drag still draws it.
//! Two shapes of one name can still be chosen separately, and a Shapes panel move or delete of the chosen shape behaves
//! as before.

use egui::vec2;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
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

/// Opens the picker's popup from the options bar's field, and the folders `groups` of its grid with the AccessKit Expand
/// request.
fn open_picker(h: &mut H, groups: &[String]) {
    // The popup is as tall as the window allows: a small one lists no more than the first folders.
    h.set_size(vec2(1200.0, 900.0));
    h.run_steps(2);
    let at = h.get_by_label("Shape").rect().center();
    h.event(egui::Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
    for group in groups {
        let (target_node, target_tree) = h.get_by_role_and_label(egui::accesskit::Role::Heading, group).accesskit_node().locate();
        h.event(egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Expand,
            target_node,
            target_tree,
            data: None,
        }));
        h.run_steps(3);
    }
}

/// Clicks the `n`th tile named `SHAPE` of the open picker, counted in the order the grid lists them.
fn click_tile(h: &mut H, n: usize) {
    let mut tiles: Vec<egui::Rect> = h.query_all_by_label(SHAPE).map(|node| node.rect()).collect();
    assert_eq!(tiles.len(), 2, "the open picker lists both {SHAPE} tiles: {tiles:?}");
    tiles.sort_by(|a, b| (a.min.y, a.min.x).partial_cmp(&(b.min.y, b.min.x)).unwrap());
    let at = tiles[n].center();
    h.event(egui::Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
}

/// A click on either tile of the two shapes of one name in the picker stores that row's own key, and the tool then
/// draws that shape.
#[test]
fn clicking_either_tile_of_two_shapes_of_one_name_stores_its_own_key() {
    let mut h = harness();
    h.state_mut().run("shape.presets.reset", json!({"append": true})).unwrap();
    h.run_steps(4);
    let found = places(h.state());
    assert_eq!(found.len(), 2, "the append adds a second {SHAPE}: {found:?}");
    let groups = all_groups(&h.state().session);
    let names = vec![groups[found[0].0].name.clone(), groups[found[1].0].name.clone()];
    assert!(names[0] != names[1], "the two shapes are in groups of different names: {names:?}");
    open_picker(&mut h, &names);
    // Each pick differs from the shape the field shows before it, as a pick must to be taken.
    for n in [1, 0, 1] {
        let k = key(h.state(), found[n]);
        assert!(k != SHAPE, "a shared name keys each shape by its group and position: {k}");
        click_tile(&mut h, n);
        assert_eq!(h.state().ui.presets_ui.custom_shape, k, "the click on tile {n} stores that row's key");
        // The open popup's grid is also named "Shape": the field is the node with a value.
        let shown = h.query_all_by_label("Shape").find_map(|node| node.value());
        assert_eq!(shown.as_deref(), Some(SHAPE), "the field shows the clicked shape");
        assert_eq!(chosen_at(h.state()), Some(found[n]), "the tool draws the {SHAPE} at {:?}", found[n]);
        // The field's text is the same for both tiles: the row the picker is bound to tells them apart.
        let groups = all_groups(&h.state().session);
        let bound = super::picker_shape_key(
            &groups,
            has_custom_shapes(&h.state().session),
            &h.state().ui.presets_ui.custom_shape,
            h.state().ui.presets_ui.custom_shape_path.as_ref(),
        );
        assert_eq!(bound, k, "the picker is bound to the row of tile {n}");
    }
}

/// A defined custom shape the tool has chosen stays the tool's when a library shape later gets its name (here a New
/// shape, which checks its name against the library only): the stored key names the shape by group and position.
#[test]
fn a_chosen_defined_shape_is_kept_when_a_library_shape_gets_its_name() {
    let mut h = harness();
    let app = h.state_mut();
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[10, 10], [90, 10], [50, 80]]}]}})).unwrap();
    app.run("edit.defineCustomShape", json!({"name": "Tent"})).unwrap();
    let ctx = egui::Context::default();
    apply(app, &ctx, SHAPES, &[], &[], vec![PresetEvent::select(PresetKey::Item("Tent".into()), craft::keymap::Mods::NONE)]);
    let stored = app.ui.presets_ui.custom_shape.clone();
    assert!(stored != "Tent", "a defined shape is keyed by its group and position: {stored}");
    let square = photocraft_doc::vector::Path::new(vec![photocraft_doc::vector::Subpath::polygon(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)])]);
    app.run("shape.presets.new", json!({"name": "Tent", "path": photocraft_engine::vector_cmds::path_json(&square)})).unwrap();
    h.run_steps(4);
    let app = h.state();
    assert_eq!(app.ui.presets_ui.custom_shape, stored, "the new shape changes no choice");
    assert_eq!(field(&h), "Tent", "the field still shows the chosen shape");
    assert_eq!(knots(&chosen_shape(app).unwrap().path), 3, "the tool still draws the defined triangle, not the library square");
    assert_eq!(draw(h.state_mut()).0, 3);
}

/// A drag with a defined custom shape the tool stores by group and position journals `shape.presets.place` by the bare
/// name while no other shape has it, so a recorded action does not depend on the shape's place in the list.
#[test]
fn a_drag_with_a_uniquely_named_defined_shape_journals_its_name_alone() {
    let mut h = harness();
    let app = h.state_mut();
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[10, 10], [90, 10], [50, 80]]}]}})).unwrap();
    app.run("edit.defineCustomShape", json!({"name": "Tent"})).unwrap();
    let ctx = egui::Context::default();
    apply(app, &ctx, SHAPES, &[], &[], vec![PresetEvent::select(PresetKey::Item("Tent".into()), craft::keymap::Mods::NONE)]);
    assert!(app.ui.presets_ui.custom_shape != "Tent", "the tool stores a defined shape by group and position");
    draw(app);
    let (_, params) = app.session.journal.iter().rev().find(|(id, _)| id == "shape.presets.place").cloned().expect("the drag is journaled");
    assert_eq!(params["preset"], "Tent");
    assert!(params.get("position").is_none() && params.get("group").is_none(), "the name alone names the shape: {params}");
}

/// The Shapes panel's Delete of a uniquely named defined shape, whose selection the panel stores by group and position,
/// journals `shape.presets.edit` by the bare name, so a recorded action does not depend on the shape's place in the list.
#[test]
fn the_footer_delete_of_a_uniquely_named_defined_shape_journals_its_name_alone() {
    let mut h = harness();
    let app = h.state_mut();
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[10, 10], [90, 10], [50, 80]]}]}})).unwrap();
    app.run("edit.defineCustomShape", json!({"name": "Tent"})).unwrap();
    let ctx = egui::Context::default();
    apply(app, &ctx, SHAPES, &[], &[], vec![PresetEvent::select(PresetKey::Item("Tent".into()), craft::keymap::Mods::NONE)]);
    assert!(app.ui.presets_ui.selected.get(SHAPES.id).is_some_and(|key| key != "Tent"), "the panel stores a defined shape by group and position");
    apply(app, &ctx, SHAPES, &[], &[], vec![PresetEvent::Footer(super::PresetFooterEvent::Delete)]);
    let (_, params) = app.session.journal.iter().rev().find(|(id, _)| id == "shape.presets.edit").cloned().expect("the delete is journaled");
    assert_eq!((params["action"].as_str(), params["preset"].as_str()), (Some("delete"), Some("Tent")), "{params}");
    assert!(params.get("position").is_none() && params.get("group").is_none(), "the name alone names the shape: {params}");
    assert!(all_groups(&app.session).iter().all(|g| g.items.iter().all(|s| s.name != "Tent")), "the delete removed the shape");
}

/// A choice stored by its bare name keeps naming the shape by its name once another shape has it: the drag and the footer
/// Delete send the name alone, as they did before, and not the group and position of the row the name resolves to.
#[test]
fn a_bare_name_choice_that_gains_a_duplicate_is_recorded_by_its_name() {
    let mut h = harness();
    h.state_mut().run("shape.presets.reset", json!({"append": true})).unwrap();
    let app = h.state_mut();
    assert_eq!(app.ui.presets_ui.custom_shape, SHAPE, "the choice is still the bare name");
    draw(app);
    let journaled = |app: &PhotocraftApp, id: &str| app.session.journal.iter().rev().find(|(i, _)| i == id).map(|(_, p)| p.clone()).expect("journaled");
    let place = journaled(app, "shape.presets.place");
    assert_eq!(place["preset"], SHAPE);
    assert!(place.get("position").is_none() && place.get("group").is_none(), "the name alone names the shape: {place}");
    let ctx = egui::Context::default();
    app.ui.presets_ui.selected.insert(SHAPES.id.into(), SHAPE.into());
    apply(app, &ctx, SHAPES, &[], &[], vec![PresetEvent::Footer(super::PresetFooterEvent::Delete)]);
    let delete = journaled(app, "shape.presets.edit");
    assert_eq!((delete["action"].as_str(), delete["preset"].as_str()), (Some("delete"), Some(SHAPE)), "{delete}");
    assert!(delete.get("position").is_none() && delete.get("group").is_none(), "the name alone names the shape: {delete}");
}

/// A defined shape the tool and the panel have chosen stays the chosen one when an action deletes an earlier defined shape
/// and defines another of its name: the stale position now holds the new shape, which is not taken for it.
#[test]
fn a_stale_position_that_holds_another_shape_of_the_name_is_not_the_chosen_shape() {
    let mut h = harness();
    let app = h.state_mut();
    let square = json!({"subpaths": [{"closed": true, "knots": [[0, 0], [100, 0], [100, 100], [0, 100]]}]});
    let triangle = json!({"subpaths": [{"closed": true, "knots": [[10, 10], [90, 10], [50, 80]]}]});
    app.run("path.set", json!({"name": "work", "path": square})).unwrap();
    app.run("edit.defineCustomShape", json!({"name": "A"})).unwrap();
    app.run("path.set", json!({"name": "work", "path": triangle})).unwrap();
    app.run("edit.defineCustomShape", json!({"name": "Tent"})).unwrap();
    let ctx = egui::Context::default();
    apply(app, &ctx, SHAPES, &[], &[], vec![PresetEvent::select(PresetKey::Item("Tent".into()), craft::keymap::Mods::NONE)]);
    // Engine-side edits no panel reconciles: the chosen Tent moves up a place, a square Tent takes its old place.
    app.run("shape.presets.edit", json!({"action": "delete", "preset": "A"})).unwrap();
    app.run("path.set", json!({"name": "work", "path": square})).unwrap();
    app.run("edit.defineCustomShape", json!({"name": "Tent"})).unwrap();
    assert_eq!(knots(&chosen_shape(app).unwrap().path), 3, "the tool still draws the triangle");
    assert_eq!(draw(app).0, 3);
    apply(app, &ctx, SHAPES, &[], &[], vec![PresetEvent::Footer(super::PresetFooterEvent::Delete)]);
    let left: Vec<usize> = all_groups(&app.session).iter().flat_map(|g| &g.items).filter(|s| s.name == "Tent").map(|s| knots(&s.path)).collect();
    assert_eq!(left, [4], "the footer's Delete deleted the triangle, not the new square");
}

/// A selected defined shape that an action deletes (here one of two "Tent"s) leaves the panel with no selection: the
/// stale position is not resolved to the other Tent, so the footer's Delete deletes nothing, also after an action defines
/// another Tent of another outline at the freed position.
#[test]
fn a_selection_whose_shape_an_action_deleted_is_cleared_not_moved_to_its_namesake() {
    let mut h = harness();
    let app = h.state_mut();
    let triangle = json!({"subpaths": [{"closed": true, "knots": [[10, 10], [90, 10], [50, 80]]}]});
    let square = json!({"subpaths": [{"closed": true, "knots": [[0, 0], [100, 0], [100, 100], [0, 100]]}]});
    let pentagon = json!({"subpaths": [{"closed": true, "knots": [[50, 0], [100, 40], [80, 100], [20, 100], [0, 40]]}]});
    for path in [&triangle, &square] {
        app.run("path.set", json!({"name": "work", "path": path})).unwrap();
        app.run("edit.defineCustomShape", json!({"name": "Tent"})).unwrap();
    }
    let ctx = egui::Context::default();
    let square_key = {
        let groups = all_groups(&app.session);
        shape_keys(&groups, has_custom_shapes(&app.session)).last().unwrap()[1].clone()
    };
    apply(app, &ctx, SHAPES, &[], &[], vec![PresetEvent::select(PresetKey::Item(square_key.clone()), craft::keymap::Mods::NONE)]);
    assert!(app.ui.presets_ui.selected_shape_path.is_some(), "the selection keeps the square's outline");
    let tents = |app: &PhotocraftApp| -> Vec<usize> {
        all_groups(&app.session).iter().flat_map(|g| &g.items).filter(|s| s.name == "Tent").map(|s| knots(&s.path)).collect()
    };
    app.run("shape.presets.edit", json!({"action": "delete", "preset": "Tent", "group": CUSTOM_GROUP, "position": 1})).unwrap();
    assert_eq!(tents(app), [3]);
    apply(app, &ctx, SHAPES, &[], &[], vec![PresetEvent::Footer(super::PresetFooterEvent::Delete)]);
    assert_eq!(tents(app), [3], "the footer's Delete does not delete the triangle, which was not selected");
    // Another Tent now holds the stale position: it is not the selected shape either.
    app.ui.presets_ui.selected.insert(SHAPES.id.into(), square_key);
    app.run("path.set", json!({"name": "work", "path": pentagon})).unwrap();
    app.run("edit.defineCustomShape", json!({"name": "Tent"})).unwrap();
    assert_eq!(tents(app), [3, 5]);
    apply(app, &ctx, SHAPES, &[], &[], vec![PresetEvent::Footer(super::PresetFooterEvent::Delete)]);
    assert_eq!(tents(app), [3, 5], "the footer's Delete does not delete the pentagon at the stale position");
}

/// A choice stored by its bare name and outline, whose shape is not the first of its name (two defined shapes share the
/// name, the first with another outline), is framed, previewed and also drawn and deleted as the shape with that outline:
/// the commands name it by group and position, as the engine takes a bare name for the first shape of the name.
#[test]
fn a_bare_name_choice_that_is_not_the_first_of_its_name_is_drawn_and_deleted_as_chosen() {
    let mut h = harness();
    let app = h.state_mut();
    let square = json!({"subpaths": [{"closed": true, "knots": [[0, 0], [100, 0], [100, 100], [0, 100]]}]});
    let triangle = json!({"subpaths": [{"closed": true, "knots": [[10, 10], [90, 10], [50, 80]]}]});
    for path in [&triangle, &square] {
        app.run("path.set", json!({"name": "work", "path": path})).unwrap();
        app.run("edit.defineCustomShape", json!({"name": "Tent"})).unwrap();
    }
    let groups = all_groups(&app.session);
    let outline = groups.last().and_then(|g| g.items.last()).map(|s| s.path.clone());
    assert_eq!(outline.as_ref().map(knots), Some(4), "the last Tent is the square");
    let ui = &mut app.ui.presets_ui;
    (ui.custom_shape, ui.custom_shape_path) = ("Tent".into(), outline.clone());
    ui.selected.insert(SHAPES.id.into(), "Tent".into());
    ui.selected_shape_path = outline;
    assert_eq!(knots(&chosen_shape(app).unwrap().path), 4, "the tool previews the square");
    assert_eq!(draw(app).0, 4, "a drag draws the square, not the first Tent");
    let ctx = egui::Context::default();
    apply(app, &ctx, SHAPES, &[], &[], vec![PresetEvent::Footer(super::PresetFooterEvent::Delete)]);
    let left: Vec<usize> = all_groups(&app.session).iter().flat_map(|g| &g.items).filter(|s| s.name == "Tent").map(|s| knots(&s.path)).collect();
    assert_eq!(left, [3], "the footer's Delete deleted the square, the shape the panel frames");
}

/// The Shapes panel's selection of a defined custom shape stays on it when a library shape gets its name.
#[test]
fn the_shapes_panel_selection_of_a_defined_shape_stays_on_it_when_a_library_shape_gets_its_name() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[10, 10], [90, 10], [50, 80]]}]}})).unwrap();
    app.run("edit.defineCustomShape", json!({"name": "Tent"})).unwrap();
    let ctx = egui::Context::default();
    apply(&mut app, &ctx, SHAPES, &[], &[], vec![PresetEvent::select(PresetKey::Item("Tent".into()), craft::keymap::Mods::NONE)]);
    let square = photocraft_doc::vector::Path::new(vec![photocraft_doc::vector::Subpath::polygon(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)])]);
    app.run("shape.presets.new", json!({"name": "Tent", "path": photocraft_engine::vector_cmds::path_json(&square)})).unwrap();
    let groups = all_groups(&app.session);
    let has_custom = has_custom_shapes(&app.session);
    let stored = app.ui.presets_ui.selected.get(SHAPES.id).cloned().unwrap();
    let (gi, ii) = super::shape_at(&groups, has_custom, &stored).unwrap();
    assert_eq!(gi, groups.len() - 1, "the selection is the defined Tent, not the library one");
    assert_eq!(knots(&groups[gi].items[ii].path), 3);
}

/// The Shapes panel's selected row after an append: the stored `Diamond` is a name two rows share now, so the panel
/// frames the first Diamond's row by that row's own key.
#[test]
fn the_shapes_panel_selection_stays_on_a_row_after_the_append() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.presets_ui.selected.insert(SHAPES.id.into(), SHAPE.into());
    app.run("shape.presets.reset", json!({"append": true})).unwrap();
    let found = places(&app);
    assert_eq!(found.len(), 2, "the append adds a second {SHAPE}: {found:?}");
    let groups = all_groups(&app.session);
    let names = vec![groups[found[0].0].name.clone(), groups[found[1].0].name.clone()];
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1200.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| super::shapes_panel(app, ui), app);
    h.run_steps(4);
    for group in &names {
        let (target_node, target_tree) = h.get_by_role_and_label(egui::accesskit::Role::ListBoxOption, group).accesskit_node().locate();
        h.event(egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Expand,
            target_node,
            target_tree,
            data: None,
        }));
        h.run_steps(3);
    }
    let tiles: Vec<_> = h.query_all_by_label(SHAPE).collect();
    assert_eq!(tiles.len(), 2, "the panel lists both {SHAPE} rows");
    let selected = tiles.iter().filter(|node| node.accesskit_node().is_selected() == Some(true)).count();
    assert_eq!(selected, 1, "one {SHAPE} row is framed as the selection");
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
