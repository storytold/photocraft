use craft::draw::ui::paths::{PathsEvent, PathsFooterButton};
use craft::keymap::Mods;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::paths_panel::apply;
use crate::PhotocraftApp;
use crate::dialogs::{self, alerts};
use crate::direct_select::PathRef;
use crate::panels::{region_versions, timeline_ui};

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> H {
    harness_with(|_, _| {})
}

fn harness_with(panel: fn(&mut PhotocraftApp, &mut egui::Ui)) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 24, "height": 24})).unwrap();
    app.run("path.set", json!({"name": "Outline", "path": {"subpaths": []}})).unwrap();
    apply(&mut app, PathsEvent::Select(Some(PathRef::Saved(0))));
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(740.0, 480.0)).build_ui_state(
        move |ui, app| {
            panel(app, ui);
            dialogs::run(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(3);
    h
}

fn trash(h: &mut H, mods: Mods) {
    apply(h.state_mut(), PathsEvent::footer(PathsFooterButton::Delete, vec![PathRef::Saved(0)], mods));
    h.run_steps(4);
}

fn steps(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

#[test]
fn trash_names_the_path_and_only_yes_deletes_it() {
    let mut h = harness();
    let before = steps(&h);
    for button in ["No", "Escape", "Yes"] {
        trash(&mut h, Mods::default());
        assert_eq!(steps(&h), before);
        h.get_by_label("Delete the path \"Outline\"?");
        if button == "Escape" {
            h.key_press(egui::Key::Escape);
        } else {
            h.get_by_role_and_label(Role::Button, button).click();
        }
        h.run_steps(4);
        assert!(!alerts::prompt_open(h.state()));
        if button != "Yes" {
            assert_eq!(steps(&h), before);
            assert_eq!(h.state().ui.selected_path.as_deref(), Some("Outline"));
            assert_eq!(h.state().session.active().unwrap().doc.paths.len(), 1);
        }
    }
    let st = h.state().session.active().unwrap();
    assert!(st.doc.paths.is_empty());
    assert_eq!(steps(&h), before + 1);
    assert_eq!(st.history.undo_label(), Some("Delete Path"));
    assert!(h.state().ui.selected_path.is_none());
}

#[test]
fn alt_click_skips_the_question() {
    let mut h = harness();
    trash(&mut h, Mods::ALT);
    assert!(!alerts::prompt_open(h.state()));
    assert!(h.state().session.active().unwrap().doc.paths.is_empty());
    assert!(h.state().ui.selected_path.is_none());
}

fn confirm(h: &mut H, choice: &str) -> Value {
    let id = h.state().framework.dialogs.stack().top().unwrap();
    let (request, _) = crate::control::ControlRequest::new("ui.dialog.confirm", json!({"dialog": id.value().to_string(), "choice": choice}));
    let ctx = h.ctx.clone();
    match crate::control::handle(h.state_mut(), &ctx, &request) {
        crate::control::Reply::Done(value) => value,
        _ => panic!("expected an immediate reply"),
    }
}

#[test]
fn confirmation_checks_permission_and_never_deletes_a_replacement() {
    let mut h = harness();
    trash(&mut h, Mods::default());
    h.state_mut().services.automation_command = Some(Box::new(|id, params| {
        assert_eq!((id, params), ("path.delete", &json!({"name": "Outline"})));
        Err(photocraft_engine::EngineError::Other("deletion denied".into()))
    }));
    assert_eq!(confirm(&mut h, "yes")["error"], "deletion denied");
    assert_eq!(h.state().session.active().unwrap().doc.paths.len(), 1);
    h.state_mut().services.automation_command = None;
    h.state_mut().run("path.delete", json!({"name": "Outline"})).unwrap();
    h.state_mut().run("path.set", json!({"name": "Outline", "path": {"subpaths": []}})).unwrap();
    assert_eq!(confirm(&mut h, "yes")["ok"], false);
    assert_eq!(confirm(&mut h, "no")["ok"], true);
    assert_eq!(h.state().session.active().unwrap().doc.paths.len(), 1);
}

#[test]
fn trashing_a_shape_path_cannot_delete_a_saved_path_named_layer() {
    let mut h = harness();
    let app = h.state_mut();
    app.run("path.set", json!({"name": "layer", "saved": true, "path": {"subpaths": []}})).unwrap();
    app.run("shape.create", json!({"kind": "ellipse", "rect": [2, 2, 10, 10]})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    for mods in [Mods::default(), Mods::ALT] {
        apply(app, PathsEvent::footer(PathsFooterButton::Delete, vec![PathRef::Layer(layer.0)], mods));
        assert!(app.ui.status_error);
        assert!(!alerts::prompt_open(app));
        assert!(app.session.active().unwrap().doc.paths.iter().any(|p| p.name == "layer"));
    }
}

#[test]
fn trash_click_on_saved_layer_leaves_the_active_layers_path() {
    for (with_mask, modifiers) in [(false, egui::Modifiers::NONE), (false, egui::Modifiers::ALT), (true, egui::Modifiers::NONE)] {
        let mut h = harness_with(|app, ui| region_versions::show_panel(app, ui, "paths"));
        let app = h.state_mut();
        app.run("path.set", json!({"name": "layer", "saved": true, "path": {"subpaths": []}})).unwrap();
        if with_mask {
            add_mask(app);
        } else {
            app.run("shape.create", json!({"kind": "ellipse", "rect": [2, 2, 10, 10]})).unwrap();
        }
        let layer = app.session.active().unwrap().active_layer.unwrap();
        apply(app, PathsEvent::Select(Some(PathRef::Layer(layer.0))));
        h.run_steps(3);
        if with_mask {
            h.get_by_role_and_label(Role::Button, "Delete Vector Mask");
        }
        apply(h.state_mut(), PathsEvent::Select(Some(PathRef::Saved(1))));
        h.run_steps(3);

        let pos = h.get_by_role_and_label(Role::Button, "Delete current path").rect().center();
        h.event(egui::Event::PointerMoved(pos));
        for pressed in [true, false] {
            h.event_modifiers(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers }, modifiers);
        }
        h.run_steps(4);
        if !modifiers.alt {
            h.get_by_label("Delete the path \"layer\"?");
            assert_eq!(confirm(&mut h, "yes")["ok"], true);
        }
        assert!(!alerts::prompt_open(h.state()));
        let st = h.state().session.active().unwrap();
        let remaining = st.doc.layer(layer).unwrap();
        assert!(if with_mask { remaining.vector_mask.is_some() } else { matches!(remaining.content, photocraft_doc::LayerContent::Shape(_)) });
        assert!(!st.doc.paths.iter().any(|p| p.name == "layer"));
        assert_eq!(st.doc.paths[0].name, "Outline");
    }
}

#[test]
fn footer_fallback_never_switches_a_saved_layer_target_to_another_path() {
    let mut h = harness();
    let app = h.state_mut();
    app.run("path.set", json!({"name": "layer", "saved": true, "path": {"subpaths": []}})).unwrap();
    app.run("path.set", json!({"name": "work", "path": {"subpaths": []}})).unwrap();
    add_mask(app);
    apply(app, PathsEvent::Select(Some(PathRef::Saved(1))));
    apply(app, PathsEvent::footer(PathsFooterButton::Delete, vec![], Mods::ALT));
    let st = app.session.active().unwrap();
    assert!(!st.doc.paths.iter().any(|p| p.name == "layer"));

    // A command can remove the selected path without a panel click to clear the target.
    app.run("path.set", json!({"name": "layer", "saved": true, "path": {"subpaths": []}})).unwrap();
    apply(app, PathsEvent::Select(Some(PathRef::Saved(1))));
    app.run("path.delete", json!({"name": "layer", "saved": true})).unwrap();
    apply(app, PathsEvent::footer(PathsFooterButton::Delete, vec![], Mods::ALT));
    let st = app.session.active().unwrap();
    assert!(st.doc.work_path.is_some());
    assert!(st.doc.layer(st.active_layer.unwrap()).unwrap().vector_mask.is_some());
}

fn add_mask(app: &mut PhotocraftApp) -> PathRef {
    let added = app.run("layer.new.layer", json!({"name": "Masked"})).unwrap();
    app.run("layer.vectorMask.revealAll", json!({})).unwrap();
    PathRef::Layer(added["layer"].as_u64().unwrap())
}

#[test]
fn locked_vector_mask_refuses_the_whole_selection_before_deletion() {
    let mut h = harness();
    let mask = add_mask(h.state_mut());
    h.state_mut().run("layer.lockLayers", json!({"all": true})).unwrap();
    let before = steps(&h);
    let locked = "layer \"Masked\" is locked";
    for rows in [vec![mask], vec![PathRef::Saved(0), mask]] {
        apply(h.state_mut(), PathsEvent::footer(PathsFooterButton::Delete, rows.clone(), Mods::default()));
        let reply = confirm(&mut h, "yes");
        assert_eq!(reply["ok"], false);
        assert_eq!(reply["error"], locked);
        assert!(alerts::prompt_open(h.state()));
        assert_eq!(confirm(&mut h, "no")["ok"], true);

        apply(h.state_mut(), PathsEvent::footer(PathsFooterButton::Delete, rows, Mods::ALT));
        assert_eq!(h.state().ui.status, locked);
        assert!(!alerts::prompt_open(h.state()));
        assert_eq!(steps(&h), before);
        let st = h.state().session.active().unwrap();
        assert_eq!(st.doc.paths[0].name, "Outline");
        assert!(st.doc.layer(st.active_layer.unwrap()).unwrap().vector_mask.is_some());
    }
}

#[test]
fn control_yes_reports_an_execution_error_and_clears_a_deleted_target() {
    let mut h = harness();
    let mask = add_mask(h.state_mut());
    apply(h.state_mut(), PathsEvent::Select(Some(PathRef::Saved(0))));
    apply(h.state_mut(), PathsEvent::footer(PathsFooterButton::Delete, vec![PathRef::Saved(0), mask], Mods::default()));
    // The session can refuse a command as it runs, even after the dialog's checks pass.
    h.state_mut().session.authorize =
        Some(|id, _| if id == "layer.vectorMask.delete" { Err(photocraft_engine::EngineError::Other("mask deletion refused".into())) } else { Ok(()) });
    let reply = confirm(&mut h, "yes");
    assert_eq!(reply["ok"], false);
    assert_eq!(reply["error"], "mask deletion refused");
    assert!(h.state().session.active().unwrap().doc.paths.is_empty());
    assert!(h.state().ui.selected_path.is_none());
}

#[test]
fn trash_pauses_playback_and_only_unchanged_cancellation_resumes_it() {
    let mut h = harness_with(|app, ui| region_versions::show_panel(app, ui, "timeline"));
    h.state_mut().run("timeline.create", json!({"duration": 600, "fps": 30.0})).unwrap();
    let play = |h: &mut H| {
        h.run_steps(3);
        h.get_by_label(craft::timeline::ui::TransportWords::default().play_stop.as_str()).click();
        h.run_steps(2);
        let now = h.ctx.input(|i| i.time);
        timeline_ui::end_preroll(h.state_mut(), now);
        h.run_steps(4);
        assert!(h.state().ui.timeline.playing());
    };
    play(&mut h);
    for choice in ["no", "escape", "changed", "yes"] {
        trash(&mut h, Mods::default());
        assert!(alerts::prompt_open(h.state()));
        assert!(!h.state().ui.timeline.playing());
        let revision = h.state().session.active().unwrap().revision;
        h.run_steps(4);
        assert_eq!(h.state().session.active().unwrap().revision, revision);
        match choice {
            "escape" => {
                h.key_press(egui::Key::Escape);
                h.run_steps(4);
            }
            "changed" => {
                h.state_mut().run("timeline.setFrame", json!({"frame": 0})).unwrap();
                assert_eq!(confirm(&mut h, "no")["ok"], true);
            }
            _ => assert_eq!(confirm(&mut h, choice)["ok"], true),
        }
        assert!(!alerts::prompt_open(h.state()));
        assert_eq!(h.state().ui.timeline.playing(), matches!(choice, "no" | "escape"));
        if choice == "changed" {
            play(&mut h);
        }
    }
    assert!(h.state().session.active().unwrap().doc.paths.is_empty());
}
