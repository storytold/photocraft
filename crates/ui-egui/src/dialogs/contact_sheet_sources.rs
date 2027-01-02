//! The sources of File › Automate › Contact Sheet II… (#13686), as in the reference application: Use (Files, Folder
//! and, while a document is open, Open Documents), and for Files the list of the images by name with Browse…, Remove,
//! Add Open Files and Sort By Name beside it. Open Documents shows only how many there are.
//!
//! The list holds file paths and open documents, saved or not, in list order. A document is listed by its id with the
//! name it had when it was added; OK sends it as `{"documentId": id}`, which the command reads when it runs. The list
//! is the dialog's own and is not kept between opens.

use std::borrow::Cow;
use std::path::Path;

use craft::behavior::{DisplayOrder, ItemSource, Selection};
use craft::host::{PickRequest, Picked};
use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Pad, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing, clicked};
use craft::ui::dialog::DialogId;
use craft::ui::display::Text;
use craft::ui::layout_components::Stack;
use craft::ui::list::{List, ListRow};
use craft::ui::patterns::form_dialogs::{CustomContext, DialogFields, FieldValue, HostedParamDialog, Param, ParamKind};
use craft::ui::runtime::env::Label;
use craft::ui::style::SurfaceKind;
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// `"folder"`, `"files"` or `"openDocuments"`: the Use list. Not a command param.
pub(crate) const USE: &str = "source";
/// The list of Use: Files. Not a command param: OK sends it as the command's `input`.
pub(crate) const FILES: &str = "files";
/// The position of the selected row, from 0; -1 for none. Not a command param.
pub(crate) const SELECTED: &str = "files.selected";
/// The row of Use: Open Documents. Not a command param: it holds the documents open when the dialog opened, which OK
/// compares with the documents open then and which name a listed document that was closed since.
pub(crate) const COUNT: &str = "source.count";

/// The rows shown for Use: Folder only, which Load… fills whatever Use shows.
pub(crate) const FOLDER_ROWS: [&str; 3] = ["input", "includeSubfolders", "groupByFolder"];

/// The alert for OK with Use: Files and nothing listed (our own words: not measured in the reference).
pub(crate) const NO_FILES_ALERT: &str = "Add files to the list";

pub(crate) const BROWSE: &str = "contactSheet.browse";
pub(crate) const ADD_OPEN: &str = "contactSheet.addOpenFiles";

/// The list shows this many rows, then scrolls.
const LIST_ROWS: u16 = 6;

/// An open document as the dialog names it: its id and its name.
pub(crate) type OpenDocument = (String, String);

/// The open documents in tab order, saved or not.
pub(crate) fn open_documents(app: &PhotocraftApp) -> Vec<OpenDocument> {
    app.session.documents().iter().map(|d| (d.doc.id.0.to_string(), d.doc.name.clone())).collect()
}

/// One row of the list.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Source {
    File(String),
    Document { id: String, name: String },
}

impl Source {
    /// A stored list entry: a path, or `{"documentId": id, "name": name}`.
    fn of_field(value: &FieldValue) -> Option<Source> {
        match value {
            FieldValue::Text(path) => Some(Source::File(path.clone())),
            FieldValue::Json(entry) => Source::of_json(entry),
            _ => None,
        }
    }

    /// A list entry as JSON: a path, or `{"documentId": id}` with the id (a whole number) as a string or a number and
    /// an optional `"name"`.
    fn of_json(entry: &Value) -> Option<Source> {
        if let Some(path) = entry.as_str() {
            return Some(Source::File(path.to_owned()));
        }
        let id = entry.get("documentId")?;
        // One spelling per document ("007" is 7), so a document is listed once however its id was written.
        let id = id.as_u64().or_else(|| id.as_str().and_then(|id| id.parse().ok()))?.to_string();
        let name = entry.get("name").and_then(Value::as_str).unwrap_or_default().to_owned();
        Some(Source::Document { id, name })
    }

    fn to_field(&self) -> FieldValue {
        match self {
            Source::File(path) => FieldValue::Text(path.clone()),
            Source::Document { id, name } => FieldValue::Json(json!({"documentId": id, "name": name})),
        }
    }

    /// The entry of the command's `input`.
    fn to_param(&self) -> Value {
        match self {
            Source::File(path) => json!(path),
            Source::Document { id, .. } => json!({"documentId": id}),
        }
    }

    /// Whether `other` is the same file or the same document, whatever name it was added under.
    fn same(&self, other: &Source) -> bool {
        match (self, other) {
            (Source::File(a), Source::File(b)) => a == b,
            (Source::Document { id: a, .. }, Source::Document { id: b, .. }) => a == b,
            _ => false,
        }
    }

    /// The name the row shows: the file's name without its folder, or the document's name. A document set by
    /// automation without a name takes the one it had when the dialog opened (`open`), else its id.
    fn shown(&self, open: &[OpenDocument]) -> String {
        match self {
            Source::File(path) => file_name(Path::new(path)),
            Source::Document { name, .. } if !name.is_empty() => name.clone(),
            Source::Document { id, .. } => open.iter().find(|(open_id, _)| open_id == id).map_or_else(|| id.clone(), |(_, name)| name.clone()),
        }
    }
}

/// The Use list: Files, Folder and, with a document open, Open Documents, as measured. It opens on Folder every time:
/// the list of Files is not kept, and the documents open now may be gone at the next open.
pub(crate) fn use_row(any_open: bool) -> Param {
    let mut options = vec![("files".to_owned(), Label::from(tl!("Files"))), ("folder".to_owned(), Label::from(tl!("Folder")))];
    if any_open {
        options.push(("openDocuments".to_owned(), Label::from(tl!("Open Documents"))));
    }
    Param::new(USE, tl!("Use:"), ParamKind::choice(options, Some("folder".into())))
        .tooltip(tl!("Select whether to use files or a folder of images"))
        .not_remembered()
}

/// The list of Use: Files with its buttons. `open` are the documents open when the dialog opened: none greys Add Open
/// Files.
pub(crate) fn files_row(open: Vec<OpenDocument>) -> Param {
    Param::custom(FILES, Label::Empty, move |ui, fields, cx| draw(ui, fields, cx, &open))
        .companions([SELECTED])
        .opens_with(FieldValue::List(Vec::new()))
        .on_set(set)
        .visible_when(USE, "files")
        .full_width()
}

/// The row of Use: Open Documents: "N files selected", N the open documents.
pub(crate) fn count_row(open: Vec<OpenDocument>) -> Param {
    let held = FieldValue::List(open.iter().map(|(id, name)| Source::Document { id: id.clone(), name: name.clone() }.to_field()).collect());
    let count = open.len();
    Param::custom(COUNT, Label::Empty, move |ui, _, _| {
        let text = crate::i18n::trn(crate::i18n::current(), count as u64, "{n} file selected", "{n} files selected");
        Stack::new()
            .show(ui, |ui, _| {
                Text::new(text.clone()).show(ui);
            })
            .output
    })
    .opens_with(held)
    .visible_when(USE, "openDocuments")
    .full_width()
}

/// The documents open when the dialog opened, as its count row holds them.
pub(crate) fn opened_with(fields: &DialogFields) -> Option<Vec<OpenDocument>> {
    let held = fields.list(COUNT)?;
    Some(
        held.iter()
            .filter_map(|entry| match Source::of_field(entry) {
                Some(Source::Document { id, name }) => Some((id, name)),
                _ => None,
            })
            .collect(),
    )
}

/// Whether the documents open now are the ones in `shown` (by id, whatever their order): none closed, none opened.
pub(crate) fn same_documents(app: &PhotocraftApp, shown: &[OpenDocument]) -> bool {
    let open = open_documents(app);
    open.len() == shown.len() && open.iter().all(|(id, _)| shown.iter().any(|(shown_id, _)| shown_id == id))
}

/// The listed documents that are no longer open, by the name their row shows: the row takes a name the entry lacks from
/// the documents open when the dialog opened (`fields` hold them in the count row), and so does this.
pub(crate) fn closed(app: &PhotocraftApp, fields: &DialogFields, list: &[Source]) -> Vec<String> {
    let open = open_documents(app);
    let at_opening = opened_with(fields).unwrap_or_default();
    let gone = |source: &&Source| matches!(source, Source::Document { id, .. } if !open.iter().any(|(open_id, _)| open_id == id));
    list.iter().filter(gone).map(|source| source.shown(&at_opening)).collect()
}

/// The listed sources, in list order.
pub(crate) fn listed(fields: &DialogFields) -> Vec<Source> {
    fields.list(FILES).map(|list| list.iter().filter_map(Source::of_field).collect()).unwrap_or_default()
}

fn as_value(list: &[Source]) -> FieldValue {
    FieldValue::List(list.iter().map(Source::to_field).collect())
}

/// Appends the sources not listed yet, in order.
fn append(list: &mut Vec<Source>, sources: impl IntoIterator<Item = Source>) {
    for source in sources {
        if !list.iter().any(|listed| listed.same(&source)) {
            list.push(source);
        }
    }
}

/// The selected row's position, when it is a listed one.
fn selected(fields: &DialogFields, rows: usize) -> Option<usize> {
    fields.int(SELECTED).and_then(|at| usize::try_from(at).ok()).filter(|at| *at < rows)
}

/// The dialog's values as the command takes its sources (`map` holds every field as JSON): Use: Files sends the list
/// as `input`, Use: Open Documents `useOpenDocuments` without an `input`, and Use: Folder (or no Use at all, as a
/// recorded step has none) leaves the folder in `input` as it is. The dialog's own keys go.
pub(crate) fn command_params(map: &mut serde_json::Map<String, Value>) {
    let source = map.remove(USE);
    let files = map.remove(FILES);
    map.remove(SELECTED);
    map.remove(COUNT);
    match source.as_ref().and_then(Value::as_str) {
        Some("files") => {
            let list: Vec<Value> = files
                .as_ref()
                .and_then(Value::as_array)
                .map(|list| list.iter().filter_map(Source::of_json).map(|s| s.to_param()).collect())
                .unwrap_or_default();
            map.insert("input".into(), Value::Array(list));
        }
        Some("openDocuments") => {
            map.remove("input");
            map.insert("useOpenDocuments".into(), json!(true));
        }
        _ => {}
    }
}

/// `ui.dialog.set` on the list: `files` takes a list of paths and `{"documentId": id}` entries (each listed once),
/// `files.selected` the position of a listed row, or -1 for none.
fn set(fields: &mut DialogFields, key: &str, value: Value) -> Result<(), String> {
    if key == FILES {
        let refused = || format!("`{FILES}` takes a list of paths and {{\"documentId\": id}} entries, got {value}");
        let entries: Option<Vec<Source>> = value.as_array().and_then(|list| list.iter().map(Source::of_json).collect());
        let mut list = Vec::new();
        append(&mut list, entries.ok_or_else(refused)?);
        fields.set(SELECTED, -1_i64);
        fields.set(FILES, as_value(&list));
        return Ok(());
    }
    let rows = listed(fields).len();
    match value.as_i64() {
        Some(-1) => fields.set(SELECTED, -1_i64),
        Some(at) if usize::try_from(at).is_ok_and(|at| at < rows) => fields.set(SELECTED, at),
        _ => return Err(format!("`{SELECTED}` takes the position of a listed row from 0, or -1, got {value}")),
    }
    Ok(())
}

/// A button beside the list the user pressed.
#[derive(Clone, Copy, PartialEq)]
enum Pressed {
    Browse,
    Remove,
    AddOpen,
    Sort,
}

fn draw(ui: &mut egui::Ui, fields: &mut DialogFields, cx: &mut CustomContext, open: &[OpenDocument]) -> egui::Response {
    let mut list = listed(fields);
    let names: Vec<String> = list.iter().map(|source| source.shown(open)).collect();
    let was = selected(fields, list.len());
    let mut selection = was.map_or_else(Selection::default, Selection::single);
    let mut pressed = None;
    let shown = Stack::new()
        .fill_width()
        .footer(|ui, _| {
            let button = |ui: &mut egui::Ui, label: &'static str, enabled: bool| {
                clicked(&Button::new(Label::from(label)).enabled(enabled).sizing(Sizing::FillWidth).id_salt(label).show(ui))
            };
            let browse = button(ui, tl!("Browse…"), true);
            let remove = button(ui, tl!("Remove"), was.is_some());
            let add_open = button(ui, tl!("Add Open Files"), !open.is_empty());
            let sort = button(ui, tl!("Sort By Name"), true);
            // The footer is measured in a sizing pass before it is shown: only the shown pass takes the press.
            if ui.is_sizing_pass() {
                return;
            }
            pressed = [(browse, Pressed::Browse), (remove, Pressed::Remove), (add_open, Pressed::AddOpen), (sort, Pressed::Sort)]
                .into_iter()
                .find_map(|(on, p)| on.then_some(p));
        })
        .footer_beside()
        .show(ui, |ui, _| {
            List::<usize>::new(Label::from(tl!("Source Images")))
                .id_salt("contact-sheet-sources")
                .surface(SurfaceKind::Sunken)
                .pad(Pad::Control)
                .max_rows(LIST_ROWS)
                .select(SelectMode::Single)
                .selection(Bind::bound(&mut selection))
                .show_items(ui, &Rows(&names), &mut |at, _| row(list.get(*at), names.get(*at)));
        });
    let now = selection.items.first().copied().filter(|at| *at < list.len());
    match pressed {
        Some(Pressed::Remove) => {
            if let Some(at) = now {
                list.remove(at);
                fields.set(FILES, as_value(&list));
            }
            fields.set(SELECTED, -1_i64);
        }
        Some(Pressed::Sort) => {
            // By the name shown, ascending, whatever its case; rows of the same name keep their order.
            let mut order: Vec<usize> = (0..list.len()).collect();
            order.sort_by_cached_key(|at| names.get(*at).map(|name| name.to_lowercase()).unwrap_or_default());
            let sorted: Vec<Source> = order.into_iter().filter_map(|at| list.get(at).cloned()).collect();
            fields.set(FILES, as_value(&sorted));
            fields.set(SELECTED, -1_i64);
        }
        Some(Pressed::Browse) => cx.request_action(BROWSE),
        Some(Pressed::AddOpen) => cx.request_action(ADD_OPEN),
        None => {
            if now != was {
                fields.set(SELECTED, now.and_then(|at| i64::try_from(at).ok()).unwrap_or(-1));
            }
        }
    }
    shown.output
}

/// Browse… and Add Open Files of dialog `id`, for the dialog's `ParamFamily::footer`.
pub(crate) fn action(app: &mut PhotocraftApp, id: DialogId, action: &str) -> Result<Value, String> {
    match action {
        BROWSE => browse(app, id),
        _ => add_open_files(app, id),
    }
}

/// Changes the list of dialog `id`.
fn edit(app: &mut PhotocraftApp, id: DialogId, change: impl FnOnce(&mut Vec<Source>)) -> Result<(), String> {
    let dialog = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id).ok_or("the dialog was closed")?;
    let mut list = listed(dialog.fields());
    change(&mut list);
    dialog.set_field(FILES, as_value(&list));
    Ok(())
}

/// Browse…: the multi-select Open dialog. The picked files PhotoCraft opens as images are appended in pick order, each
/// once; the others are left out without a message, as measured, and so is a path that is not valid UTF-8 (it could only
/// be listed in a changed form, which the command cannot read). Files a browser picked have no path the command could
/// read again: that is an error, not rows. An answer that comes after the dialog was closed, or closed and opened again
/// (its id repeats at every opening), is dropped.
fn browse(app: &mut PhotocraftApp, id: DialogId) -> Result<Value, String> {
    let Some(serial) = app.framework.dialogs.open_serial(id) else { return Ok(Value::Null) };
    app.ask_file(PickRequest::open_many("contactSheet"), move |app, picked| {
        if app.framework.dialogs.open_serial(id) != Some(serial) {
            return Ok(Value::Null);
        }
        let paths = match picked {
            Picked::Paths(paths) => paths,
            Picked::Contents(_) => return Err(tl!("Files picked in the browser cannot be listed: the sheet needs files with a path.").to_owned()),
            _ => return Ok(Value::Null),
        };
        let images: Vec<String> =
            paths.iter().filter_map(|p| p.to_str().map(str::to_owned)).filter(|p| photocraft_engine::file_cmds::is_openable_image(p)).collect();
        edit(app, id, |list| append(list, images.into_iter().map(Source::File)))?;
        Ok(Value::Null)
    })
    .map(|_| Value::Null)
}

/// Add Open Files: every open document by its name, in tab order, also one never saved or changed since: the sheet
/// takes the document as it is, not its file. The button is enabled by the documents open when the dialog opened, so a
/// press with none open now is an error, not a silent no-op.
fn add_open_files(app: &mut PhotocraftApp, id: DialogId) -> Result<Value, String> {
    let open = open_documents(app);
    if open.is_empty() {
        return Err(tl!("Open a document first").to_owned());
    }
    edit(app, id, |list| append(list, open.into_iter().map(|(id, name)| Source::Document { id, name })))?;
    Ok(Value::Null)
}

/// The names as the list's item source, keyed by position (two rows may show the same name).
struct Rows<'a>(&'a [String]);

impl DisplayOrder<usize> for Rows<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.0.len()).then_some(*key)
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.0.get(at).map(|name| Cow::Borrowed(name.as_str()))
    }
}

impl ItemSource<usize> for Rows<'_> {}

/// A row: the name, and for a file its full path as tooltip.
fn row<'a>(source: Option<&Source>, name: Option<&String>) -> ListRow<'a> {
    let row = ListRow::new(name.cloned().unwrap_or_default());
    match source {
        Some(Source::File(path)) => row.description(path.clone()).tooltip(path.clone()),
        _ => row,
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.to_string_lossy(), |name| name.to_string_lossy()).into_owned()
}
