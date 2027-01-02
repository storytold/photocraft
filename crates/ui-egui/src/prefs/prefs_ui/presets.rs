//! Edit › Presets › Preset Manager and Export/Import Presets, as hosted dialogs read back by `take`.
//!
//! The Preset Manager's gear menu (#26029) resets, replaces or appends the contours and the tool presets: Reset and the
//! named sets ask whether to replace the list (OK), leave it (Cancel) or add the set after it (Append); Replace… opens
//! the Load dialog, whose file takes the list's place. When the list differs from when it was last loaded or saved, OK
//! and Replace… first ask whether to save it (Yes, No, Cancel). A confirmed save or an explicit Cancel in Save As
//! continues the requested replacement. Every change runs an engine command, so the control channel and MCP do the
//! same without the questions.

use std::sync::Arc;

use craft::host::{PickRequest, Picked};
use craft::ui::contract::{Bind, Entry};
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StackDialog as _, StandardPrompt};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::patterns::presets::{HostedPresetManager, PresetEvent, PresetRow};
use craft::ui::runtime::access::{Politeness, announce};
use craft::ui::runtime::env::{Env, Label};
use photocraft_engine::contour_lib_cmds::CONTOUR_SET;
use photocraft_engine::presets::tools::{PRINT_SIZE_SET, SET_EXTENSION, TYPE_SET, dialog_folder};
use photocraft_engine::presets::{PresetsExt, tools::ToolPreset};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::alerts;
use crate::dialogs::params::ParamFamily;
use crate::panels::preset_panels::tool_preset_sets;
use crate::panels::{preset_browser, preset_panels::tool_presets};
use crate::shortcuts;

/// The Preset Manager: the preset kind picked by its id, and the preset by its index in that kind's list.
type Manager = HostedPresetManager<String>;

/// The command and dialog key of Export/Import Presets.
const IO: &str = "edit.presets.exportImportPresets";

/// The kinds the manager lists, with their ids in `edit.presets.presetManager`. Brushes, custom shapes and patterns
/// are managed in their own panels.
fn kinds() -> Vec<Entry<String>> {
    KIND_KEYS.iter().map(|(kind, keys)| Entry::new((*kind).to_string(), kind_label(kind)).shortcut(shortcuts::pretty(keys))).collect()
}

/// The keys that show each kind while the manager is the top dialog.
const KIND_KEYS: [(&str, &str); 2] = [("contours", "Cmd+1"), ("tools", "Cmd+2")];

fn kind_label(kind: &str) -> &'static str {
    if kind == "tools" { tl!("Tools") } else { tl!("Contours") }
}

/// Shows the kind whose keys were pressed, as a pick in the Preset Type list does. The list only shows the keys, so
/// this is the app's half.
fn take_kind_keys(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some((id, shown)) = app.framework.dialogs.get::<Manager>().map(|manager| (manager.id(), manager.kind().clone())) else { return };
    if app.top_dialog() != Some(id) {
        return;
    }
    let pressed = KIND_KEYS.iter().find(|(_, keys)| shortcuts::parse(keys).is_some_and(|keys| ctx.input_mut(|i| i.consume_shortcut(&keys))));
    if let Some((kind, _)) = pressed.filter(|(kind, _)| *kind != shown)
        && pick_kind(app, ctx, id, kind)
    {
        // The focus stays where it is, so the change is said.
        announce(ctx, kind_label(kind), Politeness::Polite);
    }
}

/// Picks `kind` in the manager `id`'s Preset Type list; [`take_manager`] then loads its rows.
fn pick_kind(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId, kind: &str) -> bool {
    app.framework.dialogs.set_json_field(ctx, id, "kind", json!(kind)).is_ok()
}

/// Shows the tool presets in the Preset Manager that was just opened: the Tool Presets menu's Preset Manager… (#17815).
pub(crate) fn show_tools(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if let Some(id) = app.framework.dialogs.get::<Manager>().map(|manager| manager.id())
        && pick_kind(app, ctx, id, "tools")
    {
        take_manager(app);
    }
}

/// The footer buttons of `kind`: Load… imports Photoshop brushes (.abr), so only Brushes has it.
fn actions_for(kind: &str) -> Vec<(Label, Option<Label>)> {
    if kind == "brushes" { vec![(tl!("Load…").into(), Some(tl!("Import brushes (.abr)").into()))] } else { Vec::new() }
}

/// The names of `kind`'s presets, in order (the manager keys each by its index).
fn load_names(app: &mut PhotocraftApp, kind: &str) -> Vec<String> {
    app.session
        .execute("edit.presets.presetManager", json!({"kind": kind}))
        .ok()
        .and_then(|v| v.get(kind).cloned())
        .and_then(|v| serde_json::from_value::<Vec<String>>(v).ok())
        .unwrap_or_default()
}

/// The rows of `kind`'s presets, each keyed by its index; a tool preset's shows its tool's icon, as in the Tool Presets
/// panel.
fn load_rows(app: &mut PhotocraftApp, kind: &str) -> Vec<PresetRow<usize>> {
    if kind == "tools" {
        let row = |preset: &ToolPreset| (tool_presets::row_key(&preset.name, 0), preset.tool.clone());
        let presets: Vec<(String, String)> = app.session.presets().tool_presets.iter().map(row).collect();
        let rows = preset_browser::tool_preset_rows(&presets.as_slice(), &Env::of_root(app.ctx()));
        return rows.into_iter().enumerate().map(|(index, row)| row.with_key(index)).collect();
    }
    load_names(app, kind).into_iter().enumerate().map(|(index, name)| PresetRow::item(index, name, 0)).collect()
}

/// Opens the Preset Manager, on Contours every time ([`show_tools`] then turns it to Tools).
pub(crate) fn open_manager(app: &mut PhotocraftApp) -> DialogId {
    let mut manager = Manager::new(tl!("Preset Manager"), kinds(), "contours".to_string());
    manager.rows(load_rows(app, "contours"));
    manager.actions(actions_for("contours"));
    manager.menu(menu_entries(app, "contours"));
    app.framework.dialogs.open(manager)
}

// ------------------------------------------------------------------ the gear menu (#26029)

/// A list the gear menu resets, replaces or appends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum List {
    Tools,
    Contours,
}

impl List {
    /// The list of the manager's `kind`; the other kinds have no gear menu entries.
    fn of(kind: &str) -> Option<List> {
        match kind {
            "tools" => Some(List::Tools),
            "contours" => Some(List::Contours),
            _ => None,
        }
    }

    /// Returns true if the list has unsaved changes.
    fn changed(self, app: &PhotocraftApp) -> bool {
        match self {
            List::Tools => photocraft_engine::presets::tools::tool_presets_changed(&app.session),
            List::Contours => photocraft_engine::contour_lib_cmds::contours_changed(&app.session),
        }
    }

    pub(crate) fn snapshot(self, app: &PhotocraftApp) -> PresetSnapshot {
        let presets = app.session.presets();
        match self {
            Self::Tools => PresetSnapshot::Tools(presets.tool_presets.clone()),
            Self::Contours => PresetSnapshot::Contours(presets.contours.clone()),
        }
    }

    /// The questions' title.
    fn title(self) -> &'static str {
        match self {
            List::Tools => tl!("Tool Presets"),
            List::Contours => tl!("Contours"),
        }
    }
}

/// The contents that the user agreed to save or replace.
pub(crate) enum PresetSnapshot {
    Tools(Vec<ToolPreset>),
    Contours(Vec<photocraft_doc::Contour>),
}

impl PresetSnapshot {
    fn check(&self, app: &PhotocraftApp) -> Result<(), String> {
        let presets = app.session.presets();
        let current = match self {
            Self::Tools(rows) => *rows == presets.tool_presets,
            Self::Contours(rows) => *rows == presets.contours,
        };
        if current { Ok(()) } else { Err(tl!("The presets changed. Try again.").to_owned()) }
    }

    /// Writes `bytes`, the list as it was snapshotted, to `path`. `Ok(true)`: the file is written and confirmed, so it is
    /// listed among the saved sets and the list counts as saved. `Ok(false)`: the host cannot confirm the write (a
    /// browser's download), so the file is not listed and the list is not marked. Only the Preset Manager turns that
    /// into a refusal ([`save_then`]); the Tool Presets panel and the contour picker go on as they always did.
    pub(crate) fn write(&self, app: &mut PhotocraftApp, path: &str, bytes: &[u8]) -> Result<bool, String> {
        self.check(app)?;
        let write = app.services.write.as_mut().ok_or("no writer configured")?;
        write(path, bytes).map_err(|error| format!("{path}: {error}"))?;
        if app.services.write_unconfirmed {
            return Ok(false);
        }
        match self {
            Self::Tools(_) => {
                app.run("tool.presets.save", json!({"path": path, "listOnly": true}))?;
                self.check(app)?;
                photocraft_engine::presets::tools::mark_tool_presets_loaded(&mut app.session);
                tool_preset_sets::read_again(app.ctx());
            }
            Self::Contours(_) => {
                app.run("layer.layerStyle.contours.save", json!({"path": path, "written": true}))?;
            }
        }
        Ok(true)
    }
}

/// What a Replace / Cancel / Append question puts into a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SetSource {
    /// The defaults (`tool.presets.reset`, `layer.layerStyle.contours.reset`).
    Defaults,
    /// A named set: its `loadSet` id and its translated name.
    Named(&'static str, &'static str),
    /// A tool preset set saved through Save Tool Presets…, by its path.
    Saved(String),
}

/// What comes after the save question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Then {
    /// The source in place of the list.
    Replace(SetSource),
    /// The Load dialog, whose file takes the list's place (Replace…).
    LoadInstead,
}

/// What a gear menu entry does.
#[derive(Clone, Debug, PartialEq, Eq)]
enum MenuAction {
    /// Reset or a set: the Replace / Cancel / Append question.
    Ask(SetSource),
    /// Replace…
    Replace,
}

/// The tag of the Replace / Cancel / Append question.
pub(crate) struct ManagerReplaceQuestion(pub(crate) List, pub(crate) SetSource);

/// The tag of the Yes / No / Cancel save question.
pub(crate) struct ManagerSaveQuestion(List, Then, PresetSnapshot);

/// The saved tool preset sets as (name, path), as the Tool Presets panel's menu lists them.
type SavedSets = Vec<(String, String)>;

/// The gear menu as it was given to the manager for a kind: each row's action, a separator as `None`, and the saved sets
/// it listed. A pick resolves against these rows, the ones the user saw, and not against the saved sets of the moment,
/// which a file added or removed since (or a slow disk that answered late) can have shifted.
#[derive(Clone)]
struct GivenMenu {
    actions: Vec<Option<MenuAction>>,
    saved: Arc<SavedSets>,
}

fn given_menu_id(kind: &str) -> egui::Id {
    egui::Id::unique(("photocraft-preset-manager-menu", kind))
}

/// The gear menu's rows for `list`, a separator as `None`: Reset… and Replace…, then the named sets, then (tool presets)
/// the saved sets by name when there are any. With the saved sets they were built from.
fn menu_rows(app: &PhotocraftApp, list: List) -> (Vec<Option<(Label, MenuAction)>>, Arc<SavedSets>) {
    let item = |label: Label, action: MenuAction| Some((label, action));
    let mut listed = Arc::default();
    let rows = match list {
        List::Tools => {
            let mut rows = vec![
                item(tl!("Reset Tool Presets…").into(), MenuAction::Ask(SetSource::Defaults)),
                item(tl!("Replace Tool Presets…").into(), MenuAction::Replace),
                None,
            ];
            for (set, name) in [(PRINT_SIZE_SET, tl!("Crop and Marquee")), (TYPE_SET, tl!("Text"))] {
                rows.push(item(name.into(), MenuAction::Ask(SetSource::Named(set, name))));
            }
            // The sets as the Tool Presets panel's menu lists them: read off this thread.
            let saved = tool_preset_sets::listed(app);
            if !saved.is_empty() {
                rows.push(None);
            }
            rows.extend(saved.iter().cloned().map(|(name, path)| item(name.into(), MenuAction::Ask(SetSource::Saved(path)))));
            listed = saved;
            rows
        }
        List::Contours => vec![
            item(tl!("Reset Contours…").into(), MenuAction::Ask(SetSource::Defaults)),
            item(tl!("Replace Contours…").into(), MenuAction::Replace),
            None,
            item(tl!("Contours").into(), MenuAction::Ask(SetSource::Named(CONTOUR_SET, tl!("Contours")))),
        ],
    };
    (rows, listed)
}

/// The gear menu of the manager's `kind`, each entry valued by its row in [`menu_rows`]. The rows are kept for
/// [`run_menu`], so give the entries to the manager as they are returned.
pub(crate) fn menu_entries(app: &PhotocraftApp, kind: &str) -> Vec<Entry<usize>> {
    let Some(list) = List::of(kind) else { return Vec::new() };
    let (rows, saved) = menu_rows(app, list);
    let actions = rows.iter().map(|row| row.as_ref().map(|(_, action)| action.clone())).collect();
    app.ctx().data_mut(|data| data.insert_temp(given_menu_id(kind), GivenMenu { actions, saved }));
    rows.into_iter()
        .enumerate()
        .map(|(at, row)| match row {
            Some((label, _)) => Entry::new(at, label),
            None => Entry::separator(),
        })
        .collect()
}

/// Whether the saved sets that `kind`'s gear menu was built from are not those listed now: a set file was added or
/// removed, or a slow first reading has since answered. Only the tool presets have saved sets.
fn menu_is_stale(app: &PhotocraftApp, kind: &str) -> bool {
    if kind != "tools" {
        return false;
    }
    match app.ctx().data(|data| data.get_temp::<GivenMenu>(given_menu_id(kind))) {
        Some(given) => *given.saved != *tool_preset_sets::listed(app),
        None => true,
    }
}

/// Runs the gear menu entry at row `pick` of the menu last given to the manager for `kind`.
fn run_menu(app: &mut PhotocraftApp, kind: &str, pick: usize) {
    let Some(list) = List::of(kind) else { return };
    let given = app.ctx().data(|data| data.get_temp::<GivenMenu>(given_menu_id(kind)));
    let Some(Some(action)) = given.and_then(|given| given.actions.into_iter().nth(pick)) else { return };
    match action {
        MenuAction::Ask(source) => ask_replace(app, list, source),
        MenuAction::Replace => replace(app, list, Then::LoadInstead),
    }
}

/// Opens `prompt`, or says why it could not open: another question is up.
fn ask(app: &mut PhotocraftApp, prompt: StandardPrompt) {
    if alerts::open_prompt(app, prompt).is_err() {
        alerts::report_error(app, tl!("Answer the open question first, then try again."));
    }
}

/// Reset or a set: asks whether to replace the list with `source` or append `source` to it.
fn ask_replace(app: &mut PhotocraftApp, list: List, source: SetSource) {
    let set = match &source {
        SetSource::Defaults => None,
        SetSource::Named(_, name) => Some((*name).to_owned()),
        SetSource::Saved(path) => Some(photocraft_engine::presets::tools::saved_set_name(path)),
    };
    let message = match (list, set) {
        (List::Tools, None) => tl!("Replace the current tool presets with the default tool presets?").to_owned(),
        (List::Contours, None) => tl!("Replace the current contours with the default contours?").to_owned(),
        (List::Tools, Some(set)) => crate::i18n::fmt(tl!("Replace the current tool presets with the tool presets from {set}?"), &[("set", &set)]),
        (List::Contours, Some(set)) => crate::i18n::fmt(tl!("Replace the current contours with the contours from {set}?"), &[("set", &set)]),
    };
    let append = match list {
        List::Tools => tl!("Append adds them after the current tool presets."),
        List::Contours => tl!("Append adds them after the current contours."),
    };
    let prompt = StandardPrompt::custom(message)
        .title(list.title().to_owned())
        .paragraph(append.to_owned())
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .button(PromptChoice::Alternate, tl!("Append").to_owned())
        .tag(ManagerReplaceQuestion(list, source));
    ask(app, prompt);
}

/// OK in the replace question, and Replace…: asks to save the list first only when it changed since it was last loaded
/// or saved.
fn replace(app: &mut PhotocraftApp, list: List, then: Then) {
    if list.changed(app) {
        ask_save(app, list, then);
    } else {
        go_on(app, list, then);
    }
}

/// Asks whether to save the current list before `then` replaces it.
fn ask_save(app: &mut PhotocraftApp, list: List, then: Then) {
    let message = match list {
        List::Tools => tl!("Save the current tool presets before they are replaced?"),
        List::Contours => tl!("Save the current contours before they are replaced?"),
    };
    let prompt = StandardPrompt::custom(message.to_owned())
        .title(list.title().to_owned())
        .button(PromptChoice::Proceed, tl!("Yes").to_owned())
        .button(PromptChoice::Alternate, tl!("No").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .tag(ManagerSaveQuestion(list, then, list.snapshot(app)));
    ask(app, prompt);
}

/// The `PROMPTS` entry of the gear menu's questions; `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    if let Some(ManagerReplaceQuestion(list, source)) = answer.take_tag::<ManagerReplaceQuestion>() {
        match answer.choice {
            PromptChoice::Proceed => replace(app, list, Then::Replace(source)),
            PromptChoice::Alternate => take_in(app, list, &source, "append"),
            _ => {}
        }
        return true;
    }
    if let Some(ManagerSaveQuestion(list, then, snapshot)) = answer.take_tag::<ManagerSaveQuestion>() {
        if answer.choice != PromptChoice::Cancel
            && let Err(error) = snapshot.check(app)
        {
            alerts::report_error(app, error);
            return true;
        }
        match answer.choice {
            PromptChoice::Proceed => save_then(app, list, then, snapshot),
            PromptChoice::Alternate => go_on(app, list, then),
            _ => {}
        }
        return true;
    }
    false
}

/// What follows the save question once it is answered.
fn go_on(app: &mut PhotocraftApp, list: List, then: Then) {
    match then {
        Then::Replace(source) => take_in(app, list, &source, "replace"),
        Then::LoadInstead => load_replacing(app, list),
    }
}

/// Runs the command that puts `source` into `list` in `mode`; a refusal shows in an alert.
fn take_in(app: &mut PhotocraftApp, list: List, source: &SetSource, mode: &str) {
    let result = match (list, source) {
        (List::Tools, SetSource::Defaults) => app.run("tool.presets.reset", json!({"mode": mode})),
        (List::Tools, SetSource::Named(set, _)) => app.run("tool.presets.loadSet", json!({"set": set, "mode": mode})),
        (List::Tools, SetSource::Saved(path)) => app.run("tool.presets.load", json!({"path": path, "mode": mode})),
        (List::Contours, SetSource::Defaults) => app.run("layer.layerStyle.contours.reset", json!({"mode": mode})),
        (List::Contours, SetSource::Named(set, _)) => app.run("layer.layerStyle.contours.loadSet", json!({"set": set, "mode": mode})),
        (List::Contours, SetSource::Saved(path)) => app.run("layer.layerStyle.contours.load", json!({"path": path, "mode": mode})),
    };
    match result {
        Ok(_) => refresh_manager(app),
        Err(error) => {
            alerts::alert(app, error);
        }
    }
}

/// Yes in the save question. Only the user can cancel Save As and continue without a file.
fn save_then(app: &mut PhotocraftApp, list: List, then: Then, snapshot: PresetSnapshot) {
    // The native host without a configured picker answers every request with Cancel.
    #[cfg(not(target_arch = "wasm32"))]
    if app.services.files.is_none() {
        alerts::report_error(app, tl!("No file picker is available."));
        return;
    }
    let (command, suggested, extension, purpose) = match list {
        List::Tools => ("tool.presets.save", tool_preset_sets::SUGGESTED_FILE, SET_EXTENSION, "toolPresets"),
        List::Contours => ("layer.layerStyle.contours.save", "Contours.shc", "shc", "contours"),
    };
    let bytes = app.run(command, json!({})).and_then(|reply| {
        reply["data"].as_str().and_then(photocraft_engine::paint::tile::b64_decode).ok_or_else(|| tl!("The preset export returned no data.").to_owned())
    });
    let bytes = match bytes {
        Ok(bytes) => bytes,
        Err(error) => {
            alerts::report_error(app, error);
            return;
        }
    };
    let mut request = PickRequest::save(purpose).file_name(suggested).suggested_extension(extension).filter(list.title(), &[extension]);
    if list == List::Tools
        && let Some(folder) = dialog_folder(&app.session)
    {
        request = request.directory(folder);
    }
    let picked = app.ask_file_choice(request, move |app, picked| {
        let result = match picked {
            Picked::Cancelled => {
                snapshot.check(app)?;
                Value::Null
            }
            Picked::Failed(why) | Picked::Unavailable(why) => return Err(format!("{}: {why}", list.title())),
            Picked::Downloaded(_) => return Err(tl!("The download cannot be confirmed.").to_owned()),
            picked => {
                let paths = crate::file_dialog::path_strings(&picked);
                let [path] = paths.as_slice() else { return Err(crate::file_dialog::UNEXPECTED.into()) };
                if !snapshot.write(app, path, &bytes)? {
                    return Err(tl!("The download cannot be confirmed. The presets have not been marked as saved.").to_owned());
                }
                let template = match list {
                    List::Tools => tl!("Saved tool presets to {file}"),
                    List::Contours => tl!("Saved contours to {file}"),
                };
                app.ui.status_error = false;
                app.ui.status = crate::i18n::fmt(template, &[("file", &crate::file_open::display_name(path))]);
                refresh_manager(app);
                json!({"path": path})
            }
        };
        go_on(app, list, then);
        Ok(result)
    });
    report_pick(app, picked);
}

/// Replace…'s Load dialog: the chosen file's tool presets or contours take the list's place; a file that is not one
/// is refused in an alert and changes nothing.
fn load_replacing(app: &mut PhotocraftApp, list: List) {
    let (command, extension) = match list {
        List::Tools => ("tool.presets.load", SET_EXTENSION),
        List::Contours => ("layer.layerStyle.contours.load", "shc"),
    };
    let snapshot = list.snapshot(app);
    let picked = app.pick_file_bytes_filtered(&[extension], move |app, name, bytes| {
        snapshot.check(app)?;
        let data = photocraft_engine::paint::tile::b64_encode(&bytes);
        let file = crate::file_open::display_name(&name);
        match app.run(command, json!({"data": data, "mode": "replace"})) {
            Ok(reply) => {
                refresh_manager(app);
                let template = match list {
                    List::Tools => tl!("Loaded tool presets from {file}"),
                    List::Contours => tl!("Loaded contours from {file}"),
                };
                app.ui.status_error = false;
                app.ui.status = crate::i18n::fmt(template, &[("file", &file)]);
                Ok(reply)
            }
            Err(error) => {
                alerts::alert(app, format!("{file}: {error}"));
                Ok(Value::Null)
            }
        }
    });
    report_pick(app, picked);
}

/// A file dialog that could not open says why; one that opened reports through its own answer.
fn report_pick(app: &mut PhotocraftApp, picked: Result<Value, String>) {
    if let Err(error) = picked
        && error != crate::file_dialog::CANCELLED
    {
        alerts::report_error(app, error);
    }
}

/// Gives the open Preset Manager its kind's rows and gear menu as they are now.
fn refresh_manager(app: &mut PhotocraftApp) {
    let Some(kind) = app.framework.dialogs.get::<Manager>().map(|manager| manager.kind().clone()) else { return };
    let rows = load_rows(app, &kind);
    let menu = menu_entries(app, &kind);
    if let Some(manager) = app.framework.dialogs.get_mut::<Manager>() {
        manager.rows(rows);
        manager.menu(menu);
    }
}

/// The rows of Export/Import Presets.
fn io_params() -> Vec<Param> {
    vec![
        Param::new(
            "action",
            tl!("Action"),
            ParamKind::radio(
                vec![("export".to_string(), tl!("Export Presets").into()), ("import".to_string(), tl!("Import Presets").into())],
                Some("export".to_string()),
            ),
        ),
        Param::new("brushes", tl!("Brushes"), ParamKind::bool(true)),
        Param::new("customShapes", tl!("Custom Shapes"), ParamKind::bool(true)),
        Param::new("tools", tl!("Tool Presets"), ParamKind::bool(true)),
    ]
}

/// Opens Export/Import Presets, set to export everything.
pub(crate) fn open_io(app: &mut PhotocraftApp) -> DialogId {
    let fields = DialogFields::from_pairs([
        ("action", FieldValue::Text("export".into())),
        ("brushes", FieldValue::Bool(true)),
        ("customShapes", FieldValue::Bool(true)),
        ("tools", FieldValue::Bool(true)),
    ]);
    let dialog = HostedParamDialog::command(app.ctx(), IO, fields, |fields| {
        ParamDialog::command(IO, tl!("Export/Import Presets"), io_params()).values(Bind::bound(fields))
    });
    app.framework.dialogs.open(dialog)
}

/// Reads what the preset dialogs did since the last pass and runs it.
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    take_kind_keys(app, ctx);
    take_manager(app);
}

/// Export/Import Presets as a family of the parameter dialogs: OK runs the export or import.
pub(crate) const PRESETS_FAMILY: ParamFamily = ParamFamily::new(|key| key == IO, run_io);

fn take_manager(app: &mut PhotocraftApp) {
    let Some(manager) = app.framework.dialogs.get_mut::<Manager>() else { return };
    let taken = manager.take();
    let shown = manager.kind().clone();
    if taken.kind.is_none() && taken.events.is_empty() && taken.actions.is_empty() && taken.menu.is_empty() {
        // No input, but the saved sets can have changed under the menu: a file another window or program wrote, or a
        // slow disk's first reading arriving late. The menu follows them, as the Tool Presets panel's does.
        if menu_is_stale(app, &shown) {
            let menu = menu_entries(app, &shown);
            if let Some(manager) = app.framework.dialogs.get_mut::<Manager>() {
                manager.menu(menu);
            }
        }
        return;
    }
    let kind_changed = taken.kind.is_some();
    let kind = taken.kind.unwrap_or(shown);
    // Events and gear menu picks of a pass that also changed the kind name rows of the old list, which the new kind's
    // rows replace.
    if !kind_changed {
        for event in taken.events {
            run_event(app, &kind, event);
        }
        for pick in taken.menu {
            run_menu(app, &kind, pick);
        }
    }
    // Load… is the first and only action, offered for Brushes.
    if taken.actions.contains(&0) {
        let _ = app.open_dialog_file();
    }
    let rows = load_rows(app, &kind);
    let menu = menu_entries(app, &kind);
    if let Some(manager) = app.framework.dialogs.get_mut::<Manager>() {
        manager.rows(rows);
        manager.menu(menu);
        if kind_changed {
            manager.actions(actions_for(&kind));
        }
    }
}

/// Runs a Preset Manager row's rename or delete of `kind`'s preset at the event's index. For a custom shape, the Shapes
/// panel's selection and the Custom Shape tool's shape stay on their shapes, as after the panel's own rename or delete
/// (#14291).
pub(crate) fn run_event(app: &mut PhotocraftApp, kind: &str, event: PresetEvent<usize>) {
    let (request, deleted) = match event {
        PresetEvent::Rename { key, text, .. } => (json!({"action": "rename", "kind": kind, "index": key, "newName": text}), None),
        PresetEvent::Delete(key) => (json!({"action": "delete", "kind": kind, "index": key}), Some(key)),
        _ => return,
    };
    let chosen = (kind == "customShapes").then(|| preset_browser::shapes_before_manager_edit(app, deleted));
    // A tool preset's names before the edit, and the row the Tool Presets panel has selected: the selection follows that row.
    let tools_before = (kind == "tools").then(|| (tool_preset_names(app), selected_tool_row(app)));
    let at = request["index"].as_u64().and_then(|at| usize::try_from(at).ok());
    match app.run("edit.presets.presetManager", request) {
        Ok(_) => {
            if let Some(chosen) = chosen {
                preset_browser::keep_chosen_shapes(app, chosen);
            }
            if let (Some((before, selected)), Some(at)) = (tools_before, at) {
                follow_tool_preset_selection(app, &before, selected, at, deleted.is_some());
            }
        }
        Err(error) => app.ui.status = error,
    }
}

/// The names of the tool presets, in the Tool Presets panel's order.
fn tool_preset_names(app: &PhotocraftApp) -> Vec<String> {
    app.session.presets().tool_presets.iter().map(|preset| preset.name.clone()).collect()
}

/// The row the Tool Presets panel has selected, with its place in the list.
fn selected_tool_row(app: &PhotocraftApp) -> Option<(usize, ToolPreset)> {
    let key = app.ui.presets_ui.selected.get(preset_browser::TOOL_PRESETS.id)?;
    let at = tool_presets::row_index(app, key)?;
    Some((at, app.session.presets().tool_presets[at].clone()))
}

/// After the Preset Manager renamed or deleted the tool preset at `at` of `before`, the Tool Presets panel's selection
/// follows it as after the panel's own rename or delete, when `selected` (the row it was on) is that preset: a rename
/// moves it to the renamed row, found by its stored name (the one name the list has more of than before) and its
/// tool and options, a delete clears it. A preset of the same name that is not the selected row leaves it alone, and so
/// does a rename that leaves no single row to move to: the selection is cleared then, as it is when rows can't be told apart.
fn follow_tool_preset_selection(app: &mut PhotocraftApp, before: &[String], selected: Option<(usize, ToolPreset)>, at: usize, deleted: bool) {
    let id = preset_browser::TOOL_PRESETS.id;
    let Some((selected_at, row)) = selected else { return };
    if selected_at != at {
        return;
    }
    if deleted {
        app.ui.presets_ui.selected.remove(id);
        app.ui.presets_ui.tool_selection = None;
        return;
    }
    let names = tool_preset_names(app);
    let count = |names: &[String], name: &str| names.iter().filter(|n| *n == name).count();
    let mut kept = before.to_vec();
    kept.remove(at);
    let Some(renamed) = names.iter().find(|name| count(&names, name) > count(&kept, name)).cloned() else { return };
    let rows = &app.session.presets().tool_presets;
    let mut found = rows.iter().enumerate().filter(|(_, p)| p.name == renamed && p.tool == row.tool && p.options == row.options);
    let key = match (found.next(), found.next()) {
        (Some((index, _)), None) => Some(tool_presets::row_key(&renamed, rows[..index].iter().filter(|p| p.name == renamed).count())),
        _ => None,
    };
    match key {
        Some(key) => tool_presets::remember_selection(app, &key),
        None => {
            app.ui.presets_ui.selected.remove(id);
            app.ui.presets_ui.tool_selection = None;
        }
    }
}

fn run_io(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    if let Err(error) = confirm_io(app, &result.fields) {
        app.ui.status = error;
    }
}

/// OK on Export/Import Presets.
fn confirm_io(app: &mut PhotocraftApp, f: &DialogFields) -> Result<Value, String> {
    let kinds: Vec<&str> = ["brushes", "customShapes", "tools"].into_iter().filter(|k| f.bool(k).unwrap_or(true)).collect();
    if f.text("action") == Some("import") {
        app.pick_file_bytes(move |app, name, bytes| {
            let text = String::from_utf8(bytes).map_err(|_| format!("{name} is not a preset file"))?;
            app.run("edit.presets.exportImportPresets", json!({"action": "import", "kinds": kinds, "data": text}))
        })
    } else {
        let out = app.run("edit.presets.exportImportPresets", json!({"action": "export", "kinds": kinds}))?;
        let text = serde_json::to_string_pretty(&out["data"]).map_err(|e| e.to_string())?;
        app.pick_save("Presets.pcpresets", move |app, path| {
            let write = app.services.write.as_mut().ok_or("no writer configured")?;
            write(&path, text.as_bytes())?;
            let template = "Exported presets to {path}";
            app.ui.status = crate::i18n::fmt(tl!(template), &[("path", &path)]);
            Ok(json!({"path": path}))
        })
    }
}

#[cfg(test)]
#[path = "preset_manager_shape_tests.rs"]
mod preset_manager_shape_tests;

#[cfg(test)]
#[path = "preset_manager_sets_tests.rs"]
mod preset_manager_sets_tests;

#[cfg(test)]
#[path = "preset_manager_kinds_tests.rs"]
mod preset_manager_kinds_tests;
