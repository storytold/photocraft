//! #14291: two custom shapes can share a name, so the Shapes panel and the Shape picker key each shape on its own:
//! renaming, deleting and placing one of two "TriS" from the panel or the Custom Shape tool changes or uses only that
//! one. A name no other shape has stays the key, as before.

use photocraft_doc::{LayerContent, LayerId};
use photocraft_engine::presets::shapes::{CUSTOM_GROUP, all_groups};
use serde_json::json;

use super::{Act, PresetEvent, PresetFooterEvent, PresetKey, SHAPES, act, apply, finish_custom_shape, shape_keys, shape_place, shape_ref};
use crate::PhotocraftApp;

/// An app with two custom shapes named "TriS": a triangle, then a square.
fn app() -> Box<PhotocraftApp> {
    app_named("TriS", "TriS")
}

/// An app with two custom shapes: a triangle named `triangle`, then a square named `square`.
fn app_named(triangle: &str, square: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    for (name, knots) in [(triangle, json!([[10, 10], [90, 10], [50, 80]])), (square, json!([[100, 100], [200, 100], [200, 200], [100, 200]]))] {
        app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
        app.run("edit.defineCustomShape", json!({"name": name})).unwrap();
    }
    app
}

/// The panel keys of the custom group.
fn custom_keys(app: &PhotocraftApp) -> Vec<String> {
    let groups = all_groups(&app.session);
    let at = groups.iter().position(|g| g.name == CUSTOM_GROUP).unwrap();
    shape_keys(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session)).swap_remove(at)
}

fn knots(path: &photocraft_doc::Path) -> usize {
    path.subpaths.iter().map(|sp| sp.knots.len()).sum()
}

fn library(app: &PhotocraftApp) -> Vec<(String, usize)> {
    photocraft_engine::edit_menu_cmds::custom_shapes(&app.session).iter().map(|c| (c.name.clone(), knots(&c.path))).collect()
}

/// Runs what the Shapes panel does for `event`.
fn perform(app: &mut PhotocraftApp, event: PresetEvent<PresetKey>) {
    let Some(Act::Run(command, params)) = act(SHAPES, &event, &[], None) else { panic!("{event:?} runs no command") };
    app.run(&command, params).unwrap();
}

fn active_layer(app: &PhotocraftApp) -> photocraft_doc::LayerId {
    app.session.active().unwrap().active_layer.unwrap()
}

fn active_shape_knots(app: &PhotocraftApp) -> usize {
    let st = app.session.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        LayerContent::Shape(sh) => knots(&sh.path),
        other => panic!("not a shape layer: {other:?}"),
    }
}

#[test]
fn shapes_of_one_name_get_their_own_keys() {
    let app = app();
    let keys = custom_keys(&app);
    assert_eq!(keys.len(), 2);
    assert_ne!(keys[0], keys[1]);
    assert_eq!(shape_ref(&keys[1], true), json!({"preset": "TriS", "group": CUSTOM_GROUP, "position": 1}));
    // A unique name is still its own key.
    let groups = all_groups(&app.session);
    let heart = shape_keys(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session)).into_iter().flatten().find(|k| k == "Heart");
    assert_eq!(heart.as_deref(), Some("Heart"));
    assert_eq!(shape_ref("Heart", true), json!({"preset": "Heart"}));
}

#[test]
fn renaming_the_second_renames_only_it() {
    let mut app = app();
    let second = custom_keys(&app)[1].clone();
    perform(&mut app, PresetEvent::rename(PresetKey::Item(second), "Square"));
    assert_eq!(library(&app), [("TriS".to_string(), 3), ("Square".to_string(), 4)]);
}

#[test]
fn deleting_the_second_deletes_only_it() {
    let mut app = app();
    let second = custom_keys(&app)[1].clone();
    perform(&mut app, PresetEvent::Delete(PresetKey::Item(second)));
    assert_eq!(library(&app), [("TriS".to_string(), 3)]);
}

#[test]
fn placing_the_second_places_it() {
    let mut app = app();
    let second = custom_keys(&app)[1].clone();
    let r = app.run("shape.presets.place", shape_place(&app, &second, None)).unwrap();
    assert!(r["layer"].as_u64().map(LayerId).is_some());
    assert_eq!(active_shape_knots(&app), 4, "the panel places the square");
    // The Custom Shape tool draws the shape the panel or picker chose.
    let placed = active_layer(&app);
    app.ui.presets_ui.custom_shape = second;
    finish_custom_shape(&mut app, [20.0, 20.0, 100.0, 100.0], true, json!(null), json!(null), None);
    assert_ne!(active_layer(&app), placed, "the tool draws a new layer");
    assert_eq!(active_shape_knots(&app), 4, "the tool draws the square");
    let square = active_layer(&app);
    app.ui.presets_ui.custom_shape = custom_keys(&app)[0].clone();
    finish_custom_shape(&mut app, [20.0, 20.0, 100.0, 100.0], true, json!(null), json!(null), None);
    assert_ne!(active_layer(&app), square, "the first draws a layer of its own");
    assert_eq!(active_shape_knots(&app), 3, "and the triangle for the first");
}

/// A key whose position went stale (the other "TriS" was deleted) draws the shape of that name.
#[test]
fn a_stale_key_falls_back_to_the_name() {
    let mut app = app();
    let [first, second] = <[String; 2]>::try_from(custom_keys(&app)).unwrap();
    perform(&mut app, PresetEvent::Delete(PresetKey::Item(first)));
    app.ui.presets_ui.custom_shape = second;
    finish_custom_shape(&mut app, [20.0, 20.0, 100.0, 100.0], true, json!(null), json!(null), None);
    assert_eq!(active_shape_knots(&app), 4);
    assert!(!app.ui.status_error, "no error left behind: {}", app.ui.status);
}

/// Renaming the selected second "TriS" keeps it selected by its own key, also when the new name is another shape's:
/// the footer's Delete then deletes it, not the first "TriS".
#[test]
fn a_renamed_selection_keeps_its_shape() {
    let mut app = app();
    let ctx = egui::Context::default();
    let panel = |app: &mut PhotocraftApp, event| apply(app, &ctx, SHAPES, &[], &[], vec![event]);
    let second = custom_keys(&app)[1].clone();
    app.ui.presets_ui.selected.insert(SHAPES.id.into(), second.clone());
    panel(&mut app, PresetEvent::rename(PresetKey::Item(second.clone()), "TriS"));
    assert_eq!(app.ui.presets_ui.selected.get(SHAPES.id), Some(&second), "renamed to its own name");
    panel(&mut app, PresetEvent::rename(PresetKey::Item(second.clone()), "Square"));
    // A defined shape's key has its group and position also while its name is unique (#30929).
    assert_eq!(app.ui.presets_ui.selected.get(SHAPES.id), Some(&super::positioned_key("Square", CUSTOM_GROUP, 1)), "a defined shape keeps its position");
    panel(&mut app, PresetEvent::rename(PresetKey::Item("Square".into()), "TriS"));
    assert_eq!(app.ui.presets_ui.selected.get(SHAPES.id), Some(&second), "a shared name keys it by its position");
    panel(&mut app, PresetEvent::Footer(PresetFooterEvent::Delete));
    assert_eq!(library(&app), [("TriS".to_string(), 3)], "Delete deletes the renamed square");
}

/// Renaming another shape to the selected shape's name keys both by position, and the selection and the Custom Shape
/// tool stay on the selected shape: the tool draws it and the footer's Delete deletes it, not the renamed one.
#[test]
fn renaming_another_shape_to_the_selected_name_keeps_the_selection() {
    let mut app = app_named("A", "B");
    let ctx = egui::Context::default();
    app.ui.presets_ui.selected.insert(SHAPES.id.into(), "B".into());
    app.ui.presets_ui.custom_shape = "B".into();
    apply(&mut app, &ctx, SHAPES, &[], &[], vec![PresetEvent::rename(PresetKey::Item("A".into()), "B")]);
    let square = custom_keys(&app)[1].clone();
    assert_ne!(square, "B", "a shared name is keyed by position");
    assert_eq!(app.ui.presets_ui.selected.get(SHAPES.id), Some(&square), "the selection stays on the square");
    assert_eq!(app.ui.presets_ui.custom_shape, square, "the tool keeps the square");
    finish_custom_shape(&mut app, [20.0, 20.0, 100.0, 100.0], true, json!(null), json!(null), None);
    assert_eq!(active_shape_knots(&app), 4, "the tool draws the square");
    apply(&mut app, &ctx, SHAPES, &[], &[], vec![PresetEvent::Footer(PresetFooterEvent::Delete)]);
    assert_eq!(library(&app), [("B".to_string(), 3)], "Delete deletes the square");
}

/// Renaming one of two "TriS" away gives the other back its name as its key, and the selection and the Custom Shape
/// tool on it follow, so the panel still shows it selected.
#[test]
fn renaming_a_duplicate_away_gives_the_selection_its_name_back() {
    let mut app = app();
    let ctx = egui::Context::default();
    let [first, second] = <[String; 2]>::try_from(custom_keys(&app)).unwrap();
    app.ui.presets_ui.selected.insert(SHAPES.id.into(), second.clone());
    app.ui.presets_ui.custom_shape = second;
    apply(&mut app, &ctx, SHAPES, &[], &[], vec![PresetEvent::rename(PresetKey::Item(first), "Tri")]);
    assert_eq!(custom_keys(&app), ["Tri", "TriS"]);
    // The selection and the tool keep a defined shape by its group and position also while its name is unique (#30929).
    let square = super::positioned_key("TriS", CUSTOM_GROUP, 1);
    assert_eq!(app.ui.presets_ui.selected.get(SHAPES.id), Some(&square), "the selection is the square");
    assert_eq!(app.ui.presets_ui.custom_shape, square, "the tool's shape is the square");
}

/// Renaming the group of a selected shape whose name a custom shape shares keeps the selection and the tool on it under
/// the group's new name.
#[test]
fn renaming_the_group_of_a_shared_name_keeps_the_selection() {
    let mut app = app_named("Heart", "B");
    let ctx = egui::Context::default();
    let groups = all_groups(&app.session);
    let (gi, ii) = groups.iter().enumerate().find_map(|(gi, g)| Some((gi, g.items.iter().position(|s| s.name == "Heart")?))).unwrap();
    let group = groups[gi].name.clone();
    let heart = shape_keys(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session))[gi][ii].clone();
    assert_ne!(heart, "Heart", "the preset Heart shares its name with the custom one");
    app.ui.presets_ui.selected.insert(SHAPES.id.into(), heart.clone());
    app.ui.presets_ui.custom_shape = heart;
    apply(&mut app, &ctx, SHAPES, &[], &[], vec![PresetEvent::rename(PresetKey::Group(group), "Mine")]);
    let groups = all_groups(&app.session);
    assert_eq!(groups[gi].name, "Mine");
    let heart = shape_keys(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session))[gi][ii].clone();
    assert_eq!(app.ui.presets_ui.selected.get(SHAPES.id), Some(&heart));
    assert_eq!(app.ui.presets_ui.custom_shape, heart);
}

/// A Custom Shape tool drag with a path operation adds the chosen one of two "TriS" to the active shape layer.
#[test]
fn a_drag_with_a_path_operation_adds_the_chosen_shape() {
    use crate::tools::vector_ui::shapes::{finish_drag, kind_of};
    use craft::draw::geometry::ShapeGeometry;
    let mut app = app();
    app.ui.tool = crate::Tool::CustomShape;
    let second = custom_keys(&app)[1].clone();
    app.run("shape.presets.place", shape_place(&app, &second, None)).unwrap();
    let (layer, layers) = (active_layer(&app), app.session.active().unwrap().doc.walk().len());
    app.ui.presets_ui.custom_shape = second;
    app.ui.tool_options.shape_path_op = "combine".into();
    let geometry = ShapeGeometry::Custom { rect: craft::behavior::kurbo::Rect::new(20.0, 20.0, 120.0, 120.0), keep_proportions: true };
    finish_drag(&mut app, kind_of(crate::Tool::CustomShape), &geometry, craft::keymap::Mods::default());
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert_eq!(app.session.active().unwrap().doc.walk().len(), layers, "no new layer");
    assert_eq!(active_layer(&app), layer);
    assert_eq!(active_shape_knots(&app), 8, "the square joins the square");
}

/// An app with three custom shapes named "TriS": a triangle, a square, then a pentagon.
fn app_three() -> Box<PhotocraftApp> {
    let mut app = app();
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[10, 10], [90, 10], [120, 60], [50, 100], [0, 60]]}]}}))
        .unwrap();
    app.run("edit.defineCustomShape", json!({"name": "TriS"})).unwrap();
    app
}

/// Deleting the first of three "TriS" keeps the Custom Shape tool on the shape it chose: the second (the square) and
/// the third (the pentagon) move up one place, and the tool still draws each, not the shape now at its old place.
#[test]
fn deleting_an_earlier_shape_keeps_the_tool_on_its_shape() {
    let ctx = egui::Context::default();
    for (chosen, knots) in [(1, 4), (2, 5)] {
        let mut app = app_three();
        let keys = custom_keys(&app);
        app.ui.presets_ui.custom_shape = keys[chosen].clone();
        apply(&mut app, &ctx, SHAPES, &[], &[], vec![PresetEvent::Delete(PresetKey::Item(keys[0].clone()))]);
        assert_eq!(library(&app), [("TriS".to_string(), 4), ("TriS".to_string(), 5)]);
        assert_eq!(app.ui.presets_ui.custom_shape, custom_keys(&app)[chosen - 1], "shape {chosen} moved up");
        finish_custom_shape(&mut app, [20.0, 20.0, 100.0, 100.0], true, json!(null), json!(null), None);
        assert!(!app.ui.status_error, "{}", app.ui.status);
        assert_eq!(active_shape_knots(&app), knots, "the tool draws shape {chosen}");
    }
}

/// Deleting the Custom Shape tool's shape (here with the footer's Delete on the selection) leaves the tool on none of
/// the remaining "TriS": it goes back to its default shape.
#[test]
fn deleting_the_tools_shape_clears_the_tools_choice() {
    let mut app = app_three();
    let ctx = egui::Context::default();
    let keys = custom_keys(&app);
    app.ui.presets_ui.selected.insert(SHAPES.id.into(), keys[1].clone());
    app.ui.presets_ui.custom_shape = keys[1].clone();
    apply(&mut app, &ctx, SHAPES, &[], &[], vec![PresetEvent::Footer(PresetFooterEvent::Delete)]);
    assert_eq!(library(&app), [("TriS".to_string(), 3), ("TriS".to_string(), 5)]);
    assert!(app.ui.presets_ui.custom_shape.is_empty(), "cleared, not {:?}", app.ui.presets_ui.custom_shape);
    assert_eq!(app.ui.presets_ui.selected.get(SHAPES.id), None);
}

/// Two shapes of one name and size of path but different outlines get different thumbnails under the same panel key
/// (a delete moves a shape onto another's key).
#[test]
fn a_thumbnail_key_tells_outlines_apart() {
    let app = app_three();
    let shapes: Vec<_> = all_groups(&app.session).into_iter().find(|g| g.name == CUSTOM_GROUP).unwrap().items;
    let (mut a, mut b) = (shapes[1].clone(), shapes[1].clone());
    b.path.subpaths[0].knots[0].anchor.x += 1.0;
    assert_ne!(super::shape_key("TriS", &a), super::shape_key("TriS", &b));
    a.path = b.path.clone();
    assert_eq!(super::shape_key("TriS", &a), super::shape_key("TriS", &b), "the same outline shares its picture");
}

/// A shape name or group name holding the key separator round-trips: a custom shape literally named like another
/// shape's key names itself, not that shape.
#[test]
fn a_name_like_a_key_names_its_own_shape() {
    use photocraft_engine::presets::Group;
    use photocraft_engine::presets::shapes::ShapePreset;
    let mut app = app();
    let groups = all_groups(&app.session);
    let (gi, ii) = groups.iter().enumerate().find_map(|(gi, g)| Some((gi, g.items.iter().position(|s| s.name == "Heart")?))).unwrap();
    let literal = format!("Heart\u{1f}{}\u{1f}{ii}", groups[gi].name);
    app.run("edit.defineCustomShape", json!({"name": literal})).unwrap();
    let groups = all_groups(&app.session);
    let at = groups.iter().position(|g| g.name == CUSTOM_GROUP).unwrap();
    let key = shape_keys(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session))[at].last().unwrap().clone();
    assert_eq!(super::shape_name(&key), literal);
    assert_eq!(super::shape_at(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session), &key), Some((at, groups[at].items.len() - 1)));
    // Shared names in groups whose names hold the separator, or the escape, round-trip too.
    let shape = |name: &str| ShapePreset { name: name.into(), ..groups[at].items[0].clone() };
    let odd = [
        Group { name: "a\u{1f}b".into(), items: vec![shape("x\u{1f}y"), shape("x\u{1f}y")], subgroups: Vec::new() },
        Group { name: "c\u{1e}\u{1f}".into(), items: vec![shape("\u{1e}"), shape("\u{1e}")], subgroups: Vec::new() },
    ];
    for (gi, keys) in shape_keys(&odd, false).iter().enumerate() {
        for (ii, key) in keys.iter().enumerate() {
            assert_eq!(super::shape_at(&odd, false, key), Some((gi, ii)), "{key:?}");
            let r = shape_ref(key, true);
            assert_eq!((r["preset"].as_str(), r["group"].as_str()), (Some(odd[gi].items[ii].name.as_str()), Some(odd[gi].name.as_str())));
        }
    }
}

/// Deleting the group of the Custom Shape tool's shape clears the tool's choice, also when another group has a shape of
/// that name (the custom "Heart" here): the tool does not move to that shape, and the panel's selection there is
/// cleared. A shape in a later group stays chosen and selected.
#[test]
fn deleting_the_tools_group_clears_the_tools_choice() {
    let mut app = app_named("Heart", "B");
    let ctx = egui::Context::default();
    let groups = all_groups(&app.session);
    let (gi, ii) = groups.iter().enumerate().find_map(|(gi, g)| Some((gi, g.items.iter().position(|s| s.name == "Heart")?))).unwrap();
    let group = groups[gi].name.clone();
    app.ui.presets_ui.custom_shape = shape_keys(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session))[gi][ii].clone();
    app.ui
        .presets_ui
        .selected
        .insert(SHAPES.id.into(), shape_keys(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session))[gi][ii].clone());
    apply(&mut app, &ctx, SHAPES, &[], &[], vec![PresetEvent::Delete(PresetKey::Group(group.clone()))]);
    assert!(all_groups(&app.session).iter().all(|g| g.name != group), "the group is gone");
    assert!(app.ui.presets_ui.custom_shape.is_empty(), "cleared, not {:?}", app.ui.presets_ui.custom_shape);
    assert_eq!(app.ui.presets_ui.selected.get(SHAPES.id), None, "the selection in the deleted group is cleared");
    // The custom "B", in the last group, stays chosen across another group's delete.
    let mut app = app_named("Heart", "B");
    app.ui.presets_ui.custom_shape = "B".into();
    app.ui.presets_ui.selected.insert(SHAPES.id.into(), "B".into());
    apply(&mut app, &ctx, SHAPES, &[], &[], vec![PresetEvent::Delete(PresetKey::Group(group))]);
    // The tool's and the selection's key for a defined shape has its group and position also while its name is unique
    // (#30929).
    let kept = super::positioned_key("B", CUSTOM_GROUP, 1);
    assert_eq!(app.ui.presets_ui.custom_shape, kept);
    assert_eq!(app.ui.presets_ui.selected.get(SHAPES.id), Some(&kept), "a selection in another group stays");
}

/// With a custom "Heart", the built-in Heart is keyed by its group and position too, and the panel's Rename and Delete
/// reach either row: each changes only its own shape.
#[test]
fn both_hearts_rename_and_delete_from_the_panel() {
    let built_in = |app: &PhotocraftApp| {
        let groups = all_groups(&app.session);
        let at = groups.iter().position(|g| g.name == CUSTOM_GROUP).unwrap();
        groups.iter().take(at).flat_map(|g| &g.items).map(|s| s.name.clone()).filter(|n| n == "Heart" || n == "Love").collect::<Vec<_>>()
    };
    let heart_keys = |app: &PhotocraftApp| {
        let groups = all_groups(&app.session);
        let keys = shape_keys(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session));
        let builtin = groups.iter().enumerate().find_map(|(gi, g)| Some(keys[gi][g.items.iter().position(|s| s.name == "Heart")?].clone())).unwrap();
        (builtin, custom_keys(app)[0].clone())
    };
    // The built-in row.
    let mut app = app_named("Heart", "B");
    let (builtin, custom) = heart_keys(&app);
    assert_ne!(builtin, custom);
    perform(&mut app, PresetEvent::rename(PresetKey::Item(builtin), "Love"));
    assert_eq!(built_in(&app), ["Love"]);
    assert_eq!(library(&app), [("Heart".to_string(), 3), ("B".to_string(), 4)]);
    let mut app = app_named("Heart", "B");
    let key = heart_keys(&app).0;
    perform(&mut app, PresetEvent::Delete(PresetKey::Item(key)));
    assert!(built_in(&app).is_empty(), "the built-in Heart is deleted");
    assert_eq!(library(&app), [("Heart".to_string(), 3), ("B".to_string(), 4)]);
    // The custom row.
    let mut app = app_named("Heart", "B");
    let key = heart_keys(&app).1;
    perform(&mut app, PresetEvent::rename(PresetKey::Item(key), "Mine"));
    assert_eq!(built_in(&app), ["Heart"]);
    assert_eq!(library(&app), [("Mine".to_string(), 3), ("B".to_string(), 4)]);
    let mut app = app_named("Heart", "B");
    let key = heart_keys(&app).1;
    perform(&mut app, PresetEvent::Delete(PresetKey::Item(key)));
    assert_eq!(built_in(&app), ["Heart"]);
    assert_eq!(library(&app), [("B".to_string(), 4)]);
}

/// After Reset Shapes with Append there are two Hearts. Moving the second Heart to another group, or moving a shape
/// before it out of its group, keeps the Custom Shape tool and the panel's selection on that Heart: its group and
/// position key follows it, and the tool does not fall back to the first Heart.
#[test]
fn moving_shapes_keeps_the_tool_on_its_shape() {
    let ctx = egui::Context::default();
    let hearts = |app: &PhotocraftApp| -> Vec<(usize, usize)> {
        all_groups(&app.session)
            .iter()
            .enumerate()
            .flat_map(|(gi, g)| g.items.iter().enumerate().filter(|(_, s)| s.name == "Heart").map(move |(ii, _)| (gi, ii)))
            .collect()
    };
    let setup = || {
        let mut app = app();
        app.run("shape.presets.reset", json!({"append": true})).unwrap();
        let found = hearts(&app);
        assert_eq!(found.len(), 2, "two Hearts after Append");
        let key = shape_keys(&all_groups(&app.session), photocraft_engine::presets::shapes::has_custom_shapes(&app.session))[found[1].0][found[1].1].clone();
        app.ui.presets_ui.custom_shape = key.clone();
        app.ui.presets_ui.selected.insert(SHAPES.id.into(), key.clone());
        (app, found[1], key)
    };
    let chosen = |app: &PhotocraftApp| {
        let groups = all_groups(&app.session);
        let selected = app
            .ui
            .presets_ui
            .selected
            .get(SHAPES.id)
            .and_then(|key| super::shape_at(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session), key));
        (super::shape_at(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session), &app.ui.presets_ui.custom_shape), selected)
    };
    // The second Heart moves to the end of the first group.
    let (mut app, _, key) = setup();
    let first = all_groups(&app.session)[0].name.clone();
    apply(&mut app, &ctx, SHAPES, &[], &[], vec![PresetEvent::move_to(PresetKey::Item(key), PresetKey::Group(first))]);
    let moved = (0, all_groups(&app.session)[0].items.len() - 1);
    assert_eq!(hearts(&app)[1], moved, "the second Heart is now the first group's last shape");
    assert_eq!(chosen(&app), (Some(moved), Some(moved)), "the tool and the selection follow the moved Heart");
    // The first shape of the appended group moves out: the shape after it, which shares its name with a built-in
    // shape too, moves up a place and stays chosen.
    let (mut app, (gi, _), _) = setup();
    let groups = all_groups(&app.session);
    let keys = shape_keys(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session));
    let (out, kept) = (keys[gi][0].clone(), keys[gi][1].clone());
    assert_ne!(kept, groups[gi].items[1].name, "keyed by group and position");
    app.ui.presets_ui.custom_shape = kept.clone();
    app.ui.presets_ui.selected.insert(SHAPES.id.into(), kept);
    let first = groups[0].name.clone();
    apply(&mut app, &ctx, SHAPES, &[], &[], vec![PresetEvent::move_to(PresetKey::Item(out), PresetKey::Group(first))]);
    assert_eq!(all_groups(&app.session)[gi].items[0].name, groups[gi].items[1].name, "the shape moved up a place");
    assert_eq!(chosen(&app), (Some((gi, 0)), Some((gi, 0))), "the tool and the selection stay on that shape");
}

/// A library group may be named "Custom Shapes", as on main (CSH import, Migrate Presets, a saved library, a new preset
/// or a move into a group of that name). Its shapes get keys of their own, after the custom shapes' positions, so a
/// "TriS" in it and the two custom "TriS" are three shapes, and the panel's Delete on the library one deletes only it.
#[test]
fn a_library_group_named_like_the_custom_shapes_is_keyed_apart() {
    use photocraft_engine::presets::{Group, PresetsExt};
    let mut app = app();
    let triangle = all_groups(&app.session).pop().unwrap().items.swap_remove(0);
    app.session.presets_mut().shapes.push(Group::new(CUSTOM_GROUP, vec![triangle]));
    let groups = all_groups(&app.session);
    let keys = shape_keys(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session));
    let mut all: Vec<&String> = keys.iter().flatten().collect();
    let count = all.len();
    all.sort();
    all.dedup();
    assert_eq!(all.len(), count, "every shape has its own key");
    for (gi, row) in keys.iter().enumerate() {
        for (ii, key) in row.iter().enumerate() {
            assert_eq!(super::shape_at(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session), key), Some((gi, ii)), "{key:?}");
        }
    }
    let (saved, custom) = (groups.len() - 2, groups.len() - 1);
    let other = app_named("TriS", "TriS");
    let other_keys = shape_keys(&all_groups(&other.session), photocraft_engine::presets::shapes::has_custom_shapes(&other.session));
    assert_eq!(keys[custom][1], other_keys.last().unwrap()[1], "the custom keys stay");
    perform(&mut app, PresetEvent::Delete(PresetKey::Item(keys[saved][0].clone())));
    assert!(app.session.presets().shapes[saved].items.is_empty(), "the library TriS is deleted");
    assert_eq!(library(&app), [("TriS".to_string(), 3), ("TriS".to_string(), 4)], "the custom shapes stay");
}

/// A Move To a group named "Custom Shapes" makes a library group of that name before the custom shapes, as on main.
/// The Custom Shape tool on the first custom "TriS" and the selection on the second stay on their shapes.
#[test]
fn a_move_into_a_new_custom_shapes_group_keeps_the_tool_on_its_shape() {
    let ctx = egui::Context::default();
    let mut app = app();
    let keys = custom_keys(&app);
    app.ui.presets_ui.custom_shape = keys[0].clone();
    app.ui.presets_ui.selected.insert(SHAPES.id.into(), keys[1].clone());
    apply(&mut app, &ctx, SHAPES, &[], &[], vec![PresetEvent::move_to(PresetKey::Item("Star".into()), PresetKey::Group(CUSTOM_GROUP.into()))]);
    let groups = all_groups(&app.session);
    assert_eq!(groups[groups.len() - 2].name, CUSTOM_GROUP, "the move made a library group of that name");
    let custom = groups.len() - 1;
    assert_eq!(
        super::shape_at(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session), &app.ui.presets_ui.custom_shape),
        Some((custom, 0)),
        "the tool stays on the first TriS"
    );
    let selected = app
        .ui
        .presets_ui
        .selected
        .get(SHAPES.id)
        .and_then(|key| super::shape_at(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session), key));
    assert_eq!(selected, Some((custom, 1)), "the selection stays on the second");
    // A second move into the library group, which now exists, comes after the defined shapes' group by name too.
    apply(&mut app, &ctx, SHAPES, &[], &[], vec![PresetEvent::move_to(PresetKey::Item("Heart".into()), PresetKey::Group(CUSTOM_GROUP.into()))]);
    let groups = all_groups(&app.session);
    assert_eq!(groups[custom - 1].items.len(), 2, "the Heart joined the library group");
    assert_eq!(
        super::shape_at(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session), &app.ui.presets_ui.custom_shape),
        Some((custom, 0)),
        "the tool still on the first TriS"
    );
    let selected = app
        .ui
        .presets_ui
        .selected
        .get(SHAPES.id)
        .and_then(|key| super::shape_at(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session), key));
    assert_eq!(selected, Some((custom, 1)), "the selection still on the second");
}

/// New in the Shapes panel with the name of a defined custom shape ("Shape"): both rows get group and position keys,
/// and the panel selects the new library row by its key, not by the bare name no row has.
#[test]
fn new_with_a_custom_shapes_name_selects_the_new_row() {
    let ctx = egui::Context::default();
    let mut app = app_named("Shape", "B");
    apply(&mut app, &ctx, SHAPES, &[], &[], vec![PresetEvent::Footer(PresetFooterEvent::New)]);
    let groups = all_groups(&app.session);
    let new = (0, groups[0].items.len() - 1);
    assert_eq!(groups[new.0].items[new.1].name, "Shape", "New appends a library \"Shape\" to the first group");
    let selected = app.ui.presets_ui.selected.get(SHAPES.id).cloned().unwrap();
    assert_ne!(selected, "Shape", "the name is shared, so the key has its group and position");
    assert_eq!(super::shape_at(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session), &selected), Some(new), "the new row is selected");
    assert_eq!(selected, shape_keys(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session))[new.0][new.1]);
}

/// New with the name of a defined shape ("Shape"), then a reset that removes the new library shape: the footer's Delete
/// has no shape to act on, and does not remove the defined "Shape" that is left.
#[test]
fn delete_after_new_and_a_reset_leaves_the_defined_shape_of_the_name() {
    let ctx = egui::Context::default();
    let mut app = app_named("Shape", "B");
    apply(&mut app, &ctx, SHAPES, &[], &[], vec![PresetEvent::Footer(PresetFooterEvent::New)]);
    assert!(app.ui.presets_ui.selected_shape_path.is_some(), "the selection keeps the new shape's outline");
    let defined = library(&app);
    app.run("shape.presets.reset", json!({})).unwrap();
    assert_eq!(library(&app), defined, "the reset leaves the defined shapes");
    apply(&mut app, &ctx, SHAPES, &[], &[], vec![PresetEvent::Footer(PresetFooterEvent::Delete)]);
    assert_eq!(library(&app), defined, "the footer's Delete removed no defined shape");
}

/// A selection with a group and position and no outline kept (nothing sets one now) is stale once its position holds no
/// shape of its name: the footer has nothing to delete.
#[test]
fn a_positioned_selection_without_an_outline_is_cleared_when_its_position_is_gone() {
    let ctx = egui::Context::default();
    let mut app = app_named("Shape", "B");
    apply(&mut app, &ctx, SHAPES, &[], &[], vec![PresetEvent::Footer(PresetFooterEvent::New)]);
    let groups = all_groups(&app.session);
    let has_custom = photocraft_engine::presets::shapes::has_custom_shapes(&app.session);
    let key = app.ui.presets_ui.selected.get(SHAPES.id).cloned().unwrap();
    assert!(!super::selection_is_stale(&groups, has_custom, &key, None), "the new shape's position holds it");
    app.run("shape.presets.reset", json!({})).unwrap();
    let groups = all_groups(&app.session);
    let has_custom = photocraft_engine::presets::shapes::has_custom_shapes(&app.session);
    assert!(super::selection_is_stale(&groups, has_custom, &key, None), "the position holds no shape of the name now");
}

/// Two library groups named "Set", each with a "Badge": with the Custom Shape tool and the selection on the second
/// group's Badge, moving a shape between other groups leaves them on that Badge, not the first group's.
#[test]
fn a_move_elsewhere_keeps_the_tool_in_the_second_of_two_groups_of_one_name() {
    use photocraft_engine::presets::{Group, PresetsExt};
    let ctx = egui::Context::default();
    let mut app = app();
    let mut shapes = all_groups(&app.session).pop().unwrap().items;
    let (mut square, mut triangle) = (shapes.swap_remove(1), shapes.swap_remove(0));
    (triangle.name, square.name) = ("Badge".into(), "Badge".into());
    app.session.presets_mut().shapes.push(Group::new("Set", vec![triangle]));
    app.session.presets_mut().shapes.push(Group::new("Set", vec![square]));
    let groups = all_groups(&app.session);
    let second = (groups.iter().rposition(|g| g.name == "Set").unwrap(), 0);
    let key = shape_keys(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session))[second.0][second.1].clone();
    app.ui.presets_ui.custom_shape = key.clone();
    app.ui.presets_ui.selected.insert(SHAPES.id.into(), key);
    let first = groups[0].name.clone();
    apply(&mut app, &ctx, SHAPES, &[], &[], vec![PresetEvent::move_to(PresetKey::Item("Star".into()), PresetKey::Group(first))]);
    let groups = all_groups(&app.session);
    assert_eq!(
        super::shape_at(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session), &app.ui.presets_ui.custom_shape),
        Some(second),
        "the tool stays on the second Badge"
    );
    let selected = app
        .ui
        .presets_ui
        .selected
        .get(SHAPES.id)
        .and_then(|key| super::shape_at(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session), key));
    assert_eq!(selected, Some(second), "the selection stays on the second Badge");
}

/// New in the Shapes panel with the name of the Custom Shape tool's defined shape ("Shape") keeps the tool on that
/// shape: its bare key would now name the new library shape, which comes first. With an empty library, New adds a
/// group before the defined shapes, and the tool still follows its shape.
#[test]
fn new_with_the_tools_shape_name_keeps_the_tool_on_its_shape() {
    use photocraft_engine::presets::PresetsExt;
    let ctx = egui::Context::default();
    for empty in [false, true] {
        let mut app = app_named("Shape", "B");
        if empty {
            app.session.presets_mut().shapes.clear();
        }
        app.ui.presets_ui.custom_shape = "Shape".into();
        apply(&mut app, &ctx, SHAPES, &[], &[], vec![PresetEvent::Footer(PresetFooterEvent::New)]);
        let groups = all_groups(&app.session);
        let custom = groups.len() - 1;
        assert_eq!(
            super::shape_at(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session), &app.ui.presets_ui.custom_shape),
            Some((custom, 0)),
            "empty library {empty}: the tool stays on the defined Shape"
        );
    }
}

/// #31963: a long new name is stored cut, and the selection and the Custom Shape tool stay on the renamed shape.
#[test]
fn renaming_to_a_long_name_keeps_the_selection_and_the_tool() {
    let ctx = egui::Context::default();
    for shape in ["B", "Heart"] {
        let mut app = app_named("A", "B");
        app.ui.presets_ui.selected.insert(SHAPES.id.into(), shape.into());
        app.ui.presets_ui.custom_shape = shape.into();
        apply(&mut app, &ctx, SHAPES, &[], &[], vec![PresetEvent::rename(PresetKey::Item(shape.into()), "é".repeat(300))]);
        let stored = "é".repeat(photocraft_engine::edit_menu_cmds::MAX_SHAPE_NAME);
        assert!(all_groups(&app.session).iter().flat_map(|g| &g.items).any(|s| s.name == stored), "{shape}");
        // A defined shape's key has its group and position also while its name is unique (#30929).
        let key = if shape == "B" { super::positioned_key(&stored, CUSTOM_GROUP, 1) } else { stored.clone() };
        assert_eq!(app.ui.presets_ui.selected.get(SHAPES.id), Some(&key), "{shape}");
        assert_eq!(app.ui.presets_ui.custom_shape, key, "{shape}");
    }
}

/// Define Custom Shape can put a second "Star" beside the first in its group (#31932): Move To takes the row it is given,
/// and the selection and the tool stay on that shape, also when the group is called "Custom Shapes".
#[test]
fn move_to_takes_the_second_shape_of_a_name() {
    use photocraft_engine::presets::{PresetsExt, shapes::has_custom_shapes};
    for (group, outside) in [("Symbols", false), (CUSTOM_GROUP, false), (CUSTOM_GROUP, true)] {
        let mut app = app();
        app.session.presets_mut().shapes[0].name = group.into();
        app.run("edit.defineCustomShape", json!({"name": "Star", "after": {"preset": "Star"}})).unwrap();
        if outside {
            app.run("edit.defineCustomShape", json!({"name": "Star"})).unwrap();
        }
        let has_custom = has_custom_shapes(&app.session);
        let key = shape_keys(&all_groups(&app.session), has_custom)[0][2].clone();
        app.ui.presets_ui.selected.insert(SHAPES.id.into(), key.clone());
        app.ui.presets_ui.custom_shape = key.clone();
        let move_to = PresetEvent::move_to(PresetKey::Item(key), PresetKey::Group("Arrows".into()));
        apply(&mut app, &egui::Context::default(), SHAPES, &[], &[], vec![move_to]);
        assert!(!app.ui.status_error, "{group}: {}", app.ui.status);
        let groups = all_groups(&app.session);
        let knots = |g: usize| -> Vec<usize> { groups[g].items.iter().filter(|s| s.name == "Star").map(|s| s.path.subpaths[0].knots.len()).collect() };
        assert_eq!((knots(0), knots(1)), (vec![10], vec![4]), "{group}: the drawn star stays, the defined square moves");
        let new = shape_keys(&groups, has_custom)[1].last().unwrap().clone();
        assert_eq!((app.ui.presets_ui.selected.get(SHAPES.id), &app.ui.presets_ui.custom_shape), (Some(&new), &new), "{group}");
    }
}
