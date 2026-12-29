//! Layer › Layer Mask is greyed as a whole on a layer with Lock All, with several layers selected and with none, while
//! the Layers panel still adds a mask to every selected layer (#30512).

use craft::layers::ui::panel::MenuTarget;
use craft::layers::ui::tree::LayerRowKey;
use craft::menu::Node;
use photocraft_engine::Session;
use serde_json::json;

use crate::PhotocraftApp;
use crate::panels::layers_tree::{PhotoLayers, row_menu};

/// A document with the pixel layers "One" and "Two" over the Background, "Two" active, and a selection.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.run("layer.new.layer", json!({"name": "One"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Two"})).unwrap();
    app.run("select.rect", json!({"x": 4, "y": 4, "width": 10, "height": 10})).unwrap();
    app
}

/// Whether the Layer Mask entry itself is enabled in the menu bar, so that it opens.
fn opens(app: &PhotocraftApp) -> bool {
    let bar = crate::menus::fresh_bar(app);
    let layer = bar.menus.iter().find(|menu| menu.title == "Layer").expect("the Layer menu");
    let entry = layer.children.iter().find_map(|node| match node {
        Node::Submenu { label, english, enabled, .. } if english.as_deref().unwrap_or(label) == "Layer Mask" => Some(*enabled),
        _ => None,
    });
    entry.expect("the submenu is listed")
}

/// How many layers have a mask.
fn masks(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.walk().iter().filter(|(_, _, l)| l.mask.is_some()).count()
}

const REVEAL_ALL: &str = "layer.layerMask.revealAll";

/// Whether the macOS menu bar holds the key of Reveal All.
fn native_key(app: &mut PhotocraftApp) -> bool {
    let ctx = app.ctx().clone();
    let bar = crate::menus::native_menu::laid_out(app, &ctx).bar;
    bar.items().into_iter().any(|item| item.command.id == REVEAL_ALL && item.shortcut.is_some())
}

#[test]
fn lock_all_and_no_layer_grey_the_entry_and_a_single_lock_does_not() {
    let empty = PhotocraftApp::new(Session::new(), crate::Services::default());
    assert!(!opens(&empty), "no document");
    let mut app = app();
    assert!(opens(&app));
    for lock in ["transparency", "pixels", "position"] {
        app.run("layer.lockLayers", json!({lock: true})).unwrap();
        assert!(opens(&app), "{lock}");
        app.run("layer.lockLayers", json!({lock: false})).unwrap();
    }
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    assert!(!opens(&app), "Lock All");
    app.run("layer.lockLayers", json!({"all": false})).unwrap();
    // The toggles and Delete of a mask that is there grey too.
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    assert!(opens(&app), "with a mask");
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    assert!(!opens(&app), "Lock All with a mask");
    app.run("select.deselectLayers", json!({})).unwrap();
    assert!(app.session.active().unwrap().doc.selection.is_some());
    assert!(!opens(&app), "no layer, with a selection");
    // Not measured, so unchanged: a Lock All of the group around the layer.
    app.run("layer.select", json!({"name": "One"})).unwrap();
    app.run("layer.new.groupFromLayers", json!({})).unwrap();
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    assert!(!opens(&app), "the locked group itself");
    app.run("layer.select", json!({"name": "One"})).unwrap();
    assert!(opens(&app), "a layer in it");
}

#[test]
fn several_layers_grey_the_entry_and_keep_the_panels_add_layer_mask() {
    let mut app = app();
    app.run("layer.select", json!({"name": "One", "mode": "add"})).unwrap();
    assert!(!opens(&app));
    let (click, _rx) = crate::ControlRequest::new("ui.menu.invoke", json!({"id": REVEAL_ALL}));
    let ctx = app.ctx().clone();
    let crate::control::Reply::Done(reply) = crate::control::handle(&mut app, &ctx, &click) else { panic!("an immediate reply") };
    assert!(reply.to_string().contains("one selected layer"), "a menu click is refused: {reply}");
    assert_eq!(masks(&app), 0);
    // Show All Menu Items, listed for a hidden row, does not open the entry.
    app.session.edit_prefs(|prefs| prefs.menus.hidden = vec![REVEAL_ALL.into()]);
    assert!(!opens(&app), "with a hidden row");
    app.session.edit_prefs(|prefs| prefs.menus.hidden.clear());

    let st = app.session.active().unwrap();
    let mut target = MenuTarget::new(st.active_layer.map(LayerRowKey::Layer));
    target.on_selection = true;
    let tree = PhotoLayers::new(&app, st, &Default::default(), false, None);
    let menu = row_menu(&app, &tree, &target);
    let add = menu.iter().find(|e| e.value().is_some_and(|v| v == "layer.layerMask.revealSelection"));
    assert!(add.is_some_and(|e| e.is_enabled()), "Add Layer Mask in the row menu");

    app.run("layer.layerMask.revealSelection", json!({})).unwrap();
    assert_eq!(masks(&app), 2);
    assert!(!opens(&app), "with masks");
}

#[test]
fn the_greyed_native_rows_give_up_their_keys() {
    let mut h = crate::shortcut_dispatch::tests::app_harness(app());
    h.state_mut().session.edit_prefs(|prefs| _ = prefs.shortcuts.insert(REVEAL_ALL.into(), "Cmd+Alt+Shift+J".into()));
    h.run_steps(3);
    assert!(native_key(h.state_mut()));
    h.state_mut().run("layer.select", json!({"name": "One", "mode": "add"})).unwrap();
    h.run_steps(3);
    assert!(!native_key(h.state_mut()), "a greyed native row would swallow the key");
    h.key_press_modifiers(egui::Modifiers::COMMAND | egui::Modifiers::ALT | egui::Modifiers::SHIFT, egui::Key::J);
    h.run_steps(3);
    assert_eq!(masks(h.state()), 2, "the key still masks both layers");
}
