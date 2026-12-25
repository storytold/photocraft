//! #23482: Image › Mode › Grayscale asks before it discards colour. A layered document is first asked whether to
//! flatten (Flatten, Cancel, Don't Flatten), then the colour question follows (Discard, Cancel, "Don't show again",
//! kept only with Discard). Cancel in either changes nothing; a run with params never asks.

use craft::ui::dialog::{DialogId, StackDialog as _, StandardPrompt};
use photocraft_doc::ColorMode;
use serde_json::{Value, json};

use super::alerts;
use super::grayscale_mode_prompt::{PREF, open_question};
use crate::PhotocraftApp;

/// A coloured RGB document; with `layers`, a pixel layer above the Background.
fn app(layers: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.run("edit.fill", json!({"color": "#e03020"})).unwrap();
    if layers {
        app.run("layer.new.layer", json!({})).unwrap();
    }
    app
}

fn menu(app: &mut PhotocraftApp, params: Value) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "image.mode.grayscale", params).unwrap();
}

fn answer(app: &mut PhotocraftApp, id: DialogId, choice: &str, skip: bool) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!(choice)).unwrap();
    // The flatten question has no "Don't show again" box.
    let boxed = app.framework.dialogs.get::<StandardPrompt>().and_then(|p| p.json_fields()).is_some_and(|f| f.get("skip").is_some());
    if boxed {
        app.framework.dialogs.set_json_field(&ctx, id, "skip", json!(skip)).unwrap();
    }
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

fn mode(app: &PhotocraftApp) -> ColorMode {
    app.session.active().unwrap().doc.mode
}

fn layers(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.layer_count()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn a_flat_document_asks_only_the_colour_question_and_cancel_keeps_the_colour() {
    let mut app = app(false);
    let before = steps(&app);
    menu(&mut app, json!({}));
    let (id, flatten) = open_question(&app).expect("the colour question");
    assert!(!flatten, "a lone Background is not asked to flatten");
    let fields = app.framework.dialogs.get::<StandardPrompt>().and_then(|p| p.json_fields()).unwrap();
    assert_eq!(fields["skip"], json!(false), "Don't show again starts unticked");
    assert_eq!(mode(&app), ColorMode::Rgb, "nothing converts before the answer");
    answer(&mut app, id, "cancel", false);
    assert!(open_question(&app).is_none());
    assert_eq!(mode(&app), ColorMode::Rgb);
    assert_eq!(steps(&app), before, "Cancel adds no history step");
}

#[test]
fn discard_converts_in_one_step() {
    let mut app = app(false);
    let before = steps(&app);
    menu(&mut app, json!({}));
    let (id, _) = open_question(&app).unwrap();
    answer(&mut app, id, "proceed", false);
    assert_eq!(mode(&app), ColorMode::Grayscale);
    assert_eq!(steps(&app), before + 1);
}

#[test]
fn a_layered_document_is_asked_to_flatten_first_and_cancel_there_changes_nothing() {
    let mut app = app(true);
    let before = steps(&app);
    menu(&mut app, json!({}));
    let (id, flatten) = open_question(&app).expect("a question");
    assert!(flatten, "the flatten question comes first");
    answer(&mut app, id, "cancel", false);
    assert!(open_question(&app).is_none(), "Cancel ends the command without the colour question");
    assert_eq!(mode(&app), ColorMode::Rgb);
    assert_eq!(steps(&app), before);
}

#[test]
fn flatten_then_discard_flattens_and_converts_in_one_step() {
    let mut app = app(true);
    let (before, count) = (steps(&app), layers(&app));
    menu(&mut app, json!({}));
    let (id, _) = open_question(&app).unwrap();
    answer(&mut app, id, "proceed", false);
    let (id, flatten) = open_question(&app).expect("the colour question follows");
    assert!(!flatten);
    assert_eq!(mode(&app), ColorMode::Rgb, "nothing converts before the colour answer");
    answer(&mut app, id, "proceed", false);
    assert_eq!(mode(&app), ColorMode::Grayscale);
    assert!(layers(&app) < count, "Flatten merged the layers");
    assert_eq!(steps(&app), before + 1);
}

#[test]
fn dont_flatten_then_discard_keeps_the_layers() {
    let mut app = app(true);
    let count = layers(&app);
    menu(&mut app, json!({}));
    let (id, _) = open_question(&app).unwrap();
    answer(&mut app, id, "alternate", false);
    let (id, _) = open_question(&app).expect("the colour question follows");
    answer(&mut app, id, "proceed", false);
    assert_eq!(mode(&app), ColorMode::Grayscale);
    assert_eq!(layers(&app), count);
}

#[test]
fn dont_show_again_is_kept_only_with_discard() {
    let mut app = app(false);
    menu(&mut app, json!({}));
    let (id, _) = open_question(&app).unwrap();
    answer(&mut app, id, "cancel", true);
    assert!(!alerts::dismissed(&app, PREF), "a ticked box with Cancel is not kept");
    menu(&mut app, json!({}));
    let (id, _) = open_question(&app).expect("the question again");
    answer(&mut app, id, "proceed", true);
    assert!(alerts::dismissed(&app, PREF));

    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    menu(&mut app, json!({}));
    assert!(open_question(&app).is_none(), "the ticked question is skipped");
    assert_eq!(mode(&app), ColorMode::Grayscale);
}

#[test]
fn a_refused_discard_keeps_no_ticked_box() {
    let mut app = app(false);
    menu(&mut app, json!({}));
    let (id, _) = open_question(&app).unwrap();
    // The document changes while the question is open (a finished job, a script).
    app.run("edit.fill", json!({"color": "#20a040"})).unwrap();
    answer(&mut app, id, "proceed", true);
    assert_eq!(mode(&app), ColorMode::Rgb, "the stale answer converts nothing");
    assert!(!alerts::dismissed(&app, PREF), "a refused answer keeps no ticked box");
    menu(&mut app, json!({}));
    assert!(open_question(&app).is_some(), "the question is asked again");
}

/// The desktop app converts in the background: a ticked box waits for the job to be done.
#[test]
fn a_cancelled_background_conversion_keeps_no_ticked_box() {
    let mut app = app(false);
    app.background_jobs = true;
    let ctx = app.ctx().clone();
    for cancel in [true, false] {
        menu(&mut app, json!({}));
        let (id, _) = open_question(&app).expect("the colour question");
        answer(&mut app, id, "proceed", true);
        assert!(!alerts::dismissed(&app, PREF), "nothing has converted yet");
        if cancel {
            let job = app.session.jobs()[0].id;
            assert!(crate::jobs_ui::cancel(&mut app, job));
        }
        let started = std::time::Instant::now();
        loop {
            crate::jobs_ui::tick(&mut app, &ctx);
            if !app.session.has_jobs() {
                break;
            }
            assert!(started.elapsed() < std::time::Duration::from_secs(10), "the job did not finish");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(mode(&app), if cancel { ColorMode::Rgb } else { ColorMode::Grayscale });
        assert_eq!(alerts::dismissed(&app, PREF), !cancel);
    }
}

#[test]
fn a_lone_layer_that_is_not_a_background_is_not_asked_to_flatten() {
    let mut app = app(false);
    app.run("layer.new.layerFromBackground", json!({})).unwrap();
    menu(&mut app, json!({}));
    let (_, flatten) = open_question(&app).expect("the colour question");
    assert!(!flatten);
}

#[test]
fn a_cmyk_document_is_asked_too_and_shares_the_box() {
    let mut app = app(false);
    app.run("image.mode.cmyk", json!({})).unwrap();
    menu(&mut app, json!({}));
    let (id, _) = open_question(&app).expect("the colour question");
    answer(&mut app, id, "proceed", true);
    assert_eq!(mode(&app), ColorMode::Grayscale);

    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    menu(&mut app, json!({}));
    assert!(open_question(&app).is_none(), "the box ticked on the CMYK question also skips the RGB one");
}

#[test]
fn a_run_with_params_never_asks() {
    let mut app = app(true);
    menu(&mut app, json!({"flatten": false}));
    assert!(open_question(&app).is_none());
    assert_eq!(mode(&app), ColorMode::Grayscale);
}
