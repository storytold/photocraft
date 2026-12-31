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

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 24, "height": 24})).unwrap();
    app.run("path.set", json!({"name": "Outline", "path": {"subpaths": []}})).unwrap();
    apply(&mut app, PathsEvent::Select(Some(PathRef::Saved(0))));
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(740.0, 480.0)).build_ui_state(|ui, app| dialogs::run(app, ui), app);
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
