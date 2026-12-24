//! Native template picks are continued outside the measured form and remain scoped to its opening.
#[cfg(not(target_arch = "wasm32"))]
use craft::host::{PickRequest, Picked};
use craft::ui::contract::{Bind, Entry, Props as _, SaveKey, Show as _};
use craft::ui::dialog::{DialogId, DialogResult, DialogStack, FieldRefusal, HeldAnswer, HeldOk, StackDialog, dialog_id};
use craft::ui::patterns::form_dialogs::{DialogFields, FormDialog, Param, ParamKind, ParamRows, set_param_field};
use craft::ui::pickers::Select;
use craft::ui::runtime::memory::{saved_value, set_saved_value};
use photocraft_doc::DocId;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{COMMAND, FileInfoDialog, Label, Notice, NoticeLayout, Pages, PhotocraftApp, Tone, command_params, initial_fields};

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

/// One import the draft holds: the template packet, how it was merged, the read-only pages that
/// merge left and the metadata it started from.
#[derive(Clone, Debug)]
struct Import {
    /// The document's packet the first of the draft's imports was made over.
    base: Option<std::sync::Arc<str>>,
    mode: String,
    packet: std::sync::Arc<str>,
    pages: std::sync::Arc<Pages>,
}

/// What the draft imported, in order. OK sends these, not the packet they made, and Undo and Reset
/// restore them with the draft's packet.
#[derive(Clone, Debug, Default)]
pub(super) struct Imports(std::sync::Arc<Vec<Import>>);

impl PartialEq for Imports {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
            || (self.0.len() == other.0.len() && self.0.iter().zip(other.0.iter()).all(|(a, b)| a.base == b.base && a.mode == b.mode && a.packet == b.packet))
    }
}

impl Eq for Imports {}

impl Imports {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// These imports and one more.
    fn then(&self, import: Import) -> Self {
        let mut list = self.0.as_ref().clone();
        list.push(import);
        Self(std::sync::Arc::new(list))
    }

    /// The document's packet the first import was made over; none before any import.
    pub(super) fn base(&self) -> Option<&str> {
        self.0.first().and_then(|import| import.base.as_deref())
    }

    /// The pages the last import left; none before any import.
    pub(super) fn pages(&self) -> Option<std::sync::Arc<Pages>> {
        self.0.last().map(|import| import.pages.clone())
    }

    /// The `imports` parameter of `file.fileInfo`.
    pub(super) fn to_json(&self) -> Value {
        Value::Array(self.0.iter().map(|import| json!({"packet":import.packet.as_ref(),"mode":import.mode})).collect())
    }
}

pub(super) struct State {
    /// The packet the imports made, for the Raw Data page and Export.
    pub packet: Option<std::sync::Arc<str>>,
    pub imports: Imports,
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
        let mut state = Self { packet: None, imports: Imports::default(), folder, files: Vec::new(), selected, pending: None, error: None };
        // An automation client that only opened the dialog did not ask for the list, so a refusal is not its error.
        let automated = app.automation_input || app.session.authorize.is_some();
        if let Err(error) = state.refresh(app)
            && !automated
        {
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
        let params = json!({"template":{"action":"list","folder":folder}});
        // Ask the gates first: a refused listing through `app.run` would put a red message in the
        // status bar of a client that only opened the dialog. Its list stays empty.
        if refused_by_gates(app, &params) {
            return Ok(());
        }
        let listed = app.run(COMMAND, params)?;
        self.files = listed_files(&listed);
        Ok(())
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, enabled: bool) {
        let available = self.folder.is_some() && !cfg!(target_arch = "wasm32");
        // Closed-field steps must not start file operations. Activate them from the open menu only.
        let mut entries = vec![
            Entry::new(Choice::Folder, tl!("Template Folder")).stepped(false),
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
        let mut operation = json!({"action":action,"fields":command_params(&DialogFields::new(), fields)});
        if let Some(packet) = &self.packet {
            operation["base"] = json!(packet.as_ref());
        }
        operation
    }
}

/// The (name, path) of each template a `list` reply names.
fn listed_files(listed: &Value) -> Vec<(String, String)> {
    listed["templates"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| Some((entry["name"].as_str()?.to_owned(), entry["path"].as_str()?.to_owned())))
        .collect()
}

/// Whether a gate on this session refuses `params`: the one a control request installs on the
/// session, the automation services' during injected input, and the command policy of either.
/// Nothing is run or reported; the caller leaves out what the client may not do.
fn refused_by_gates(app: &PhotocraftApp, params: &Value) -> bool {
    let automated = app.automation_input || app.session.authorize.is_some();
    let gate = app.session.authorize.or(if app.automation_input { app.services.automation_authorize } else { None });
    gate.is_some_and(|gate| gate(COMMAND, params).is_err())
        || (automated && app.services.automation_command.as_ref().is_some_and(|gate| gate(COMMAND, params).is_err()))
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
    app.framework.dialogs.open_child(ImportOptions { owner, packet, fields, held: HeldAnswer::new() }, owner.id);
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
                    // The template is written. The listing below only refreshes the dropdown, so a
                    // folder that cannot be listed keeps the old list and the export still succeeds.
                    let folder = app.framework.dialogs.get_by_id::<FileInfoDialog>(owner.id).and_then(|dialog| dialog.templates.folder.clone());
                    // `app.run` reports a failed command in the status bar; a failed refresh must not.
                    let status = (app.ui.status.clone(), app.ui.status_error);
                    let listed = folder.and_then(|folder| run(app, owner, json!({"action":"list","folder":folder})).ok());
                    if listed.is_none() {
                        (app.ui.status, app.ui.status_error) = status;
                    }
                    // Refresh only the list, never replace the captured draft or last pick.
                    if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<FileInfoDialog>(owner.id) {
                        if let Some(listed) = listed {
                            dialog.templates.files = listed_files(&listed);
                        }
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
        let choice = app.framework.dialogs.get_mut_by_id::<FileInfoDialog>(owner.id).and_then(|dialog| {
            let choice = dialog.templates.pending.take()?;
            dialog.templates.error = None;
            Some(choice)
        });
        if let Some(choice) = choice
            && let Err(error) = choose(app, owner, choice)
        {
            report(app, owner, error);
        }
    }
    let asked = app.framework.dialogs.get_mut_by_id::<ImportOptions>(dialog_id(IMPORT)).and_then(|options| {
        let mode = options.held.take()?;
        Some((options.owner, options.packet.clone(), mode))
    });
    if let Some((owner, packet, mode)) = asked {
        let imported = import(app, owner, &packet, &mode).map_err(Label::from);
        if let Some(options) = app.framework.dialogs.get_mut_by_id::<ImportOptions>(dialog_id(IMPORT)) {
            options.held.answer(imported);
        }
    }
    // The import already ran while its OK was held.
    while app.framework.dialogs.take::<ImportOptions>().is_some() {}
}

/// Merges the picked template into File Info's draft.
fn import(app: &mut PhotocraftApp, owner: Owner, packet: &str, mode: &str) -> Result<(), String> {
    let changed = || tl!("The File Info dialog changed. Choose the template again.").to_owned();
    let dialog = app.framework.dialogs.get_by_id::<FileInfoDialog>(owner.id).filter(|_| current(app, owner)).ok_or_else(changed)?;
    let mut operation = dialog.templates.operation(&dialog.fields, "apply");
    operation["packet"] = json!(packet);
    operation["mode"] = json!(mode);
    // The first import merges over the document's packet as it is now, so only what the user changed
    // goes over it: the other values the dialog opened with would undo what the document got since.
    // Later ones merge over the draft's own packet.
    let base = match dialog.templates.imports.0.first() {
        Some(first) => first.base.clone(),
        None => {
            if let Some(sent) = operation["fields"].as_object_mut() {
                sent.retain(|key, _| dialog.fields.text(key) != dialog.opening.text(key));
            }
            app.session.documents().iter().find(|state| state.doc.id == owner.document).and_then(|state| state.doc.metadata.xmp.clone())
        }
    };
    let result = run(app, owner, operation)?;
    let merged = result["packet"].as_str().ok_or_else(|| tl!("The metadata template has no packet.").to_owned())?;
    let pages = Pages { camera: result["camera"].clone(), gps: result["gps"].clone(), history: result["history"].as_str().unwrap_or_default().to_owned() };
    let dialog = app.framework.dialogs.get_mut_by_id::<FileInfoDialog>(owner.id).ok_or_else(changed)?;
    // A template has Basic fields only: the audio and video fields the draft holds stay, and so does `loop`.
    let mut imported = initial_fields(&result["fields"]);
    for key in super::media::EDITABLE.into_iter().chain(["loop"]) {
        if let Some(value) = dialog.fields.get(key) {
            imported.set(key, value.clone());
        }
    }
    dialog.fields = imported;
    dialog.templates.packet = Some(merged.into());
    dialog.templates.imports = dialog.templates.imports.then(Import { base, mode: mode.to_owned(), packet: packet.into(), pages: std::sync::Arc::new(pages) });
    dialog.show_pages();
    *dialog.raw.borrow_mut() = None;
    dialog.templates.error = None;
    dialog.held.clear_refusal();
    Ok(())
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
    /// The chosen mode, held until the import ran, so a refused one keeps the dialog open with its reason.
    held: HeldAnswer<String>,
}

impl ImportOptions {
    fn file_ok(&mut self) {
        if !self.held.is_waiting() {
            self.held.file(self.fields.text("mode").unwrap_or("replaceAll").to_owned());
        }
    }
}

impl StackDialog for ImportOptions {
    type Result = ();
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
        self.held.clear_refusal();
        set_param_field(&rows(), &mut self.fields, field, value)
    }
    fn held_state(&self) -> Option<HeldOk> {
        self.held.state()
    }
    fn confirm(&mut self, _: &egui::Context) -> Option<()> {
        if self.held.finish().is_some() {
            return Some(());
        }
        self.file_ok();
        None
    }
    fn show(&mut self, ui: &mut egui::Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        let measuring = craft::ui::runtime::measure::active(ui.ctx());
        if !measuring && self.held.finish().is_some() {
            return Some(DialogResult::Ok(()));
        }
        let rows = rows();
        let refusal = self.held.refusal().map(|(reason, _)| reason.clone());
        let before = self.fields.clone();
        let shown = FormDialog::new(tl!("Import Options"), Bind::bound(&mut self.fields)).accept_stays_open(true).ok_enabled(!self.held.is_waiting()).show(
            ui,
            |ui, _, fields| {
                ParamRows::new(tl!("Import Options"), &rows, Bind::bound(fields)).show(ui);
                if let Some(reason) = &refusal {
                    Notice::new(Tone::Bad, reason.clone()).layout(NoticeLayout::Inline).show(ui);
                }
                true
            },
        );
        if measuring {
            return None;
        }
        if self.fields != before {
            self.held.clear_refusal();
        }
        if shown.picked == Some(0) || shown.accepted.is_some() {
            self.file_ok();
        }
        (shown.closed.is_some() && !self.held.is_waiting()).then_some(DialogResult::Cancel)
    }
}

#[cfg(test)]
#[path = "templates_tests.rs"]
mod tests;
