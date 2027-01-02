//! File › Automate › Merge to HDR Pro, step 1: the reference application's source dialog (#14010). A Source Files
//! group with "Use:" (Files or Folder), the list of chosen files (names only, single selection), Browse…, Remove and
//! Add Open Files beside it, and Attempt to Automatically Align Source Images under it; OK and Cancel at the side.
//!
//! - Browse… asks for several files in Files mode and for a folder in Folder mode; a folder's image files are appended
//!   in name order. Either way, files already in the list are skipped, and switching the mode keeps the list.
//! - Add Open Files appends the open documents that are saved and unmodified; any other open document raises
//!   "Documents must be saved before they can be merged." and is skipped. It is greyed with no document open.
//! - OK and the align box are greyed while the list holds fewer than two files.
//!
//! OK hands the list to the command's settings form (`open_merge_hdr_settings`) as its `paths`; the command and its
//! params are unchanged, so agents and the CLI keep passing `paths`. Sources of different sizes raise "Images to be
//! merged must be the same size" over the source dialog, open again with the same list (#22453).

use std::borrow::Cow;
use std::path::Path;

use craft::behavior::{DisplayOrder, ItemSource, Selection};
use craft::host::{PickRequest, Picked};
use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Pad, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing, clicked};
use craft::ui::dialog::{ButtonPlace, DialogId};
use craft::ui::layout_components::{Row, Stack};
use craft::ui::list::{List, ListRow};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use craft::ui::style::SurfaceKind;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params;

/// The command this dialog collects the sources of.
pub const COMMAND: &str = "file.automate.mergeToHdrPro";
/// The source dialog's key (it is not a command of its own).
pub const KEY: &str = "file.automate.mergeToHdrPro.sources";
/// "Use:": `files` or `folder`.
pub const USE: &str = "use";
/// The list of chosen files, as a JSON array of paths.
pub const FILES: &str = "files";
/// The selected file's path, while one is selected.
pub const SELECTED: &str = "selected";
/// The align box: the command's `align`.
pub const ALIGN: &str = "align";
/// The custom row's Browse… action.
pub const BROWSE: &str = "browse";
/// The custom row's Add Open Files action.
pub const ADD_OPEN: &str = "addOpenFiles";
/// The alert Add Open Files raises for an open document that is new or modified.
pub const UNSAVED: &str = "Documents must be saved before they can be merged.";
/// The error for Browse… answered with file contents instead of paths (a browser's picker).
pub const CONTENTS: &str = tl_en!("Merge to HDR Pro needs source files with a path on disk");
/// The alert OK raises for sources of different pixel sizes (the merge's own refusal); the source dialog opens again
/// under it with the same list.
pub const DIFFERENT_SIZES: &str = tl_en!("Images to be merged must be the same size");
/// How many files the merge needs before OK takes the list.
pub const MIN_FILES: usize = 2;
/// The list shows this many rows, then scrolls.
const LIST_ROWS: u16 = 6;
/// The longest list automation may set.
const MAX_FILES: usize = 1000;

/// Whether `key` is this dialog's key.
pub(crate) fn owns(key: &str) -> bool {
    key == KEY
}

/// The files in the list, in order.
pub fn files(fields: &DialogFields) -> Vec<String> {
    match fields.get(FILES) {
        Some(FieldValue::Json(Value::Array(list))) => list.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
        Some(FieldValue::List(list)) => list
            .iter()
            .filter_map(|v| match v {
                FieldValue::Text(path) => Some(path.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Puts `list` in the dialog's values as the file list.
fn set_files(fields: &mut DialogFields, list: &[String]) {
    fields.set(FILES, FieldValue::Json(json!(list)));
}

/// Appends `paths` that are not in the list yet, in order.
pub fn append(fields: &mut DialogFields, paths: impl IntoIterator<Item = String>) {
    let mut list = files(fields);
    for path in paths {
        if list.len() < MAX_FILES && !list.contains(&path) {
            list.push(path);
        }
    }
    set_files(fields, &list);
}

/// Whether Use: is Folder.
fn folder_mode(fields: &DialogFields) -> bool {
    fields.text(USE) == Some("folder")
}

/// Automation's write of the list (`ui.dialog.set`): an array of paths, at most [`MAX_FILES`].
fn set_list(fields: &mut DialogFields, key: &str, value: Value) -> Result<(), String> {
    if key == SELECTED {
        match value {
            Value::String(path) => fields.set(SELECTED, FieldValue::Text(path)),
            Value::Null => {
                fields.remove(SELECTED);
            }
            _ => return Err("the selected file must be a path".into()),
        }
        return Ok(());
    }
    let Value::Array(items) = value else { return Err("the source files must be a list of paths".into()) };
    if items.len() > MAX_FILES {
        return Err(format!("at most {MAX_FILES} source files"));
    }
    let list: Option<Vec<String>> = items.iter().map(|v| v.as_str().map(str::to_owned)).collect();
    let list = list.ok_or_else(|| "the source files must be a list of paths".to_string())?;
    fields.remove(FILES);
    append(fields, list);
    Ok(())
}

/// The dialog's rows. `has_documents` enables Add Open Files.
fn rows(has_documents: bool) -> Vec<Param> {
    vec![
        Param::section(tl!("Source Files")),
        Param::content_line("intro", tl!("Choose two or more files from a set of exposures to merge and create a High Dynamic Range image.")),
        Param::new(
            USE,
            tl!("Use:"),
            ParamKind::choice(vec![("files".into(), Label::from(tl!("Files"))), ("folder".into(), Label::from(tl!("Folder")))], Some("files".into())),
        )
        .not_remembered(),
        Param::custom(FILES, tl!("Source Files"), move |ui, fields, cx| list_row(ui, fields, cx, has_documents))
            .full_width()
            .opens_with(FieldValue::Json(json!([])))
            .companions([SELECTED])
            .on_set(set_list),
        Param::new(ALIGN, tl!("Attempt to Automatically Align Source Images"), ParamKind::bool(true)),
    ]
}

/// The list with Browse…, Remove and Add Open Files beside it. Remove acts here; the other two need the app and go
/// to [`footer`].
fn list_row(ui: &mut egui::Ui, fields: &mut DialogFields, cx: &mut craft::ui::patterns::form_dialogs::CustomContext, has_documents: bool) -> egui::Response {
    let mut list = files(fields);
    let mut selected = fields.text(SELECTED).map(str::to_owned).filter(|path| list.contains(path));
    let shown = Row::new()
        .sizing(Sizing::FillWidth)
        .show(ui, |ui, _| {
            let paths: Vec<std::path::PathBuf> = list.iter().map(std::path::PathBuf::from).collect();
            let source = Rows::new(&paths);
            let mut selection = selected.as_ref().map_or_else(Selection::default, |path| Selection::single(std::path::PathBuf::from(path)));
            List::new(tl!("Source Files"))
                .id_salt("hdr-sources")
                .surface(SurfaceKind::Sunken)
                .pad(Pad::Control)
                .min_rows(LIST_ROWS)
                .max_rows(LIST_ROWS)
                .sizing(Sizing::FillWidth)
                .select(SelectMode::Single)
                .selection(Bind::bound(&mut selection))
                .show_items(ui, &source, &mut |path, _| {
                    let full = path.to_string_lossy().into_owned();
                    ListRow::new(file_name(path)).description(full.clone()).tooltip(full)
                });
            selected = selection.items.first().map(|path| path.to_string_lossy().into_owned());
            Stack::new().show(ui, |ui, _| {
                let button = |ui: &mut egui::Ui, label: &str, salt: &str, enabled: bool| {
                    clicked(&Button::new(label.to_owned()).enabled(enabled).sizing(Sizing::FillWidth).id_salt(salt).show(ui))
                };
                if button(ui, tl!("Browse…"), "browse", true) {
                    cx.request_action(BROWSE);
                }
                if button(ui, tl!("Remove"), "remove", selected.is_some())
                    && let Some(path) = selected.take()
                {
                    list.retain(|file| *file != path);
                }
                if button(ui, tl!("Add Open Files"), "add-open", has_documents) {
                    cx.request_action(ADD_OPEN);
                }
            });
        })
        .output;
    if files(fields) != list {
        set_files(fields, &list);
    }
    match selected {
        Some(path) if fields.text(SELECTED) != Some(path.as_str()) => fields.set(SELECTED, FieldValue::Text(path)),
        None if fields.contains(SELECTED) => {
            fields.remove(SELECTED);
        }
        _ => {}
    }
    shown
}

/// Opens the source dialog with an empty list, Use: Files and the align box as it was last confirmed (on at first).
pub fn open(app: &mut PhotocraftApp) -> DialogId {
    carry_align(app.ctx());
    open_with(app, DialogFields::new())
}

/// Opens the source dialog over `fields`: empty for a new run, the confirmed values when OK was refused.
fn open_with(app: &mut PhotocraftApp, fields: DialogFields) -> DialogId {
    let rows = rows(!app.session.documents().is_empty());
    params::open_param(app, KEY, fields, Value::Null, move |fields: &mut DialogFields| {
        let ready = files(fields).len() >= MIN_FILES;
        let mut rows = rows.clone();
        // The align box greys (keeping its tick) and OK stays disabled below two files.
        if !ready && let Some(align) = rows.iter_mut().find(|row| row.key == ALIGN) {
            *align = align.clone().disabled();
        }
        ParamDialog::command(KEY, tl!("Merge to HDR Pro"), rows)
            .values(Bind::bound(fields))
            .ok_enabled(ready)
            .alt_resets(false)
            .shaped(|dialog| dialog.button_place(ButtonPlace::Side))
    })
}

/// Before this dialog the merge's settings form remembered the align box; a choice made there is carried to this
/// dialog's memory once, while this dialog remembers nothing yet, so a saved "off" stays off.
fn carry_align(ctx: &egui::Context) {
    use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
    let own = SaveKey::named(params::memory_scope(KEY));
    if saved_value::<Option<DialogFields>>(ctx, &own).is_some() {
        return;
    }
    let before = saved_value::<Option<DialogFields>>(ctx, &SaveKey::named(params::memory_scope(COMMAND)));
    let Some(align) = before.and_then(|fields| fields.bool(ALIGN)) else { return };
    let mut fields = DialogFields::new();
    fields.set(ALIGN, FieldValue::Bool(align));
    set_saved_value(ctx, &own, Some(fields));
}

/// The open documents Add Open Files takes, in tab order, and whether it skipped one that is new or modified.
pub fn open_documents(app: &PhotocraftApp) -> (Vec<String>, bool) {
    let mut saved = Vec::new();
    let mut skipped = false;
    for doc in app.session.documents() {
        match &doc.path {
            Some(path) if !doc.is_dirty() => saved.push(path.clone()),
            _ => skipped = true,
        }
    }
    (saved, skipped)
}

/// Appends `paths` to the list of the open source dialog `id`.
fn append_to(app: &mut PhotocraftApp, id: DialogId, paths: Vec<String>) {
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) else { return };
    let mut fields = dialog.fields().clone();
    append(&mut fields, paths);
    if let Some(list) = fields.get(FILES).cloned() {
        dialog.set_field(FILES, list);
    }
}

/// Browse… and Add Open Files, reported by the list row.
pub(crate) fn footer(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId, action: &str) {
    match action {
        ADD_OPEN => {
            let (paths, skipped) = open_documents(app);
            append_to(app, id, paths);
            if skipped {
                crate::dialogs::alerts::alert(app, tl!("Documents must be saved before they can be merged."));
            }
            ctx.request_repaint();
        }
        BROWSE => {
            if let Err(error) = browse(app, ctx, id) {
                crate::notices::error(app, error);
            }
        }
        _ => {}
    }
}

/// Browse…: several files in Files mode, a folder in Folder mode; the answer is appended to the list.
fn browse(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId) -> Result<Value, String> {
    let folder = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some_and(|dialog| folder_mode(dialog.fields()));
    let request = if folder { PickRequest::folder("hdr-sources").title(tl!("Select folder")) } else { PickRequest::open_many("hdr-sources") };
    let ctx = ctx.clone();
    app.ask_file(request, move |app, picked| {
        let paths = match picked {
            Picked::Paths(paths) => paths,
            // A browser's picked files have no path the merge could read again; say so rather than list nothing.
            Picked::Contents(_) => return Err(tl!(CONTENTS).into()),
            _ => return Ok(Value::Null),
        };
        let paths: Vec<String> = paths.iter().map(|path| path.to_string_lossy().into_owned()).collect();
        let found = match (folder, paths.first()) {
            (true, Some(dir)) => listing(dir)?,
            (true, None) => Vec::new(),
            (false, _) => paths,
        };
        append_to(app, id, found);
        ctx.request_repaint();
        Ok(Value::Null)
    })
}

/// The image files of `dir` in name order (what Browse… appends in Folder mode); a folder that cannot be read is an
/// error, an empty one an empty list.
pub fn listing(dir: &str) -> Result<Vec<String>, String> {
    photocraft_engine::file_cmds::list_images(dir).map_err(|error| error.to_string())
}

/// OK: reads the sources; different sizes are refused with an alert over the source dialog, open again with the same
/// list (#22453), and any other read error with an alert alone. Sources without exposure data go to Manually
/// Set EV (#14013), the others straight to the merge's settings. The align box is remembered once the next step opens
/// (the list is not remembered).
pub(crate) fn run(app: &mut PhotocraftApp, ctx: &egui::Context, result: ParamResult) {
    let list = files(&result.fields);
    if list.len() < MIN_FILES {
        crate::notices::error(app, tl!("Choose two or more files to merge").to_string());
        return;
    }
    let align = result.fields.bool(ALIGN).unwrap_or(true);
    // Automation pressing the rendered OK reaches this without `dialogs::confirm`, so the merge's policy is applied
    // here too, before any file is read (#14013).
    if app.automation_input
        && let Some(authorize) = app.services.automation_command.as_ref()
        && let Err(error) = authorize(COMMAND, &json!({"paths": list, "useOpenDocuments": false, "align": align}))
    {
        crate::notices::error(app, error.to_string());
        return;
    }
    let sources = match photocraft_engine::photo_cmds::hdr_sources::hdr_sources(&app.session, &list, PREVIEW_SIDE) {
        Ok(sources) => sources,
        Err(error) => {
            let message = error.to_string();
            // Different sizes send the user back to the same list, as the reference does (#22453); the alert opens over it.
            if message == DIFFERENT_SIZES {
                // The dialog opens with the remembered values over the given ones, so the confirmed align box is put
                // back after it opened.
                let id = open_with(app, result.fields);
                if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) {
                    dialog.set_field(ALIGN, FieldValue::Bool(align));
                }
            }
            crate::dialogs::alerts::alert(app, tl!(&message));
            return;
        }
    };
    if sources.iter().any(|source| source.exif_ev.is_none()) {
        crate::dialogs::hdr_manual_ev::open(app, &list, align, &sources);
    } else if crate::view_cmds::dialogs::open_merge_hdr_settings(app, &list, align, None).is_none() {
        crate::notices::error(app, tl!("Merge to HDR Pro is unavailable").to_string());
        return;
    }
    result.remember(ctx);
}

/// The longest side of the previews Manually Set EV shows.
const PREVIEW_SIDE: usize = 220;

/// The settings form's rows with the sources in place of the Source Folder, Use Open Documents and Align rows: hidden
/// rows that hold the chosen `paths`, `useOpenDocuments` off, `align` and, when Manually Set EV gave them, the
/// `exposures`, so OK sends them as the command's params.
pub(crate) fn with_sources(rows: Vec<Param>, paths: &[String], align: bool, exposures: Option<&[f64]>) -> Vec<Param> {
    let given = |key: &str, value: Value| {
        Param::custom(key, Label::Empty, |ui, _, _| ui.allocate_response(egui::Vec2::ZERO, egui::Sense::hover()))
            .opens_with(FieldValue::Json(value))
            .visible_when("__hidden", true)
    };
    let mut out = vec![given("paths", json!(paths)), given("useOpenDocuments", json!(false)), given(ALIGN, json!(align))];
    if let Some(exposures) = exposures {
        out.push(given("exposures", json!(exposures)));
    }
    out.extend(rows.into_iter().filter(|row| !matches!(row.key.as_str(), "paths" | "useOpenDocuments" | ALIGN | "exposures")));
    out
}

/// The files as the list's item source: a file's path is its key.
struct Rows<'a> {
    paths: &'a [std::path::PathBuf],
    names: Vec<String>,
}

impl<'a> Rows<'a> {
    fn new(paths: &'a [std::path::PathBuf]) -> Self {
        Rows { paths, names: paths.iter().map(|path| file_name(path)).collect() }
    }
}

impl DisplayOrder<std::path::PathBuf> for Rows<'_> {
    fn len(&self) -> usize {
        self.paths.len()
    }

    fn key(&self, at: usize) -> std::path::PathBuf {
        self.paths.get(at).cloned().unwrap_or_default()
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.names.get(at).map(|name| Cow::Borrowed(name.as_str()))
    }
}

impl ItemSource<std::path::PathBuf> for Rows<'_> {}

/// A file's name without its folder.
fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.to_string_lossy(), |name| name.to_string_lossy()).into_owned()
}

#[cfg(test)]
#[path = "hdr_sources_dialog_tests.rs"]
mod hdr_sources_dialog_tests;
