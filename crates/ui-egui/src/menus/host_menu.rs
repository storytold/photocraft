//! The host menu (`--host-menu <file>`, `PHOTOCRAFT_HOST_MENU`): one more menu, after Window, whose rows belong to the
//! program that started PhotoCraft (a launcher, a pipeline's integration, a script). Choosing a row runs nothing in
//! PhotoCraft: the choice is queued under a sequence number, and that program collects the queue over the control
//! channel (`host.events`; docs/control-protocol.md › Host menu).
//!
//! Titles and labels are the host's text, shown as given and never translated. The rows carry the command ids
//! `host.menu.<item id>` ([`PREFIX`]); like most other rows they are greyed, and their clicks refused, while a modal
//! dialog or a full-window workspace is open or a crop is pending (`menus::menu_gate`). They are not engine commands,
//! so Edit › Keyboard Shortcuts and Edit › Menus do not list them.

use std::collections::{HashSet, VecDeque};

use craft::menu::{MenuBar, MenuRole, Row, from_items};
use craft::ui::runtime::access::{Politeness, announce};
use photocraft_engine::error::AutomationErrorCode;
use photocraft_engine::{EngineError, Result as EngineResult};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::i18n::fmt;

/// The command id of a host menu row: this prefix, then the item's id.
pub const PREFIX: &str = "host.menu.";

/// The longest title, in characters.
pub const MAX_TITLE_CHARS: usize = 32;
/// The most entries a menu file lists, separators counted.
pub const MAX_ENTRIES: usize = 64;
/// The longest item id, in characters.
pub const MAX_ID_CHARS: usize = 64;
/// The longest label, in characters.
pub const MAX_LABEL_CHARS: usize = 80;
/// The choices kept for the host: one more drops the oldest.
pub const MAX_PENDING_CLICKS: usize = 64;

/// The label that marks a separator row, so no item may have it.
const SEPARATOR_LABEL: &str = "---";

/// One entry of the menu, in the file's order. A separator stands only between two items ([`HostMenu::parse`]).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Entry {
    Item { id: String, label: String },
    Separator,
}

/// A host menu that passed every rule of [`HostMenu::parse`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostMenu {
    title: String,
    entries: Vec<Entry>,
}

/// Why a menu file is not a host menu. Items are numbered from 0, as the file's `items` list is, separators counted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostMenuError {
    /// Not JSON; the parser's own message.
    Json(String),
    NotAnObject,
    NoTitle,
    /// The title is empty, too long or has a control character.
    Title,
    /// The title is already in the menu bar: one of PhotoCraft's own menus, or the application menu.
    TitleTaken(String),
    NoItems,
    /// No entries, or more than [`MAX_ENTRIES`].
    ItemCount,
    OnlySeparators,
    ItemNotAnObject(usize),
    ItemNoId(usize),
    /// The id is empty, too long or has a character outside `A-Z a-z 0-9 . _ -`.
    ItemId(usize),
    ItemNoLabel(usize),
    /// The label is empty, too long, has a control character or is the separator's `---`.
    ItemLabel(usize),
    /// A second item with the id of an earlier one.
    DuplicateId(usize, String),
}

impl HostMenuError {
    /// The reason in the interface language: the clause the notice of a launch fills into its sentence about the file.
    pub fn message(&self) -> String {
        let item = |template: &str, index: &usize| fmt(template, &[("index", &index.to_string())]);
        match self {
            Self::Json(error) => fmt(tl!("the host menu file is not JSON: {error}"), &[("error", error)]),
            Self::NotAnObject => tl!("the host menu must be a JSON object").to_owned(),
            Self::NoTitle => tl!("the host menu needs a `title` string").to_owned(),
            Self::Title => fmt(tl!("the host menu `title` must be 1 to {max} printable characters"), &[("max", &MAX_TITLE_CHARS.to_string())]),
            Self::TitleTaken(title) => fmt(tl!("the host menu `title` \"{title}\" is already a PhotoCraft menu"), &[("title", title)]),
            Self::NoItems => tl!("the host menu needs an `items` list").to_owned(),
            Self::ItemCount => fmt(tl!("the host menu needs 1 to {max} `items`"), &[("max", &MAX_ENTRIES.to_string())]),
            Self::OnlySeparators => tl!("the host menu has only separators").to_owned(),
            Self::ItemNotAnObject(index) => item(tl!("host menu item {index} must be an object"), index),
            Self::ItemNoId(index) => item(tl!("host menu item {index} needs an `id` string"), index),
            Self::ItemId(index) => fmt(
                tl!("host menu item {index}: `id` must be 1 to {max} of A-Z a-z 0-9 . _ -"),
                &[("index", &index.to_string()), ("max", &MAX_ID_CHARS.to_string())],
            ),
            Self::ItemNoLabel(index) => item(tl!("host menu item {index} needs a `label` string"), index),
            Self::ItemLabel(index) => fmt(
                tl!("host menu item {index}: `label` must be 1 to {max} printable characters"),
                &[("index", &index.to_string()), ("max", &MAX_LABEL_CHARS.to_string())],
            ),
            Self::DuplicateId(index, id) => fmt(tl!("host menu item {index}: the id \"{id}\" is used twice"), &[("index", &index.to_string()), ("id", id)]),
        }
    }
}

/// Whether `text`, already trimmed, can be a title or a label of at most `max` characters: not empty, and nothing a
/// menu cannot show on its one line (a tab, a line break or another control character).
fn shows(text: &str, max: usize) -> bool {
    !text.is_empty() && text.chars().count() <= max && !text.chars().any(char::is_control)
}

/// Whether `id` can name an item: it becomes the end of a command id, so only `A-Z a-z 0-9 . _ -`, as written.
fn names_an_item(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_ID_CHARS && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// Whether the bar already has a menu that reads `title`, whatever the case: one of PhotoCraft's own by its English
/// title (rows are filed under it, so a second File would join PhotoCraft's), the same menu as the interface language
/// shows it now, or the application menu, which carries the app's name.
fn taken(title: &str) -> bool {
    let lang = crate::i18n::current();
    let title = title.to_lowercase();
    let reads = |own: &str| own.to_lowercase() == title;
    reads(crate::native_menu::APP_NAME) || super::TOP_MENUS.iter().any(|&own| reads(own) || reads(crate::i18n::tr(lang, own)))
}

impl HostMenu {
    /// Reads a menu file's text: `{"title": "Pipeline", "items": [{"id": "files", "label": "Files…"},
    /// {"separator": true}, …]}`. The title and the labels lose the spaces around them; keys it does not know are
    /// ignored. The first rule the file breaks is the error. The title is compared with PhotoCraft's own titles in the
    /// language the interface is drawn in when this is called ([`crate::i18n::current`]).
    ///
    /// A separator is kept only between two items: one before the first item, after the last, or right after another
    /// separator is left out here, as a menu draws none there (`craft::menu::tidy`). The rows `ui.menu.list` lists
    /// and the rows the menu draws come from this one list, so they are the same.
    pub fn parse(json: &[u8]) -> Result<HostMenu, HostMenuError> {
        let value: Value = serde_json::from_slice(json).map_err(|error| HostMenuError::Json(error.to_string()))?;
        let menu = value.as_object().ok_or(HostMenuError::NotAnObject)?;
        let title = menu.get("title").and_then(Value::as_str).ok_or(HostMenuError::NoTitle)?.trim();
        if !shows(title, MAX_TITLE_CHARS) {
            return Err(HostMenuError::Title);
        }
        if taken(title) {
            return Err(HostMenuError::TitleTaken(title.to_owned()));
        }
        let items = menu.get("items").and_then(Value::as_array).ok_or(HostMenuError::NoItems)?;
        if items.is_empty() || items.len() > MAX_ENTRIES {
            return Err(HostMenuError::ItemCount);
        }
        let mut entries: Vec<Entry> = Vec::with_capacity(items.len());
        let mut ids = HashSet::new();
        for (index, item) in items.iter().enumerate() {
            let item = item.as_object().ok_or(HostMenuError::ItemNotAnObject(index))?;
            if item.get("separator") == Some(&Value::Bool(true)) {
                if matches!(entries.last(), Some(Entry::Item { .. })) {
                    entries.push(Entry::Separator);
                }
                continue;
            }
            let id = item.get("id").and_then(Value::as_str).ok_or(HostMenuError::ItemNoId(index))?;
            if !names_an_item(id) {
                return Err(HostMenuError::ItemId(index));
            }
            let label = item.get("label").and_then(Value::as_str).ok_or(HostMenuError::ItemNoLabel(index))?.trim();
            if !shows(label, MAX_LABEL_CHARS) || label == SEPARATOR_LABEL {
                return Err(HostMenuError::ItemLabel(index));
            }
            if !ids.insert(id) {
                return Err(HostMenuError::DuplicateId(index, id.to_owned()));
            }
            entries.push(Entry::Item { id: id.to_owned(), label: label.to_owned() });
        }
        if ids.is_empty() {
            return Err(HostMenuError::OnlySeparators);
        }
        if matches!(entries.last(), Some(Entry::Separator)) {
            entries.pop();
        }
        Ok(HostMenu { title: title.to_owned(), entries })
    }

    /// The menu's title in the bar.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// The items as `(id, label)`, top to bottom, separators left out.
    pub fn items(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries.iter().filter_map(|entry| match entry {
            Entry::Item { id, label } => Some((id.as_str(), label.as_str())),
            Entry::Separator => None,
        })
    }

    /// The menu's rows as the model lists them, each under the title.
    fn rows(&self, app: &PhotocraftApp) -> Vec<Row> {
        let path = [self.title.as_str()];
        self.entries
            .iter()
            .map(|entry| match entry {
                Entry::Separator => Row::separator(&path),
                Entry::Item { id, label } => {
                    let command = format!("{PREFIX}{id}");
                    Row::new(&path, command.as_str(), label.as_str()).enabled(super::is_enabled(app, &command))
                }
            })
            .collect()
    }
}

/// A choice the host has not collected yet.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Click {
    /// Its number in this run of PhotoCraft: the first is 1, each later one is one more.
    seq: u64,
    id: String,
    label: String,
}

/// The app's side of the host menu: the menu of this launch, if any, and the choices waiting for `host.events`.
#[derive(Default)]
pub(crate) struct HostMenuState {
    menu: Option<HostMenu>,
    /// Oldest first, at most [`MAX_PENDING_CLICKS`], their numbers rising.
    clicks: VecDeque<Click>,
    /// The number of the last choice queued in this run, collected or not; 0 before the first.
    issued: u64,
    /// Moves when the menu is set: the menu model is built again then ([`super::facts::MenuFacts`]).
    revision: u64,
}

impl HostMenuState {
    /// What the menu model and the title bar key on.
    pub(super) fn revision(&self) -> u64 {
        self.revision
    }

    /// Queues the choice of item `id` under the next number and returns it with the menu's title; when the queue is
    /// full the oldest choice is dropped.
    fn click(&mut self, id: &str) -> Result<(Click, &str), String> {
        let menu = self.menu.as_ref().ok_or_else(|| tl!("PhotoCraft was started without a host menu").to_owned())?;
        let (_, label) = menu
            .items()
            .find(|(item, _)| *item == id)
            .ok_or_else(|| fmt(tl!("the {title} menu has no item \"{id}\""), &[("title", menu.title()), ("id", id)]))?;
        self.issued = self.issued.saturating_add(1);
        let click = Click { seq: self.issued, id: id.to_owned(), label: label.to_owned() };
        if self.clicks.len() >= MAX_PENDING_CLICKS {
            self.clicks.pop_front();
        }
        self.clicks.push_back(click.clone());
        Ok((click, menu.title()))
    }
}

impl PhotocraftApp {
    /// Shows `menu` after Window for the rest of the run: the desktop app sets it once, at launch, and only when the
    /// launch runs a control server, since nothing else can read the choices. Choices queued for an earlier menu are
    /// dropped with it; their numbers are not issued again.
    pub fn set_host_menu(&mut self, menu: HostMenu) {
        let state = &mut self.host_menu;
        state.menu = Some(menu);
        state.clicks.clear();
        state.revision += 1;
    }

    /// The menu of the program that started PhotoCraft, when it gave one.
    pub fn host_menu(&self) -> Option<&HostMenu> {
        self.host_menu.menu.as_ref()
    }

    /// `host.events`: what was chosen in the host menu and is still queued, oldest first, as
    /// `{events: [{seq, id, label}], last}`, where `last` is the number of the newest choice of this run (0 before
    /// the first).
    ///
    /// Without `after` every queued choice is returned and the queue is emptied. With `after`, the `seq` of the last
    /// choice the caller handled, only the choices up to that number are dropped and the later ones are returned and
    /// kept: a caller whose reply was lost asks again with the same number and gets the same choices. A number this
    /// run never issued (kept from an earlier run of PhotoCraft) acknowledges nothing, so everything queued is
    /// returned and kept.
    pub fn host_events(&mut self, after: Option<u64>) -> Value {
        let state = &mut self.host_menu;
        if let Some(handled) = after.filter(|handled| *handled <= state.issued) {
            state.clicks.retain(|click| click.seq > handled);
        }
        let events: Vec<Value> = state.clicks.iter().map(|click| json!({"seq": click.seq, "id": click.id, "label": click.label})).collect();
        if after.is_none() {
            state.clicks.clear();
        }
        json!({"events": events, "last": state.issued})
    }
}

/// Adds the host menu to a model being built: its rows after every other row, and its menu right after Window
/// (before Help), in the in-window bar and the macOS bar alike. Called once the rows and titles are translated, so
/// the host's text stays as given even where it reads like one of PhotoCraft's own labels.
pub(super) fn add(app: &PhotocraftApp, rows: &mut Vec<Row>, bar: &mut MenuBar) {
    let Some(menu) = app.host_menu() else { return };
    let own = menu.rows(app);
    let after_window = bar.menus.iter().position(|placed| placed.role == MenuRole::Window).map_or(bar.menus.len(), |at| at + 1);
    bar.menus.splice(after_window..after_window, from_items(&[menu.title()], &own).menus);
    rows.extend(own);
}

/// The click of command `id` when it is a host menu row's (`None` for every other command). The item is queued for
/// `host.events` and named in the reply with its number, and the status line and the live region say that it was
/// chosen and who carries it out: nothing else in PhotoCraft shows that the click was taken. An id of no item, and
/// any when no menu was given, is an error: to automation an unknown command, as no such row exists.
pub(super) fn click(app: &mut PhotocraftApp, id: &str) -> Option<EngineResult<Value>> {
    let item = id.strip_prefix(PREFIX)?;
    let queued = app.host_menu.click(item).map(|(click, title)| {
        let said = fmt(tl!("{menu}: {item} was chosen. The program that started PhotoCraft carries it out."), &[("menu", title), ("item", &click.label)]);
        (click.seq, said)
    });
    Some(match queued {
        Ok((seq, said)) => {
            announce(app.ctx(), said.clone(), Politeness::Polite);
            app.ui.status = said;
            app.ui.status_error = false;
            Ok(json!({"queued": item, "seq": seq}))
        }
        Err(message) => Err(EngineError::Automation { code: AutomationErrorCode::UnknownCommand, message }),
    })
}

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod tests;
