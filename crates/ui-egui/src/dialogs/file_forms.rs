//! The File-menu forms that run a command from a few values: Contact Sheet II, Create Droplet, Script Events
//! Manager, Package and Export Paths to File. Each is a hosted command form whose key is the command id; OK runs
//! the command through the `filter_dialog` family runner.

use craft::host::{PickRequest, Picked};
use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Entry, Show as _, ShowContainer as _, clicked};
use craft::ui::dialog::{Alert, DialogId};
use craft::ui::display::Text;
use craft::ui::layout_components::Stack;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::pickers::Select;
use craft::ui::runtime::env::Label;
use craft::ui::runtime::requests::{PathFilter, PathKind, PathRequest};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params;
use crate::menus::view_cmds::dialogs::label_of;

const CONTACT_SHEET: &str = crate::dialogs::contact_sheet_ui::COMMAND;
pub(crate) const CREATE_DROPLET: &str = "file.automate.createDroplet";
pub(crate) const SCRIPT_EVENTS: &str = "file.scripts.scriptEventsManager";
const PACKAGE: &str = "file.package";
const PATHS_TO_FILE: &str = "file.export.pathsToIllustrator";

/// Whether `key` is the command id of one of these forms.
pub(crate) fn owns(key: &str) -> bool {
    matches!(key, CONTACT_SHEET | CREATE_DROPLET | SCRIPT_EVENTS | PACKAGE | PATHS_TO_FILE)
}

/// The folder of the active document, else the working directory.
pub(crate) fn default_dir(app: &PhotocraftApp) -> String {
    app.session.active().and_then(|d| d.path.as_deref()).and_then(|p| p.rfind(['/', '\\']).map(|i| p[..i].to_string())).unwrap_or_else(|| ".".into())
}

/// A packaged macOS app does not start in a useful writable working directory. A saved
/// document keeps its own folder; otherwise prefer the user's Documents folder.
pub(crate) fn droplet_default_dir(app: &PhotocraftApp) -> String {
    let dir = default_dir(app);
    if dir != "." {
        return dir;
    }
    #[cfg(target_os = "macos")]
    if let Some(home) = std::env::var_os("HOME") {
        let home = std::path::PathBuf::from(home);
        let documents = home.join("Documents");
        return if documents.is_dir() { documents } else { home }.to_string_lossy().into_owned();
    }
    dir
}

/// The active document's name without its extension.
pub(crate) fn doc_stem(app: &PhotocraftApp) -> String {
    app.session.active().map(|d| d.doc.name.rsplit_once('.').map_or(d.doc.name.clone(), |(a, _)| a.to_string())).unwrap_or_else(|| tl!("Untitled").into())
}

/// Choice options whose labels are the ids read as words.
fn ids(ids: &[&str]) -> Vec<(String, Label)> {
    ids.iter().map(|id| ((*id).to_owned(), Label::from(tl!(&label_of(id)).to_string()))).collect()
}

fn open_form(app: &mut PhotocraftApp, key: &'static str, title: &str, rows: Vec<Param>) -> DialogId {
    let title = Label::from(title.to_string());
    // Contact Sheet II's Load…, Save… and Reset… (#13698).
    let extra = if key == CONTACT_SHEET { crate::dialogs::contact_sheet_ui::footer_buttons() } else { Vec::new() };
    params::open_param(app, key, DialogFields::new(), Value::Null, move |fields: &mut DialogFields| {
        let mut rows = rows.clone();
        if key == CONTACT_SHEET {
            crate::dialogs::contact_sheet_ui::follow_units(fields);
            crate::dialogs::contact_sheet_ui::size_bounds(&mut rows, fields);
            crate::dialogs::contact_sheet_ui::follow_font(&mut rows, fields);
        }
        ParamDialog::command(key, title.clone(), rows).values(Bind::bound(fields)).extra_buttons(extra.clone())
    })
}

/// File › Automate › Contact Sheet II.
pub(crate) fn open_contact_sheet(app: &mut PhotocraftApp) -> DialogId {
    crate::dialogs::contact_sheet_ui::opened(app.ctx());
    let rows = crate::dialogs::contact_sheet_ui::rows(app);
    open_form(app, CONTACT_SHEET, tl!("Contact Sheet II"), rows)
}

/// File › Automate › Create Droplet, on the Actions panel's selected action. Refused without one.
pub(crate) fn open_create_droplet(app: &mut PhotocraftApp) -> Result<DialogId, String> {
    let Some(action) = crate::actions::selected_action(app) else {
        return Err("record an action in the Actions panel first".into());
    };
    let name = action.name.clone();
    let mut rows = vec![
        Param::framed(tl!("Save Droplet In")),
        droplet_path_row(),
        Param::section_end("__dropletPathEnd"),
        Param::new("name", tl!("Name"), ParamKind::text(name)).remember_text(),
    ];
    // The same Set and Action dropdowns as the Batch form (#13672). The selected action checked
    // above is what those rows open on, so their rows are here whenever this dialog opens.
    if let Some(playback) = crate::actions::set_and_action_rows(app, None) {
        rows.extend(playback.into_iter().map(|row| row.not_remembered().on_change(clear_droplet_replacement)));
    }
    // The Play group (#13709): four checkboxes under the Set and Action choices, all off. The droplet saves them and
    // hands them to each run.
    rows.extend([
        Param::new("overrideOpen", tl!("Override Action \"Open\" Commands"), ParamKind::bool(false)),
        Param::new("includeSubfolders", tl!("Include All Subfolders"), ParamKind::bool(false)),
        Param::new("suppressOpenOptions", tl!("Suppress File Open Options Dialogs"), ParamKind::bool(false)),
        Param::new("suppressWarnings", tl!("Suppress Color Profile Warnings"), ParamKind::bool(false)),
    ]);
    // Destination (#13711), worded as the reference application words its three choices, opening on
    // None; the values stay the command's own words (`none`, `saveAndClose`, `folder`). Only a
    // folder run names a folder and its Override "Save As" tick, so both rows take input only with
    // Folder; the box rides into the droplet either way (the run not acting on it is what #13711
    // measures). The reference measured greyed with None and live with Folder; the unmeasured middle
    // choice keeps both rows off, so no unmeasured state gains an input.
    rows.push(Param::new(
        "destination",
        tl!("Destination"),
        ParamKind::choice(
            vec![
                ("none".to_owned(), Label::from(tl!("None").to_string())),
                ("saveAndClose".to_owned(), Label::from(tl!("Save and Close").to_string())),
                ("folder".to_owned(), Label::from(tl!("Folder").to_string())),
            ],
            Some("none".to_owned()),
        ),
    ));
    rows.push(Param::new("overrideSaveAs", tl!("Override Action \"Save As\" Commands"), ParamKind::bool(false)).enabled_when("destination", "folder"));
    rows.push(droplet_output_row());
    rows.push(Param::new("format", tl!("Format"), ParamKind::choice(ids(&["same", "png", "jpg", "psd", "tiff"]), Some("same".into()))));
    // Errors (#13713), worded as the reference application words its two entries and in its order,
    // opening on Stop for Errors. The ids are the words `create_droplet` turns into Batch's own
    // `stopOnError` and `errorLog`, so a droplet saved without this key keeps today's behaviour.
    rows.push(Param::new(
        "errors",
        tl!("Errors"),
        ParamKind::choice(
            vec![("stop".to_owned(), Label::from(tl!("Stop for Errors").to_string())), ("log".to_owned(), Label::from(tl!("Log Errors to File").to_string()))],
            Some("stop".to_owned()),
        ),
    ));
    // Save As… is greyed with Stop for Errors and opens the log's save dialog with Log Errors to
    // File; the chosen path stays in its field.
    rows.push(
        Param::new("errorLog", tl!("Save As…"), ParamKind::text(""))
            .browse(PathKind::SaveFile)
            .enabled_when("errors", "log")
            .remember_text()
            .tooltip(tl!("Specify name and choose location for error log file")),
    );
    // Both custom picker rows restore saved text before rendering. Set and Action still
    // follow the panel, so never carry permission to replace a previous droplet across opens.
    use craft::ui::runtime::memory::{SaveKey, saved_value};
    let legacy = saved_value::<Option<DialogFields>>(app.ctx(), &SaveKey::named(params::memory_scope(CREATE_DROPLET)));
    let remembered =
        |key: &str, field: &str| saved_value::<Option<String>>(app.ctx(), &SaveKey::named(key)).or_else(|| legacy.as_ref()?.text(field).map(str::to_owned));
    let path = remembered(DROPLET_SAVED_PATH, "path").filter(|path| !path.is_empty());
    let output = remembered(DROPLET_SAVED_OUTPUT, "output");
    let previous = path.as_deref().map(droplet_destination);
    let captured = json!({ "previousDroplet": previous });
    let replace = Param::new("replaceDroplet", tl!("Replace the previously saved droplet"), ParamKind::bool(false)).not_remembered();
    let mut initial = DialogFields::new();
    if let Some(path) = path {
        initial.set("path", FieldValue::Text(path));
    }
    if let Some(output) = output {
        initial.set("output", FieldValue::Text(output));
    }
    Ok(params::open_param(app, CREATE_DROPLET, initial, captured, move |fields| {
        let same = same_droplet_destination(previous.as_deref(), fields);
        let replacing = same && fields.bool("replaceDroplet") != Some(true);
        let mut rows = rows.clone();
        if previous.is_some() {
            rows.push(replace.clone().shown(same));
        }
        let dialog = ParamDialog::command(CREATE_DROPLET, tl!("Create Droplet"), rows).values(Bind::bound(fields));
        if replacing { dialog.ok_enabled(false).ok_reason(Label::from(tl!("Choose a different path or confirm replacement."))) } else { dialog }
    }))
}

/// Match create_droplet's suffix rule, including uppercase extensions selected in Browse.
fn droplet_destination(path: &str) -> String {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".pcdroplet") || lower.ends_with(".json") { path.to_owned() } else { format!("{path}.pcdroplet") }
}

fn same_droplet_destination(previous: Option<&str>, fields: &DialogFields) -> bool {
    previous.zip(fields.text("path")).is_some_and(|(previous, path)| photocraft_engine::file_cmds::same_file(previous, droplet_destination(path)))
}

/// The framework invokes this on real row changes, including native picker answers
/// and automation writes. Consent belongs to the chosen path and action, not the dialog.
fn clear_droplet_replacement(fields: &mut DialogFields) {
    if fields.bool("replaceDroplet") == Some(true) {
        fields.set("replaceDroplet", FieldValue::Bool(false));
    }
}

/// The footer action of Create Droplet's Choose… under Destination Folder.
pub(crate) const CHOOSE_DROPLET_OUTPUT: &str = "chooseDropletOutput";

/// Create Droplet's Destination Folder row (#15872): Choose… opens the folder picker ([`choose_droplet_output`]), and
/// the chosen folder shows under it as a path label ending in a path separator; nothing shows before a folder is
/// chosen. The `output` value opens empty if no folder was saved, so OK with Destination on Folder and no folder chosen gets the "You must
/// choose a destination folder." alert of [`check`] (#13715). Automation sets `output` as before.
fn droplet_output_row() -> Param {
    Param::custom("output", tl!("Output"), |ui, fields, context| {
        Stack::new()
            .show(ui, |ui, _| {
                let button = Button::new(tl!("Choose…")).show(ui);
                if clicked(&button) {
                    context.request_action(CHOOSE_DROPLET_OUTPUT);
                }
                if let Some(folder) = fields.text("output").filter(|path| !path.is_empty()) {
                    Text::new(folder_label(folder)).show(ui);
                }
                button.response.clone()
            })
            .output
    })
    .opens_with(FieldValue::Text(String::new()))
    .on_set(|fields, key, value| {
        let Value::String(path) = value else { return Err("output must be a folder path".into()) };
        fields.set(key, FieldValue::Text(path));
        Ok(())
    })
    .enabled_when("destination", "folder")
}

/// A chosen folder as the dialog shows it: its path with a trailing path separator. `\` counts as one
/// only where the platform says so (Windows); elsewhere it is a file name character.
pub(crate) fn folder_label(path: &str) -> String {
    if path.chars().next_back().is_some_and(std::path::is_separator) { path.to_owned() } else { format!("{path}{}", std::path::MAIN_SEPARATOR) }
}

/// Create Droplet's Choose…: the folder picker titled as the reference titles it; the chosen folder becomes `output`.
/// The picker starts in the folder `output` names, else in its existing parent, else in the document's folder. A
/// cancelled picker leaves the row as it was, and an answer that comes after the dialog closed is dropped.
pub(crate) fn choose_droplet_output(app: &mut PhotocraftApp, id: DialogId) {
    let current = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).and_then(|dialog| match dialog.fields().get("output") {
        Some(FieldValue::Text(text)) if !text.is_empty() => Some(std::path::PathBuf::from(text)),
        _ => None,
    });
    let start = current
        .and_then(|path| if path.is_dir() { Some(path) } else { path.parent().map(std::path::Path::to_path_buf) })
        .filter(|dir| dir.is_dir())
        .unwrap_or_else(|| std::path::PathBuf::from(droplet_default_dir(app)));
    let mut request = PickRequest::folder(CHOOSE_DROPLET_OUTPUT).title(tl!("Choose a folder for the droplet's output..."));
    if start.is_dir() {
        request = request.directory(start);
    }
    let result = app.ask_file(request, move |app, picked| {
        let Picked::Paths(paths) = picked else { return Err("no folder chosen".into()) };
        let folder = paths.first().and_then(|path| path.to_str()).ok_or("no folder chosen")?.to_owned();
        if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) {
            dialog.set_field("output", FieldValue::Text(folder));
        }
        Ok(Value::Null)
    });
    if let Err(error) = result
        && error != crate::file_dialog::CANCELLED
    {
        crate::dialogs::alerts::alert(app, error);
    }
}

const DROPLET_PATH_PICK: &str = "pickDropletPath";
const DROPLET_SAVED_PATH: &str = "file.automate.createDroplet.savedPath";
const DROPLET_SAVED_OUTPUT: &str = "file.automate.createDroplet.savedOutput";

/// The two custom Choose rows are not SDK text rows. Keep their values only when OK
/// successfully wrote a droplet, not when either picker answers.
pub(super) fn keep_droplet_paths(ctx: &egui::Context, result: &ParamResult) {
    use craft::ui::runtime::memory::{SaveKey, set_saved_value};
    if result.key != CREATE_DROPLET {
        return;
    }
    if let Some(path) = result.fields.text("path").filter(|path| !path.is_empty()) {
        set_saved_value(ctx, &SaveKey::named(DROPLET_SAVED_PATH), Some(path.to_owned()));
    }
    if let Some(output) = result.fields.text("output") {
        set_saved_value(ctx, &SaveKey::named(DROPLET_SAVED_OUTPUT), Some(output.to_owned()));
    }
}

/// What Create Droplet's OK asks for, in the reference application's order and words (#13715).
const NO_DROPLET_FILE: &str = "You must choose a file to save the droplet in.";
const NO_DESTINATION_FOLDER: &str = "You must choose a destination folder.";
const NO_ERROR_LOG: &str = "You must specify a file to log errors to.";

/// The `ParamFamily::check` of Create Droplet (#13715): OK asks for the droplet file, then the
/// destination folder, then, with Errors on Log Errors to File, the log file, and stops at the first
/// that is missing. The reference shows each as one alert titled "Create Droplet" with OK, and the
/// dialog stays open with every value as typed: the `Err` is the framework's held-OK refusal, so OK
/// never runs the command and nothing is written. Only Create Droplet is measured, so the other forms
/// of this family answer `Ok` and close as they do today. The folder is asked for only with Destination
/// on Folder (#13711): None and Save and Close take no folder, and their Output row is greyed.
pub(crate) fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    if result.key != CREATE_DROPLET {
        return Ok(());
    }
    // A native picker answer or action edit may arrive in the same pass as OK, after the
    // footer was built. Validate the final fields against the path captured when opening.
    let captured = params::captured(app, CREATE_DROPLET);
    if same_droplet_destination(captured["previousDroplet"].as_str(), &result.fields) && result.fields.bool("replaceDroplet") != Some(true) {
        return Err(Label::from(tl!("Choose a different path or confirm replacement.")));
    }
    // An absent value counts as empty: the engine's own `create_droplet` reads the same fields and
    // treats a missing or empty `path` the same way. The log row goes one step further and counts
    // spaces as missing, because that is what the run does with it: `run_droplet` reads the saved
    // `errorLog` through `filter(|path| !path.trim().is_empty())`, so a blank path is stored and then
    // ignored and the droplet silently writes no log at all (#15869 review). An absent Destination is
    // a folder droplet, as `create_droplet` stores and runs one.
    let missing = if result.fields.text("path").is_none_or(str::is_empty) {
        NO_DROPLET_FILE
    } else if matches!(result.fields.text("destination"), None | Some("folder")) && result.fields.text("output").is_none_or(str::is_empty) {
        NO_DESTINATION_FOLDER
    } else if result.fields.text("errors") == Some("log") && result.fields.text("errorLog").is_none_or(|path| path.trim().is_empty()) {
        NO_ERROR_LOG
    } else {
        return Ok(());
    };
    let _ = crate::dialogs::alerts::show(app, Alert::new(tl!("Create Droplet"), tl!(missing)));
    Err(Label::from(tl!(missing).to_owned()))
}

/// The file name Create Droplet's save dialog suggests (#13710).
const DROPLET_SUGGESTED_NAME: &str = "Untitled.pcdroplet";

fn droplet_path_row() -> Param {
    Param::custom("path", Label::Empty, |ui, fields, requests| {
        ui.vertical(|ui| {
            if clicked(&Button::new(tl!("Choose...")).show(ui)) {
                requests.request_action(DROPLET_PATH_PICK);
            }
            if let Some(path) = fields.text("path").filter(|path| !path.is_empty()) {
                Text::new(path.to_owned()).show(ui);
            }
        })
        .response
    })
    .opens_with(FieldValue::Text(String::new()))
    .full_width()
    .on_change(clear_droplet_replacement)
    // The control channel and MCP still write the command's path directly.
    .on_set(|fields, key, value| {
        let path = value.as_str().ok_or_else(|| format!("{key} must be text"))?;
        fields.set(key, FieldValue::Text(path.to_owned()));
        Ok(())
    })
}

/// Route only Create Droplet's Choose action through the hosted save picker.
pub(crate) fn droplet_path_request(key: Option<&str>, action: Option<&str>) -> Option<PathRequest> {
    (key == Some(CREATE_DROPLET) && action == Some(DROPLET_PATH_PICK))
        .then(|| PathRequest::save("path", DROPLET_SUGGESTED_NAME, [PathFilter::new(tl!("Save droplet in (*.pcdroplet)"), &["pcdroplet"])]))
}

/// File › Scripts › Script Events Manager.
pub(crate) fn open_script_events(app: &mut PhotocraftApp) -> DialogId {
    use photocraft_engine::automate_cmds::EVENTS;

    let enabled = app.session.prefs().script_events.enabled;
    let events = EVENTS.iter().map(|(id, label)| ((*id).to_owned(), Label::from(tl!(label)))).collect();
    // The browser's picker hands over a file's contents and no path, so the web build keeps the typed path.
    let (script, help) = if cfg!(target_arch = "wasm32") {
        (Param::new("script", tl!("Script"), ParamKind::text("")), tl!("Enter the path of the script file that runs when the event happens."))
    } else {
        (script_events_script_row(), tl!("Choose the script file that runs when the event happens. Browse… opens a file picker for script files."))
    };
    let rows = vec![
        // Adding a script, or a command call, can turn events on: open on the saved state, not on the last OK's box.
        Param::new("enabled", tl!("Enabled"), ParamKind::bool(enabled)).not_remembered(),
        Param::new("event", tl!("Event"), ParamKind::choice(events, Some(EVENTS[0].0.into()))).not_remembered(),
        script,
        Param::read_only_text("description", tl!("Description"), help),
        Param::new("name", tl!("Name"), ParamKind::text("")),
    ];
    open_form(app, SCRIPT_EVENTS, tl!("Script Events Manager"), rows)
}

/// Script Events Manager's OK (`command`) in the command's own shape (#26761): the Event, Script and Name rows become its
/// `add` object, as the command documents it, and only with a script; an empty Script only sets Enabled.
pub(crate) fn nest_script_event(command: &str, map: &mut serde_json::Map<String, Value>) {
    if command != SCRIPT_EVENTS {
        return;
    }
    let (event, script, name) = (map.remove("event"), map.remove("script"), map.remove("name"));
    if script.as_ref().and_then(Value::as_str).is_some_and(|s| !s.trim().is_empty()) {
        map.insert("add".into(), json!({"event": event, "script": script, "name": name}));
    }
}

/// The action the Script Events Manager's Browse… entry asks the host for (#26530).
pub(crate) const SCRIPT_PATH_PICK: &str = "pickScriptEventScript";

/// The Script dropdown's value of its Browse… entry, which no file path can equal.
const SCRIPT_BROWSE: &str = "\u{0}browse";

/// A script path as the Script dropdown shows it: its file name with extension, by the platform's path rules (`\` is a
/// file name character outside Windows). A path with no file name shows whole, so the dropdown is never blank.
fn script_label(path: &str) -> String {
    std::path::Path::new(path).file_name().map_or_else(|| path.to_owned(), |name| name.to_string_lossy().into_owned())
}

/// The Script Events Manager's Script dropdown (#26530): the picked file by its name with extension, a separator, then
/// Browse…, which opens the file picker. The row holds the picked file's full path, which OK sends as `script`;
/// Browse… itself never becomes the value, so a cancelled picker leaves the dropdown as it was. PhotoCraft bundles no
/// event scripts yet, so nothing else is listed. Nothing is remembered between openings.
fn script_events_script_row() -> Param {
    let label = Label::from(tl!("Script"));
    Param::custom("script", label.clone(), move |ui, fields, requests| {
        let path = fields.text("script").unwrap_or_default().to_owned();
        let mut entries = Vec::new();
        if !path.is_empty() {
            entries.push(Entry::new(path.clone(), Label::from(script_label(&path))));
            entries.push(Entry::separator());
        }
        // An action only the open list offers: an arrow or the wheel over the closed dropdown never opens the picker.
        entries.push(Entry::new(SCRIPT_BROWSE.to_owned(), Label::from(tl!("Browse…"))).stepped(false));
        let out = Select::new(label.clone(), Bind::given(path), &entries).show(ui);
        if out.events.committed().is_some_and(|picked| picked.as_str() == SCRIPT_BROWSE) {
            requests.request_action(SCRIPT_PATH_PICK);
        }
        out.response
    })
    .opens_with(FieldValue::Text(String::new()))
    // The control channel and MCP still write the command's script path directly.
    .on_set(|fields, key, value| {
        let path = value.as_str().ok_or_else(|| format!("{key} must be text"))?;
        fields.set(key, FieldValue::Text(path.to_owned()));
        Ok(())
    })
}

/// The Script Events Manager's Browse…: the picker File › Scripts › Browse… shows (its title, its one filter and its
/// script file types), and the two share the remembered scripts folder. The picker starts in the folder of the row's
/// script while that exists, else where File › Scripts › Browse… starts. The picked file's full path becomes `script`.
/// A cancelled picker leaves the row as it was. An answer that comes after the dialog was closed, or closed and opened
/// again (its id repeats at every opening), is dropped: it sets no row and remembers no folder.
pub(crate) fn browse_script_events_script(app: &mut PhotocraftApp, id: DialogId) {
    let Some(serial) = app.framework.dialogs.open_serial(id) else { return };
    let current = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).and_then(|dialog| dialog.fields().text("script").map(std::path::PathBuf::from));
    let start = current
        .and_then(|path| path.parent().map(std::path::Path::to_path_buf))
        .filter(|dir| dir.is_dir())
        .or_else(|| app.scripts_start_dir().map(std::path::PathBuf::from));
    let mut request = PickRequest::open(SCRIPT_PATH_PICK).title(tl!("Load")).filter(tl!("Script Files"), crate::dialogs::file_ui::SCRIPT_EXTENSIONS);
    if let Some(dir) = start {
        request = request.directory(dir);
    }
    let result = app.ask_file(request, move |app, picked| {
        let Picked::Paths(paths) = picked else { return Err("no script file chosen".into()) };
        let script = paths.first().and_then(|path| path.to_str()).ok_or("no script file chosen")?.to_owned();
        if app.framework.dialogs.open_serial(id) != Some(serial) {
            return Ok(Value::Null);
        }
        let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) else { return Ok(Value::Null) };
        dialog.set_field("script", FieldValue::Text(script.clone()));
        app.remember_scripts_folder(&script);
        Ok(Value::Null)
    });
    if let Err(error) = result
        && error != crate::file_dialog::CANCELLED
    {
        crate::dialogs::alerts::alert(app, error);
    }
}

/// File › Package on the web build, which has no folder picker (the desktop asks with one, #14074).
/// Desktop tests open it too, as a form of the same family as Create Droplet's.
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn open_package(app: &mut PhotocraftApp) -> DialogId {
    let rows = vec![Param::new("dir", tl!("Dir"), ParamKind::text(default_dir(app))).browse(PathKind::Folder)];
    open_form(app, PACKAGE, tl!("Package"), rows)
}

/// File › Export › Paths to Illustrator.
pub(crate) fn open_paths_to_file(app: &mut PhotocraftApp) -> DialogId {
    let rows = paths_to_file_rows(app);
    open_form(app, PATHS_TO_FILE, tl!("Export Paths to File"), rows)
}

/// The Paths to Illustrator form's rows: only the Paths choice; OK then asks where to save the `.ai` file (#13778).
pub(crate) fn paths_to_file_rows(app: &PhotocraftApp) -> Vec<Param> {
    let (entries, groups) = paths_export_entries(app);
    let fallback = if entries.len() > 1 { "all" } else { "documentBounds" };
    // Opens on the Paths panel's selected row, as the reference application does (#13777): its layer row is the
    // layer path's entry, a saved path its entry's value. A row the document no longer has falls back to All Paths
    // (Document Bounds without paths).
    let layer = app.session.active().and_then(|d| photocraft_engine::print_cmds::active_layer_path(&d.doc, d.active_layer).map(|(n, _)| n));
    // The Paths panel keeps the raw name of the selected row, so `layer` and `work` are the layer row or the Work Path
    // and also a saved path of that name. With such a path in the document the panel's selection says nothing about
    // which: open on All Paths rather than export the wrong geometry.
    let ambiguous = |s: &str| matches!(s, "layer" | "work") && app.session.active().is_some_and(|d| d.doc.paths.iter().any(|p| p.name == s));
    let selected = app.ui.selected_path.as_deref().filter(|s| !ambiguous(s)).map(|s| match s {
        "layer" => layer.as_ref().map(|_| "layer".to_string()).unwrap_or_default(),
        "work" => "work".to_string(),
        name => saved_path_value(name),
    });
    let selected = selected.filter(|s| entries.iter().any(|(v, _)| v == s)).unwrap_or_else(|| fallback.to_string());
    let separators: Vec<usize> = entries.iter().enumerate().filter(|(_, (v, _))| groups.contains(v)).map(|(i, _)| i).collect();
    // Literal labels: the reserved entries are already translated, and a saved path's own name must not be.
    let options = entries.into_iter().map(|(value, label)| (value, Label::from(label))).collect();
    // The choice is not remembered between openings (#13777).
    let row = Param::new("paths", tl!("Paths"), ParamKind::choice(options, Some(selected))).not_remembered();
    vec![separators.into_iter().fold(row, Param::separated_at)]
}

/// The Paths to Illustrator entries as the reference application lists them (#13776): Document Bounds, a separator,
/// All Paths, a separator, then the paths as the Paths panel lists them: the saved paths, the Work Path and the active
/// layer's path (#13774). A document without paths offers Document Bounds alone. Returns the `(value, label)` entries
/// and the values a separator goes above.
pub(crate) fn paths_export_entries(app: &PhotocraftApp) -> (Vec<(String, String)>, Vec<String>) {
    let mut entries = vec![("documentBounds".to_string(), tl!("Document Bounds").to_string())];
    let Some(d) = app.session.active() else { return (entries, Vec::new()) };
    let layer = photocraft_engine::print_cmds::active_layer_path(&d.doc, d.active_layer).map(|(n, _)| n);
    let mut paths: Vec<(String, String)> = d.doc.paths.iter().map(|p| (saved_path_value(&p.name), p.name.clone())).collect();
    if d.doc.work_path.is_some() {
        paths.push(("work".into(), tl!("Work Path").to_string()));
    }
    // The active layer's path has its own selector, so a saved path of the same name stays distinct.
    paths.extend(layer.map(|n| ("layer".to_string(), n)));
    let Some((first, _)) = paths.first() else { return (entries, Vec::new()) };
    let groups = vec!["all".to_string(), first.clone()];
    entries.push(("all".into(), tl!("All Paths").to_string()));
    entries.extend(paths);
    (entries, groups)
}

/// The command params of the Paths to Illustrator dialog's choice. A saved path goes as `savedPath`, its exact name,
/// apart from `paths`, which keeps its older reading for scripts (a `paths` of `path:all` still means a path literally
/// named so when it exists). The reserved choices stay `paths`.
pub(crate) fn paths_export_params(choice: &str) -> Value {
    if matches!(choice, "documentBounds" | "all" | "work" | "layer") {
        json!({"paths": choice})
    } else {
        json!({"savedPath": choice.strip_prefix("path:").unwrap_or(choice)})
    }
}

/// The value a saved path is exported by: its name, or `path:<name>` when the name is one of the reserved values
/// (`all`, `work`, `layer`, `documentBounds`) or itself starts with `path:` (#13776).
fn saved_path_value(name: &str) -> String {
    if matches!(name, "all" | "work" | "layer" | "documentBounds") || name.starts_with("path:") { format!("path:{name}") } else { name.to_string() }
}

/// The `ParamFamily::run` of these forms: Paths to Illustrator's OK asks for the file first (#13778); the others run
/// their command through the generic filter family.
pub(crate) fn run(app: &mut PhotocraftApp, ctx: &egui::Context, result: ParamResult) {
    if result.key != PATHS_TO_FILE {
        crate::dialogs::filter_dialog::run(app, ctx, result);
    } else if let Err(error) = export_paths(app, &result) {
        crate::notices::error(app, error);
    }
}

/// Paths to Illustrator's OK: the save dialog for the `.ai` file, suggesting the document name with its last extension
/// replaced (`My Doc.v2.psd` → `My Doc.v2.ai`). The file service adds a missing `.ai` and asks before replacing a file;
/// the dialog starts where the last export went, and Cancel writes nothing. The web downloads the file under the
/// chosen name. A playing action's step goes on once the file is written and ends when it is not.
fn export_paths(app: &mut PhotocraftApp, result: &ParamResult) -> Result<Value, String> {
    let params = paths_export_params(result.fields.text("paths").unwrap_or("all"));
    let suggested = format!("{}.ai", doc_stem(app));
    // The file dialog answers on a later frame, when another document may be active: the export is of the document
    // that asked, as the other deferred exports are.
    let doc = app.active_doc_id()?;
    let (dialog, token) = (result.id, crate::actions::token_of(app, result.id));
    let outcome = app.pick_export(&suggested, move |app, path| {
        app.refocus(doc)?;
        let mut params = params;
        if cfg!(target_arch = "wasm32") {
            let r = crate::actions::run_step_dialog(app, dialog, PATHS_TO_FILE, params)?;
            let text = r["ai"].as_str().unwrap_or_default().to_string();
            let write = app.services.write.as_mut().ok_or("no writer configured")?;
            write(&path, text.as_bytes())?;
            return Ok(json!({"path": path, "paths": r["paths"]}));
        }
        params["path"] = json!(path);
        crate::actions::run_step_dialog(app, dialog, PATHS_TO_FILE, params)
    });
    if let Some(token) = token {
        if outcome.is_err() {
            crate::actions::abandoned(app, token);
        } else {
            // Cancel and a failed export end the step; a written file lets the action go on.
            app.after_file_dialog(move |app, outcome| {
                match &outcome {
                    Ok(_) => crate::actions::resume(app, token)?,
                    Err(_) => crate::actions::abandoned(app, token),
                }
                outcome
            });
        }
    }
    outcome
}

#[cfg(test)]
#[path = "paths_export_entries_tests.rs"]
mod paths_export_entries_tests;

#[cfg(test)]
#[path = "paths_export_save_dialog_tests.rs"]
mod paths_export_save_dialog_tests;

#[cfg(test)]
#[path = "droplet_output_choose_tests.rs"]
mod droplet_output_choose_tests;
#[cfg(test)]
#[path = "script_events_browse_tests.rs"]
mod script_events_browse_tests;
#[cfg(test)]
#[path = "script_events_event_list_tests.rs"]
mod script_events_event_list_tests;

#[cfg(test)]
mod tests;
