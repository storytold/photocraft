//! #26063: Save As's "ICC Profile: <profile name>" box. It opens ticked each time; unticked, the file is written
//! without the document's profile (PSD, TIFF, PNG, JPEG) and the open document keeps it. `file.saveAs` takes it as
//! `embedProfile`, recorded steps keep it, and the `save` event's `embedProfiles` imports to it and exports from it.
//! Save a Copy is unchanged, and a bad value is an error.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use craft::host::{Picked, ScriptedFiles};
use craft::ui::dialog::{DialogId, StackDialog};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_engine::actions_cmds::{Action, ActionStep};
use serde_json::{Value, json};

use crate::dialogs::save_as_icc_ui::{EMBED, KIND};
use crate::{PhotocraftApp, Services, menus};

/// The bytes the app's writer was given, by path.
type Written = Rc<RefCell<HashMap<String, Vec<u8>>>>;

/// An app with a Display P3 document (a profile no format writes as a shorthand chunk), the real encoders, a writer
/// that keeps the bytes, and file dialogs the test answers.
fn app() -> (Box<PhotocraftApp>, Arc<ScriptedFiles>, Written) {
    app_with(None)
}

/// [`app`] with the automation policy `command`.
fn app_with(command: Option<crate::services::AutomationCommandFn>) -> (Box<PhotocraftApp>, Arc<ScriptedFiles>, Written) {
    let files = Arc::new(ScriptedFiles::held());
    let written: Written = Default::default();
    let w = written.clone();
    let services = Services {
        export: Some(Box::new(|doc: &photocraft_doc::Document, path: &str, settings: &crate::ExportSettings| {
            photocraft_io::export(doc, path, &settings.io_options()).map(|result| (result.bytes, result.warnings)).map_err(|error| error.to_string())
        })),
        write: Some(Box::new(move |path: &str, bytes: &[u8]| {
            w.borrow_mut().insert(path.to_string(), bytes.to_vec());
            Ok(())
        })),
        files: Some(files.clone()),
        automation_command: command,
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 8, "height": 8, "profile": "display-p3"})).unwrap();
    assert!(app.session.active().unwrap().doc.icc_profile.is_some(), "the document has a profile");
    (app, files, written)
}

/// File › Save As with no path, its dialog answered with `path`.
fn pick(app: &mut PhotocraftApp, files: &ScriptedFiles, path: &str) {
    let ctx = app.ctx().clone();
    menus::invoke(app, &ctx, "file.saveAs", json!({})).unwrap();
    files.answer(Picked::Paths(vec![PathBuf::from(path)])).expect("the save dialog is open");
    app.poll_file_dialog();
}

/// The open ICC Profile question.
fn question(app: &PhotocraftApp) -> Option<DialogId> {
    let dialogs = &app.framework.dialogs;
    dialogs.stack().ids().find(|id| dialogs.get_by_id::<HostedParamDialog>(*id).and_then(StackDialog::key) == Some(KIND))
}

/// The box's value in the open question, after a pass of the dialog host has loaded its defaults.
fn ticked(app: &mut PhotocraftApp) -> Option<bool> {
    crate::dialogs::testing::show(app);
    let id = question(app)?;
    crate::new_layer_ui::testing::fields(app, id).bool(EMBED)
}

/// Answers the question with the box at `embed`, then OK; a JPEG or TIFF goes on to its options, answered with OK.
fn answer(app: &mut PhotocraftApp, embed: bool) {
    crate::dialogs::testing::show(app);
    let id = question(app).expect("the question is open");
    crate::new_layer_ui::testing::set(app, id, EMBED, json!(embed)).unwrap();
    crate::dialogs::testing::confirm(app, id).unwrap();
    if app.parked_save.is_some() {
        let ctx = app.ctx().clone();
        crate::format_prompts::confirm(app, &ctx);
    }
}

/// Whether the file written to `path` carries a profile, read back by the importer.
fn has_profile(written: &Written, path: &str) -> bool {
    let bytes = written.borrow().get(path).cloned().unwrap_or_else(|| panic!("{path} was written"));
    photocraft_io::import(path, &bytes).unwrap().document.icc_profile.is_some()
}

/// The newest journaled `file.saveAs` step.
fn last_save_as(app: &PhotocraftApp) -> Value {
    app.session.journal.iter().rev().find(|(id, _)| id == "file.saveAs").map(|(_, step)| step.clone()).expect("a Save As step")
}

#[test]
fn the_box_names_the_profile_and_opens_ticked_each_time() {
    let (mut app, files, written) = app();
    pick(&mut app, &files, "/pics/first.psd");
    assert!(written.borrow().is_empty(), "the save waits on the question");
    assert_eq!(ticked(&mut app), Some(true), "ticked on the first open");
    let name = crate::chrome_ui::profile_name(&app.session.active().unwrap().doc);
    let id = question(&app).unwrap();
    crate::new_layer_ui::testing::set(&mut app, id, EMBED, json!(false)).unwrap();
    crate::dialogs::testing::cancel(&mut app, id).unwrap();
    assert!(question(&app).is_none() && written.borrow().is_empty(), "Cancel saves nothing");
    pick(&mut app, &files, "/pics/first.psd");
    assert_eq!(ticked(&mut app), Some(true), "unticking is not remembered");
    let mut h = Harness::builder()
        .with_size(egui::vec2(900.0, 600.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h.get_by_role_and_label(Role::CheckBox, &format!("ICC Profile: {name}"));
    h.get_by_role_and_label(Role::Button, "OK");
}

#[test]
fn unticked_writes_no_profile_and_the_document_keeps_it() {
    for ext in ["psd", "tif", "png", "jpg"] {
        for embed in [true, false] {
            let (mut app, files, written) = app();
            let path = format!("/pics/out.{ext}");
            pick(&mut app, &files, &path);
            answer(&mut app, embed);
            assert_eq!(has_profile(&written, &path), embed, "{ext}, box {embed}");
            assert!(app.session.active().unwrap().doc.icc_profile.is_some(), "{ext}, box {embed}: the document keeps its profile");
        }
    }
}

#[test]
fn a_document_without_a_profile_saves_without_asking() {
    let (mut app, files, written) = app();
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    pick(&mut app, &files, "/pics/untagged.png");
    assert!(question(&app).is_none());
    assert!(written.borrow().contains_key("/pics/untagged.png"));
}

#[test]
fn file_save_as_takes_embed_profile_and_the_recorded_step_keeps_it() {
    let (mut app, files, written) = app();
    let ctx = app.ctx().clone();
    menus::invoke(&mut app, &ctx, "file.saveAs", json!({"path": "/pics/script.png", "embedProfile": false})).unwrap();
    assert!(question(&app).is_none(), "a script's answer doesn't ask");
    assert!(!has_profile(&written, "/pics/script.png"));
    assert_eq!(last_save_as(&app)["embedProfile"], json!(false), "the step records the answer");
    // The box unticked in the dialog is recorded too; ticked (the default) adds nothing.
    pick(&mut app, &files, "/pics/dialog.png");
    answer(&mut app, false);
    assert_eq!(last_save_as(&app)["embedProfile"], json!(false));
    pick(&mut app, &files, "/pics/dialog.png");
    answer(&mut app, true);
    assert_eq!(last_save_as(&app).get("embedProfile"), None);
    // Played back, the recorded step writes without the profile.
    app.replay_save("file.saveAs", &json!({"path": "/pics/replayed.png", "embedProfile": false})).unwrap();
    assert!(!has_profile(&written, "/pics/replayed.png"));
    app.replay_save("file.saveAs", &json!({"path": "/pics/replayed-default.png"})).unwrap();
    assert!(has_profile(&written, "/pics/replayed-default.png"));
}

#[test]
fn a_bad_embed_profile_is_an_error() {
    let (mut app, _, written) = app();
    let ctx = app.ctx().clone();
    for bad in [json!("no"), json!(0), json!([false]), json!(null)] {
        let r = menus::invoke(&mut app, &ctx, "file.saveAs", json!({"path": "/pics/bad.png", "embedProfile": bad}));
        assert!(r.is_err(), "{bad}");
        assert!(app.replay_save("file.saveAs", &json!({"path": "/pics/bad.png", "embedProfile": bad})).is_err(), "{bad}");
    }
    assert!(written.borrow().is_empty());
}

#[test]
fn save_a_copy_still_embeds_the_profile_without_asking() {
    let (mut app, files, written) = app();
    let ctx = app.ctx().clone();
    menus::invoke(&mut app, &ctx, "file.saveACopy", json!({})).unwrap();
    files.answer(Picked::Paths(vec![PathBuf::from("/pics/copy.png")])).expect("the save dialog is open");
    app.poll_file_dialog();
    assert!(question(&app).is_none(), "Save a Copy has no ICC Profile question");
    assert!(has_profile(&written, "/pics/copy.png"));
}

#[test]
fn the_save_events_embed_profiles_imports_and_exports_as_embed_profile() {
    let steps = vec![
        ActionStep::new("file.saveAs", json!({"path": "/out/plain.png", "embedProfile": false})),
        ActionStep::new("file.saveAs", json!({"folder": "/out", "extension": "png", "embedProfile": false})),
        ActionStep::new("file.saveAs", json!({"path": "/out/kept.png"})),
        // A plain Save that asked for its file name keeps the box too.
        ActionStep::new("file.save", json!({"embedProfile": false})),
        ActionStep::new("file.save", json!({})),
    ];
    let (bytes, skipped) = photocraft_engine::atn_cmds::export("Saves", &[&Action::new("A", steps.clone())], &[], false).unwrap();
    assert!(skipped.is_empty());
    let file = craft_psd::atn::parse(&bytes).unwrap();
    let embeds: Vec<_> = file.actions[0].items.iter().map(|item| item.descriptor.as_ref().unwrap().get("embedProfiles").cloned()).collect();
    let off = Some(craft_psd::descriptor::Value::Boolean(false));
    assert_eq!(embeds, [off.clone(), off.clone(), None, off, None]);
    let imported = photocraft_engine::atn_cmds::import(&bytes).unwrap();
    assert_eq!(imported.actions[0].steps, steps);
    // A hand-edited step whose value the command would refuse is not exported as a save that embeds.
    for bad in [
        ("file.saveAs", json!({"path": "/out/bad.png", "embedProfile": "false"})),
        ("file.save", json!({"embedProfile": "false"})),
        ("file.saveAs", json!({"path": "/out/null.png", "embedProfile": null})),
        ("file.saveAs", json!({"folder": "/out", "extension": "png", "embedProfile": null})),
        ("file.save", json!({"embedProfile": null})),
    ] {
        let exported = photocraft_engine::atn_cmds::export("Saves", &[&Action::new("A", vec![ActionStep::new(bad.0, bad.1)])], &[], false);
        assert!(exported.map_or(true, |(_, skipped)| !skipped.is_empty()), "{}: the step is reported, not exported", bad.0);
    }
}

#[test]
fn the_question_keeps_a_scripts_tiff_layers_answer() {
    let (mut app, files, written) = app();
    app.run("layer.new.layer", json!({})).unwrap();
    let ctx = app.ctx().clone();
    menus::invoke(&mut app, &ctx, "file.saveAs", json!({"tiffLayers": false})).unwrap();
    files.answer(Picked::Paths(vec![PathBuf::from("/pics/flat.tif")])).expect("the save dialog is open");
    app.poll_file_dialog();
    answer(&mut app, true);
    assert_eq!(last_save_as(&app)["tiffLayers"], json!(false), "the step keeps the script's answer");
    let bytes = written.borrow().get("/pics/flat.tif").cloned().expect("the TIFF was written");
    let saved = photocraft_io::import("/pics/flat.tif", &bytes).unwrap().document;
    assert!(saved.layers.len() < app.session.active().unwrap().doc.layers.len(), "the layers were discarded");
}

/// File › Save of a flat file asks for its name; confirming the document's own file with the box unticked records a
/// plain Save that keeps the answer, and playing it back writes no profile either.
#[test]
fn a_plain_save_with_the_box_unticked_records_and_replays_it() {
    for ext in ["png", "jpg", "tif"] {
        let (mut app, files, written) = app();
        let path = format!("/pics/own.{ext}");
        let bytes = photocraft_io::export(&app.session.active().unwrap().doc, &path, &Default::default()).unwrap().bytes;
        let doc = photocraft_io::import(&path, &bytes).unwrap().document;
        assert!(doc.icc_profile.is_some(), "{ext}: the opened file has a profile");
        app.session.add_document(doc, Some(path.clone()));
        // The dialog File › Save opens for a flat file it can't write straight back.
        app.save_dialog_flow(None, crate::FormatChoices::default(), true, true).unwrap();
        files.answer(Picked::Paths(vec![PathBuf::from(&path)])).expect("Save asks for the file name");
        app.poll_file_dialog();
        answer(&mut app, false);
        assert!(!has_profile(&written, &path), "{ext}: written without the profile");
        let (id, step) = app.session.journal.last().cloned().expect("the save is journaled");
        assert_eq!(id, "file.save", "{ext}: recorded as a plain Save");
        assert_eq!(step.get("path"), None, "{ext}: no fixed path");
        assert_eq!(step["embedProfile"], json!(false), "{ext}: the step keeps the box");
        written.borrow_mut().clear();
        app.replay_save("file.save", &step).unwrap();
        assert!(!has_profile(&written, &path), "{ext}: played back without the profile");
    }
}

/// The native file is written without the profile too, so the box means the same for every format that holds one.
#[test]
fn unticked_writes_no_profile_into_the_native_file() {
    for embed in [true, false] {
        let (mut app, files, written) = app();
        pick(&mut app, &files, "/pics/out.pcraft");
        answer(&mut app, embed);
        assert_eq!(has_profile(&written, "/pics/out.pcraft"), embed, "box {embed}");
        assert!(app.session.active().unwrap().doc.icc_profile.is_some(), "box {embed}: the document keeps its profile");
    }
}

/// A control client answering the question is judged as the Save As the question holds: a policy that refuses the
/// write leaves the question open and nothing written, and one that allows it saves with the client's answer.
#[test]
fn a_control_client_answers_the_question_as_the_save_it_holds() {
    let policy = |id: &str, params: &Value| {
        let private = params.get("path").and_then(Value::as_str).is_some_and(|path| path.starts_with("/private/"));
        if id == "file.saveAs" && private { Err(photocraft_engine::EngineError::Other("outside the write root".into())) } else { Ok(()) }
    };
    let confirm = |app: &mut PhotocraftApp, id: DialogId| {
        let ctx = app.ctx().clone();
        let (request, _reply) = crate::control::ControlRequest::new("ui.dialog.confirm", json!({"dialog": id.value()}));
        match crate::control::handle(app, &ctx, &request) {
            crate::control::Reply::Done(reply) => reply,
            _ => panic!("expected an immediate reply"),
        }
    };
    let (mut app, files, written) = app_with(Some(Box::new(policy)));
    pick(&mut app, &files, "/private/out.png");
    crate::dialogs::testing::show(&mut app);
    let id = question(&app).expect("the question is open");
    assert_eq!(confirm(&mut app, id)["ok"], json!(false), "the policy refuses the write");
    assert!(question(&app).is_some() && written.borrow().is_empty(), "the question stays open and nothing is written");
    crate::dialogs::testing::cancel(&mut app, id).unwrap();

    pick(&mut app, &files, "/pics/out.png");
    crate::dialogs::testing::show(&mut app);
    let id = question(&app).expect("the question is open");
    crate::new_layer_ui::testing::set(&mut app, id, EMBED, json!(false)).unwrap();
    assert_eq!(confirm(&mut app, id)["ok"], json!(true));
    assert!(!has_profile(&written, "/pics/out.png"));
}

/// Automation pressing the drawn OK (a synthetic key or click) is judged as the held save too: the dialog host takes
/// that answer without `ui.dialog.confirm`. A refusal keeps the question open with nothing written. A person's OK is
/// not judged.
#[test]
fn synthetic_input_on_the_drawn_ok_is_judged_as_the_held_save() {
    let policy = |id: &str, params: &Value| {
        let private = params.get("path").and_then(Value::as_str).is_some_and(|path| path.starts_with("/private/"));
        if id == "file.saveAs" && private { Err(photocraft_engine::EngineError::Other("outside the write root".into())) } else { Ok(()) }
    };
    let (mut app, files, written) = app_with(Some(Box::new(policy)));
    pick(&mut app, &files, "/private/out.png");
    crate::dialogs::testing::show(&mut app);
    let id = question(&app).expect("the question is open");
    let ctx = app.ctx().clone();
    // The drawn OK files its answer, and the dialog host takes it in the pass the injected input arrived in.
    app.automation_input = true;
    app.framework.dialogs.confirm_by_id(&ctx, id);
    crate::dialogs::take_results(&mut app, &ctx);
    app.automation_input = false;
    assert!(question(&app).is_some() && written.borrow().is_empty(), "the question stays open and nothing is written");
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert!(has_profile(&written, "/private/out.png"), "a person's OK saves");
}

/// The control API's format options opener starts a save of its own: it waits on the question as every other save
/// does, and opens once the question is answered.
#[test]
fn the_format_options_opener_waits_on_the_question() {
    let (mut app, files, written) = app();
    pick(&mut app, &files, "/pics/held.png");
    let id = question(&app).expect("the question is open");
    let ctx = app.ctx().clone();
    let other = json!({"format": "jpeg", "path": "/pics/other.jpg"});
    assert_eq!(crate::format_prompts::open(&mut app, &ctx, &other).unwrap_err(), crate::SAVE_OPTIONS_OPEN);
    assert!(app.parked_save.is_none() && written.borrow().is_empty(), "no second save is parked");
    crate::dialogs::testing::cancel(&mut app, id).unwrap();
    crate::format_prompts::open(&mut app, &ctx, &other).expect("the options open once the question is gone");
}

/// File › Save that writes a flat file straight back asks for no file name, so it has no box: `embedProfile` does not
/// take the profile out of the file there.
#[test]
fn a_save_straight_back_to_a_flat_file_keeps_its_profile() {
    let (mut app, _, written) = app();
    let path = "/pics/own.png";
    let bytes = photocraft_io::export(&app.session.active().unwrap().doc, path, &Default::default()).unwrap().bytes;
    let doc = photocraft_io::import(path, &bytes).unwrap().document;
    app.session.add_document(doc, Some(path.to_owned()));
    let ctx = app.ctx().clone();
    menus::invoke(&mut app, &ctx, "file.save", json!({"embedProfile": false})).unwrap();
    assert!(question(&app).is_none(), "nothing is asked");
    assert!(has_profile(&written, path), "the file keeps its profile");
}

/// A layered file written straight back asks for no file name either, so `embedProfile` does not take its profile out.
#[test]
fn a_save_straight_back_to_a_layered_file_keeps_its_profile() {
    let (mut app, _, written) = app();
    let path = "/pics/own.psd";
    let bytes = photocraft_io::export(&app.session.active().unwrap().doc, path, &Default::default()).unwrap().bytes;
    let doc = photocraft_io::import(path, &bytes).unwrap().document;
    app.session.add_document(doc, Some(path.to_owned()));
    let ctx = app.ctx().clone();
    menus::invoke(&mut app, &ctx, "file.save", json!({"embedProfile": false})).unwrap();
    assert!(question(&app).is_none(), "nothing is asked");
    assert!(has_profile(&written, path), "the file keeps its profile");
    assert_eq!(app.session.journal.last().map(|(id, _)| id.as_str()), Some("file.save"));
    assert_eq!(app.session.journal.last().unwrap().1.get("embedProfile"), None, "the step records no answer");
}

/// A PDF/X that keeps the document's colour tags it with the document's profile, which the unticked box leaves out:
/// the scripted and the replayed save are refused, and the dialog names the problem until the colour is converted.
#[test]
fn a_pdf_x_that_keeps_the_color_is_refused_with_the_box_unticked() {
    use crate::pdf_options_ui::PdfOptionsDialog;
    let save = |convert: bool| json!({"path": "/pics/x.pdf", "pdfStandard": "x4-2008", "pdfOutputProfile": "working-cmyk", "pdfConvert": convert});
    let unticked = |convert: bool| {
        let mut params = save(convert);
        params[EMBED] = json!(false);
        params
    };
    let (mut app, files, written) = app();
    let ctx = app.ctx().clone();
    assert!(menus::invoke(&mut app, &ctx, "file.saveAs", unticked(false)).is_err(), "the scripted save is refused");
    assert!(app.replay_save("file.saveAs", &unticked(false)).is_err(), "the replayed step is refused");
    assert!(written.borrow().is_empty(), "nothing is written");
    menus::invoke(&mut app, &ctx, "file.saveAs", unticked(true)).expect("converted colour carries no document profile");
    menus::invoke(&mut app, &ctx, "file.saveAs", save(false)).expect("with the profile embedded the colour is kept");

    pick(&mut app, &files, "/pics/asked.pdf");
    crate::dialogs::testing::show(&mut app);
    let id = question(&app).expect("the question is open");
    crate::new_layer_ui::testing::set(&mut app, id, EMBED, json!(false)).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    let id = app.framework.dialogs.get::<PdfOptionsDialog>().expect("Save as PDF asks").id();
    let set = |app: &mut PhotocraftApp, field: &str, value: Value| app.framework.dialogs.set_json_field(&ctx, id, field, value).unwrap();
    set(&mut app, "pdfOutputProfile", json!("working-cmyk"));
    set(&mut app, "pdfStandard", json!("x4-2008"));
    set(&mut app, "pdfConvert", json!(false));
    let problem =
        |app: &PhotocraftApp| app.framework.dialogs.get::<PdfOptionsDialog>().and_then(|d| d.json_fields()).expect("Save as PDF is open")["problem"].clone();
    assert!(problem(&app).as_str().is_some_and(|p| p.contains("ICC Profile")), "keeping the colour is refused: {}", problem(&app));
    set(&mut app, "pdfConvert", json!(true));
    assert_eq!(problem(&app), Value::Null, "converting the colour is not");
}
