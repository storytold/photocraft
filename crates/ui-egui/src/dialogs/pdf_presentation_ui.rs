//! File › Automate › PDF Presentation…: a hosted form with the Source Files list (Browse…,
//! Remove, Add Open Files, Sort By Name; drag rows or the stacking keys to reorder) and the output
//! options (encoding, JPEG quality, PDF resolution). OK asks for the .pdf to write and runs the
//! engine command with the list in row order.
//!
//! The list mixes files and open documents: a path row is read back from its file, a document row
//! is the command's `{"document":id}` input and flattens the document's live state at merge time,
//! so unsaved edits and never-saved documents merge as they are on screen instead of silently
//! contributing a stale or missing file.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use craft::behavior::{DisplayOrder, EditEvent, ItemSource, Selection};
use craft::host::{PickRequest, Picked};
use craft::ui::buttons::Button;
use craft::ui::contract::{
    Bind, CollectionEvent, Pad, Props as _, ReorderRule, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing, clicked,
};
use craft::ui::dialog::DialogId;
use craft::ui::layout_components::Stack;
use craft::ui::list::{List, ListRow};
use craft::ui::patterns::form_dialogs::{CustomContext, DialogFields, FieldValue, HostedParamDialog, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::drag::OsFile;
use craft::ui::runtime::env::Label;
use craft::ui::style::SurfaceKind;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params;

/// The command id of PDF Presentation, which is also its dialog's key.
pub const COMMAND: &str = "file.automate.pdfPresentation";

const ENCODINGS: [(&str, &str); 2] = [("jpeg", "JPEG"), ("zip", "ZIP (lossless)")];

/// The list of sources: paths and `{"document":id}` rows, in page order.
const FILES: &str = "files";
/// The selected row's identity (a path, or `document:<id>`). Not a command param.
const SELECTED: &str = "files.selected";

const BROWSE: &str = "pdfPresentation.browse";
const ADD_OPEN: &str = "pdfPresentation.addOpenFiles";

/// The list shows this many rows, then scrolls.
const LIST_ROWS: u16 = 6;

fn opts(list: &[(&'static str, &'static str)]) -> Vec<(String, Label)> {
    list.iter().map(|(id, label)| ((*id).to_owned(), Label::from(tl!(label)))).collect()
}

/// One row of the Source Files list: a file read back from disk, or an open document whose live
/// state flattens into the merge.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// A file path, as Browse…, a drop or automation adds it.
    Path(String),
    /// An open document by its session id, with its name when it was added for the row's text.
    Document(u64, String),
}

impl Source {
    /// The row's identity in the list widget.
    fn key(&self) -> RowKey {
        match self {
            Source::Path(path) => RowKey::Path(PathBuf::from(path)),
            Source::Document(id, _) => RowKey::Document(*id),
        }
    }

    /// What Sort By Name compares: a file's name without its folder, a document's name.
    fn sort_name(&self) -> String {
        match self {
            Source::Path(path) => file_name(Path::new(path)),
            Source::Document(_, name) => name.clone(),
        }
    }

    /// The persisted selection form: the path itself, `document:<id>` for a document.
    fn selected_form(&self) -> String {
        match self {
            Source::Path(path) => path.clone(),
            Source::Document(id, _) => format!("document:{id}"),
        }
    }

    /// The command input entry: a bare path string, or the `{"document":id}` object the engine
    /// reads (the row's display name is the dialog's own and does not go to the command).
    fn input(&self) -> Value {
        match self {
            Source::Path(path) => json!(path),
            Source::Document(id, _) => json!({"document": id}),
        }
    }

    /// A stored list value as a source: a text row is a path, a JSON object with a numeric
    /// `document` is the document row (its `name`, when stored, is the row text).
    fn stored(value: &FieldValue) -> Option<Source> {
        match value {
            FieldValue::Text(path) => Some(Source::Path(path.clone())),
            FieldValue::Json(Value::Object(object)) => {
                let id = object.get("document").and_then(Value::as_u64)?;
                let name = object.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
                Some(Source::Document(id, name))
            }
            _ => None,
        }
    }

    /// The stored form: paths as text, documents as the object with the display name kept for the row.
    fn store(&self) -> FieldValue {
        match self {
            Source::Path(path) => FieldValue::Text(path.clone()),
            Source::Document(id, name) => FieldValue::Json(json!({"document": id, "name": name})),
        }
    }
}

/// The list widget's key of a row: the path, or the document id (distinct paths and documents are
/// distinct rows, so the selection and the keyboard lead follow a row when the list reorders).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum RowKey {
    Path(PathBuf),
    Document(u64),
}

/// The entries of the Source Files list, in row order.
pub fn entries(fields: &DialogFields) -> Vec<Source> {
    let stored = match fields.get(FILES) {
        Some(FieldValue::List(list)) => list.clone(),
        Some(FieldValue::Json(Value::Array(list))) => list.iter().map(|v| FieldValue::Json(v.clone())).collect(),
        _ => Vec::new(),
    };
    stored.iter().filter_map(Source::stored).collect()
}

/// Replaces the list. A selected row the new list does not hold is dropped, so it cannot come
/// back when the same entry is listed again.
fn set_entries(fields: &mut DialogFields, list: &[Source]) {
    if let Some(selected) = fields.text(SELECTED).map(str::to_owned)
        && !selected.is_empty()
        && !list.iter().any(|source| source.selected_form() == selected)
    {
        fields.set(SELECTED, String::new());
    }
    fields.set(FILES, FieldValue::List(list.iter().map(Source::store).collect()));
}

/// Appends the entries not listed yet, in order: a path repeats by its text, a document by id.
fn append(list: &mut Vec<Source>, more: impl IntoIterator<Item = Source>) {
    for source in more {
        let held = list.iter().any(|one| match (one, &source) {
            (Source::Path(a), Source::Path(b)) => a == b,
            (Source::Document(a, _), Source::Document(b, _)) => a == b,
            _ => false,
        });
        if !held {
            list.push(source);
        }
    }
}

/// `ui.dialog.set` on the rows: `files` takes a list of paths and `{"document":id}` entries,
/// `files.selected` a listed row.
fn set(fields: &mut DialogFields, key: &str, value: Value) -> Result<(), String> {
    match key {
        FILES => {
            let Value::Array(items) = value else { return Err(format!("`{FILES}` takes a list of paths and {{\"document\":id}} entries, got {value}")) };
            let mut list = Vec::new();
            for item in items {
                let source = match &item {
                    Value::String(path) => Some(Source::Path(path.clone())),
                    Value::Object(_) => {
                        let id = item.get("document").and_then(Value::as_u64);
                        let name = item.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
                        id.map(|id| Source::Document(id, name))
                    }
                    _ => None,
                };
                let Some(source) = source else { return Err(format!("`{FILES}` takes a list of paths and {{\"document\":id}} entries, got {item}")) };
                append(&mut list, [source]);
            }
            set_entries(fields, &list);
        }
        _ => match value.as_str() {
            Some(selected) if entries(fields).iter().any(|source| source.selected_form() == selected) => fields.set(SELECTED, selected),
            _ => return Err(format!("`{SELECTED}` takes a listed row, got {value}")),
        },
    }
    Ok(())
}

/// Opens PDF Presentation… with an empty Files list.
pub fn open(app: &mut PhotocraftApp) -> DialogId {
    let rows = rows(!app.session.documents().is_empty());
    params::open_param(app, COMMAND, DialogFields::new(), Value::Null, move |fields: &mut DialogFields| {
        let ready = !entries(fields).is_empty();
        ParamDialog::command(COMMAND, Label::from(tl!("PDF Presentation…")), rows.clone()).values(Bind::bound(fields)).ok_enabled(ready)
    })
}

/// The dialog's rows. `any_open` greys Add Open Files when no document is open.
fn rows(any_open: bool) -> Vec<Param> {
    vec![
        Param::custom(FILES, tl!("Source Files"), move |ui, fields, cx| list_row(ui, fields, cx, any_open))
            .full_width()
            .opens_with(FieldValue::List(Vec::new()))
            .companions([SELECTED])
            .on_set(set),
        Param::section(tl!("Output Options")),
        Param::new("encoding", tl!("Encoding"), ParamKind::choice(opts(&ENCODINGS), Some("jpeg".into()))),
        Param::new("quality", tl!("JPEG Quality"), ParamKind::number(Some(0.0), Some(12.0), 10.0, 1.0, 0)),
        Param::new("pdfResolution", tl!("PDF Resolution"), ParamKind::number(Some(1.0), Some(2400.0), 300.0, 1.0, 0)),
    ]
}

/// A button of the list row the user pressed.
#[derive(Clone, Copy, PartialEq)]
enum Pressed {
    Browse,
    Remove,
    AddOpen,
    Sort,
}

/// The list with Browse…, Remove, Add Open Files and Sort By Name beside it. Remove, Sort and the
/// row reorder act here; Browse and Add Open Files need the app and go to [`footer`].
fn list_row(ui: &mut egui::Ui, fields: &mut DialogFields, cx: &mut CustomContext, any_open: bool) -> egui::Response {
    let mut list = entries(fields);
    let keys: Vec<RowKey> = list.iter().map(Source::key).collect();
    let mut selection = fields
        .text(SELECTED)
        .map(str::to_owned)
        .filter(|selected| !selected.is_empty())
        .and_then(|selected| list.iter().find(|source| source.selected_form() == selected).map(Source::key))
        .map_or_else(Selection::default, Selection::single);
    let has_selection = !selection.items.is_empty();
    let row_count = list.len();
    let mut pressed = None;
    let shown = Stack::new()
        .fill_width()
        .footer(|ui, _| {
            let button = |ui: &mut egui::Ui, label: &'static str, enabled: bool| {
                clicked(&Button::new(Label::from(label)).enabled(enabled).sizing(Sizing::FillWidth).id_salt(label).show(ui))
            };
            let browse = button(ui, tl!("Browse…"), true);
            let remove = button(ui, tl!("Remove"), has_selection);
            let add_open = button(ui, tl!("Add Open Files"), any_open);
            let sort = button(ui, tl!("Sort By Name"), row_count > 1);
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
            let events = List::<RowKey>::new(Label::from(tl!("Source Files")))
                .id_salt("pdf-presentation-sources")
                .surface(SurfaceKind::Sunken)
                .pad(Pad::Control)
                .max_rows(LIST_ROWS)
                .select(SelectMode::Single)
                .deletable(true)
                .reorder(ReorderRule::new())
                .selection(Bind::bound(&mut selection))
                .show_items(ui, &Rows::new(&list, &keys), &mut |key, _| row_for(key, &list))
                .events;
            for event in events {
                match event {
                    CollectionEvent::Delete(deleted) => {
                        list.retain(|source| !deleted.contains(&source.key()));
                        selection = Selection::default();
                    }
                    CollectionEvent::Reorder(EditEvent::Set { after, .. } | EditEvent::Commit { after, .. }) => {
                        move_entries(&mut list, &after.keys, after.to);
                    }
                    _ => {}
                }
            }
        })
        .output;
    match pressed {
        Some(Pressed::Remove) => {
            if let Some(key) = selection.items.first() {
                list.retain(|source| source.key() != *key);
            }
            fields.set(SELECTED, String::new());
            set_entries(fields, &list);
        }
        Some(Pressed::Browse) => cx.request_action(BROWSE),
        Some(Pressed::AddOpen) => cx.request_action(ADD_OPEN),
        Some(Pressed::Sort) => {
            list.sort_by_key(|source| source.sort_name().to_lowercase());
            set_entries(fields, &list);
        }
        None => {
            if entries(fields) != list {
                set_entries(fields, &list);
            }
            let selected = selection.items.first().and_then(|key| list.iter().find(|source| source.key() == *key)).map(Source::selected_form);
            match selected {
                Some(form) if fields.text(SELECTED) != Some(form.as_str()) => fields.set(SELECTED, form),
                None if fields.text(SELECTED).is_some_and(|s| !s.is_empty()) => fields.set(SELECTED, String::new()),
                _ => {}
            }
        }
    }
    shown
}

/// Moves the rows of `keys` to `to`, keeping their relative order (the list widget's reorder).
fn move_entries(list: &mut Vec<Source>, keys: &[RowKey], to: usize) {
    let mut places: Vec<usize> = keys.iter().filter_map(|key| list.iter().position(|source| source.key() == *key)).collect();
    places.sort_unstable();
    places.dedup();
    let moved: Vec<Source> = places.iter().map(|&at| list[at].clone()).collect();
    for &at in places.iter().rev() {
        list.remove(at);
    }
    let to = to.min(list.len());
    list.splice(to..to, moved);
}

/// The entries as the list's item source: a row's key is its identity.
struct Rows<'a> {
    list: &'a [Source],
    keys: &'a [RowKey],
}

impl<'a> Rows<'a> {
    fn new(list: &'a [Source], keys: &'a [RowKey]) -> Self {
        Rows { list, keys }
    }
}

impl DisplayOrder<RowKey> for Rows<'_> {
    fn len(&self) -> usize {
        self.keys.len()
    }

    fn key(&self, at: usize) -> RowKey {
        self.keys.get(at).cloned().unwrap_or(RowKey::Document(u64::MAX))
    }

    fn index_of(&self, key: &RowKey) -> Option<usize> {
        self.keys.iter().position(|one| one == key)
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.list.get(at).map(|source| Cow::Owned(source.sort_name()))
    }
}

impl ItemSource<RowKey> for Rows<'_> {}

/// The row's rendering: a file by name with its path beside, a document by name.
fn row_for<'a>(key: &RowKey, list: &[Source]) -> ListRow<'a> {
    let Some(source) = list.iter().find(|source| &source.key() == key) else { return ListRow::new("") };
    match source {
        Source::Path(path) => {
            let name = file_name(Path::new(path));
            ListRow::new(name).description(path.clone()).tooltip(path.clone())
        }
        Source::Document(_, name) => ListRow::new(name.clone()).description(tl!("open document").to_string()),
    }
}

/// A file's name without its folder.
fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.to_string_lossy(), |name| name.to_string_lossy()).into_owned()
}

/// The `ParamFamily::footer` of the dialog: the list row's Browse… and Add Open Files.
pub(crate) fn footer(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId, action: &str) {
    let outcome = match action {
        BROWSE => browse(app, id),
        ADD_OPEN => add_open_files(app, id),
        _ => Ok(()),
    };
    if let Err(error) = outcome {
        crate::notices::error(app, error);
    }
    ctx.request_repaint();
}

/// Applies `change` to the open dialog's list.
fn edit(app: &mut PhotocraftApp, id: DialogId, change: impl FnOnce(&mut Vec<Source>)) -> Result<(), String> {
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) else { return Ok(()) };
    let mut fields = dialog.fields().clone();
    let mut list = entries(&fields);
    change(&mut list);
    set_entries(&mut fields, &list);
    if let Some(value) = fields.get(FILES).cloned() {
        dialog.set_field(FILES, value);
    }
    Ok(())
}

/// Browse…: several files, appended to the list.
fn browse(app: &mut PhotocraftApp, id: DialogId) -> Result<(), String> {
    app.ask_file(PickRequest::open_many("pdf-presentation"), move |app, picked| {
        let paths = match picked {
            Picked::Paths(paths) => paths,
            _ => return Ok(Value::Null),
        };
        edit(app, id, |list| append(list, paths.iter().map(|path| Source::Path(path.to_string_lossy().into_owned()))))?;
        Ok(Value::Null)
    })
    .map(|_| ())
}

/// Add Open Files: every open document joins the list as a document row, in tab order. The merge
/// flattens their live state, so unsaved edits and never-saved documents are no reason to skip one.
fn add_open_files(app: &mut PhotocraftApp, id: DialogId) -> Result<(), String> {
    let documents: Vec<Source> = app.session.documents().iter().map(|st| Source::Document(st.doc.id.0, st.doc.name.clone())).collect();
    edit(app, id, |list| append(list, documents))
}

/// The files list as the command's input array, in row order; `None` while it is empty, which
/// is also when OK stays disabled.
fn inputs(fields: &DialogFields) -> Option<Value> {
    let list: Vec<Value> = entries(fields).iter().map(Source::input).collect();
    (!list.is_empty()).then(|| json!(list))
}

/// OK: ask for the .pdf to write, then merge. Cancelling the picker writes nothing, as the
/// reference application's cancelled save does.
pub(crate) fn run(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let Some(input) = inputs(&result.fields) else {
        app.ui.status = tl!("Add the files to merge").to_string();
        app.ui.status_error = true;
        return;
    };
    // A document row names a live document: one closed while the dialog was open cannot merge,
    // and the row's name says which.
    for source in entries(&result.fields) {
        if let Source::Document(id, name) = source
            && !app.session.documents().iter().any(|st| st.doc.id.0 == id)
        {
            crate::notices::error(app, crate::i18n::fmt(tl!("{name} is no longer open"), &[("name", &name)]));
            return;
        }
    }
    let encoding = result.fields.text("encoding").unwrap_or("jpeg").to_string();
    let quality = result.fields.number("quality").unwrap_or(10.0);
    let pdf_resolution = result.fields.number("pdfResolution").unwrap_or(300.0);
    // The picker offers only PDF: the command writes PDF bytes whatever the name says. The
    // extension check stays because some pickers accept a typed extension outside their filters.
    let outcome = app.pick_save_only("presentation.pdf", "pdf", move |app, path| {
        let is_pdf = std::path::Path::new(&path).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"));
        if !is_pdf {
            return Err(tl!("PDF Presentation writes a PDF: choose a name ending in .pdf").to_string());
        }
        let r = app.run(COMMAND, json!({"input": input, "path": path, "encoding": encoding, "quality": quality, "pdfResolution": pdf_resolution}));
        if let Ok(v) = &r {
            crate::notices::io_result_warnings(app, v, tl!("PDF saved"));
        }
        app.sync_views();
        r
    });
    if let Err(error) = outcome
        && error != crate::file_dialog::CANCELLED
    {
        crate::notices::error(app, error);
    }
}

/// Whether the dialog is open: the window's drop target asks every pass, as a drop while it is
/// belongs in the Source Files list — and only a target that knows opts into taking files under
/// the dialog's modal layer.
pub(crate) fn is_open(app: &PhotocraftApp) -> bool {
    app.framework.dialogs.open_dialogs().iter().any(|d| d.key.as_deref() == Some(COMMAND))
}

/// Files dropped on the window while PDF Presentation is open join its Source Files list
/// instead of opening or placing, as a drop on the dialog means: the dialog is what the files
/// are for. Reads the list, appends the paths it does not hold yet and writes it back; folders
/// are skipped with a status note, as Browse does not take them either. Answers whether the
/// dialog was open and took the drop.
pub(crate) fn feed_dropped(app: &mut PhotocraftApp, ctx: &egui::Context, files: &[OsFile]) -> bool {
    let Some(open) = app.framework.dialogs.open_dialogs().into_iter().find(|d| d.key.as_deref() == Some(COMMAND)) else {
        return false;
    };
    let mut merged = app.framework.dialogs.get_by_id::<HostedParamDialog>(open.id).map(|dialog| entries(dialog.fields())).unwrap_or_default();
    let mut folders = 0usize;
    let mut unreadable_names = 0usize;
    let mut accepted: Vec<String> = Vec::new();
    for file in files {
        let Some(path) = file.path.as_deref().filter(|path| path.is_absolute()) else { continue };
        if crate::file_open::folder_error(path).is_some() {
            folders += 1;
            continue;
        }
        // A lossy copy would name another file than the one dropped (#6601), so the merge would
        // fail on — or worse, read — the wrong path: refuse the name as Open does.
        let Ok(path) = crate::file_open::path_text(path, false) else {
            unreadable_names += 1;
            continue;
        };
        accepted.push(path);
    }
    // Files dropped together join in name order, as a drop of pages opens in name order
    // (#12806): the OS's own order is not the arrangement the user meant.
    accepted.sort_by(|a, b| crate::file_open::natural_cmp(&file_name(std::path::Path::new(a)), &file_name(std::path::Path::new(b))));
    append(&mut merged, accepted.into_iter().map(Source::Path));
    if folders > 0 || unreadable_names > 0 {
        app.ui.status = match (folders, unreadable_names) {
            (0, _) => tl!("Files skipped: their names are not valid Unicode").to_string(),
            (_, 0) => tl!("Folders skipped: drop the files inside them instead").to_string(),
            (_, _) => tl!("Folders and files with non-Unicode names skipped").to_string(),
        };
        app.ui.status_error = true;
    }
    let value = json!(merged.iter().map(Source::input_for_write).collect::<Vec<_>>());
    if let Err(error) = app.framework.dialogs.set_json_field(ctx, open.id, "files", value) {
        log::warn!("PDF Presentation: dropped files did not reach the list: {error}");
    }
    true
}

impl Source {
    /// The form `ui.dialog.set` writes: paths as strings, documents as their object, name kept.
    fn input_for_write(&self) -> Value {
        match self {
            Source::Path(path) => json!(path),
            Source::Document(id, name) => json!({"document": id, "name": name}),
        }
    }
}

#[cfg(test)]
#[path = "pdf_presentation_ui/tests.rs"]
mod tests;
