//! #7321: with Path Selection, Copy copies the selected path components and Paste adds them to the
//! shape layer's path, in place, instead of making a new shape layer.

use egui::{Key, Modifiers};
use photocraft_doc::{LayerContent, LayerId, Path};
use serde_json::json;

use crate::PhotocraftApp;
use crate::direct_select::PathRef;
use crate::state::Tool;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app
}

fn layers(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.layers.len()
}

fn shape_path(app: &PhotocraftApp, id: u64) -> Path {
    let st = app.session.active().unwrap();
    let LayerContent::Shape(sh) = &st.doc.layer(LayerId(id)).unwrap().content else { panic!("shape") };
    sh.path.clone()
}

fn invoke(app: &mut PhotocraftApp, id: &str) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, json!({})).unwrap();
}

#[test]
fn copy_and_paste_add_the_component_to_the_shape_layer() {
    let mut app = app();
    let id = app.run("shape.create", json!({"kind": "rect", "rect": [100, 300, 200, 200], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
    app.sync_views();
    app.ui.tool = Tool::PathSelection;
    crate::path_components::press(&mut app, [100.0, 400.0], false);
    assert!(matches!(crate::path_components::selected(&app), Some((PathRef::Layer(l), ..)) if l == id), "the rectangle is selected");
    let (n, before) = (layers(&app), shape_path(&app, id));
    crate::canvas::testing::key(&mut app, Key::C, Modifiers::COMMAND);
    crate::canvas::testing::key(&mut app, Key::V, Modifiers::COMMAND);
    assert_eq!(layers(&app), n, "no new layer");
    let after = shape_path(&app, id);
    assert_eq!(after.components().len(), before.components().len() + 1, "one more component");
    assert_eq!(after.subpaths.last().map(|s| &s.knots), before.subpaths.first().map(|s| &s.knots), "pasted in place");
    let (r, _, heads) = crate::path_components::selected(&app).expect("the pasted component is selected");
    assert_eq!((r, heads), (PathRef::Layer(id), vec![before.subpaths.len()]));
    assert!(app.session.undo());
    assert_eq!(shape_path(&app, id), before, "one History step");
}

#[test]
fn paste_in_place_adds_the_copied_components_not_older_pixels() {
    let mut app = app();
    let id = app.run("shape.create", json!({"kind": "rect", "rect": [100, 300, 200, 200], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
    app.sync_views();
    let background = app.session.active().unwrap().doc.layers[0].id;
    app.session.select_layer(background).unwrap();
    invoke(&mut app, "edit.copy");
    app.session.select_layer(LayerId(id)).unwrap();
    app.ui.tool = Tool::PathSelection;
    crate::path_components::press(&mut app, [100.0, 400.0], false);
    let (n, before) = (layers(&app), shape_path(&app, id));
    invoke(&mut app, "edit.copy");
    invoke(&mut app, "edit.pasteSpecial.pasteInPlace");
    assert_eq!(layers(&app), n, "the older pixels are not pasted as a layer");
    let after = shape_path(&app, id);
    assert_eq!(after.components().len(), before.components().len() + 1, "one more component");
    assert_eq!(after.subpaths.last().map(|s| &s.knots), before.subpaths.first().map(|s| &s.knots), "pasted in place");
}

#[test]
fn pixels_copied_after_the_components_paste_as_pixels() {
    let mut app = app();
    let id = app.run("shape.create", json!({"kind": "rect", "rect": [100, 300, 200, 200], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
    app.sync_views();
    app.ui.tool = Tool::PathSelection;
    crate::path_components::press(&mut app, [100.0, 400.0], false);
    invoke(&mut app, "edit.copy");
    let before = shape_path(&app, id);
    app.ui.tool = Tool::Move;
    let background = app.session.active().unwrap().doc.layers[0].id;
    app.session.select_layer(background).unwrap();
    invoke(&mut app, "edit.copy");
    let n = layers(&app);
    invoke(&mut app, "edit.paste");
    assert!(layers(&app) > n, "the pixels paste as a layer");
    assert_eq!(shape_path(&app, id), before, "the shape keeps its components");
}

#[test]
fn an_image_copied_elsewhere_before_the_components_does_not_win_paste() {
    let image = Some((4, 4, vec![200u8; 4 * 4 * 4]));
    let services = crate::Services { clipboard_get_image: Some(Box::new(move || Ok(image.clone()))), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    let id = app.run("shape.create", json!({"kind": "rect", "rect": [100, 300, 200, 200], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
    app.sync_views();
    app.ui.tool = Tool::PathSelection;
    crate::path_components::press(&mut app, [100.0, 400.0], false);
    let (n, before) = (layers(&app), shape_path(&app, id));
    invoke(&mut app, "edit.copy");
    invoke(&mut app, "edit.paste");
    assert_eq!(layers(&app), n, "the older image is not pasted");
    assert!(shape_path(&app, id).components().len() > before.components().len(), "the components are pasted");
}

/// #7842: an image pasted after the components were copied is the newer copy while the browser
/// still reads it, so neither Paste adds the older components. An unavailable clipboard does not
/// hide them.
#[test]
fn components_do_not_paste_while_a_newer_image_is_being_read() {
    let pending = std::rc::Rc::new(std::cell::Cell::new(true));
    let is_pending = pending.clone();
    let services = crate::Services {
        clipboard_get_image: Some(Box::new(|| Err("no image yet".into()))),
        clipboard_image_pending: Some(Box::new(move || is_pending.get())),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    let id = app.run("shape.create", json!({"kind": "rect", "rect": [100, 300, 200, 200], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
    app.sync_views();
    app.ui.tool = Tool::PathSelection;
    crate::path_components::press(&mut app, [100.0, 400.0], false);
    invoke(&mut app, "edit.copy");
    let before = shape_path(&app, id);
    let ctx = app.ctx().clone();
    for paste in ["edit.paste", "edit.pasteSpecial.pasteInPlace"] {
        pending.set(true);
        let error = crate::menus::invoke(&mut app, &ctx, paste, json!({})).unwrap_err().to_string();
        assert!(error.contains("no image yet"), "{paste} reports the read: {error}");
        assert_eq!(shape_path(&app, id), before, "{paste} adds nothing while the image is read");
        pending.set(false);
        invoke(&mut app, paste);
        assert!(shape_path(&app, id).components().len() > before.components().len(), "{paste} adds the components");
        assert!(app.session.undo());
    }
}

#[test]
fn a_locked_shape_layer_refuses_the_components_instead_of_the_work_path_taking_them() {
    let mut app = app();
    let id = app.run("shape.create", json!({"kind": "rect", "rect": [100, 300, 200, 200], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
    app.sync_views();
    app.ui.tool = Tool::PathSelection;
    crate::path_components::press(&mut app, [100.0, 400.0], false);
    invoke(&mut app, "edit.copy");
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    let before = shape_path(&app, id);
    let ctx = app.ctx().clone();
    assert!(crate::menus::invoke(&mut app, &ctx, "edit.paste", json!({})).is_err(), "Paste is refused");
    assert!(app.session.active().unwrap().doc.work_path.is_none(), "no Work Path is made");
    assert_eq!(shape_path(&app, id), before);
}

#[test]
fn copied_components_alone_enable_purge_clipboard_in_the_menu() {
    let mut app = app();
    let purge = |app: &PhotocraftApp| crate::menus::menu_rows(app).into_iter().find(|r| r.command.id == "edit.purge.clipboard").map(|r| r.enabled);
    assert_eq!(purge(&app), Some(false), "nothing is copied yet");
    let empty = crate::menus::facts::key(&app);
    // Only the component clipboard changes, as when Copy leaves every other menu input as it was.
    app.session.path_clipboard = Some((Path::default(), app.session.clipboard.revision()));
    assert_ne!(crate::menus::facts::key(&app), empty, "copied components change the menu state");
    assert_eq!(purge(&app), Some(true));
}

/// #33233: Cut with anchors selected cuts them out of the path; with none selected it still cuts pixels.
#[test]
fn cut_takes_the_selected_anchors_not_the_pixels_of_the_active_layer() {
    let mut app = app();
    app.run("layer.new.layer", json!({"name": "Red"})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 150})).unwrap();
    app.run("edit.fill", json!({"use": "color", "color": "#dc1e1e"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let path = json!({"subpaths": [
        {"closed": true, "knots": [[100, 300], [300, 300], [300, 500], [100, 500]]},
        {"closed": false, "knots": [[400, 300], [700, 300]]},
    ]});
    app.run("path.set", json!({"name": "Path 1", "path": path})).unwrap();
    app.sync_views();
    app.ui.selected_path = Some("Path 1".into());
    app.ui.tool = Tool::DirectSelection;
    let saved = |app: &PhotocraftApp| app.session.active().unwrap().doc.paths[0].path.clone();
    let last_step = |app: &PhotocraftApp| app.session.active().unwrap().history.undo_label().map(str::to_string);
    let (before, pixels) = (saved(&app), app.session.active().unwrap().doc.layers.clone());
    for (mods, left) in [(Modifiers::NONE, vec![vec![[300.0, 500.0], [100.0, 500.0], [100.0, 300.0]]]), (Modifiers::ALT, vec![])] {
        crate::canvas::testing::click(&mut app, [300.0, 300.0], mods);
        crate::canvas::testing::key(&mut app, Key::X, Modifiers::COMMAND);
        let after = saved(&app);
        let (line, square) = after.subpaths.split_last().unwrap();
        let square: Vec<Vec<[f64; 2]>> = square.iter().map(|sp| sp.knots.iter().map(|k| [k.anchor.x, k.anchor.y]).collect()).collect();
        assert_eq!(square, left, "{mods:?}");
        assert!(after.subpaths.iter().all(|sp| !sp.closed), "{mods:?}: the square is open or gone");
        assert_eq!(Some(line), before.subpaths.last(), "{mods:?}: the line is unchanged");
        assert_eq!(app.session.active().unwrap().doc.layers, pixels, "{mods:?}: no pixel changes");
        assert_eq!(last_step(&app).as_deref(), Some("Cut Path"), "{mods:?}");
        if mods == Modifiers::NONE {
            crate::canvas::testing::key(&mut app, Key::X, Modifiers::COMMAND);
            assert_eq!(saved(&app).subpaths, std::slice::from_ref(line), "the anchors left are selected: a second Cut takes the rest");
            assert!(app.session.undo());
        }
        assert!(app.session.undo());
        assert_eq!(saved(&app), before, "{mods:?}: one History step");
    }
    crate::canvas::testing::click(&mut app, [200.0, 300.0], Modifiers::NONE);
    assert!(app.ui.direct_selection.segment.is_some());
    crate::canvas::testing::key(&mut app, Key::X, Modifiers::COMMAND);
    assert_eq!((saved(&app), &app.session.active().unwrap().doc.layers), (before.clone(), &pixels), "a selected segment is refused");
    app.ui.direct_selection = Default::default();
    app.ui.selected_path = None;
    crate::canvas::testing::key(&mut app, Key::X, Modifiers::COMMAND);
    assert_eq!((saved(&app), last_step(&app).as_deref()), (before, Some("Cut Pixels")));
    assert_ne!(app.session.active().unwrap().doc.layers, pixels);
}

/// #33233: a live shape asks before a Cut opens its path, and Yes cuts every selected anchor.
#[test]
fn cut_on_a_live_shape_asks_first() {
    let mut app = app();
    let id = app.run("shape.create", json!({"kind": "rect", "rect": [100, 300, 200, 200], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
    app.sync_views();
    app.ui.tool = Tool::DirectSelection;
    let before = shape_path(&app, id);
    let idle = crate::menus::facts::key(&app);
    crate::canvas::testing::click(&mut app, [300.0, 400.0], Modifiers::NONE);
    assert!(app.ui.direct_selection.segment.is_some());
    assert_ne!(crate::menus::facts::key(&app), idle, "the menu is read again");
    assert!(crate::menus::is_enabled(&app, "edit.cut"), "with a segment selected Cut can be chosen, and says why it is refused");
    crate::canvas::testing::click(&mut app, [300.0, 300.0], Modifiers::NONE);
    crate::canvas::testing::click(&mut app, [300.0, 500.0], Modifiers::SHIFT);
    invoke(&mut app, "edit.cut");
    assert_eq!(shape_path(&app, id), before, "nothing changes before the answer");
    let ctx = app.ctx().clone();
    let question = crate::dialogs::live_shape_prompt::open_question(&app).expect("the question is open");
    app.framework.dialogs.set_json_field(&ctx, question, "choice", json!("proceed")).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, question).unwrap();
    let left: Vec<[f64; 2]> = shape_path(&app, id).subpaths.iter().flat_map(|sp| sp.knots.iter().map(|k| [k.anchor.x, k.anchor.y])).collect();
    assert_eq!(left, [[100.0, 500.0], [100.0, 300.0]], "the left edge stays");
}

/// #33233: an image from another app that can't be read for now would be read, and win, at Paste: the cut is refused.
/// With no clipboard to read at all it goes through.
#[test]
fn cut_is_refused_while_the_system_clipboard_cannot_be_read() {
    // `unmirrored`: the pixels are our own copy, made with Export Clipboard off, which Paste keeps when a read fails.
    for (gone, unmirrored, components) in [(false, false, 1), (false, true, 1), (true, false, 0), (true, true, 0)] {
        let services = crate::Services {
            clipboard_get_image: Some(Box::new(|| Err("clipboard is busy".into()))),
            clipboard_unreadable: Some(Box::new(move || gone)),
            ..Default::default()
        };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
        // Pixels copied earlier; another app may have copied an image since.
        app.run("select.all", json!({})).unwrap();
        app.session.execute("edit.copy", json!({})).unwrap();
        app.clip_unmirrored = unmirrored;
        app.run("select.deselect", json!({})).unwrap();
        app.run("path.set", json!({"name": "Path 1", "path": {"subpaths": [{"closed": true, "knots": [[100, 300], [300, 300], [300, 500]]}]}})).unwrap();
        app.sync_views();
        app.ui.selected_path = Some("Path 1".into());
        app.ui.tool = Tool::DirectSelection;
        crate::canvas::testing::click(&mut app, [300.0, 300.0], Modifiers::ALT);
        let ctx = app.ctx().clone();
        assert_eq!(crate::menus::invoke(&mut app, &ctx, "edit.cut", json!({})).is_err(), !gone, "no clipboard at all: {gone}, unmirrored: {unmirrored}");
        assert_eq!(app.session.active().unwrap().doc.paths[0].path.components().len(), components, "no clipboard at all: {gone}, unmirrored: {unmirrored}");
    }
}

/// #7321: Copy removes nothing, so an image from another app that can't be read for now does not stop it, as before Cut
/// existed; Paste then pastes the components.
#[test]
fn copy_still_copies_while_the_system_clipboard_cannot_be_read() {
    for gone in [false, true] {
        let services = crate::Services {
            clipboard_get_image: Some(Box::new(|| Err("clipboard is busy".into()))),
            clipboard_unreadable: Some(Box::new(move || gone)),
            ..Default::default()
        };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
        app.run("select.all", json!({})).unwrap();
        app.session.execute("edit.copy", json!({})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        app.run("path.set", json!({"name": "Path 1", "path": {"subpaths": [{"closed": true, "knots": [[100, 300], [300, 300], [300, 500]]}]}})).unwrap();
        app.sync_views();
        app.ui.selected_path = Some("Path 1".into());
        app.ui.tool = Tool::DirectSelection;
        crate::canvas::testing::click(&mut app, [300.0, 300.0], Modifiers::ALT);
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, "edit.copy", json!({})).unwrap_or_else(|e| panic!("Copy is not refused (no clipboard at all: {gone}): {e}"));
        assert!(photocraft_engine::path_edit_cmds::components_copied_last(&app.session), "the components are the copy (no clipboard at all: {gone})");
    }
}
