//! #31908: the Shape row of the Shape Blur dialog is a picker over the custom shape library: every group and shape of
//! `shape.presets.list`, groups closed when the dialog opens, a thumbnail named by its shape. The first library shape
//! is current at the first use and a confirmed one the next time; OK sends the shape's own outline.

use egui::accesskit::{Action, ActionRequest, Role};
use egui::{Event, Key, Modifiers, PointerButton};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Map, Value, json};

use crate::panels::preset_browser::ShapeLibrary;
use crate::shape_blur_dialog_ok_tests::{App, COMMAND, app, click, edit, open, picture, preview, sent, set, smart_filter};

/// The library as `shape.presets.list` gives it: the groups with their shapes' names, and the shapes outside a group.
fn listed(h: &mut App) -> (Vec<(String, Vec<String>)>, Vec<String>) {
    let list = h.state_mut().run("shape.presets.list", json!({})).unwrap();
    let names = |shapes: &Value| shapes.as_array().unwrap().iter().map(|shape| shape["name"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
    let groups = list["groups"].as_array().unwrap().iter().map(|group| (group["name"].as_str().unwrap().to_owned(), names(&group["shapes"]))).collect();
    (groups, names(&list["shapes"]))
}

/// The outline of the library's shape `name` as the command takes it. `nth` picks among shapes of one name.
fn outline(h: &App, name: &str, nth: usize) -> Value {
    let library = ShapeLibrary::of(&h.state().session);
    let shape = library.shapes().filter(|(_, shape)| shape.name == name).nth(nth).expect("the shape is in the library").1;
    photocraft_engine::vector_cmds::path_json(&shape.path)
}

fn press(h: &mut App, at: egui::Pos2) {
    for pressed in [true, false] {
        h.event(Event::PointerMoved(at));
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
}

/// The picker's closed field in the dialog.
fn field<'a>(h: &'a App) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(Role::ComboBox, "Shape")
}

/// The name the field shows.
fn shown(h: &App) -> Option<String> {
    field(h).accesskit_node().value()
}

/// Opens the picker's popup with a click on its field.
fn open_picker(h: &mut App) {
    let at = field(h).rect().center();
    press(h, at);
}

/// Whether the popup's group `name` is open; `None` when the popup shows no such group.
fn expanded(h: &App, name: &str) -> Option<bool> {
    h.query_all_by_label(name).find_map(|node| node.accesskit_node().data().is_expanded())
}

/// Opens the popup's group `name`, as assistive technology does.
fn expand(h: &mut App, name: &str) {
    let (target_node, target_tree) = h.get_by_role_and_label(Role::Heading, name).accesskit_node().locate();
    h.event(Event::AccessKitActionRequest(ActionRequest { action: Action::Expand, target_node, target_tree, data: None }));
    h.run_steps(3);
}

/// Where the popup's thumbnails named `name` are.
fn thumbs(h: &App, name: &str) -> Vec<egui::Rect> {
    h.query_all_by_label(name).filter(|node| node.accesskit_node().role() == Role::ListItem).map(|node| node.rect()).collect()
}

/// Clicks the popup's only thumbnail named `name`.
fn pick(h: &mut App, name: &str) {
    let found = thumbs(h, name);
    assert_eq!(found.len(), 1, "one thumbnail named {name}");
    press(h, found[0].center());
}

fn escape(h: &mut App) {
    h.key_press(Key::Escape);
    h.run_steps(4);
}

fn text<'a>(params: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    params.get(key).and_then(Value::as_str)
}

/// Defines a custom shape `name` with the outline `knots`, as Edit > Define Custom Shape does.
fn define(h: &mut App, name: &str, knots: Value) {
    h.state_mut().run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
    h.state_mut().run("edit.defineCustomShape", json!({"name": name})).unwrap();
}

/// The first group of the library with two shapes or more, and their names.
fn a_group(h: &mut App) -> (String, Vec<String>) {
    listed(h).0.into_iter().find(|(_, shapes)| shapes.len() >= 2).expect("a group of two shapes")
}

#[test]
fn the_picker_lists_every_group_and_shape_of_the_library_with_the_groups_closed() {
    let mut h = app(false);
    define(&mut h, "Own", json!([[10, 10], [90, 10], [50, 80]]));
    let (groups, top) = listed(&mut h);
    let all: Vec<&String> = groups.iter().flat_map(|(_, shapes)| shapes).chain(&top).collect();
    assert!(groups.iter().any(|(_, shapes)| shapes.iter().any(|name| name == "Wedge")) && top == ["Own"], "an imported and an own shape: {groups:?} {top:?}");
    let library = ShapeLibrary::of(&h.state().session);
    assert_eq!(library.shapes().map(|(_, shape)| &shape.name).collect::<Vec<_>>(), all, "every shape, in the list's order");

    let id = open(&mut h);
    open_picker(&mut h);
    for (group, shapes) in &groups {
        assert_eq!(expanded(&h, group), Some(false), "{group} is listed, closed");
        assert!(shapes.iter().all(|shape| thumbs(&h, shape).is_empty()), "{group} shows no thumbnail yet");
    }
    assert_eq!(thumbs(&h, "Own").len(), 1, "the own shape stands after the groups, as in the Shapes panel");
    let (group, shapes) = groups.iter().find(|(_, shapes)| shapes.len() >= 2).unwrap();
    expand(&mut h, group);
    assert!(shapes.iter().all(|shape| !thumbs(&h, shape).is_empty()), "{group} shows a thumbnail for each of {shapes:?}");

    // Closed again at the next opening, also around the shape that is current.
    pick(&mut h, &shapes[1]);
    escape(&mut h);
    assert_eq!(text(&sent(&h, id), "shapeName"), Some(shapes[1].as_str()));
    click(&mut h, "OK", Modifiers::NONE);
    open(&mut h);
    open_picker(&mut h);
    assert_eq!(expanded(&h, group), Some(false), "the current shape's group is closed too");
}

#[test]
fn a_click_on_a_thumbnail_selects_it_for_the_field_and_the_preview() {
    let mut h = app(false);
    let (group, shapes) = a_group(&mut h);
    let id = open(&mut h);
    let before = (sent(&h, id), preview(&mut h), shown(&h));
    open_picker(&mut h);
    expand(&mut h, &group);
    let chosen = shapes.iter().find(|shape| Some(shape.as_str()) != text(&before.0, "shapeName")).unwrap();
    pick(&mut h, chosen);
    assert!(!thumbs(&h, chosen).is_empty(), "the popup stays open after a click");
    // A right-click neither picks nor offers to rename or delete a shape from here.
    let other = thumbs(&h, shapes.iter().find(|shape| *shape != chosen).unwrap())[0].center();
    for pressed in [true, false] {
        h.event(Event::PointerMoved(other));
        h.event(Event::PointerButton { pos: other, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
    assert!(h.query_all_by_role(Role::Menu).next().is_none(), "no row menu");
    let after = sent(&h, id);
    assert_eq!(text(&after, "shapeName"), Some(chosen.as_str()));
    assert_eq!(after.get("shapePath"), Some(&outline(&h, chosen, 0)), "the shape's own outline");
    assert!(!after.contains_key("shape") && after.keys().all(|key| !key.starts_with("__")), "{:?}", after.keys().collect::<Vec<_>>());
    assert_eq!(shown(&h).as_deref(), Some(chosen.as_str()), "the field shows the chosen shape");
    assert_ne!(shown(&h), before.2);
    assert!(preview(&mut h) != before.1, "the preview blurs with the chosen shape");
}

#[test]
fn the_first_library_shape_is_current_at_first_and_a_confirmed_one_after() {
    let mut h = app(false);
    let (groups, _) = listed(&mut h);
    let first = &groups.iter().find(|(_, shapes)| !shapes.is_empty()).unwrap().1[0];
    let (group, shapes) = a_group(&mut h);
    let id = open(&mut h);
    let opened = sent(&h, id);
    assert_eq!((text(&opened, "shapeName"), opened.get("shape")), (Some(first.as_str()), None), "the first shape of the first group");
    assert_eq!(shown(&h).as_deref(), Some(first.as_str()));

    let chosen = shapes.iter().find(|shape| *shape != first).unwrap();
    set(&mut h, id, &json!({"radius": 7}));
    open_picker(&mut h);
    expand(&mut h, &group);
    pick(&mut h, chosen);
    escape(&mut h);
    click(&mut h, "OK", Modifiers::NONE);
    let confirmed = |h: &mut App| {
        let id = open(h);
        let opened = sent(h, id);
        (opened.get("radius").and_then(Value::as_f64), text(&opened, "shapeName").map(str::to_owned), id)
    };
    let (radius, shape, id) = confirmed(&mut h);
    assert_eq!((radius, shape.as_deref()), (Some(7.0), Some(chosen.as_str())), "after OK");
    assert_eq!(shown(&h).as_deref(), Some(chosen.as_str()));

    // Cancel remembers nothing.
    set(&mut h, id, &json!({"radius": 30}));
    open_picker(&mut h);
    expand(&mut h, &group);
    pick(&mut h, first);
    escape(&mut h);
    assert_eq!(text(&sent(&h, id), "shapeName"), Some(first.as_str()));
    click(&mut h, "Cancel", Modifiers::NONE);
    let (radius, shape, _) = confirmed(&mut h);
    assert_eq!((radius, shape.as_deref()), (Some(7.0), Some(chosen.as_str())), "after Cancel");
    click(&mut h, "Cancel", Modifiers::NONE);

    // Neither does a run of the command.
    h.state_mut().run(COMMAND, json!({"radius": 20, "shapeName": first})).unwrap();
    h.state_mut().run(COMMAND, json!({"radius": 21, "shape": "star"})).unwrap();
    let (radius, shape, _) = confirmed(&mut h);
    assert_eq!((radius, shape.as_deref()), (Some(7.0), Some(chosen.as_str())), "after runs by command");
}

#[test]
fn a_confirmed_shape_that_left_the_library_gives_way_to_the_first_one() {
    let mut h = app(false);
    h.state_mut().run("shape.presets.new", json!({"name": "Gone Soon", "group": "Leaving", "path": "M 0 0 L 40 0 L 40 40 Z"})).unwrap();
    let first = listed(&mut h).0.into_iter().find(|(_, shapes)| !shapes.is_empty()).unwrap().1.remove(0);
    let id = open(&mut h);
    open_picker(&mut h);
    expand(&mut h, "Leaving");
    pick(&mut h, "Gone Soon");
    escape(&mut h);
    assert_eq!(text(&sent(&h, id), "shapeName"), Some("Gone Soon"));
    click(&mut h, "OK", Modifiers::NONE);
    h.state_mut().run("shape.presets.edit", json!({"action": "delete", "preset": "Gone Soon"})).unwrap();
    let id = open(&mut h);
    assert_eq!(text(&sent(&h, id), "shapeName"), Some(first.as_str()));
}

#[test]
fn a_thumbnail_is_named_by_its_shape_and_the_picker_works_by_keyboard() {
    let mut h = app(false);
    let (group, shapes) = a_group(&mut h);
    let id = open(&mut h);
    let before = sent(&h, id);

    // The keyboard: Space on the field opens the popup, Down and Right reach and open the first group, Down goes
    // into it, Right moves on by a thumbnail, and Enter picks it and closes the popup.
    field(&h).focus();
    h.run_steps(2);
    h.key_press(Key::Space);
    h.run_steps(4);
    assert_eq!(expanded(&h, &group), Some(false), "the popup opened by keyboard");
    let grid = h.get_by_role_and_label(Role::ListBox, "Shape");
    grid.focus();
    h.run_steps(3);
    for key in [Key::ArrowDown, Key::ArrowRight] {
        h.key_press(key);
        h.run_steps(3);
    }
    let first_group = listed(&mut h).0.remove(0);
    assert_eq!(expanded(&h, &first_group.0), Some(true), "Right opens the group");
    // Accessible name: each thumbnail of the open group is found by its shape's name.
    for shape in &first_group.1 {
        assert!(!thumbs(&h, shape).is_empty(), "a thumbnail named {shape}");
    }
    for key in [Key::ArrowDown, Key::ArrowRight, Key::Enter] {
        h.key_press(key);
        h.run_steps(3);
    }
    let after = sent(&h, id);
    let picked = text(&after, "shapeName").expect("a library shape").to_owned();
    assert!(first_group.1.contains(&picked) && text(&before, "shapeName") != Some(picked.as_str()), "{picked} of {:?}", first_group.1);
    assert_eq!(expanded(&h, &first_group.0), None, "Enter closed the popup");
    assert_eq!(shown(&h).as_deref(), Some(picked.as_str()));

    // The tooltip: hovering a thumbnail shows the shape's name.
    open_picker(&mut h);
    if expanded(&h, &group) == Some(false) {
        expand(&mut h, &group);
    }
    let other = shapes.iter().find(|shape| **shape != picked).unwrap();
    let at = thumbs(&h, other)[0].center();
    assert!(h.query_all_by_role(Role::Tooltip).next().is_none());
    h.event(Event::PointerMoved(at));
    h.run_steps(8);
    assert!(h.query_by_role_and_label(Role::Tooltip, other.as_str()).is_some(), "the tooltip names {other}");
}

#[test]
fn two_shapes_of_one_name_each_blur_with_their_own_outline() {
    let mut h = app(false);
    define(&mut h, "Twin", json!([[0, 0], [90, 0], [90, 10], [0, 10]]));
    define(&mut h, "Twin", json!([[0, 0], [10, 0], [10, 90], [0, 90]]));
    assert_eq!(listed(&mut h).1, ["Twin", "Twin"]);
    let outlines = [outline(&h, "Twin", 0), outline(&h, "Twin", 1)];
    assert_ne!(outlines[0], outlines[1]);
    let original = picture(&h);
    let mut pictures = Vec::new();
    for (nth, outline) in outlines.iter().enumerate() {
        let id = open(&mut h);
        open_picker(&mut h);
        let twins = thumbs(&h, "Twin");
        assert_eq!(twins.len(), 2, "a thumbnail for each");
        press(&mut h, twins[nth].center());
        escape(&mut h);
        let params = sent(&h, id);
        assert_eq!(params.get("shapePath"), Some(outline), "shape {nth}");
        click(&mut h, "OK", Modifiers::NONE);
        let blurred = picture(&h);

        let mut command = app(false);
        command.state_mut().run(COMMAND, json!({"radius": 10, "shapePath": outline})).unwrap();
        assert!(blurred == picture(&command), "shape {nth}: as the command with this outline");
        pictures.push(blurred);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert!(picture(&h) == original);
    }
    assert!(pictures[0] != pictures[1], "each its own picture");
}

#[test]
fn ok_records_the_library_shape_for_an_action_and_a_smart_filter() {
    // An action records what the journal holds.
    let mut h = app(false);
    let id = open(&mut h);
    let params = sent(&h, id);
    let name = text(&params, "shapeName").expect("a library shape").to_owned();
    click(&mut h, "OK", Modifiers::NONE);
    let (command, journaled) = h.state().session.journal.last().cloned().expect("the run is journaled");
    assert_eq!(command, COMMAND);
    assert_eq!((journaled["shapeName"].as_str(), &journaled["shapePath"]), (Some(name.as_str()), &outline(&h, &name, 0)), "{journaled}");
    // The recorded step opens on that shape and sends it again.
    let step = crate::panels::actions::open_recorded_editor(h.state_mut(), COMMAND, &journaled).unwrap();
    h.run_steps(4);
    assert_eq!(shown(&h).as_deref(), Some(name.as_str()));
    let again = sent(&h, step);
    assert_eq!((again.get("shapeName"), again.get("shapePath")), (journaled.get("shapeName"), journaled.get("shapePath")));

    // A smart filter keeps it, and its editor shows it.
    let mut h = app(true);
    let before = picture(&h);
    open(&mut h);
    click(&mut h, "OK", Modifiers::NONE);
    let stored = smart_filter(&h);
    assert_eq!((text(&stored, "shapeName"), stored.get("shapePath")), (Some(name.as_str()), Some(&outline(&h, &name, 0))), "{stored:?}");
    assert!(!stored.contains_key("shape") && stored.keys().all(|key| !key.starts_with("__")), "{stored:?}");
    assert!(picture(&h) != before);
    let id = edit(&mut h);
    assert_eq!(shown(&h).as_deref(), Some(name.as_str()));
    set(&mut h, id, &json!({"radius": 12}));
    click(&mut h, "OK", Modifiers::NONE);
    let edited = smart_filter(&h);
    assert_eq!((edited.get("radius"), edited.get("shapePath")), (Some(&json!(12.0)), stored.get("shapePath")));
}

#[test]
fn a_built_in_shape_of_a_step_or_a_smart_filter_still_runs() {
    // A recorded step.
    let mut h = app(false);
    let step = json!({"radius": 30, "shape": "star"});
    let id = crate::panels::actions::open_recorded_editor(h.state_mut(), COMMAND, &step).unwrap();
    h.run_steps(4);
    assert_eq!(Value::Object(sent(&h, id)), json!({"radius": 30.0, "shape": "star"}));
    assert_eq!(shown(&h).as_deref(), Some("Star"), "shown by its name");
    click(&mut h, "OK", Modifiers::NONE);
    let mut command = app(false);
    command.state_mut().run(COMMAND, step).unwrap();
    assert!(picture(&h) == picture(&command), "as the command");

    // A smart filter: its dialog opens on the built-in shape and keeps it until a thumbnail is clicked.
    let mut h = app(true);
    h.state_mut().run(COMMAND, json!({"radius": 7, "shape": "cross"})).unwrap();
    let id = edit(&mut h);
    assert_eq!(Value::Object(sent(&h, id)), json!({"radius": 7.0, "shape": "cross"}));
    set(&mut h, id, &json!({"radius": 9}));
    click(&mut h, "OK", Modifiers::NONE);
    let stored = smart_filter(&h);
    assert_eq!(Value::Object(stored), json!({"radius": 9.0, "shape": "cross"}));
    let (group, shapes) = a_group(&mut h);
    edit(&mut h);
    open_picker(&mut h);
    expand(&mut h, &group);
    pick(&mut h, &shapes[0]);
    escape(&mut h);
    click(&mut h, "OK", Modifiers::NONE);
    let stored = smart_filter(&h);
    assert_eq!((text(&stored, "shapeName"), stored.get("shape")), (Some(shapes[0].as_str()), None), "{stored:?}");
}

#[test]
fn an_empty_library_does_not_break_the_dialog() {
    let mut h = app(false);
    let (groups, top) = listed(&mut h);
    for (group, _) in &groups {
        h.state_mut().run("shape.presets.edit", json!({"action": "deleteGroup", "group": group})).unwrap();
    }
    for shape in &top {
        h.state_mut().run("shape.presets.edit", json!({"action": "delete", "preset": shape})).unwrap();
    }
    assert_eq!(listed(&mut h), (Vec::new(), Vec::new()), "the library is empty");
    let before = picture(&h);
    let id = open(&mut h);
    assert_eq!(Value::Object(sent(&h, id)), json!({"radius": 10.0, "shape": "circle"}), "the built-in shape of the command");
    assert_eq!(shown(&h).as_deref(), Some("Circle"));
    open_picker(&mut h);
    assert!(h.query_all_by_role(Role::ListItem).next().is_none(), "nothing to pick");
    escape(&mut h);
    assert_eq!(Value::Object(sent(&h, id)), json!({"radius": 10.0, "shape": "circle"}));
    click(&mut h, "OK", Modifiers::NONE);
    assert!(picture(&h) != before, "OK blurs");
}

#[test]
fn reset_gives_back_the_shape_the_dialog_opened_with() {
    let mut h = app(false);
    let (group, shapes) = a_group(&mut h);
    let id = open(&mut h);
    let opened = sent(&h, id);
    let other = shapes.iter().find(|shape| Some(shape.as_str()) != text(&opened, "shapeName")).unwrap();
    open_picker(&mut h);
    expand(&mut h, &group);
    pick(&mut h, other);
    escape(&mut h);
    assert!(sent(&h, id) != opened);
    click(&mut h, "Cancel", Modifiers::ALT);
    assert_eq!(sent(&h, id), opened);
    assert_eq!(shown(&h).as_deref(), text(&opened, "shapeName"));
}

#[test]
fn values_set_from_outside_are_checked_and_never_reach_the_command_as_the_rows_own() {
    let mut h = app(false);
    let id = open(&mut h);
    let ctx = h.ctx.clone();
    let put = |h: &mut App, key: &str, value: Value| {
        let set = h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value);
        h.run_steps(2);
        set.is_ok()
    };
    let opened = sent(&h, id);
    for (key, value) in
        [("shape", json!("banana")), ("shape", json!(7)), ("shape", Value::Null), ("__shapeKey", json!("Star")), ("__shapeRemembered", json!(false))]
    {
        assert!(!put(&mut h, key, value.clone()), "{key}: {value} is refused");
        assert_eq!(sent(&h, id), opened, "{key}: {value} changes nothing");
    }
    // A library shape by its name, as the command takes one: the picked shape's outline does not stay with it.
    assert!(put(&mut h, "shapeName", json!("Wedge")));
    assert_eq!(Value::Object(sent(&h, id)), json!({"radius": 10.0, "shapeName": "Wedge"}));
    assert_eq!(shown(&h).as_deref(), Some("Wedge"));
    assert!(put(&mut h, "shape", json!("ring")));
    assert_eq!(Value::Object(sent(&h, id)), json!({"radius": 10.0, "shape": "ring"}));
    // The same name again holds the library shape again, in place of the built-in one.
    assert!(put(&mut h, "shapeName", json!("Wedge")));
    assert_eq!(Value::Object(sent(&h, id)), json!({"radius": 10.0, "shapeName": "Wedge"}));
    // A shape set by name is the confirmed one at the next opening too.
    click(&mut h, "OK", Modifiers::NONE);
    let id = open(&mut h);
    assert_eq!(text(&sent(&h, id), "shapeName"), Some("Wedge"));
    assert_eq!(shown(&h).as_deref(), Some("Wedge"));
}

#[test]
fn a_recorded_outline_the_library_shape_no_longer_has_is_on_no_thumbnail() {
    let mut h = app(false);
    let old = json!({"subpaths": [{"closed": true, "knots": [[0, 0], [10, 0], [10, 90], [0, 90]]}]});
    let step = json!({"radius": 8, "shapeId": "test-wedge", "shapeName": "Wedge", "shapePath": old});
    let id = crate::panels::actions::open_recorded_editor(h.state_mut(), COMMAND, &step).unwrap();
    h.run_steps(4);
    assert_eq!(sent(&h, id).get("shapePath"), Some(&old), "the step's own outline");
    // A click on the library's thumbnail of that name takes the library's outline.
    let group = listed(&mut h).0.into_iter().find(|(_, shapes)| shapes.iter().any(|shape| shape == "Wedge")).unwrap().0;
    open_picker(&mut h);
    expand(&mut h, &group);
    pick(&mut h, "Wedge");
    assert_eq!(sent(&h, id).get("shapePath"), Some(&outline(&h, "Wedge", 0)));
}
