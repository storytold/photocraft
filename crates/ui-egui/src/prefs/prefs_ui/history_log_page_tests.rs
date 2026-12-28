//! #25940: Preferences › History Log is one group titled by the History Log check box (off by default). Inside it,
//! "Save Log Items To:" with the Metadata (default) / Text File / Both radios, Choose… right of them with the chosen
//! path, and Edit Log Items below. Off greys the body, Metadata greys Choose…; Text File or Both with no path opens the
//! save dialog for "PhotoCraft Edit Log.txt" at once, Cancel puts the radio back to Metadata, and Save shows the path
//! and leaves the file there and empty. With a path set the radios open no dialog; only Choose… does. A host that
//! can't pick paths (the web build) offers Metadata only.

use std::path::PathBuf;
use std::sync::Arc;

use craft::host::{PickKind, Picked, ScriptedFiles};
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use photocraft_engine::prefs::{self, LogDestination};
use serde_json::{Value, json};

use super::super::open_preferences;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// Preferences open on History Log over `files`, after `seed` edits the preferences.
fn page(files: Arc<ScriptedFiles>, seed: impl FnOnce(&mut prefs::Preferences) + 'static) -> H {
    open_on("historyLog", files, seed)
}

/// Preferences open on the page `id` over `files`, after `seed` edits the preferences.
fn open_on(id: &'static str, files: Arc<ScriptedFiles>, seed: impl FnOnce(&mut prefs::Preferences) + 'static) -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1280.0, 800.0)).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let services = crate::Services { files: Some(files), ..Default::default() };
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), services);
        app.session.edit_prefs(seed);
        open_preferences(&mut app, id);
        app
    });
    h.run_steps(4);
    h
}

/// History Log on, with `destination` and `path`.
fn on_with(destination: LogDestination, path: &'static str) -> impl FnOnce(&mut prefs::Preferences) + 'static {
    move |p| {
        p.history_log.enabled = true;
        p.history_log.destination = destination;
        p.history_log.file_path = path.into();
    }
}

fn label_is(node: &egui_kittest::Node<'_>, label: &str) -> bool {
    node.accesskit_node().label().is_some_and(|name| name.trim_end_matches(':').trim() == label)
}

fn node<'a>(h: &'a H, role: Role, label: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(role).find(|n| label_is(n, label)).unwrap_or_else(|| panic!("no {role:?} {label:?}"))
}

/// A control of the page: (on, enabled).
fn control(h: &H, role: Role, label: &str) -> (bool, bool) {
    let node = node(h, role, label);
    let node = node.accesskit_node();
    (node.toggled() == Some(Toggled::True), !node.is_disabled())
}

fn enabled(h: &H, role: Role, label: &str) -> bool {
    control(h, role, label).1
}

/// The group's title check box: the one check box on the History Log heading's line.
fn title_check(h: &H) -> egui_kittest::Node<'_> {
    let heading = node(h, Role::Heading, "History Log").rect();
    h.query_all_by_role(Role::CheckBox)
        .find(|check| {
            let rect = check.rect();
            rect.top() < heading.bottom() && rect.bottom() > heading.top()
        })
        .expect("a check box titles the History Log group")
}

fn click(h: &mut H, role: Role, label: &str) {
    node(h, role, label).click();
    h.run_steps(4);
}

/// The window's draft value of `historyLog.<key>`.
fn drafted(h: &H, key: &str) -> Value {
    let open = h.state().framework.dialogs.open_dialogs();
    let values = open.iter().find_map(|dialog| dialog.fields.as_ref()?.get("values")).expect("the Preferences draft");
    values["historyLog"][key].clone()
}

fn saved(path: &str) -> Picked {
    Picked::Saved { path: PathBuf::from(path), file_type: None }
}

#[test]
fn the_page_is_one_group_titled_by_its_check_box_with_the_reference_controls_in_order() {
    let h = page(Arc::new(ScriptedFiles::held()), |_| {});
    let check = title_check(&h);
    assert_ne!(check.accesskit_node().toggled(), Some(Toggled::True), "History Log starts off");
    assert!(control(&h, Role::RadioButton, "Metadata").0, "Metadata is the default");
    assert!(!control(&h, Role::RadioButton, "Text File").0 && !control(&h, Role::RadioButton, "Both").0);

    let top = |role, label| node(&h, role, label).rect().top();
    let order = [
        check.rect().top(),
        top(Role::RadioButton, "Metadata"),
        top(Role::RadioButton, "Text File"),
        top(Role::RadioButton, "Both"),
        top(Role::ComboBox, "Edit Log Items"),
    ];
    assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "title, Metadata, Text File, Both, Edit Log Items from the top: {order:?}");
    let choose = node(&h, Role::Button, "Choose…").rect();
    let text_file = node(&h, Role::RadioButton, "Text File").rect();
    assert!(choose.left() > text_file.right(), "Choose… stands right of Text File");
    assert!(choose.top() < text_file.bottom() && choose.bottom() > text_file.top(), "Choose… stands on Text File's line");
    assert!(h.query_by_label("Save Log Items To:").is_some() || h.query_by_label("Save Log Items To").is_some(), "the radios' label shows");
    assert!(!h.query_all_by_role(Role::ComboBox).any(|n| label_is(&n, "Destination")), "no generic Destination dropdown");
    assert!(!h.query_all_by_role(Role::TextInput).any(|n| label_is(&n, "File path")), "no free File path field");
}

#[test]
fn greying_follows_off_metadata_and_a_file_destination() {
    // Off: the whole body is greyed, its choice still shown.
    let mut h = page(Arc::new(ScriptedFiles::held()), |_| {});
    for (role, label) in [
        (Role::RadioButton, "Metadata"),
        (Role::RadioButton, "Text File"),
        (Role::RadioButton, "Both"),
        (Role::Button, "Choose…"),
        (Role::ComboBox, "Edit Log Items"),
    ] {
        assert!(!enabled(&h, role, label), "{label} is greyed while History Log is off");
    }
    assert!(control(&h, Role::RadioButton, "Metadata").0, "the choice stays visible while greyed");

    // On + Metadata: Choose… alone stays greyed.
    title_check(&h).click();
    h.run_steps(4);
    assert_eq!(drafted(&h, "enabled"), json!(true), "the title check box turns History Log on");
    for (role, label) in [(Role::RadioButton, "Metadata"), (Role::RadioButton, "Text File"), (Role::RadioButton, "Both"), (Role::ComboBox, "Edit Log Items")] {
        assert!(enabled(&h, role, label), "{label} is live once History Log is on");
    }
    assert!(!enabled(&h, Role::Button, "Choose…"), "Choose… is greyed with Metadata");

    // On + a file destination: everything is live, and the path shows.
    for destination in [LogDestination::TextFile, LogDestination::Both] {
        let h = page(Arc::new(ScriptedFiles::held()), on_with(destination, "/logs/edits.txt"));
        assert!(enabled(&h, Role::Button, "Choose…"), "Choose… is live with {destination:?}");
        assert!(h.query_by_label("/logs/edits.txt").is_some(), "the chosen path shows with {destination:?}");
    }
}

#[test]
fn text_file_without_a_path_asks_for_the_file_and_cancel_returns_to_metadata() {
    let files = Arc::new(ScriptedFiles::held());
    let mut h = page(files.clone(), on_with(LogDestination::Metadata, ""));
    click(&mut h, Role::RadioButton, "Text File");
    let asked = files.requests();
    assert_eq!(asked.len(), 1, "Text File with no path opens the save dialog at once");
    assert_eq!(asked[0].kind, PickKind::Save);
    assert_eq!(asked[0].file_name.as_deref(), Some("PhotoCraft Edit Log.txt"));
    assert!(asked[0].filters.iter().any(|filter| filter.extensions == ["txt"]), "the dialog offers Log (*.txt): {:?}", asked[0].filters);

    files.answer(Picked::Cancelled).expect("the dialog is open");
    h.run_steps(4);
    assert!(control(&h, Role::RadioButton, "Metadata").0, "Cancel puts the radio back to Metadata");
    assert_eq!(drafted(&h, "destination"), json!("metadata"));
    assert_eq!(drafted(&h, "filePath"), json!(""), "Cancel chooses no file");
}

#[test]
fn save_shows_the_path_empties_the_file_and_ok_stores_it_as_chosen() {
    let path = "/logs/PhotoCraft Edit Log.txt";
    let files = Arc::new(ScriptedFiles::held().with_file(path, b"an older log".to_vec()));
    let mut h = page(files.clone(), on_with(LogDestination::Metadata, ""));
    click(&mut h, Role::RadioButton, "Both");
    assert_eq!(files.requests().len(), 1, "Both with no path opens the save dialog at once");
    files.answer(saved(path)).expect("the dialog is open");
    h.run_steps(4);
    assert!(control(&h, Role::RadioButton, "Both").0, "Save keeps the radio");
    assert!(h.query_by_label(path).is_some(), "the chosen path shows");
    assert_eq!(files.file(std::path::Path::new(path)), Some(Vec::new()), "the chosen file is there and empty");

    h.get_by_label("OK").click();
    h.run_steps(4);
    let log = &h.state().session.prefs().history_log;
    assert!(log.enabled);
    assert_eq!(log.destination, LogDestination::Both);
    assert_eq!(log.file_path, path, "historyLog.filePath keeps the path as the dialog answered it");
}

#[test]
fn with_a_path_only_choose_asks_and_it_changes_the_path() {
    let files = Arc::new(ScriptedFiles::held());
    let mut h = page(files.clone(), on_with(LogDestination::TextFile, "/logs/old.txt"));
    for radio in ["Both", "Metadata", "Text File"] {
        click(&mut h, Role::RadioButton, radio);
    }
    assert!(files.requests().is_empty(), "switching radios with a path set opens no dialog");
    assert_eq!(drafted(&h, "destination"), json!("textFile"));

    // Tab from the chosen radio reaches Choose…, and Enter there asks.
    node(&h, Role::RadioButton, "Text File").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Tab);
    h.run_steps(2);
    assert!(node(&h, Role::Button, "Choose…").accesskit_node().is_focused(), "Tab moves from the radios to Choose…");
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(files.requests().len(), 1, "Choose… opens the save dialog");
    files.answer(saved("/logs/new.txt")).expect("the dialog is open");
    h.run_steps(4);
    assert_eq!(drafted(&h, "filePath"), json!("/logs/new.txt"), "Choose… changes the path");
    assert!(h.query_by_label("/logs/new.txt").is_some());

    // Cancel on Choose… keeps the radio and the path.
    click(&mut h, Role::Button, "Choose…");
    files.answer(Picked::Cancelled).expect("the dialog is open");
    h.run_steps(4);
    assert_eq!(drafted(&h, "destination"), json!("textFile"), "a cancelled Choose… keeps the radio");
    assert_eq!(drafted(&h, "filePath"), json!("/logs/new.txt"));
}

#[test]
fn without_a_file_dialog_only_metadata_is_offered() {
    let files = Arc::new(ScriptedFiles::new().in_browser());
    let h = page(files.clone(), on_with(LogDestination::Metadata, ""));
    assert!(enabled(&h, Role::RadioButton, "Metadata"));
    for (role, label) in [(Role::RadioButton, "Text File"), (Role::RadioButton, "Both"), (Role::Button, "Choose…")] {
        assert!(!enabled(&h, role, label), "{label} is unavailable without a file dialog");
    }
    assert!(enabled(&h, Role::ComboBox, "Edit Log Items"), "the rest of the page works");
    assert!(files.requests().is_empty());
}

fn window_open(h: &H) -> bool {
    h.state().framework.dialogs.open_dialogs().iter().any(|dialog| dialog.key.as_deref() == Some("preferences"))
}

fn shows(h: &H, part: &str) -> bool {
    h.query_all(egui_kittest::kittest::By::new().predicate(|node| node.label().is_some_and(|text| text.contains(part)))).next().is_some()
}

#[test]
fn edit_log_items_options_are_translated() {
    let german = crate::i18n::fixture_lang("de", "\tConcise\tKnapp\n");
    let options = crate::i18n::with_language(german, super::log_detail_options);
    let concise = options.iter().find(|(id, _)| id == "concise").expect("Concise is a choice");
    assert_eq!(concise.1, "Knapp", "the option shows in the window's language: {options:?}");
}

#[test]
fn search_finds_the_page_by_what_its_group_shows() {
    for query in ["edit log items", "text file", "detailed"] {
        let mut h = open_on("general", Arc::new(ScriptedFiles::held()), |_| {});
        assert!(h.query_all_by_label("History & Content Credentials").count() <= 1, "only the page list names the page before a search");
        h.get_by_label("Search settings").click();
        h.run_steps(2);
        h.get_by_label("Search settings").type_text(query);
        h.run_steps(5);
        assert!(h.query_all_by_label("History & Content Credentials").next().is_some(), "searching {query:?} lists the page");
    }
    let mut h = open_on("general", Arc::new(ScriptedFiles::held()), |_| {});
    h.get_by_label("Search settings").click();
    h.run_steps(2);
    h.get_by_label("Search settings").type_text("zzqx");
    h.run_steps(5);
    assert!(h.query_all_by_label("History & Content Credentials").next().is_none(), "an unrelated search does not list it");
}

#[test]
fn the_window_waits_for_the_save_dialog_before_ok_or_apply() {
    let files = Arc::new(ScriptedFiles::held());
    let mut h = page(files.clone(), on_with(LogDestination::Metadata, ""));
    click(&mut h, Role::RadioButton, "Text File");
    assert_eq!(files.open(), 1, "the save dialog is out");

    assert!(super::super::apply_window(h.state_mut()).is_err(), "Apply waits for the save dialog");
    h.get_by_label("OK").click();
    h.run_steps(4);
    assert!(window_open(&h), "OK waits for the save dialog");
    assert_eq!(h.state().session.prefs().history_log.destination, LogDestination::Metadata, "Text File is not saved without its file");

    files.answer(Picked::Cancelled).expect("the dialog is open");
    h.run_steps(4);
    assert_eq!(drafted(&h, "destination"), json!("metadata"));
    h.get_by_label("OK").click();
    h.run_steps(4);
    assert!(!window_open(&h), "OK closes the window once the dialog is answered");
}

#[test]
fn closing_preferences_drops_the_save_dialog_and_writes_no_file() {
    let path = "/logs/PhotoCraft Edit Log.txt";
    let files = Arc::new(ScriptedFiles::held().with_file(path, b"an older log".to_vec()));
    let mut h = page(files.clone(), on_with(LogDestination::Metadata, ""));
    click(&mut h, Role::RadioButton, "Text File");
    assert_eq!(files.open(), 1, "the save dialog is out");

    let window = h.state().framework.dialogs.open_dialogs().into_iter().find(|dialog| dialog.key.as_deref() == Some("preferences")).expect("Preferences").id;
    h.state_mut().framework.dialogs.close_by_id(window);
    h.run_steps(4);
    assert_eq!(files.open(), 0, "the closed window's save dialog is dropped");
    assert!(files.answer(saved(path)).is_none(), "nothing is left to answer");
    assert_eq!(files.file(std::path::Path::new(path)).as_deref(), Some(&b"an older log"[..]), "the file keeps its contents");
}

/// A window reopened on History Log in the pass its predecessor closed in starts without that window's save dialog:
/// it does not wait for it, and its draft takes no path it never asked for.
#[test]
fn a_reopened_window_does_not_inherit_the_closed_windows_save_dialog() {
    let path = "/logs/PhotoCraft Edit Log.txt";
    let files = Arc::new(ScriptedFiles::held().with_file(path, b"an older log".to_vec()));
    let mut h = page(files.clone(), on_with(LogDestination::Metadata, ""));
    click(&mut h, Role::RadioButton, "Text File");
    assert_eq!(files.open(), 1, "the save dialog is out");

    let window = h.state().framework.dialogs.open_dialogs().into_iter().find(|dialog| dialog.key.as_deref() == Some("preferences")).expect("Preferences").id;
    let ctx = h.ctx.clone();
    assert!(h.state_mut().framework.dialogs.cancel_by_id(&ctx, window), "a control client closes the window");
    open_preferences(h.state_mut(), "historyLog");
    assert_eq!(files.open(), 0, "the closed window's save dialog is dropped when the next window opens");
    assert!(files.answer(saved(path)).is_none(), "nothing is left to answer");
    h.run_steps(4);
    assert!(window_open(&h), "Preferences is open again");
    assert_eq!(drafted(&h, "filePath"), json!(""), "the new draft takes no path from the old dialog");
    assert_eq!(drafted(&h, "destination"), json!("metadata"));
    assert_eq!(files.file(std::path::Path::new(path)).as_deref(), Some(&b"an older log"[..]), "the file keeps its contents");
    click(&mut h, Role::RadioButton, "Both");
    assert_eq!(files.open(), 1, "the new window takes input and asks for its own file");
}

/// Automation can show another page while the save dialog is out. Nothing takes the answer there, so the dialog is
/// dropped with the pass that shows the other page, before an answer can empty the file.
#[test]
fn showing_another_page_drops_the_save_dialog_and_writes_no_file() {
    let path = "/logs/PhotoCraft Edit Log.txt";
    let files = Arc::new(ScriptedFiles::held().with_file(path, b"an older log".to_vec()));
    let mut h = page(files.clone(), on_with(LogDestination::Metadata, ""));
    click(&mut h, Role::RadioButton, "Text File");
    assert_eq!(files.open(), 1, "the save dialog is out");

    let window = h.state().framework.dialogs.open_dialogs().into_iter().find(|dialog| dialog.key.as_deref() == Some("preferences")).expect("Preferences").id;
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, window, "page", json!("general")).expect("automation changes the page");
    h.run_steps(1);
    assert!(files.answer(saved(path)).is_none(), "nothing is left to answer once the other page shows");
    assert_eq!(files.file(std::path::Path::new(path)).as_deref(), Some(&b"an older log"[..]), "the file keeps its contents");
    h.run_steps(4);
    assert!(window_open(&h), "Preferences stays open on the other page");
}

/// A dialog dropped unanswered leaves no answer to put the radio back, so dropping it does: Text File does not stay
/// without a file when History Log shows again.
#[test]
fn a_dropped_save_dialog_with_no_path_returns_to_metadata() {
    let files = Arc::new(ScriptedFiles::held());
    let mut h = page(files.clone(), on_with(LogDestination::Metadata, ""));
    click(&mut h, Role::RadioButton, "Text File");
    assert_eq!(drafted(&h, "destination"), json!("textFile"), "the radio moves while the dialog is out");

    let window = h.state().framework.dialogs.open_dialogs().into_iter().find(|dialog| dialog.key.as_deref() == Some("preferences")).expect("Preferences").id;
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, window, "page", json!("general")).expect("automation changes the page");
    h.run_steps(4);
    assert_eq!(files.open(), 0, "the save dialog is dropped");
    assert_eq!(drafted(&h, "destination"), json!("metadata"), "no file was chosen, so the destination is Metadata again");

    // With a file already chosen, a dropped Choose… keeps the destination and the file.
    let files = Arc::new(ScriptedFiles::held());
    let mut h = page(files.clone(), on_with(LogDestination::TextFile, "/logs/edits.txt"));
    click(&mut h, Role::Button, "Choose…");
    assert_eq!(files.open(), 1, "the save dialog is out");
    let window = h.state().framework.dialogs.open_dialogs().into_iter().find(|dialog| dialog.key.as_deref() == Some("preferences")).expect("Preferences").id;
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, window, "page", json!("general")).expect("automation changes the page");
    h.run_steps(4);
    assert_eq!(files.open(), 0, "the save dialog is dropped");
    assert_eq!(drafted(&h, "destination"), json!("textFile"));
    assert_eq!(drafted(&h, "filePath"), json!("/logs/edits.txt"));
}

/// A search can show History Log while another page is the chosen one. Its save dialog stays out there and is
/// answered as on the chosen page.
#[test]
fn the_save_dialog_stays_out_on_history_log_shown_by_a_search() {
    let files = Arc::new(ScriptedFiles::held());
    let mut h = open_on("general", files.clone(), on_with(LogDestination::Metadata, ""));
    let window = h.state().framework.dialogs.open_dialogs().into_iter().find(|dialog| dialog.key.as_deref() == Some("preferences")).expect("Preferences").id;
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, window, "search", json!("text file")).expect("automation searches");
    h.run_steps(5);
    click(&mut h, Role::RadioButton, "Text File");
    h.run_steps(4);
    assert_eq!(files.open(), 1, "the save dialog is still out some passes later");

    files.answer(Picked::Cancelled).expect("the dialog is open");
    h.run_steps(4);
    assert!(control(&h, Role::RadioButton, "Metadata").0, "Cancel puts the radio back to Metadata");
    assert_eq!(drafted(&h, "destination"), json!("metadata"));
}

/// The draft waits for the save dialog as the window does: a control client cannot change it under the answer.
#[test]
fn automation_cannot_write_the_draft_while_the_save_dialog_is_out() {
    let path = "/logs/PhotoCraft Edit Log.txt";
    let files = Arc::new(ScriptedFiles::held());
    let mut h = page(files.clone(), on_with(LogDestination::Metadata, ""));
    click(&mut h, Role::RadioButton, "Text File");
    assert_eq!(files.open(), 1, "the save dialog is out");

    let window = h.state().framework.dialogs.open_dialogs().into_iter().find(|dialog| dialog.key.as_deref() == Some("preferences")).expect("Preferences").id;
    let ctx = h.ctx.clone();
    let mut values =
        h.state().framework.dialogs.open_dialogs().iter().find_map(|dialog| dialog.fields.as_ref()?.get("values").cloned()).expect("the Preferences draft");
    values["historyLog"]["destination"] = json!("metadata");
    let refused = h.state_mut().framework.dialogs.set_json_field(&ctx, window, "values", values.clone());
    assert!(refused.is_err(), "the draft takes no values while the save dialog is out");
    assert_eq!(drafted(&h, "destination"), json!("textFile"), "the choice that asked is still the draft's");

    files.answer(saved(path)).expect("the dialog is open");
    h.run_steps(4);
    assert_eq!(drafted(&h, "destination"), json!("textFile"), "the answer lands on the choice that asked for it");
    assert_eq!(drafted(&h, "filePath"), json!(path));
    h.state_mut().framework.dialogs.set_json_field(&ctx, window, "values", values).expect("the draft takes values once the dialog is answered");
    assert_eq!(drafted(&h, "destination"), json!("metadata"));
}

#[test]
fn a_dialog_that_cannot_be_shown_says_why_and_returns_to_metadata() {
    let files = Arc::new(ScriptedFiles::held());
    let mut h = page(files.clone(), on_with(LogDestination::Metadata, ""));
    click(&mut h, Role::RadioButton, "Both");
    files.answer(Picked::Unavailable("no dialog service".into())).expect("the dialog is open");
    h.run_steps(4);
    assert!(control(&h, Role::RadioButton, "Metadata").0, "the radio returns to Metadata");
    assert!(shows(&h, "no dialog service"), "the page says why no file was chosen");
}

#[test]
fn choose_with_no_path_falls_back_to_metadata_when_no_file_is_saved() {
    // The old form accepted a file destination with no path; the page opens on it without asking.
    let files = Arc::new(ScriptedFiles::held());
    let mut h = page(files.clone(), on_with(LogDestination::TextFile, ""));
    assert!(files.requests().is_empty());
    assert!(control(&h, Role::RadioButton, "Text File").0);
    click(&mut h, Role::Button, "Choose…");
    files.answer(Picked::Cancelled).expect("Choose… opens the save dialog");
    h.run_steps(4);
    assert_eq!(drafted(&h, "destination"), json!("metadata"), "a file destination does not stay without a file");
}

#[cfg(unix)]
#[test]
fn a_path_that_is_not_unicode_is_refused_not_stored_as_another_name() {
    use std::os::unix::ffi::OsStrExt as _;
    let files = Arc::new(ScriptedFiles::held());
    let mut h = page(files.clone(), on_with(LogDestination::Metadata, ""));
    click(&mut h, Role::RadioButton, "Text File");
    let path = PathBuf::from(std::ffi::OsStr::from_bytes(b"/logs/edit\xff.txt"));
    files.answer(Picked::Saved { path, file_type: None }).expect("the dialog is open");
    h.run_steps(4);
    assert_eq!(drafted(&h, "filePath"), json!(""), "no altered name is stored");
    assert_eq!(drafted(&h, "destination"), json!("metadata"));
    assert!(shows(&h, "not valid Unicode"), "the page says why the file was not taken");
}
