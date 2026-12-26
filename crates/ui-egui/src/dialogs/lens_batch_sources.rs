//! The Source Files group of File › Automate › Lens Correction… (#13979), as in the reference application: the text
//! "Choose files for batch lens correction.", Use (Files or Folder), the list of the files by name and Browse…, Remove
//! and Add Open Files beside it.
//!
//! The list is the command's `input` in both modes: the full paths, in list order, so OK sends what is listed. Use only
//! says what Browse… picks: files to append, or a folder whose images replace the list.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use craft::behavior::{DisplayOrder, ItemSource, Selection};
use craft::host::{PickRequest, Picked};
use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Entry, Pad, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing, clicked};
use craft::ui::dialog::DialogId;
use craft::ui::display::Text;
use craft::ui::form::Field;
use craft::ui::layout_components::Stack;
use craft::ui::list::{List, ListRow};
use craft::ui::patterns::form_dialogs::{CustomContext, DialogFields, FieldValue, HostedParamDialog, Param};
use craft::ui::pickers::Select;
use craft::ui::runtime::env::Label;
use craft::ui::style::SurfaceKind;
use serde_json::Value;

use crate::PhotocraftApp;

/// The key of the list, the command's `input`.
pub(crate) const INPUT: &str = "input";
/// `"files"` or `"folder"`: what Browse… picks. Not a command param.
pub(crate) const USE: &str = "input.use";
/// The selected row's path. Not a command param.
pub(crate) const SELECTED: &str = "input.selected";

/// The reference application's alert for an open document Add Open Files leaves out.
pub(crate) const UNSAVED: &str = "Documents must be saved before they can be corrected";

const BROWSE: &str = "lensBatch.browse";
const ADD_OPEN: &str = "lensBatch.addOpenFiles";

/// The list shows this many rows, then scrolls.
const LIST_ROWS: u16 = 6;

/// The group's row. `any_open` greys Add Open Files when no document is open.
pub(crate) fn row(any_open: bool) -> Param {
    Param::custom(INPUT, Label::Empty, move |ui, fields, cx| draw(ui, fields, cx, any_open))
        .companions([USE, SELECTED])
        .opens_with(FieldValue::List(Vec::new()))
        .on_set(set)
        .full_width()
}

/// The listed paths, in list order.
pub(crate) fn listed(fields: &DialogFields) -> Vec<String> {
    let Some(list) = fields.list(INPUT) else { return Vec::new() };
    list.iter()
        .filter_map(|v| match v {
            FieldValue::Text(path) => Some(path.clone()),
            _ => None,
        })
        .collect()
}

fn as_value(list: Vec<String>) -> FieldValue {
    FieldValue::List(list.into_iter().map(FieldValue::Text).collect())
}

/// Replaces the list. A selected path the new list does not hold is dropped, so it cannot come back as the selection
/// when the same path is listed again.
fn set_list(fields: &mut DialogFields, list: Vec<String>) {
    if stale_selection(fields, &list) {
        fields.set(SELECTED, String::new());
    }
    fields.set(INPUT, as_value(list));
}

/// Whether the selected path is one `list` does not hold.
fn stale_selection(fields: &DialogFields, list: &[String]) -> bool {
    fields.text(SELECTED).is_some_and(|selected| !selected.is_empty() && !list.iter().any(|path| path == selected))
}

/// `paths` without repeats, in order: the list holds each path once, as Browse… and Add Open Files keep it.
fn distinct(paths: Vec<String>) -> Vec<String> {
    let mut list = Vec::with_capacity(paths.len());
    append(&mut list, paths);
    list
}

/// Appends the paths not listed yet, in order.
fn append(list: &mut Vec<String>, paths: impl IntoIterator<Item = String>) {
    for path in paths {
        if !list.contains(&path) {
            list.push(path);
        }
    }
}

fn folder_mode(fields: &DialogFields) -> bool {
    fields.text(USE) == Some("folder")
}

/// `ui.dialog.set` on the group: `input` takes a list of paths (a path given twice is listed once), `input.use`
/// `"files"` or `"folder"`, `input.selected` a listed path.
fn set(fields: &mut DialogFields, key: &str, value: Value) -> Result<(), String> {
    match key {
        INPUT => {
            let paths: Option<Vec<String>> = value.as_array().and_then(|list| list.iter().map(|v| v.as_str().map(str::to_owned)).collect());
            set_list(fields, distinct(paths.ok_or_else(|| format!("`{INPUT}` takes a list of paths, got {value}"))?));
        }
        USE => match value.as_str() {
            Some(mode @ ("files" | "folder")) => fields.set(USE, mode),
            _ => return Err(format!("`{USE}` takes \"files\" or \"folder\", got {value}")),
        },
        _ => match value.as_str() {
            Some(path) if listed(fields).iter().any(|p| p == path) => fields.set(SELECTED, path),
            _ => return Err(format!("`{SELECTED}` takes a listed path, got {value}")),
        },
    }
    Ok(())
}

/// A button of the group the user pressed.
#[derive(Clone, Copy, PartialEq)]
enum Pressed {
    Browse,
    Remove,
    AddOpen,
}

fn draw(ui: &mut egui::Ui, fields: &mut DialogFields, cx: &mut CustomContext, any_open: bool) -> egui::Response {
    let list = listed(fields);
    let paths: Vec<PathBuf> = list.iter().map(PathBuf::from).collect();
    let mode = if folder_mode(fields) { "folder" } else { "files" }.to_owned();
    let mut selection = fields.text(SELECTED).map(PathBuf::from).filter(|path| paths.contains(path)).map_or_else(Selection::default, Selection::single);
    let has_selection = !selection.items.is_empty();
    let (mut picked_mode, mut pressed) = (None, None);
    let modes = [Entry::new("files".to_owned(), Label::from(tl!("Files"))), Entry::new("folder".to_owned(), Label::from(tl!("Folder")))];
    let use_label = Label::from(tl!("Use:"));
    let shown = Stack::new()
        .fill_width()
        .header(|ui, _| {
            Text::new(Label::from(tl!("Choose files for batch lens correction."))).show(ui);
            Field::new(use_label.clone()).id_salt("lens-batch-use").show(ui, |ui, _| {
                picked_mode = Select::new(use_label.clone(), Bind::given(mode.clone()), &modes).id_salt("lens-batch-use").show(ui).value().cloned();
            });
        })
        .footer(|ui, _| {
            let button = |ui: &mut egui::Ui, label: &'static str, enabled: bool| {
                clicked(&Button::new(Label::from(label)).enabled(enabled).sizing(Sizing::FillWidth).id_salt(label).show(ui))
            };
            let browse = button(ui, tl!("Browse…"), true);
            let remove = button(ui, tl!("Remove"), has_selection);
            let add_open = button(ui, tl!("Add Open Files"), any_open);
            // The footer is measured in a sizing pass before it is shown: only the shown pass takes the press.
            if ui.is_sizing_pass() {
                return;
            }
            pressed = [(browse, Pressed::Browse), (remove, Pressed::Remove), (add_open, Pressed::AddOpen)].into_iter().find_map(|(on, p)| on.then_some(p));
        })
        .footer_beside()
        .show(ui, |ui, _| {
            List::<PathBuf>::new(Label::from(tl!("Source Files")))
                .id_salt("lens-batch-sources")
                .surface(SurfaceKind::Sunken)
                .pad(Pad::Control)
                .max_rows(LIST_ROWS)
                .select(SelectMode::Single)
                .selection(Bind::bound(&mut selection))
                .show_items(ui, &Rows::new(&paths), &mut |path, _| file_row(path));
        });
    if let Some(mode) = picked_mode {
        fields.set(USE, mode);
    }
    let selected = selection.items.first().map(|path| path.to_string_lossy().into_owned());
    match pressed {
        Some(Pressed::Remove) => {
            if let Some(path) = &selected {
                set_list(fields, list.into_iter().filter(|p| p != path).collect());
            }
            fields.set(SELECTED, String::new());
        }
        Some(Pressed::Browse) => cx.request_action(BROWSE),
        Some(Pressed::AddOpen) => cx.request_action(ADD_OPEN),
        None => {
            if let Some(path) = selected
                && fields.text(SELECTED) != Some(path.as_str())
            {
                fields.set(SELECTED, path);
            }
        }
    }
    shown.output
}

/// The `ParamFamily::footer` of the dialog: the group's Browse… and Add Open Files.
pub(crate) fn action(app: &mut PhotocraftApp, _ctx: &egui::Context, id: DialogId, action: &str) {
    let outcome = match action {
        BROWSE => browse(app, id),
        ADD_OPEN => add_open_files(app, id),
        _ => Ok(()),
    };
    if let Err(e) = outcome
        && e != crate::file_dialog::CANCELLED
    {
        crate::dialogs::alerts::report_error(app, e);
    }
}

/// Changes the list of dialog `id`.
fn edit(app: &mut PhotocraftApp, id: DialogId, change: impl FnOnce(&mut Vec<String>)) -> Result<(), String> {
    let dialog = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id).ok_or("the dialog was closed")?;
    let mut list = listed(dialog.fields());
    change(&mut list);
    if stale_selection(dialog.fields(), &list) {
        dialog.set_field(SELECTED, FieldValue::Text(String::new()));
    }
    dialog.set_field(INPUT, as_value(list));
    Ok(())
}

/// Browse…: in Files mode the multi-select Open dialog, whose files are appended; in Folder mode the folder picker,
/// whose images (the files the batch reads from a folder, by name, without sub-folders) replace the list. An answer
/// that comes after the dialog was closed, or closed and opened again (its id repeats at every opening), is dropped.
fn browse(app: &mut PhotocraftApp, id: DialogId) -> Result<(), String> {
    let Some(serial) = app.framework.dialogs.open_serial(id) else { return Ok(()) };
    let folder = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some_and(|d| folder_mode(d.fields()));
    let paths = |picked: &Picked| picked.paths().iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>();
    let same_opening = move |app: &PhotocraftApp| app.framework.dialogs.open_serial(id) == Some(serial);
    let asked = if folder {
        app.ask_file(PickRequest::folder("lensBatch").title(tl!("Select folder")), move |app, picked| {
            if !same_opening(app) {
                return Ok(Value::Null);
            }
            let dir = paths(&picked).into_iter().next().ok_or(crate::file_dialog::UNEXPECTED)?;
            let images = photocraft_engine::file_cmds::list_images(&dir).map_err(|e| e.to_string())?;
            edit(app, id, |list| *list = images)?;
            Ok(Value::Null)
        })
    } else {
        app.ask_file(PickRequest::open_many("lensBatch"), move |app, picked| {
            if !same_opening(app) {
                return Ok(Value::Null);
            }
            edit(app, id, |list| append(list, paths(&picked)))?;
            Ok(Value::Null)
        })
    };
    asked.map(|_| ())
}

/// Add Open Files: the open documents saved to a file and unchanged since, in tab order. A modified or never-saved one
/// has nothing on disk to correct: it is left out with the reference application's alert.
fn add_open_files(app: &mut PhotocraftApp, id: DialogId) -> Result<(), String> {
    let docs = app.session.documents();
    let saved: Vec<String> = docs.iter().filter(|d| !d.is_dirty()).filter_map(|d| d.path.clone()).collect();
    let skipped = saved.len() < docs.len();
    edit(app, id, |list| append(list, saved))?;
    if skipped {
        crate::dialogs::alerts::alert(app, tl!(UNSAVED));
    }
    Ok(())
}

/// The paths as the list's item source, keyed by path (the listed paths are distinct).
struct Rows<'a> {
    paths: &'a [PathBuf],
    names: Vec<String>,
}

impl<'a> Rows<'a> {
    fn new(paths: &'a [PathBuf]) -> Self {
        Rows { paths, names: paths.iter().map(|path| file_name(path)).collect() }
    }
}

impl DisplayOrder<PathBuf> for Rows<'_> {
    fn len(&self) -> usize {
        self.paths.len()
    }

    fn key(&self, at: usize) -> PathBuf {
        self.paths.get(at).cloned().unwrap_or_default()
    }

    fn index_of(&self, key: &PathBuf) -> Option<usize> {
        self.paths.iter().position(|path| path == key)
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.names.get(at).map(|name| Cow::Borrowed(name.as_str()))
    }
}

impl ItemSource<PathBuf> for Rows<'_> {}

/// A file's row: its name, with the full path as tooltip.
fn file_row<'a>(path: &Path) -> ListRow<'a> {
    let full = path.to_string_lossy().into_owned();
    ListRow::new(file_name(path)).description(full.clone()).tooltip(full)
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.to_string_lossy(), |name| name.to_string_lossy()).into_owned()
}
