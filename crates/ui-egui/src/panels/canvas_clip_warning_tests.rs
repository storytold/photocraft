//! #30112: on the Properties panel's Document page, a W, an H or an orientation that makes a side of the canvas shorter
//! asks first, with Proceed (Enter), Cancel (Escape) and an unticked "Don't show again". Proceed sets the size asked
//! for around the centre in one step; Cancel changes nothing. Larger sizes and `image.canvasSize` itself never ask.

use std::sync::Arc;

use craft::settings::testing::MemoryFiles;
use egui::accesskit::{Role, Toggled};
use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use photocraft_engine::prefs::RESET_WARNING_DIALOGS;
use serde_json::{Value, json};

use super::properties;
use crate::PhotocraftApp;
use crate::dialogs::alerts;
use crate::dialogs::canvas_clip_warning::{CanvasClipAsk, PREF};

type H = Harness<'static, Box<PhotocraftApp>>;

const MESSAGE: &str = "The new canvas is smaller than the current one, so part of the image will be cut off. Resize the canvas anyway?";
const SKIP: &str = "Don't show again";

/// The Document page and the dialogs over an 800 × 600 px document: a white Background below "Ink", a block from
/// (300, 200) to (500, 400) in the middle; no layer is selected.
fn harness_over(services: crate::Services) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 800, "height": 600, "resolution": 72, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Ink"})).unwrap();
    app.run("select.rect", json!({"x": 300, "y": 200, "width": 200, "height": 200})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("select.deselectLayers", json!({})).unwrap();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1000.0, 800.0)).with_max_steps(64).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            crate::i18n::with_language(crate::i18n::Lang::EN, || {
                ui.scope(|ui| {
                    ui.set_max_width(300.0);
                    properties(app, ui);
                });
                crate::dialogs::run(app, ui);
            });
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn harness() -> H {
    harness_over(crate::Services::default())
}

/// Types `text` into the field `label` and presses Enter.
fn type_into(h: &mut H, label: &str, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, label).click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.event(Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(Key::Enter);
    h.run_steps(6);
}

fn click(h: &mut H, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).click();
    h.run_steps(6);
}

fn press(h: &mut H, key: Key) {
    h.key_press(key);
    h.run_steps(6);
}

fn asking(h: &H) -> bool {
    alerts::prompt_tagged::<CanvasClipAsk>(h.state()).is_some()
}

fn size(h: &H) -> (u32, u32) {
    let size = h.state().session.active().unwrap().doc.size;
    (size.width, size.height)
}

fn steps(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

/// The top left corner of the block.
fn block(h: &H) -> (i32, i32) {
    let st = h.state().session.active().unwrap();
    let ink = st.doc.walk().into_iter().find(|(_, _, layer)| layer.name == "Ink").unwrap().2;
    let bounds = ink.surface().unwrap().content_bounds();
    (bounds.x0, bounds.y0)
}

/// The W and H the panel shows.
fn shown(h: &H) -> [String; 2] {
    ["W", "H"].map(|label| h.get_by_role_and_label(Role::SpinButton, label).accesskit_node().value().unwrap_or_default())
}

fn is_on(h: &H, button: &str) -> bool {
    h.get_by_role_and_label(Role::Button, button).accesskit_node().toggled() == Some(Toggled::True)
}

fn control(h: &mut H, method: &str, params: Value) -> Value {
    let ctx = h.ctx.clone();
    let (request, _reply) = crate::control::ControlRequest::new(method, params);
    let reply = match crate::control::handle(h.state_mut(), &ctx, &request) {
        crate::control::Reply::Done(value) => value,
        _ => panic!("{method}: expected an immediate reply"),
    };
    h.run_steps(6);
    reply
}

#[test]
fn a_smaller_side_asks_first_and_enter_cuts_around_the_centre_in_one_step() {
    for (field, text, cut, corner) in [("W", "400", (400, 600), (100, 200)), ("H", "300", (800, 300), (300, 50))] {
        let mut h = harness();
        let before = steps(&h);
        type_into(&mut h, field, text);
        assert!(asking(&h), "{field} {text} asks");
        assert_eq!((size(&h), steps(&h)), ((800, 600), before), "nothing changes before the answer");
        h.get_by_label(MESSAGE);
        h.get_by_role_and_label(Role::Button, "Proceed");
        h.get_by_role_and_label(Role::Button, "Cancel");
        assert_eq!(h.get_by_role_and_label(Role::CheckBox, SKIP).accesskit_node().toggled(), Some(Toggled::False));

        press(&mut h, Key::Enter);
        assert!(!asking(&h));
        assert_eq!((size(&h), block(&h), steps(&h)), (cut, corner, before + 1), "{field} {text}");
        assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Canvas Size"));
        assert!(!alerts::dismissed(h.state(), PREF), "an unticked box keeps nothing");
    }
}

#[test]
fn an_orientation_that_makes_a_side_shorter_asks_the_same() {
    let mut h = harness();
    let before = steps(&h);
    click(&mut h, Role::Button, "Portrait");
    assert!(asking(&h));
    assert_eq!((size(&h), steps(&h)), ((800, 600), before));
    click(&mut h, Role::Button, "Proceed");
    assert_eq!((size(&h), steps(&h)), ((600, 800), before + 1));
    click(&mut h, Role::Button, "Landscape");
    assert!(asking(&h), "back to landscape makes the height shorter");
    click(&mut h, Role::Button, "Proceed");
    assert_eq!((size(&h), steps(&h)), ((800, 600), before + 2));
}

#[test]
fn cancel_and_escape_change_nothing_and_the_panel_shows_the_current_size_again() {
    let mut h = harness();
    let (before, fields) = (steps(&h), shown(&h));
    for escape in [false, true] {
        for orientation in [false, true] {
            if orientation {
                click(&mut h, Role::Button, "Portrait");
            } else {
                type_into(&mut h, "W", "400");
            }
            assert!(asking(&h));
            // A box ticked before a Cancel is not kept.
            click(&mut h, Role::CheckBox, SKIP);
            if escape {
                press(&mut h, Key::Escape);
            } else {
                click(&mut h, Role::Button, "Cancel");
            }
            assert!(!asking(&h));
            assert_eq!((size(&h), steps(&h)), ((800, 600), before));
            assert_eq!(shown(&h), fields);
            assert!(is_on(&h, "Landscape") && !is_on(&h, "Portrait"));
            assert!(!alerts::dismissed(h.state(), PREF));
        }
    }
}

#[test]
fn with_the_link_on_one_question_covers_both_sides() {
    let mut h = harness();
    let before = steps(&h);
    click(&mut h, Role::Button, "Maintain aspect ratio");
    type_into(&mut h, "W", "400");
    assert!(asking(&h));
    press(&mut h, Key::Enter);
    assert!(!asking(&h), "one question");
    assert_eq!((size(&h), steps(&h)), ((400, 300), before + 1));
}

#[test]
fn a_canvas_with_no_shorter_side_asks_nothing() {
    let mut h = harness();
    let before = steps(&h);
    type_into(&mut h, "W", "1000");
    assert!(!asking(&h));
    assert_eq!((size(&h), block(&h), steps(&h)), ((1000, 600), (400, 200), before + 1));
    type_into(&mut h, "W", "1000");
    assert!(!asking(&h), "the same size again");
    assert_eq!(steps(&h), before + 1);
}

#[test]
fn dont_show_again_lasts_over_a_restart_until_the_warnings_are_reset() {
    let files = Arc::new(MemoryFiles::new());
    let mut h = harness_over(crate::testing::services_over(&files));
    type_into(&mut h, "W", "400");
    click(&mut h, Role::CheckBox, SKIP);
    click(&mut h, Role::Button, "Proceed");
    assert_eq!(size(&h), (400, 600));
    type_into(&mut h, "W", "300");
    assert!(!asking(&h));
    assert_eq!(size(&h), (300, 600), "the next cut runs right away");
    drop(h);

    let mut h = harness_over(crate::testing::services_over(&files));
    type_into(&mut h, "W", "400");
    assert!(!asking(&h));
    assert_eq!(size(&h), (400, 600), "after a restart too");
    h.state_mut().run(RESET_WARNING_DIALOGS, json!({})).unwrap();
    type_into(&mut h, "W", "300");
    assert!(asking(&h), "a reset brings it back");
    assert_eq!(size(&h), (400, 600));
}

#[test]
fn a_choice_that_cannot_be_saved_says_so_after_the_resize() {
    let files = Arc::new(MemoryFiles::new());
    let mut h = harness_over(crate::testing::services_over(&files));
    type_into(&mut h, "W", "400");
    click(&mut h, Role::CheckBox, SKIP);
    files.fail_writes(true);
    click(&mut h, Role::Button, "Proceed");
    assert_eq!(size(&h), (400, 600));
    let ui = &h.state().ui;
    assert!(ui.status_error && ui.status.starts_with("The preference could not be saved"), "{}", ui.status);
}

#[test]
fn the_command_itself_never_asks() {
    let mut h = harness();
    for (method, width) in [("engine.execute", 500), ("ui.menu.invoke", 400)] {
        let reply = control(&mut h, method, json!({"command": "image.canvasSize", "params": {"width": width, "height": 300, "anchor": "center"}}));
        assert_eq!(reply["ok"], true, "{method}: {reply}");
        assert!(!asking(&h));
        assert_eq!(size(&h), (width, 300), "{method}");
    }
}

#[test]
fn the_control_channel_reads_and_answers_the_question() {
    for (choice, expected) in [("proceed", (400, 600)), ("cancel", (800, 600))] {
        let mut h = harness();
        type_into(&mut h, "W", "400");
        let report = control(&mut h, "ui.inspect", json!({}));
        assert!(report.to_string().contains(MESSAGE), "the question is listed: {}", report["result"]["dialogs"]);
        let dialog = alerts::prompt_tagged::<CanvasClipAsk>(h.state()).unwrap().value().to_string();
        let reply = control(&mut h, "ui.dialog.confirm", json!({"dialog": dialog, "choice": choice}));
        assert_eq!(reply["ok"], true, "{reply}");
        assert!(!asking(&h));
        assert_eq!(size(&h), expected, "{choice}");
    }
}

#[test]
fn a_proceed_over_the_control_channel_follows_the_automation_command_policy() {
    let mut h = harness();
    type_into(&mut h, "W", "400");
    h.state_mut().services.automation_command = Some(Box::new(|id, params| {
        assert_eq!((id, params), ("image.canvasSize", &json!({"width": 400.0, "height": 600.0, "anchor": "center"})));
        Err(photocraft_engine::EngineError::Other("resizing denied".into()))
    }));
    let dialog = alerts::prompt_tagged::<CanvasClipAsk>(h.state()).unwrap().value().to_string();
    let reply = control(&mut h, "ui.dialog.confirm", json!({"dialog": dialog, "choice": "proceed"}));
    assert_eq!((&reply["ok"], &reply["error"]), (&json!(false), &json!("resizing denied")));
    assert_eq!((asking(&h), size(&h)), (true, (800, 600)));
}

#[test]
fn a_document_changed_under_the_question_is_not_cut() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let files = Arc::new(MemoryFiles::new());
    let mut h = harness_over(crate::testing::services_over(&files));
    type_into(&mut h, "W", "400");
    // A ticked box that cannot be saved does not hide why the canvas kept its size.
    click(&mut h, Role::CheckBox, SKIP);
    files.fail_writes(true);
    h.state_mut().run("image.canvasSize", json!({"width": 900, "height": 700})).unwrap();
    let before = steps(&h);
    click(&mut h, Role::Button, "Proceed");
    assert_eq!((size(&h), steps(&h)), ((900, 700), before));
    assert_eq!(h.state().ui.status, "The document changed before its canvas could be resized.");
}
