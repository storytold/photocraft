//! #30429: Image › Mode › CMYK Color names the working CMYK profile before it converts from RGB or Grayscale.

use craft::ui::dialog::StandardPrompt;
use photocraft_doc::{Adjustment, ColorMode, Layer, LayerContent};
use photocraft_engine::color_cmds::ColorExt as _;
use serde_json::{Value, json};

use super::alerts;
use super::cmyk_profile_notice::{PREF, question};
use crate::PhotocraftApp;

const COMMAND: &str = "image.mode.cmyk";

/// An RGB document, changed by the mode command `to` if there is one.
fn app(to: Option<&str>) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    if let Some(to) = to {
        app.run(to, json!({})).unwrap();
    }
    app
}

fn menu(app: &mut PhotocraftApp, params: Value) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, COMMAND, params).unwrap();
}

fn answer(app: &mut PhotocraftApp, choice: &str, skip: bool) {
    let ctx = app.ctx().clone();
    let id = question(app).expect("the notice is open");
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!(choice)).unwrap();
    app.framework.dialogs.set_json_field(&ctx, id, "skip", json!(skip)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

fn state(app: &PhotocraftApp) -> (ColorMode, usize) {
    let st = app.session.active().unwrap();
    (st.doc.mode, st.history.past_len())
}

#[test]
fn it_names_the_profile_and_ok_converts_in_one_step() {
    for to in [None, Some("image.mode.grayscale")] {
        let mut app = app(to);
        let before = state(&app);
        menu(&mut app, json!({}));
        let shown = app.framework.dialogs.get::<StandardPrompt>().unwrap().shown_message(app.framework.host());
        let profile = app.session.color().working(ColorMode::Cmyk).description.clone();
        assert!(!profile.is_empty() && shown.contains(&profile), "{shown}");
        answer(&mut app, "cancel", true);
        assert_eq!(state(&app), before);
        assert!(!alerts::dismissed(&app, PREF), "Cancel keeps no tick");
        menu(&mut app, json!({}));
        assert_eq!(state(&app), before, "nothing converts before the answer");
        answer(&mut app, "proceed", false);
        assert_eq!(state(&app), (ColorMode::Cmyk, before.1 + 1));
    }
}

#[test]
fn the_tick_is_kept_once_the_conversion_ran() {
    let mut app = app(None);
    menu(&mut app, json!({}));
    answer(&mut app, "proceed", true);
    assert!(alerts::dismissed(&app, PREF));
    app.run("edit.undo", json!({})).unwrap();
    menu(&mut app, json!({}));
    assert!(question(&app).is_none());
    assert_eq!(state(&app).0, ColorMode::Cmyk);
    app.run("edit.undo", json!({})).unwrap();
    app.run(photocraft_engine::prefs::RESET_WARNING_DIALOGS, json!({})).unwrap();
    menu(&mut app, json!({}));
    assert!(question(&app).is_some(), "Reset All Warning Dialogs brings it back");
}

#[test]
fn it_follows_the_question_about_a_discarded_layer() {
    let mut app = app(None);
    app.session
        .edit("Vibrance", |doc, _| {
            // A second raster layer, so that dropping the Flatten answer leaves two layers and not one.
            doc.layers.push(Layer::raster("Pixels", photocraft_doc::PixelFormat::RGBA8));
            let vibrance = Adjustment::Vibrance { vibrance: 25.0, saturation: 0.0, temperature: 0.0, tint: 0.0, use_legacy: true };
            doc.layers.push(Layer::new("Vibrance", LayerContent::Adjustment(vibrance)));
            Ok(())
        })
        .unwrap();
    let before = state(&app);
    menu(&mut app, json!({}));
    assert!(question(&app).is_none(), "the layer's question comes first");
    let first = super::mode_change_vibrance::open_question(&app).unwrap();
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, first, "choice", json!("alternate")).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, first).unwrap();
    assert_eq!(state(&app), before);
    answer(&mut app, "proceed", false);
    assert_eq!(state(&app), (ColorMode::Cmyk, before.1 + 1));
    assert_eq!(app.session.active().unwrap().doc.layer_count(), 1, "the Flatten answer carried over");
}

/// Params, a script and the modes that were not measured convert at once.
#[test]
fn the_other_ways_show_no_notice() {
    let mut plain = app(None);
    menu(&mut plain, json!({"flatten": false}));
    let mut lab = app(Some("image.mode.lab"));
    menu(&mut lab, json!({}));
    let mut script = app(None);
    script.run(COMMAND, json!({})).unwrap();
    for app in [plain, lab, script] {
        assert!(question(&app).is_none());
        assert_eq!(state(&app).0, ColorMode::Cmyk);
    }
}

/// An automation session may not read a working CMYK profile file, so it gets no notice that would read it to name it;
/// a person at the menu still does.
#[test]
fn automation_gets_no_notice_for_a_profile_file_it_may_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("photocraft-probe.icc");
    std::fs::write(&file, craft::cms::Builtin::from_id("coated-fogra39").unwrap().profile().to_bytes().as_slice()).unwrap();
    let file = file.to_str().unwrap();

    let mut person = app(None);
    person.run("edit.colorSettings", json!({"workingCmyk": file})).unwrap();
    menu(&mut person, json!({}));
    assert!(question(&person).is_some(), "a person is told which profile");

    let mut automated = app(None);
    automated.run("edit.colorSettings", json!({"workingCmyk": file})).unwrap();
    automated.automation_input = true;
    let opened = super::cmyk_profile_notice::asks(&automated);
    automated.automation_input = false;
    assert!(!opened, "automation is not asked about a file it may not read");

    let mut builtin = app(None);
    builtin.automation_input = true;
    assert!(super::cmyk_profile_notice::asks(&builtin), "a built-in profile is named to automation as before");
}

/// The control channel's OK converts while the notice is open and closes it, and the "Don't show again" a client sets with
/// `ui.dialog.set` is kept once it has converted.
#[test]
fn a_control_answer_converts() {
    let mut app = app(None);
    let ctx = app.ctx().clone();
    let mut control = |method: &str, params: Value| {
        let (request, _reply) = crate::control::ControlRequest::new(method, params);
        match crate::control::handle(&mut app, &ctx, &request) {
            crate::control::Reply::Done(reply) => reply,
            _ => panic!("{method}: expected an immediate reply"),
        }
    };
    let opened = control("ui.menu.invoke", json!({"id": COMMAND}));
    let dialog = opened["result"]["dialog"].clone();
    let set = control("ui.dialog.set", json!({"dialog": dialog, "field": "skip", "value": true}));
    assert_eq!(set["ok"], true, "{opened} {set}");
    let reply = control("ui.dialog.confirm", json!({"dialog": dialog}));
    assert_eq!(reply["ok"], true, "{opened} {reply}");
    assert!(question(&app).is_none());
    assert_eq!(state(&app).0, ColorMode::Cmyk);
    assert!(alerts::dismissed(&app, PREF), "the tick set over the control channel is remembered");
}
