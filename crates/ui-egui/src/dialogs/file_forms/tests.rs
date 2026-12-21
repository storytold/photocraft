use craft::automation::actions::{Action, ActionStep};
use craft::automation::ui::actions::ActionSelection;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog};
use photocraft_engine::actions_cmds::ActionsExt;
use serde_json::{Value, json};

use super::*;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 120, "height": 80, "name": "web"})).unwrap();
    app
}

fn set(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId, field: &str, value: Value) {
    app.framework.dialogs.set_json_field(ctx, id, field, value).unwrap_or_else(|e| panic!("{field}: {e}"));
}

/// One pass of the dialogs, so a row's own draw sees the writes the form made.
fn pass(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    ctx.run_ui(Default::default(), |ui| crate::dialogs::run(app, ui)).textures_delta.clear();
}

/// Actions in sets A and B: Create Droplet starts on the selected action's set and saves that action's steps, not
/// the first action's.
#[test]
fn create_droplet_saves_the_selected_actions_set_and_steps() {
    let mut app = app();
    let ctx = app.ctx().clone();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("b.pcdroplet").to_string_lossy().into_owned();
    app.run("file.new", json!({"width": 2, "height": 1})).unwrap();
    for (set_name, name, step) in [("A", "Retouch", "image.adjustments.invert"), ("B", "Turn", "image.imageRotation.90cw")] {
        let mut action = Action::new(name, vec![ActionStep::new(step, json!({}))]);
        action.set = Some(set_name.into());
        app.session.actions_mut().list.push(action).unwrap();
    }
    app.ui.actions.panel.selected = Some(ActionSelection::Action(1));
    let id = open_create_droplet(&mut app).unwrap();
    assert!(app.framework.dialogs.set_json_field(&ctx, id, "set", json!("Z")).is_err(), "the set choice offers only the actions' sets");
    set(&mut app, &ctx, id, "set", json!("A"));
    set(&mut app, &ctx, id, "set", json!("B"));
    set(&mut app, &ctx, id, "path", json!(path));
    // The Destination dropdown opens on None (#13711); this droplet is saved for a Folder run.
    set(&mut app, &ctx, id, "destination", json!("folder"));
    set(&mut app, &ctx, id, "output", json!(dir.path().join("out").to_string_lossy()));
    let hosted = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
    assert_eq!(hosted.fields().text("set"), Some("B"));
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["action"]["steps"], json!([["image.imageRotation.90cw", {}]]));
}

/// The droplet contains the form's chosen action; cancelling writes nothing.
#[test]
fn create_droplet_uses_the_action_selected_in_the_form() {
    let mut app = app();
    let ctx = app.ctx().clone();
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("source.png").to_string_lossy().into_owned();
    let output = dir.path().join("out").to_string_lossy().into_owned();
    let path = dir.path().join("chosen.pcdroplet").to_string_lossy().into_owned();
    app.run("file.new", json!({"width": 2, "height": 1})).unwrap();
    app.run("file.saveACopy", json!({"path": input})).unwrap();
    for (name, step) in [("Invert", "image.adjustments.invert"), ("Rotate", "image.imageRotation.90cw")] {
        app.session.actions_mut().list.push(Action::new(name, vec![ActionStep::new(step, json!({}))])).unwrap();
    }
    app.ui.actions.panel.selected = Some(ActionSelection::Action(0));
    let id = open_create_droplet(&mut app).unwrap();
    // The Action row follows the Set row (#13672): it takes a write as an open row does, and its next draw keeps an
    // action the chosen Set entry holds.
    set(&mut app, &ctx, id, "action", json!("Rotate"));
    pass(&mut app);
    set(&mut app, &ctx, id, "path", json!(path));
    // #13711: the form opens on Destination None; this flow runs a droplet, so it picks Folder.
    set(&mut app, &ctx, id, "destination", json!("folder"));
    set(&mut app, &ctx, id, "output", json!(output));
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["action"]["steps"], json!([["image.imageRotation.90cw", {}]]), "the droplet holds the chosen action");
    let result = photocraft_engine::Session::new().execute("file.automate.runDroplet", json!({"droplet": path, "input": [input]})).unwrap();
    assert_eq!(result["errors"], json!([]));
    let image = photocraft_io::import("source.png", &std::fs::read(result["files"][0].as_str().unwrap()).unwrap()).unwrap().document;
    assert_eq!((image.size.width, image.size.height), (1, 2));

    let cancelled = dir.path().join("cancelled.pcdroplet");
    let id = open_create_droplet(&mut app).unwrap();
    set(&mut app, &ctx, id, "path", json!(cancelled.to_string_lossy()));
    assert!(app.framework.dialogs.cancel_by_id(&ctx, id));
    assert!(!cancelled.exists());
}

/// A selected Rotate action, as the Actions panel keeps one.
fn push_rotate(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 2, "height": 1})).unwrap();
    app.session.actions_mut().list.push(Action::new("Rotate", vec![ActionStep::new("image.imageRotation.90cw", json!({}))])).unwrap();
    app.ui.actions.panel.selected = Some(ActionSelection::Action(0));
}

/// The Create Droplet form holds the File Naming rows (defaults Document Name + extension), the
/// Starting Serial # and the Compatibility flags (#13712).
#[test]
fn create_droplet_form_holds_the_naming_rows_serial_and_compatibility() {
    let mut app = app();
    push_rotate(&mut app);
    let id = open_create_droplet(&mut app).unwrap();
    let hosted = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the form is open");
    let naming = serde_json::to_value(hosted.fields().get("namingComponents").expect("the naming rows")).expect("a field value");
    assert_eq!(naming, json!([{"component": "name"}, {"component": "extension"}]), "defaults: Document Name + extension, four None rows store nothing");
    assert_eq!(hosted.fields().int("startingSerial"), Some(1), "Starting Serial # defaults to 1");
    let compat = serde_json::to_value(hosted.fields().get("compatibility").expect("the compatibility flags")).expect("a field value");
    assert_eq!(compat, json!({"macintosh": false, "windows": cfg!(windows), "unix": false}), "Windows checked and greyed on Windows, the others off");
}

/// OK runs the command with the form's naming rows, serial and flags, and the droplet stores them.
#[test]
fn create_droplet_stores_the_form_naming_rows_in_the_droplet() {
    let mut app = app();
    let ctx = app.ctx().clone();
    push_rotate(&mut app);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("named.pcdroplet").to_string_lossy().into_owned();
    let id = open_create_droplet(&mut app).unwrap();
    set(&mut app, &ctx, id, "path", json!(path));
    set(&mut app, &ctx, id, "destination", json!("folder"));
    set(&mut app, &ctx, id, "output", json!(dir.path().join("out").to_string_lossy()));
    set(&mut app, &ctx, id, "namingComponents", json!([{"component": "serial3"}, {"text": "_x"}, {"component": "extension"}]));
    set(&mut app, &ctx, id, "startingSerial", json!(7));
    set(&mut app, &ctx, id, "compatibility", json!({"macintosh": false, "windows": true, "unix": false}));
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["options"]["namingComponents"], json!([{"component": "serial3"}, {"text": "_x"}, {"component": "extension"}]), "{saved}");
    assert_eq!(saved["options"]["startingSerial"], 7, "{saved}");
    assert_eq!(saved["options"]["compatibility"], json!({"macintosh": false, "windows": true, "unix": false}), "{saved}");
}

/// The Example line previews the sample document through the engine's own batch naming: the
/// default rows give `MyFile.gif`; 3 Digit Serial + text `_x` + EXTENSION with Starting Serial 7
/// give `007_x.GIF`; with no rows stored it shows nothing and the run keeps input names.
#[test]
fn the_example_line_previews_the_sample_document_from_the_current_rows() {
    let mut fields = DialogFields::new();
    fields.set("namingComponents", FieldValue::Json(json!([{"component": "name"}, {"component": "extension"}])));
    assert_eq!(naming_example(&fields), "MyFile.gif", "the default Example line");
    fields.set("namingComponents", FieldValue::Json(json!([{"component": "serial3"}, {"text": "_x"}, {"component": "EXTENSION"}])));
    fields.set("startingSerial", FieldValue::Int(7));
    assert_eq!(naming_example(&fields), "007_x.GIF", "the measured rows and serial");
    fields.remove("namingComponents");
    assert_eq!(naming_example(&fields), "", "no rows, no preview");
}

/// The row model: a component row shows its entry's label in the field, a typed row jumps its
/// dropdown to None, and rows are read back into exactly six.
#[test]
fn naming_rows_round_trip_components_and_typed_text() {
    let mut fields = DialogFields::new();
    fields.set("namingComponents", FieldValue::Json(json!([{"component": "serial3"}, {"text": "_x"}, {"component": "extension"}])));
    let rows = naming_rows(&fields);
    assert_eq!(rows.len(), 6, "six rows are shown");
    assert_eq!((rows[0].rule.as_str(), rows[0].text.as_str()), ("serial3", "3 Digit Serial Number"), "a component row shows the entry's label");
    assert_eq!((rows[1].rule.as_str(), rows[1].text.as_str()), ("none", "_x"), "a text row reads as None plus its text");
    assert_eq!((rows[5].rule.as_str(), rows[5].text.as_str()), ("none", ""), "rows past the stored components are empty");
    let mut rows = rows;
    rows[0].text = "3 Digit Serial NumberZ".into();
    rows[0].rule = "none".into();
    assert_eq!(
        Value::Array(naming_components(&rows).expect("named rows store components")),
        json!([{"text": "3 Digit Serial NumberZ"}, {"text": "_x"}, {"component": "extension"}]),
        "typed text stores as a literal component"
    );
    let empty = vec![NamingRow { rule: "none".into(), text: String::new() }; 6];
    assert_eq!(naming_components(&empty), None, "all-None rows store no naming");
}

/// Independent-review MF2: picking `None` in a rule row clears that row instead of leaving the
/// old rule's LABEL in the field, which would store as literal text: the droplet keeps only the
/// extension row, not a `Document Name` text component. The cleared row keeps its place while the
/// form is open: the extension row stays second instead of moving up into it.
#[test]
fn picking_none_in_a_rule_row_leaves_no_label_text_behind() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;
    let mut app = app();
    app.session.prefs.edit(|p| p.interface.language = "en".into());
    crate::i18n::sync_context(app.ctx(), "en");
    push_rotate(&mut app);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cleared.pcdroplet").to_string_lossy().into_owned();
    let id = open_create_droplet(&mut app).unwrap();
    let ctx = app.ctx().clone();
    set(&mut app, &ctx, id, "path", json!(path));
    set(&mut app, &ctx, id, "destination", json!("folder"));
    set(&mut app, &ctx, id, "output", json!(dir.path().join("out").to_string_lossy()));
    let mut h = egui_kittest::Harness::builder()
        .with_context(ctx)
        // Tall enough that the rule dropdown's popup shows all 19 entries: `None` sits last and
        // an offscreen entry is not in the accesskit tree at all.
        .with_size(egui::vec2(760.0, 1400.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    h.run_steps(4);
    h.query_all_by_role(Role::ComboBox).find(|node| node.value().as_deref() == Some("Document Name")).expect("row 1's rule dropdown").click();
    h.run_steps(2);
    h.get_by_label("None").click();
    h.run_steps(3);
    let hosted = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the form is still open");
    let naming = serde_json::to_value(hosted.fields().get("namingComponents").expect("the naming rows")).expect("a field value");
    assert_eq!(naming, json!([{"component": "extension"}]), "the row whose rule was set to None stores nothing, not its label");
    h.run_steps(2);
    let shown: Vec<String> = h.query_all_by_role(Role::ComboBox).filter_map(|node| node.value()).filter(|v| v == "None" || v == "extension").take(2).collect();
    assert_eq!(shown, ["None", "extension"], "the cleared row keeps its place and extension stays in row 2");
}

/// Starting Serial # takes 0..9999; a typed 12345, Tab-ed out, takes the closest value 9999 and
/// the reference alert says so (#13712). The framework words the alert with the dialog's title.
#[test]
fn starting_serial_past_the_range_takes_the_closest_value_and_alerts() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;
    let mut app = app();
    // The alert words its range in English with the host's number grouping; pin "en" and compare
    // the sentence without that separator.
    app.session.prefs.edit(|p| p.interface.language = "en".into());
    crate::i18n::sync_context(app.ctx(), "en");
    push_rotate(&mut app);
    let id = open_create_droplet(&mut app).unwrap();
    let ctx = app.ctx().clone();
    set(&mut app, &ctx, id, "destination", json!("folder"));
    // The form grew with the framed Save Droplet In section and the Errors rows (#23735, #13713):
    // at 1400 the Starting Serial # row stays in the viewport, so the click reaches it.
    let mut h = egui_kittest::Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(760.0, 1400.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    h.run_steps(4);
    h.get_by_role_and_label(Role::SpinButton, "Starting Serial #").click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("12345".into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    let hosted = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the form is still open");
    assert_eq!(hosted.fields().int("startingSerial"), Some(9999), "the closest value is inserted");
    let shown: Vec<String> =
        h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string)).collect();
    // The framework words the alert with the host's number grouping ("9.999" or "9,999"); the
    // reference sentence itself is compared without that separator.
    let flat = |m: &str| m.replace(['.', ','], "");
    let want = flat("An integer between 0 and 9999 is required. Closest value inserted.");
    assert!(shown.iter().any(|m| flat(m) == want), "{shown:?}");
}

/// An app with one saved action, selected in the Actions panel: what Create Droplet asks for.
fn droplet_app() -> Box<PhotocraftApp> {
    let mut app = app();
    app.session.actions_mut().list.push(Action::new("Invert", vec![ActionStep::new("image.adjustments.invert", json!({}))])).unwrap();
    app.ui.actions.panel.selected = Some(ActionSelection::Action(0));
    app
}

/// #13711: Create Droplet carries the reference application's Destination dropdown: the values
/// `none`, `saveAndClose` and `folder` are offered (and nothing else), the form opens on None, and
/// the Override Action "Save As" Commands box starts off.
#[test]
fn create_droplet_opens_on_destination_none_offering_the_three_reference_values() {
    let mut app = droplet_app();
    let ctx = app.ctx().clone();
    let id = open_create_droplet(&mut app).unwrap();
    let hosted = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
    assert_eq!(hosted.fields().text("destination"), Some("none"), "the dropdown opens on None");
    assert_eq!(hosted.fields().bool("overrideSaveAs"), Some(false), "the Override box starts off");
    set(&mut app, &ctx, id, "destination", json!("folder"));
    set(&mut app, &ctx, id, "destination", json!("saveAndClose"));
    assert!(app.framework.dialogs.set_json_field(&ctx, id, "destination", json!("banana")).is_err(), "only the three reference values are offered");
    assert_eq!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().text("destination"), Some("saveAndClose"), "the choice took");
}

/// #13711: OK stores the Destination choice in the droplet (all three), and a ticked Override
/// Action "Save As" Commands rides with it; a call that leaves the box off stores no tick.
#[test]
fn create_droplet_ok_stores_the_destination_in_the_droplet() {
    let mut app = droplet_app();
    let ctx = app.ctx().clone();
    let dir = tempfile::tempdir().unwrap();
    let saved_at = |app: &mut PhotocraftApp, name: &str, setup: &dyn Fn(&mut PhotocraftApp, &egui::Context, DialogId)| -> Value {
        let path = dir.path().join(name).to_string_lossy().into_owned();
        let id = open_create_droplet(app).unwrap();
        set(app, &ctx, id, "path", json!(path));
        setup(app, &ctx, id);
        crate::dialogs::confirm(app, &ctx, id).unwrap();
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap()
    };
    let v = saved_at(&mut app, "default.pcdroplet", &|_, _, _| {});
    assert_eq!(v["options"]["destination"], json!("none"), "the form's default None is stored");
    assert!(v["options"].get("overrideSaveAs").is_none(), "an untouched box stores no tick");
    assert!(v["options"].get("output").is_none(), "a none droplet stores no output folder (#13711 review)");
    let v = saved_at(&mut app, "close.pcdroplet", &|app, ctx, id| set(app, ctx, id, "destination", json!("saveAndClose")));
    assert_eq!(v["options"]["destination"], json!("saveAndClose"));
    assert!(v["options"].get("output").is_none(), "a saveAndClose droplet stores no output folder either");
    let v = saved_at(&mut app, "folder.pcdroplet", &|app, ctx, id| {
        set(app, ctx, id, "destination", json!("folder"));
        set(app, ctx, id, "overrideSaveAs", json!(true));
    });
    assert_eq!(v["options"]["destination"], json!("folder"));
    assert!(v["options"]["output"].is_string(), "the folder run keeps its output path in the droplet");
    assert_eq!(v["options"]["overrideSaveAs"], json!(true), "the tick rides in the droplet");
}

/// #13711: with Destination None (and, as the unmeasured middle choice, Save and Close) the Output
/// row's Choose... and the Override Action "Save As" Commands box are greyed; with Folder both go
/// live again.
#[test]
fn create_droplet_greys_output_and_override_until_folder_is_picked() {
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    let app = droplet_app();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1000.0, 800.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    open_create_droplet(h.state_mut()).unwrap();
    h.run_steps(4);
    let greyed =
        |h: &Harness<'_, Box<PhotocraftApp>>, label: &str| h.get_by_role_and_label(egui::accesskit::Role::CheckBox, label).accesskit_node().is_disabled();
    // Save Droplet In uses its own Choose... button. Of the Browse… buttons, Output comes first,
    // followed by Errors' Save As… (#13713), which the Destination does not gate.
    let browses =
        |h: &Harness<'_, Box<PhotocraftApp>>| h.query_all_by_label("Browse…").take(1).map(|node| node.accesskit_node().is_disabled()).collect::<Vec<bool>>();
    assert!(greyed(&h, "Override Action \"Save As\" Commands"), "the box is greyed with Destination None");
    assert_eq!(browses(&h), vec![true], "the Output row's Browse… is greyed with Destination None");
    let pick = |h: &mut Harness<'_, Box<PhotocraftApp>>, caption: &str| {
        h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Destination").click();
        h.run_steps(2);
        h.get_by_label(caption).click();
        h.run_steps(2);
    };
    pick(&mut h, "Save and Close");
    assert!(greyed(&h, "Override Action \"Save As\" Commands"), "Save and Close keeps both off too (not measured to enable them)");
    assert_eq!(browses(&h), vec![true], "and its Browse… is greyed");
    pick(&mut h, "Folder");
    assert!(!greyed(&h, "Override Action \"Save As\" Commands"), "the box is live with Folder");
    assert_eq!(browses(&h), vec![false], "and Browse… opens the folder picker with Folder");
}

/// #13713: the form carries the reference application's Errors dropdown, opening on Stop for Errors
/// and offering only its two entries.
#[test]
fn create_droplet_opens_on_stop_for_errors_offering_the_two_reference_choices() {
    let mut app = droplet_app();
    let ctx = app.ctx().clone();
    let id = open_create_droplet(&mut app).unwrap();
    let hosted = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
    assert_eq!(hosted.fields().text("errors"), Some("stop"), "the dropdown opens on Stop for Errors");
    assert_eq!(hosted.fields().text("errorLog"), Some(""), "no log is chosen at first");
    set(&mut app, &ctx, id, "errors", json!("log"));
    assert!(app.framework.dialogs.set_json_field(&ctx, id, "errors", json!("quiet")).is_err(), "only the two reference choices are offered");
    assert_eq!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().text("errors"), Some("log"), "the choice took");
}

/// #13713: OK stores the choice in the droplet: Stop for Errors as `stopOnError`, and Log Errors to
/// File with the path Save As… chose.
#[test]
fn create_droplet_ok_stores_the_errors_choice_in_the_droplet() {
    let mut app = droplet_app();
    let ctx = app.ctx().clone();
    let dir = tempfile::tempdir().unwrap();
    let saved_at = |app: &mut PhotocraftApp, name: &str, setup: &dyn Fn(&mut PhotocraftApp, &egui::Context, DialogId)| -> Value {
        let path = dir.path().join(name).to_string_lossy().into_owned();
        let id = open_create_droplet(app).unwrap();
        set(app, &ctx, id, "path", json!(path));
        setup(app, &ctx, id);
        crate::dialogs::confirm(app, &ctx, id).unwrap();
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap()
    };
    let v = saved_at(&mut app, "stop.pcdroplet", &|_, _, _| {});
    assert_eq!(v["options"]["stopOnError"], json!(true), "the form's default Stop for Errors is stored");
    assert!(v["options"].get("errorLog").is_none(), "Stop for Errors stores no log path");
    let log = dir.path().join("log").join("droplog.txt").to_string_lossy().into_owned();
    let v = saved_at(&mut app, "log.pcdroplet", &|app, ctx, id| {
        set(app, ctx, id, "errors", json!("log"));
        set(app, ctx, id, "errorLog", json!(log));
    });
    assert_eq!(v["options"]["errorLog"], json!(log), "the chosen log path rides in the droplet");
    assert_eq!(v["options"]["stopOnError"], json!(false), "a logging droplet goes on after a failure");
}

/// #13713: Save As… is greyed while Errors shows Stop for Errors and goes live with Log Errors to
/// File; the Path and Output rows' Browse keep their own state either way.
#[test]
fn create_droplet_greys_save_as_until_log_errors_to_file_is_picked() {
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    let app = droplet_app();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1000.0, 800.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    open_create_droplet(h.state_mut()).unwrap();
    h.run_steps(4);
    // Save Droplet In has a separate Choose... button; Browse… belongs to Output and Save As… only.
    let browses = |h: &Harness<'_, Box<PhotocraftApp>>| h.query_all_by_label("Browse…").map(|node| node.accesskit_node().is_disabled()).collect::<Vec<bool>>();
    assert_eq!(browses(&h), vec![true, true], "Output is greyed with Destination None and Save As… with Stop for Errors");
    let pick = |h: &mut Harness<'_, Box<PhotocraftApp>>, caption: &str| {
        h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Errors").click();
        h.run_steps(2);
        h.get_by_label(caption).click();
        h.run_steps(2);
    };
    pick(&mut h, "Log Errors to File");
    assert_eq!(browses(&h), vec![true, false], "Save As… opens the log's save dialog with Log Errors to File");
    pick(&mut h, "Stop for Errors");
    assert_eq!(browses(&h), vec![true, true], "and is greyed again back on Stop for Errors");
}

/// #13712: the File Naming rows, Starting Serial # and Compatibility take input only with
/// Destination Folder, as in the reference; with the form's default None they are greyed.
#[test]
fn naming_rows_serial_and_compatibility_are_greyed_until_folder() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT, Queryable};
    let mut app = droplet_app();
    app.session.prefs.edit(|p| p.interface.language = "en".into());
    crate::i18n::sync_context(app.ctx(), "en");
    let id = open_create_droplet(&mut app).unwrap();
    let ctx = app.ctx().clone();
    let mut h = egui_kittest::Harness::builder()
        .with_context(ctx.clone())
        .with_size(egui::vec2(1000.0, 1400.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    h.run_steps(4);
    let greyed = |h: &egui_kittest::Harness<'_, Box<PhotocraftApp>>| {
        (
            h.get_by_role_and_label(Role::SpinButton, "Starting Serial #").accesskit_node().is_disabled(),
            h.get_by_role_and_label(Role::CheckBox, "Unix").accesskit_node().is_disabled(),
        )
    };
    assert_eq!(greyed(&h), (true, true), "greyed with Destination None");
    set(h.state_mut(), &ctx, id, "destination", json!("folder"));
    h.run_steps(3);
    assert_eq!(greyed(&h), (false, false), "live with Folder");
}

/// A literal File Naming text longer than Batch's 255 bytes (128 two-byte letters) holds OK with
/// the reason under the rows: the form stays open and no droplet is written, instead of closing
/// on the command's refusal.
#[test]
fn an_overlong_naming_text_holds_ok_in_the_form() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;
    let mut app = droplet_app();
    app.session.prefs.edit(|p| p.interface.language = "en".into());
    crate::i18n::sync_context(app.ctx(), "en");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("long.pcdroplet");
    let id = open_create_droplet(&mut app).unwrap();
    let ctx = app.ctx().clone();
    set(&mut app, &ctx, id, "path", json!(path.to_string_lossy()));
    // The Output row is greyed with Destination None (#13711), so the folder comes first.
    set(&mut app, &ctx, id, "destination", json!("folder"));
    set(&mut app, &ctx, id, "output", json!(dir.path().join("out").to_string_lossy()));
    set(&mut app, &ctx, id, "namingComponents", json!([{"text": "\u{e9}".repeat(128)}, {"component": "extension"}]));
    let mut h = egui_kittest::Harness::builder()
        .with_context(ctx)
        .with_size(egui::vec2(1000.0, 1400.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    h.run_steps(4);
    h.get_by_label("File Naming text can be at most 255 bytes long.");
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some(), "the form stays open");
    assert!(!path.exists(), "no droplet is written");
}
