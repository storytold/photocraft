//! Native template picks are continued outside the measured form and remain scoped to its opening.
#[cfg(not(target_arch = "wasm32"))]
use craft::host::{PickRequest, Picked};
use craft::ui::contract::{Bind, Entry, Props as _, SaveKey, Show as _};
use craft::ui::dialog::{DialogId, DialogResult, DialogStack, FieldRefusal, StackDialog, dialog_id};
use craft::ui::patterns::form_dialogs::{DialogFields, FormDialog, Param, ParamKind, ParamRows, set_param_field};
use craft::ui::pickers::Select;
use craft::ui::runtime::memory::{saved_value, set_saved_value};
use photocraft_doc::DocId;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{COMMAND, FileInfoDialog, PhotocraftApp, command_params, initial_fields};

const IMPORT: &str = "file.fileInfo.importOptions";
const LAST_TEMPLATE: SaveKey = SaveKey::new("photocraft.fileInfo.template");
type Gate = fn(&str, &Value) -> photocraft_engine::Result<()>;

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
enum Choice {
    #[default]
    Folder,
    Import,
    Export,
    Saved(String),
    Empty,
}

pub(super) struct State {
    pub packet: Option<std::sync::Arc<str>>,
    folder: Option<String>,
    files: Vec<(String, String)>,
    selected: Choice,
    pending: Option<Choice>,
    pub error: Option<String>,
}

impl State {
    pub(super) fn new(app: &mut PhotocraftApp) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let folder = app
            .services
            .settings
            .as_ref()
            .and_then(|(store, _)| store.dir())
            .map(|folder| folder.join("Metadata Templates"))
            .and_then(|folder| folder.to_str().map(str::to_owned));
        #[cfg(target_arch = "wasm32")]
        let folder = None;
        let selected = saved_value(app.ctx(), &LAST_TEMPLATE);
        let mut state = Self { packet: None, folder, files: Vec::new(), selected, pending: None, error: None };
        if let Err(error) = state.refresh(app) {
            state.error = Some(error);
        }
        // A remembered template that was deleted or renamed has no entry the dropdown could show.
        if matches!(&state.selected, Choice::Saved(path) if !state.files.iter().any(|(_, listed)| listed == path)) {
            state.selected = Choice::Folder;
        }
        state
    }

    fn refresh(&mut self, app: &mut PhotocraftApp) -> Result<(), String> {
        let Some(folder) = &self.folder else { return Ok(()) };
        let listed = app.run(COMMAND, json!({"template":{"action":"list","folder":folder}}))?;
        self.files = listed["templates"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| Some((entry["name"].as_str()?.to_owned(), entry["path"].as_str()?.to_owned())))
            .collect();
        Ok(())
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, enabled: bool) {
        let available = self.folder.is_some() && !cfg!(target_arch = "wasm32");
        // Closed-field steps must not start file operations. Activate them from the open menu only.
        let mut entries = vec![
            Entry::new(Choice::Folder, tl!("Template Folder")),
            Entry::separator(),
            Entry::new(Choice::Import, tl!("Import…")).enabled(available).stepped(false),
            Entry::new(Choice::Export, tl!("Export…")).enabled(available).stepped(false),
            Entry::separator(),
        ];
        entries.extend(self.files.iter().map(|(name, path)| Entry::new(Choice::Saved(path.clone()), name.clone()).stepped(false)));
        if self.files.is_empty() {
            entries.push(Entry::new(Choice::Empty, tl!("No Templates Found")).enabled(false));
        }
        let shown = Select::new(tl!("Template Folder"), Bind::given(self.selected.clone()), &entries).enabled(enabled && available).show(ui);
        if !craft::ui::runtime::measure::active(ui.ctx())
            && let Some(choice) = shown.events.committed().cloned()
        {
            self.selected = choice.clone();
            set_saved_value(ui.ctx(), &LAST_TEMPLATE, choice.clone());
            self.pending = Some(choice);
        }
    }

    fn operation(&self, fields: &DialogFields, action: &str) -> Value {
        let mut operation = json!({"action":action,"fields":command_params(fields)});
        if let Some(packet) = &self.packet {
            operation["base"] = json!(packet.as_ref());
        }
        operation
    }
}

#[derive(Clone, Copy)]
struct Owner {
    id: DialogId,
    serial: u64,
    document: DocId,
    gate: Option<Gate>,
    automated: bool,
    command_gate: bool,
}

fn owner(app: &PhotocraftApp) -> Option<Owner> {
    let id = dialog_id(COMMAND);
    let dialog = app.framework.dialogs.get_by_id::<FileInfoDialog>(id)?;
    Some(Owner {
        id,
        serial: app.framework.dialogs.open_serial(id)?,
        document: dialog.document,
        gate: app.session.authorize.or(if app.automation_input { app.services.automation_authorize } else { None }),
        automated: app.automation_input || app.session.authorize.is_some(),
        command_gate: app.services.automation_command.is_some(),
    })
}

fn current(app: &PhotocraftApp, owner: Owner) -> bool {
    app.framework.dialogs.open_serial(owner.id) == Some(owner.serial)
        && app.framework.dialogs.get_by_id::<FileInfoDialog>(owner.id).is_some_and(|dialog| dialog.document == owner.document)
        && app.session.documents().iter().any(|state| state.doc.id == owner.document)
}

fn authorize(app: &PhotocraftApp, owner: Owner, params: &Value) -> Result<(), String> {
    if !current(app, owner) {
        return Err(tl!("The File Info dialog changed. Choose the template again.").into());
    }
    if let Some(gate) = owner.gate {
        gate(COMMAND, params).map_err(|error| error.to_string())?;
    }
    if let Some(gate) = app.session.authorize {
        gate(COMMAND, params).map_err(|error| error.to_string())?;
    }
    if owner.automated || app.automation_input {
        match app.services.automation_command.as_ref() {
            Some(gate) => gate(COMMAND, params).map_err(|error| error.to_string())?,
            None if owner.command_gate => return Err(tl!("The command permissions changed. Choose the template again.").into()),
            None => {}
        }
    }
    Ok(())
}

fn run(app: &mut PhotocraftApp, owner: Owner, operation: Value) -> Result<Value, String> {
    let params = json!({"template":operation});
    authorize(app, owner, &params)?;
    let saved = app.session.authorize;
    app.session.authorize = owner.gate.or(saved);
    let result = app.with_document(owner.document, |app| app.run(COMMAND, params));
    app.session.authorize = saved;
    result
}

fn report(app: &mut PhotocraftApp, owner: Owner, error: String) {
    if current(app, owner)
        && let Some(dialog) = app.framework.dialogs.get_mut_by_id::<FileInfoDialog>(owner.id)
    {
        dialog.templates.error = Some(error);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn import_path(app: &mut PhotocraftApp, owner: Owner, path: String) -> Result<(), String> {
    let packet = run(app, owner, json!({"action":"apply","path":path,"mode":"replaceAll"}))?["packet"]
        .as_str()
        .ok_or_else(|| tl!("The metadata template has no packet.").to_owned())?
        .to_owned();
    let mut fields = DialogFields::new();
    fields.set("mode", "replaceAll");
    fields.snapshot();
    app.framework.dialogs.open_child(ImportOptions { owner, packet, fields }, owner.id);
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn picked_path(picked: Picked) -> Result<String, String> {
    let path = match picked {
        Picked::Paths(paths) => paths.into_iter().next(),
        Picked::Saved { path, .. } => Some(path),
        _ => None,
    }
    .ok_or(crate::file_dialog::UNEXPECTED)?;
    path.into_os_string().into_string().map_err(|_| tl!("The template path is not Unicode.").to_owned())
}

#[cfg(not(target_arch = "wasm32"))]
fn choose(app: &mut PhotocraftApp, owner: Owner, choice: Choice) -> Result<(), String> {
    let dialog = app.framework.dialogs.get_by_id::<FileInfoDialog>(owner.id).ok_or("File Info is closed")?;
    let folder = dialog.templates.folder.clone().ok_or_else(|| tl!("The metadata templates folder is unavailable.").to_owned())?;
    match choice {
        Choice::Folder | Choice::Empty => {}
        Choice::Saved(path) => import_path(app, owner, path)?,
        Choice::Import => {
            let request = PickRequest::open("metadata-template").title(tl!("Import Template")).filter(tl!("XMP Files (*.xmp)"), &["xmp"]).directory(folder);
            app.ask_file(request, move |app, picked| {
                let result = picked_path(picked).and_then(|path| import_path(app, owner, path));
                if let Err(error) = &result {
                    report(app, owner, error.clone());
                }
                result.map(|()| json!({"ok":true}))
            })?;
        }
        Choice::Export => {
            let operation = dialog.templates.operation(&dialog.fields, "export");
            // Directory creation is a write, independently authorized before the native picker.
            // The eventual destination file is authorized again in the deferred export below.
            authorize(app, owner, &json!({"template":{"action":"export","path":folder}}))?;
            std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
            let document = app.session.documents().iter().find(|state| state.doc.id == owner.document).ok_or("the document is closed")?;
            let name = std::path::Path::new(&document.doc.name).file_stem().and_then(|name| name.to_str()).unwrap_or("Untitled");
            let request = PickRequest::save("metadata-template")
                .title(tl!("Export Template"))
                .filter(tl!("XMP Files (*.xmp)"), &["xmp"])
                .directory(folder)
                .file_name(format!("{name}.xmp"))
                .suggested_extension("xmp");
            app.ask_file(request, move |app, picked| {
                let result: Result<Value, String> = (|| {
                    let path = picked_path(picked)?;
                    let mut operation = operation;
                    operation["path"] = json!(path);
                    run(app, owner, operation)?;
                    let folder = app
                        .framework
                        .dialogs
                        .get_by_id::<FileInfoDialog>(owner.id)
                        .and_then(|dialog| dialog.templates.folder.clone())
                        .ok_or("the template folder is unavailable")?;
                    let listed = run(app, owner, json!({"action":"list","folder":folder}))?;
                    // Refresh only the list, never replace the captured draft or last pick.
                    if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<FileInfoDialog>(owner.id) {
                        dialog.templates.files = listed["templates"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|entry| Some((entry["name"].as_str()?.to_owned(), entry["path"].as_str()?.to_owned())))
                            .collect();
                        dialog.templates.error = None;
                    }
                    Ok(json!({"ok":true}))
                })();
                if let Err(error) = &result {
                    report(app, owner, error.clone());
                }
                result
            })?;
        }
    }
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn choose(_: &mut PhotocraftApp, _: Owner, _: Choice) -> Result<(), String> {
    Err(tl!("Metadata template files are unavailable in the browser.").into())
}

pub(super) fn take(app: &mut PhotocraftApp) {
    if let Some(owner) = owner(app) {
        let choice = app.framework.dialogs.get_mut_by_id::<FileInfoDialog>(owner.id).and_then(|dialog| dialog.templates.pending.take());
        if let Some(choice) = choice
            && let Err(error) = choose(app, owner, choice)
        {
            report(app, owner, error);
        }
    }
    while let Some(result) = app.framework.dialogs.take::<ImportOptions>() {
        let DialogResult::Ok((owner, packet, mode)) = result else { continue };
        if !current(app, owner) {
            continue;
        }
        let Some(dialog) = app.framework.dialogs.get_by_id::<FileInfoDialog>(owner.id) else { continue };
        let mut operation = dialog.templates.operation(&dialog.fields, "apply");
        operation["packet"] = json!(packet);
        operation["mode"] = json!(mode);
        match run(app, owner, operation) {
            Ok(result) => {
                if let Some(packet) = result["packet"].as_str()
                    && let Some(dialog) = app.framework.dialogs.get_mut_by_id::<FileInfoDialog>(owner.id)
                {
                    dialog.fields = initial_fields(&result["fields"]);
                    dialog.templates.packet = Some(packet.into());
                    *dialog.raw.borrow_mut() = None;
                    dialog.templates.error = None;
                }
            }
            Err(error) => report(app, owner, error),
        }
    }
}

fn rows() -> Vec<Param> {
    let choices = [
        ("replaceAll", "Clear existing properties and replace with template properties"),
        ("replaceMatching", "Keep original metadata, but replace matching properties from template"),
        ("append", "Keep original metadata, but append matching properties from template"),
    ]
    .into_iter()
    .map(|(key, label)| (key.to_owned(), tl!(label).into()))
    .collect();
    vec![Param::new("mode", tl!("Import Options"), ParamKind::radio(choices, Some("replaceAll".into())))]
}

struct ImportOptions {
    owner: Owner,
    packet: String,
    fields: DialogFields,
}

impl StackDialog for ImportOptions {
    type Result = (Owner, String, String);
    fn id(&self) -> DialogId {
        dialog_id(IMPORT)
    }
    fn key(&self) -> Option<&str> {
        Some(IMPORT)
    }
    fn json_fields(&self) -> Option<Value> {
        serde_json::to_value(&self.fields).ok()
    }
    fn set_json_field(&mut self, _: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        if field != "mode" {
            return Err(FieldRefusal::Unknown.message(field));
        }
        set_param_field(&rows(), &mut self.fields, field, value)
    }
    fn confirm(&mut self, _: &egui::Context) -> Option<Self::Result> {
        Some((self.owner, self.packet.clone(), self.fields.text("mode").unwrap_or("replaceAll").to_owned()))
    }
    fn show(&mut self, ui: &mut egui::Ui, _: &DialogStack) -> Option<DialogResult<Self::Result>> {
        let rows = rows();
        let shown = FormDialog::new(tl!("Import Options"), Bind::bound(&mut self.fields)).show(ui, |ui, _, fields| {
            ParamRows::new(tl!("Import Options"), &rows, Bind::bound(fields)).show(ui);
            true
        });
        if let Some(fields) = shown.accepted {
            Some(DialogResult::Ok((self.owner, self.packet.clone(), fields.text("mode").unwrap_or("replaceAll").to_owned())))
        } else if shown.closed.is_some() {
            Some(DialogResult::Cancel)
        } else {
            None
        }
    }
}

#[cfg(test)]
#[path = "templates_tests.rs"]
mod tests;
