//! The File-menu forms that run a command from a few values: Contact Sheet II, Create Droplet, Script Events
//! Manager, Package and Export Paths to File. Each is a hosted command form whose key is the command id; OK runs
//! the command through the `filter_dialog` family runner.

use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Entry, Outcome as _, Props as _, Show as _, clicked};
use craft::ui::dialog::{Alert, DialogId};
use craft::ui::display::Text;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::pickers::Select;
use craft::ui::runtime::env::Label;
use craft::ui::runtime::requests::{PathFilter, PathKind, PathRequest};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params;
use crate::menus::view_cmds::dialogs::label_of;

const CONTACT_SHEET: &str = crate::dialogs::contact_sheet_ui::COMMAND;
const CREATE_DROPLET: &str = "file.automate.createDroplet";
const SCRIPT_EVENTS: &str = "file.scripts.scriptEventsManager";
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
    let dir = droplet_default_dir(app);
    let Some(action) = crate::actions::selected_action(app) else {
        return Err("record an action in the Actions panel first".into());
    };
    let name = action.name.clone();
    let mut rows = vec![
        Param::framed(tl!("Save Droplet In")),
        droplet_path_row(),
        Param::section_end("__dropletPathEnd"),
        Param::new("name", tl!("Name"), ParamKind::text(name.clone())),
    ];
    // The same Set and Action dropdowns as the Batch form (#13672). The selected action checked
    // above is what those rows open on, so their rows are here whenever this dialog opens.
    if let Some(playback) = crate::actions::set_and_action_rows(app, None) {
        rows.extend(playback);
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
    rows.push(
        Param::new("output", tl!("Output"), ParamKind::text(format!("{dir}/droplet-output"))).browse(PathKind::Folder).enabled_when("destination", "folder"),
    );
    rows.push(Param::new("format", tl!("Format"), ParamKind::choice(ids(&["same", "png", "jpg", "psd", "tiff"]), Some("same".into()))));
    // File Naming rows, the starting serial and the Compatibility checkboxes (#13712), greyed
    // unless Destination is Folder, as in the reference; the command stores them only then.
    rows.push(naming_rows_param().enabled_when("destination", "folder"));
    rows.push(Param::new("startingSerial", tl!("Starting Serial #"), ParamKind::int(Some(0), Some(9999), 1)).enabled_when("destination", "folder"));
    rows.push(compatibility_param().enabled_when("destination", "folder"));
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
            .tooltip(tl!("Specify name and choose location for error log file")),
    );
    Ok(open_form(app, CREATE_DROPLET, tl!("Create Droplet"), rows))
}

const DROPLET_PATH_PICK: &str = "pickDropletPath";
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
    let rows = vec![
        Param::new("enabled", tl!("Enabled"), ParamKind::bool(enabled)),
        Param::new("event", tl!("Event"), ParamKind::choice(events, Some(EVENTS[0].0.into()))).not_remembered(),
        Param::new("script", tl!("Script"), ParamKind::text("")),
        Param::new("name", tl!("Name"), ParamKind::text("")),
    ];
    open_form(app, SCRIPT_EVENTS, tl!("Script Events Manager"), rows)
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

/// The File Naming rows of the Create Droplet form (#13712): six rows of text field plus rule
/// dropdown over the `namingComponents` the batch engine already names with. The Batch dialog's
/// own rows are #13661; until that lands this widget stays with this form.
///
/// The dropdown's `None` entry and an empty field store nothing: a droplet with no naming keeps
/// each input's name, as before this change.
const NAMING_NONE: &str = "none";

/// The rule dropdown's entries in the reference's order, 19 with `None` last: each is the engine
/// component id Batch names with (docs/atn.md) and the entry's label.
const NAMING_RULES: &[(&str, &str)] = &[
    ("name", "Document Name"),
    ("nameLower", "document name"),
    ("nameUpper", "DOCUMENT NAME"),
    ("serial1", "1 Digit Serial Number"),
    ("serial2", "2 Digit Serial Number"),
    ("serial3", "3 Digit Serial Number"),
    ("serial4", "4 Digit Serial Number"),
    ("letter", "Serial Letter (a, b, c...)"),
    ("LETTER", "Serial Letter (A, B, C...)"),
    ("mmddyy", "mmddyy (date)"),
    ("mmdd", "mmdd (date)"),
    ("yyyymmdd", "yyyymmdd (date)"),
    ("yymmdd", "yymmdd (date)"),
    ("yyddmm", "yyddmm (date)"),
    ("ddmmyy", "ddmmyy (date)"),
    ("ddmm", "ddmm (date)"),
    ("extension", "extension"),
    ("EXTENSION", "EXTENSION"),
    (NAMING_NONE, "None"),
];

/// One shown row: the chosen rule id (`NAMING_NONE` for a literal-text row) and the field text.
#[derive(Clone, Debug, PartialEq)]
struct NamingRow {
    rule: String,
    text: String,
}

/// The stored value of `key` as JSON, as a custom row and automation keep it.
fn field_json(fields: &DialogFields, key: &str) -> Option<Value> {
    fields.get(key).and_then(|value| serde_json::to_value(value).ok())
}

/// The rule a stored component names, or `None` for a literal text row and for a component this
/// form does not offer: it reads back as an empty `None` row and a later store drops it, as it
/// does the components past the six shown rows.
fn component_rule(part: &Value) -> Option<&'static str> {
    let rule = part.get("component").and_then(Value::as_str)?;
    NAMING_RULES.iter().find(|(id, _)| *id == rule).map(|(id, _)| *id)
}

/// The label of a rule, empty for `None`.
fn rule_label(rule: &str) -> &'static str {
    NAMING_RULES.iter().find(|(id, _)| *id == rule).map_or("", |(_, label)| *label)
}

/// The six shown rows the fields hold: a component row shows its entry's label in the field, a
/// text row shows its text under `None`, and rows past the stored components are empty `None`s.
fn naming_rows(fields: &DialogFields) -> Vec<NamingRow> {
    let stored = field_json(fields, "namingComponents").filter(Value::is_array).unwrap_or_else(|| Value::Array(Vec::new()));
    let parts: &[Value] = stored.as_array().map_or(&[], Vec::as_slice);
    let mut rows: Vec<NamingRow> = parts
        .iter()
        .take(6)
        .map(|part| match component_rule(part) {
            Some(rule) => NamingRow { rule: rule.to_string(), text: tl!(rule_label(rule)).to_string() },
            None => NamingRow { rule: NAMING_NONE.to_string(), text: part.get("text").and_then(Value::as_str).unwrap_or_default().to_string() },
        })
        .collect();
    rows.resize(6, NamingRow { rule: NAMING_NONE.to_string(), text: String::new() });
    rows
}

/// The components the rows stand for, in row order, empty `None` rows left out; `None` when every
/// row is `None`, which stores no naming and keeps each input's name as before (#13712).
fn naming_components(rows: &[NamingRow]) -> Option<Vec<Value>> {
    let parts: Vec<Value> = rows
        .iter()
        .filter_map(|row| match row.rule.as_str() {
            NAMING_NONE if row.text.is_empty() => None,
            NAMING_NONE => Some(json!({"text": row.text.as_str()})),
            rule => Some(json!({"component": rule})),
        })
        .collect();
    (!parts.is_empty()).then_some(parts)
}

/// The Example line: the name the fields' rows and starting serial give the sample document
/// `MyFile.gif`, planned by the engine's own batch naming; empty when there is nothing to show.
fn naming_example(fields: &DialogFields) -> String {
    let Some(components) = naming_components(&naming_rows(fields)) else { return String::new() };
    let params = json!({"namingComponents": components, "startingSerial": fields.int("startingSerial").unwrap_or(1)});
    let inputs = [photocraft_engine::file_cmds::BatchInput { path: "MyFile.gif".into(), rel_dir: String::new() }];
    photocraft_engine::file_cmds::plan_batch_names(&inputs, "", "same", &params)
        .ok()
        .flatten()
        .and_then(|names| names.into_iter().next())
        .map(|path| path.rsplit(['/', '\\']).next().unwrap_or(path.as_str()).to_owned())
        .unwrap_or_default()
}

/// The longest literal text Batch names with, in UTF-8 bytes (`batch_naming::components`).
const NAMING_TEXT_MAX_BYTES: usize = 255;

/// The rows to show: the positions the form keeps while it is open, as long as they still stand
/// for the stored components, else the rows rebuilt from them. Storing drops an emptied row, so
/// without the kept positions the rows below it would move up under the user's cursor.
fn shown_naming_rows(fields: &DialogFields, kept: Option<Vec<NamingRow>>) -> Vec<NamingRow> {
    let stored = naming_rows(fields);
    kept.filter(|rows| naming_components(rows) == naming_components(&stored)).unwrap_or(stored)
}

/// The File Naming custom row: the Example line, then six rows of text field plus rule dropdown
/// with the reference's static "+" right of rows 1-5. Picking an entry writes its label into the
/// field; typing turns the row into literal text and jumps its dropdown to `None`. A literal text
/// Batch could not name with holds OK, with the reason under the rows.
fn naming_rows_param() -> Param {
    Param::custom("namingComponents", Label::from(tl!("File Naming")), |ui, fields, cx| {
        let kept_id = ui.scope_id().with("droplet-naming-rows");
        // The reference application greys the File Naming rows unless Destination is Folder. The
        // row's `enabled_when` gates the stored value, but the custom row's own controls draw as
        // enabled, so the gating is applied here as well.
        let folder = fields.text("destination") == Some("folder");
        let before = shown_naming_rows(fields, ui.data(|data| data.get_temp::<Vec<NamingRow>>(kept_id)));
        let mut rows = before.clone();
        let response = ui
            .add_enabled_ui(folder, |ui| {
                let mut response = ui
                    .horizontal(|ui| {
                        ui.label(tl!("Example:"));
                        ui.label(naming_example(fields));
                    })
                    .response;
                let entries: Vec<Entry<String>> = NAMING_RULES.iter().map(|(id, label)| Entry::new((*id).to_string(), Label::from(tl!(label)))).collect();
                for (index, (row, stored)) in rows.iter_mut().zip(before.iter()).enumerate() {
                    response = ui
                        .horizontal(|ui| {
                            let typed = ui
                                .add(egui::TextEdit::singleline(&mut row.text).desired_width(150.0))
                                .on_hover_text(tl!("Type specific text to be included in final file name"));
                            // Typing into a rule row makes the row literal text, and its dropdown follows (#13661 wording).
                            if row.text != stored.text && row.rule != NAMING_NONE {
                                row.rule = NAMING_NONE.to_string();
                            }
                            let out = Select::new(Label::Empty, Bind::given(row.rule.clone()), &entries).id_salt(("droplet-naming-rule", index)).show(ui);
                            if let Some(rule) = out.value()
                                && rule.as_str() != row.rule.as_str()
                            {
                                row.rule = rule.clone();
                                if rule.as_str() != NAMING_NONE {
                                    row.text = tl!(rule_label(rule)).to_string();
                                } else if row.text == tl!(rule_label(&stored.rule)) || row.text == rule_label(&stored.rule) {
                                    // Picking `None` on a rule row empties it: the old rule's LABEL is
                                    // not literal text (read back raw at naming_rows(), shown tl'd on a
                                    // pick — match either). A typed text stays under `None`.
                                    row.text = String::new();
                                }
                            }
                            if index < 5 {
                                ui.label("+");
                            }
                            out.response().clone().on_hover_text(tl!("Select a specific rule to be included in final file name")).union(typed)
                        })
                        .response;
                }
                response
            })
            .inner;
        if rows != before {
            match naming_components(&rows) {
                Some(parts) => fields.set("namingComponents", FieldValue::Json(Value::Array(parts))),
                None => drop(fields.remove("namingComponents")),
            }
        }
        let too_long = rows.iter().any(|row| row.rule == NAMING_NONE && row.text.len() > NAMING_TEXT_MAX_BYTES);
        if too_long && folder && ui.is_enabled() {
            cx.unparsed(true);
            ui.colored_label(ui.visuals().error_fg_color, tl!("File Naming text can be at most 255 bytes long."));
        }
        ui.data_mut(|data| data.insert_temp(kept_id, rows));
        response
    })
    .opens_with(FieldValue::Json(json!([{"component": "name"}, {"component": "extension"}])))
    .tooltip(tl!("Specify a rule for naming final files"))
}

/// The Compatibility custom row: Windows checked and greyed on Windows, Mac OS and Unix off.
/// Greyed as a whole unless Destination is Folder, as the row's `enabled_when` measures it; the
/// custom row's own controls need the gating applied here, as the File Naming rows do.
fn compatibility_param() -> Param {
    Param::custom("compatibility", Label::from(tl!("Compatibility")), |ui, fields, _cx| {
        let held = field_json(fields, "compatibility").unwrap_or_else(|| json!({}));
        let flag = |name: &str, default: bool| held.get(name).and_then(Value::as_bool).unwrap_or(default);
        let (mut windows, mut macintosh, mut unix) = (flag("windows", cfg!(windows)), flag("macintosh", false), flag("unix", false));
        let before = (windows, macintosh, unix);
        let folder = fields.text("destination") == Some("folder");
        let response = ui
            .add_enabled_ui(folder, |ui| {
                ui.horizontal(|ui| {
                    // On Windows the box is checked and greyed, as in the reference.
                    ui.add_enabled_ui(!cfg!(windows), |ui| {
                        ui.checkbox(&mut windows, tl!("Windows"));
                    });
                    ui.checkbox(&mut macintosh, tl!("Mac OS"));
                    ui.checkbox(&mut unix, tl!("Unix"));
                })
                .response
            })
            .inner;
        if (windows, macintosh, unix) != before {
            fields.set("compatibility", FieldValue::Json(json!({"macintosh": macintosh, "windows": windows, "unix": unix})));
        }
        response
    })
    .opens_with(FieldValue::Json(json!({"macintosh": false, "windows": cfg!(windows), "unix": false})))
}

#[cfg(test)]
#[path = "paths_export_entries_tests.rs"]
mod paths_export_entries_tests;

#[cfg(test)]
#[path = "paths_export_save_dialog_tests.rs"]
mod paths_export_save_dialog_tests;

#[cfg(test)]
#[path = "script_events_event_list_tests.rs"]
mod script_events_event_list_tests;

#[cfg(test)]
mod tests;
