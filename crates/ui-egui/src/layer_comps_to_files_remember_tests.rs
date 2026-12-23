//! #13954: Layer Comps to Files reopens with the destination, file type, Selected Layer Comps Only and options of its
//! last successful run. Cancel, Escape and a refused run keep what was there; the prefix follows the document; a folder
//! that is gone is ignored; Artboards to Files isn't seeded from these values.
use crate::PhotocraftApp;
use craft::ui::dialog::{DialogId, HostedAlert};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use serde_json::{Value, json};

const COMMAND: &str = "file.export.layerCompsToFiles";
/// The rows a run is remembered by (the prefix isn't one of them).
const KEPT: [&str; 5] = ["dir", "index", "selectedOnly", "format", "quality"];

fn app() -> (Box<PhotocraftApp>, egui::Context) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app.run("layerComp.new", json!({"name": "Comp A"})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    (app, ctx)
}

fn open(app: &mut PhotocraftApp, ctx: &egui::Context, command: &str) -> DialogId {
    let reply = crate::menus::invoke(app, ctx, command, json!({})).unwrap();
    let want = reply["dialog"].as_str().unwrap().to_owned();
    app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).unwrap()
}

fn set(app: &mut PhotocraftApp, ctx: &egui::Context, dialog: DialogId, key: &str, value: Value) {
    app.framework.dialogs.set_json_field(ctx, dialog, key, value).unwrap_or_else(|e| panic!("{key}: {e}"));
}

fn press_ok(app: &mut PhotocraftApp, ctx: &egui::Context, dialog: DialogId) {
    let _ = crate::dialogs::confirm(app, ctx, dialog);
    crate::dialogs::params::take(app, ctx);
    // The refusal or success alert.
    let _ = app.framework.dialogs.take::<HostedAlert>();
}

fn is_open(app: &PhotocraftApp, dialog: DialogId) -> bool {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(dialog).is_some()
}

fn field(app: &PhotocraftApp, dialog: DialogId, key: &str) -> Value {
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(dialog).map(|d| serde_json::to_value(d.fields()).unwrap());
    fields.and_then(|f| f.get(key).cloned()).unwrap_or(Value::Null)
}

fn kept(app: &PhotocraftApp, dialog: DialogId) -> Vec<(&'static str, Value)> {
    KEPT.iter().map(|key| (*key, field(app, dialog, key))).collect()
}

fn doc_stem(app: &PhotocraftApp) -> String {
    let name = app.session.active().unwrap().doc.name.clone();
    name.rsplit_once('.').map_or(name.clone(), |(stem, _)| stem.to_owned())
}

/// Runs into `dir` with every kept row changed from its default, the prefix typed over. Returns the kept values.
fn first_run(app: &mut PhotocraftApp, ctx: &egui::Context, dir: &std::path::Path) -> Vec<(&'static str, Value)> {
    let dialog = open(app, ctx, COMMAND);
    set(app, ctx, dialog, "dir", json!(dir));
    set(app, ctx, dialog, "prefix", json!("typed"));
    set(app, ctx, dialog, "index", json!(false));
    set(app, ctx, dialog, "selectedOnly", json!(true));
    set(app, ctx, dialog, "format", json!("jpg"));
    set(app, ctx, dialog, "quality", json!(7));
    let values = kept(app, dialog);
    press_ok(app, ctx, dialog);
    assert!(!is_open(app, dialog), "the run closes the dialog");
    assert_eq!(std::fs::read_dir(dir).unwrap().count(), 1, "the run wrote its file");
    values
}

#[test]
fn the_next_open_shows_the_last_runs_settings_and_the_documents_name() {
    let (mut app, ctx) = app();
    let dir = tempfile::tempdir().unwrap();
    let values = first_run(&mut app, &ctx, dir.path());
    assert_eq!(values[0], ("dir", json!(dir.path())));

    let dialog = open(&mut app, &ctx, COMMAND);
    assert_eq!(kept(&app, dialog), values, "the reopened dialog");
    assert_eq!(field(&app, dialog, "prefix"), json!(doc_stem(&app)), "the prefix is the document's name again");
    crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();

    // Another document: the same settings, its own name.
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app.run("layerComp.new", json!({"name": "Comp B"})).unwrap();
    app.sync_views();
    let dialog = open(&mut app, &ctx, COMMAND);
    assert_eq!(kept(&app, dialog), values, "another document");
    assert_eq!(field(&app, dialog, "prefix"), json!(doc_stem(&app)));
}

#[test]
fn cancel_escape_and_a_refused_run_keep_what_was_remembered() {
    let (mut app, ctx) = app();
    let dir = tempfile::tempdir().unwrap();
    let values = first_run(&mut app, &ctx, dir.path());
    let other = tempfile::tempdir().unwrap();
    let missing = other.path().join("nosuchdir");
    for (how, dir) in [("cancel", other.path().to_owned()), ("refused run", missing.clone())] {
        let dialog = open(&mut app, &ctx, COMMAND);
        set(&mut app, &ctx, dialog, "dir", json!(dir));
        set(&mut app, &ctx, dialog, "index", json!(true));
        set(&mut app, &ctx, dialog, "selectedOnly", json!(false));
        // Quality takes input only for JPEG.
        set(&mut app, &ctx, dialog, "quality", json!(3));
        set(&mut app, &ctx, dialog, "format", json!("png24"));
        if how == "refused run" {
            press_ok(&mut app, &ctx, dialog);
            assert!(is_open(&app, dialog), "a missing folder is refused");
        }
        // Cancel and Escape take the same path.
        crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();
        let dialog = open(&mut app, &ctx, COMMAND);
        assert_eq!(kept(&app, dialog), values, "after {how}");
        crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();
    }
}

#[test]
fn a_remembered_folder_that_is_gone_is_ignored() {
    let (mut app, ctx) = app();
    let dialog = open(&mut app, &ctx, COMMAND);
    let default = field(&app, dialog, "dir");
    crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let values = first_run(&mut app, &ctx, dir.path());
    let path = dir.path().to_owned();
    drop(dir);
    assert!(!path.exists());

    let dialog = open(&mut app, &ctx, COMMAND);
    assert_eq!(field(&app, dialog, "dir"), default, "the default destination");
    // The other settings still come back.
    assert_eq!(kept(&app, dialog)[1..], values[1..]);

    // autocraft-bot on #22825: the fallback is the open dialog's only; Cancel leaves the remembered folder (a drive that
    // is only offline) in the saved values.
    crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();
    let key = craft::ui::runtime::memory::SaveKey::named(format!("photocraft.{COMMAND}"));
    let saved = craft::ui::runtime::memory::saved_value::<Option<craft::ui::patterns::form_dialogs::DialogFields>>(&ctx, &key).unwrap();
    assert_eq!(saved.text("dir"), path.to_str(), "the remembered folder is still remembered after Cancel");
}

#[test]
fn artboards_to_files_is_not_seeded_from_these_values() {
    let (mut app, ctx) = app();
    let dialog = open(&mut app, &ctx, "file.export.artboardsToFiles");
    let before: Vec<Value> = ["dir", "format"].iter().map(|key| field(&app, dialog, key)).collect();
    crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();

    let dir = tempfile::tempdir().unwrap();
    first_run(&mut app, &ctx, dir.path());
    let dialog = open(&mut app, &ctx, "file.export.artboardsToFiles");
    let after: Vec<Value> = ["dir", "format"].iter().map(|key| field(&app, dialog, key)).collect();
    assert_eq!(after, before);
}

#[test]
fn a_stored_quality_that_is_no_quality_is_ignored() {
    let (mut app, ctx) = app();
    for stored in [json!({"quality": 40}), json!({"quality": -1}), json!({"quality": "high"}), json!("not an object"), json!([7])] {
        app.session.edit_prefs(|prefs| {
            prefs.dialogs.insert(COMMAND.into(), stored.clone());
        });
        let dialog = open(&mut app, &ctx, COMMAND);
        assert_eq!(field(&app, dialog, "quality"), Value::Null, "{stored}: the Custom box off");
        crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();
    }
}

/// CodeRabbit on #22825: the remembered quality seeds the dialog once. Unticking Custom must stay unticked on the
/// following frames instead of the row's default ticking it again.
#[test]
fn custom_stays_off_after_it_is_cleared_on_a_reopened_dialog() {
    use egui::accesskit::{Role, Toggled};
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    let (app, _) = app();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.state_mut().session.edit_prefs(|prefs| {
        prefs.dialogs.insert(COMMAND.into(), json!({"quality": 7}));
    });
    let ctx = h.ctx.clone();
    let dialog = open(h.state_mut(), &ctx, COMMAND);
    set(h.state_mut(), &ctx, dialog, "format", json!("jpg"));
    h.run_steps(4);
    assert_eq!(field(h.state(), dialog, "quality").as_f64(), Some(7.0), "reopened with the remembered quality");

    fn custom<S>(h: &Harness<'_, S>) -> Option<Toggled> {
        h.get_all_by_role_and_label(Role::CheckBox, "Custom").next().unwrap().accesskit_node().toggled()
    }
    assert_eq!(custom(&h), Some(Toggled::True), "Custom is ticked with a remembered quality");
    h.get_all_by_role_and_label(Role::CheckBox, "Custom").next().unwrap().click();
    h.run_steps(4);
    assert_eq!(field(h.state(), dialog, "quality"), Value::Null, "clearing Custom leaves no quality");
    assert_eq!(custom(&h), Some(Toggled::False), "Custom stays off on the frames after");
}

/// autocraft-bot on #22825: a remembered folder that is gone gives way to the default destination, and Reset must
/// restore that default too, not the missing folder the dialog was built over.
#[test]
fn reset_restores_the_default_destination_when_the_remembered_folder_is_gone() {
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    let (mut app, ctx) = app();
    let dialog = open(&mut app, &ctx, COMMAND);
    let default = field(&app, dialog, "dir");
    crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();
    let dir = tempfile::tempdir().unwrap();
    first_run(&mut app, &ctx, dir.path());
    drop(dir);

    let mut h = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    let dialog = open(h.state_mut(), &ctx, COMMAND);
    h.run_steps(4);
    assert_eq!(field(h.state(), dialog, "dir"), default, "opens with the default destination");
    set(h.state_mut(), &ctx, dialog, "prefix", json!("changed"));
    h.run_steps(2);
    // Alt turns Cancel into Reset.
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::ALT));
    h.run_steps(2);
    let at = h.get_by_role_and_label(Role::Button, "Reset").rect().center();
    h.event(egui::Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::ALT });
        h.run_steps(1);
    }
    h.run_steps(4);
    assert_eq!(field(h.state(), dialog, "prefix"), json!(doc_stem(h.state())), "Reset ran: the prefix is the document's name again");
    assert_eq!(field(h.state(), dialog, "dir"), default, "Reset restores the default destination, not the missing folder");
}
