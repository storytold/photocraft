//! #30762: a lock can temporarily force other boxes on without overwriting their draft values.

use egui::accesskit::{Role, Toggled};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::new_layer_ui::testing::set;

fn app() -> Box<PhotocraftApp> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 20, "height": 20})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    PhotocraftApp::new(s, crate::Services::default())
}

#[test]
fn nested_locks_restore_the_individual_boxes_and_block_edits_while_disabled() {
    let mut h = app_harness(app());
    let id = super::open_lock_layers(h.state_mut());
    let check = |h: &egui_kittest::Harness<'_, Box<PhotocraftApp>>, label: &str, checked: bool, disabled: bool| {
        let row = h.get_by_role(Role::Dialog).get_by_role_and_label(Role::CheckBox, label);
        assert_eq!(row.accesskit_node().is_disabled(), disabled, "{label}");
        assert_eq!(row.accesskit_node().toggled(), Some(if checked { Toggled::True } else { Toggled::False }), "{label}");
    };
    set(h.state_mut(), id, "position", json!(true)).unwrap();
    set(h.state_mut(), id, "pixels", json!(true)).unwrap();
    h.run_steps(4);
    check(&h, "Transparency", true, true);
    check(&h, "Position", true, false);
    check(&h, "Prevent Auto-Nesting", false, false);
    assert!(set(h.state_mut(), id, "transparency", json!(false)).is_err());

    set(h.state_mut(), id, "all", json!(true)).unwrap();
    h.run_steps(3);
    for label in ["Transparency", "Image", "Position", "Prevent Auto-Nesting"] {
        check(&h, label, true, true);
    }
    assert!(set(h.state_mut(), id, "pixels", json!(false)).is_err());
    let inspected = crate::control::inspect(h.state(), h.state().ctx());
    let fields = &inspected["dialogs"][0]["fields"];
    assert_eq!(fields["artboard"], true);
    assert_eq!(fields["transparency"], true);

    set(h.state_mut(), id, "all", json!(false)).unwrap();
    h.run_steps(3);
    check(&h, "Image", true, false);
    check(&h, "Transparency", true, true);
    check(&h, "Position", true, false);
    check(&h, "Prevent Auto-Nesting", false, false);
    set(h.state_mut(), id, "pixels", json!(false)).unwrap();
    h.run_steps(3);
    check(&h, "Transparency", false, false);
}

#[test]
fn stored_image_and_confirmed_all_seed_the_next_opening() {
    let mut app = app();
    app.run(super::LOCK_LAYERS, json!({"pixels":true})).unwrap();
    let id = super::open_lock_layers(&mut app);
    set(&mut app, id, "pixels", json!(false)).unwrap();
    let inspected = crate::control::inspect(&app, app.ctx());
    assert_eq!(inspected["dialogs"][0]["fields"]["transparency"], true);
    set(&mut app, id, "transparency", json!(false)).unwrap();
    set(&mut app, id, "all", json!(true)).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();

    let id = super::open_lock_layers(&mut app);
    set(&mut app, id, "all", json!(false)).unwrap();
    let inspected = crate::control::inspect(&app, app.ctx());
    for key in ["pixels", "position", "artboard"] {
        assert_eq!(inspected["dialogs"][0]["fields"][key], true, "{key}");
    }
    assert!(set(&mut app, id, "transparency", json!(false)).is_err());
}

#[test]
fn reticking_a_stored_image_lock_stores_transparency_as_shown() {
    let mut app = app();
    app.run(super::LOCK_LAYERS, json!({"pixels":true})).unwrap();
    let id = super::open_lock_layers(&mut app);
    set(&mut app, id, "pixels", json!(false)).unwrap();
    set(&mut app, id, "transparency", json!(false)).unwrap();
    set(&mut app, id, "pixels", json!(true)).unwrap();
    let inspected = crate::control::inspect(&app, app.ctx());
    assert_eq!(inspected["dialogs"][0]["fields"]["transparency"], true);
    // OK sends the same projection, whichever way Image got ticked; the engine keeps Image alone for both.
    let drafts = |key: &str| key == "pixels";
    for apply_all in [false, true] {
        assert_eq!(super::lock_values(drafts, apply_all)["transparency"], true);
    }
    let runs = |app: &PhotocraftApp| app.session.journal.iter().filter(|(id, _)| id == super::LOCK_LAYERS).count();
    let before = runs(&app);
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert_eq!(runs(&app), before + 1, "OK runs Lock Layers once");
    let (_, submitted) = app.session.journal.last().cloned().unwrap();
    assert_eq!(submitted["transparency"], true, "OK submits the projected Transparency, not the raw draft");
    assert_eq!(submitted["pixels"], true);
    let st = app.session.active().unwrap();
    let locks = st.doc.layer(st.active_layer().unwrap()).unwrap().locks;
    assert_eq!(locks, photocraft_doc::Locks { pixels: true, ..Default::default() });
}

#[test]
fn confirming_a_shortcut_all_lock_keeps_all_alone() {
    let mut app = app();
    app.run(super::LOCK_LAYERS, json!({})).unwrap();
    let mut h = app_harness(app);
    super::open_lock_layers(h.state_mut());
    h.run_steps(4);
    h.get_by_role(Role::Dialog).get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    assert!(h.query_by_role(Role::Dialog).is_none());

    let locks = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        st.doc.layer(st.active_layer().unwrap()).unwrap().locks
    };
    assert_eq!(locks(h.state()), photocraft_doc::Locks { all: true, ..Default::default() });

    let id = super::open_lock_layers(h.state_mut());
    set(h.state_mut(), id, "all", json!(false)).unwrap();
    let inspected = crate::control::inspect(h.state(), h.state().ctx());
    for key in ["transparency", "pixels", "position", "artboard"] {
        assert_eq!(inspected["dialogs"][0]["fields"][key], false, "{key}");
    }
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    assert_eq!(locks(h.state()), photocraft_doc::Locks::default());
}
