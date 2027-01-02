//! Window › Libraries (#31323): the libraries on this computer, and what is in each one. The first level lists them; a click
//! opens one, and the link with its name goes back to the list. Creating and renaming a library take a form in the panel.
//!
//! The panel reads the store ([`PresetStoreExt::libraries`]) and changes it only with the `library.*` commands. What it read
//! stands until this program changes a library, or its window comes to the front again: another program may have.

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::{MutexGuard, TryLockError};

use craft::behavior::{DisplayOrder, IconId, ItemSource, Selection, SelectionChange};
use craft::theme::Variant;
use craft::theme::variant::Tone;
use craft::ui::buttons::Button;
use craft::ui::contract::{
    ActivateOn, Bind, CollectionEvent, CommandSet, LeadSource, MemoProps, PopupKind, Props as _, SelectMode, Show as _, ShowCollection as _,
    ShowContainer as _, Sizing, Trigger, clicked,
};
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use craft::ui::layout_components::Row;
use craft::ui::list::{List, ListRow, ThumbAspect, ThumbPoints, ThumbSize};
use craft::ui::menu::{Menu, MenuItem, PanelRow};
use craft::ui::notices::{Notice, NoticeIcon, NoticeLayout};
use craft::ui::primitives::{FacePaint, IconSpec};
use craft::ui::runtime::access::{Politeness, announce};
use craft::ui::runtime::commands::{CommandRef, CommandState};
use craft::ui::runtime::env::Label;
use craft::ui::runtime::focus::FocusRequest;
use craft::ui::sections::{FooterAction, FooterBar, Panel, Section};
use craft::ui::text::TextField;
use craft::ui::tile_grid::{CaptionPlace, ColumnRule, GridZoom, Tile, TileGrid};
use egui::{Color32, ColorImage, Shape, Ui};
use photocraft_doc::text::{CharStyle, TextRun};
use photocraft_engine::Session;
use photocraft_engine::asset_library_cmds::{Element, elements};
use photocraft_engine::preset_store::{Asset, Library, LibraryItem, MAX_LIBRARY_NAME, PresetStoreExt, libraries_revision};
use photocraft_engine::presets::swatches::{SwatchConv, hex};
use photocraft_text::TextEngine;
use serde_json::json;

use super::preset_browser::picture;
use crate::PhotocraftApp;
use crate::dialogs::alerts;
use crate::type_tool;

/// The panel's id in the dock.
pub(crate) const PANEL: &str = "libraries";

/// The panel's icon.
pub(crate) const ICON: &str = "bookmark";

/// How many times as wide as high the picture of a character style is.
const SAMPLE_ASPECT: u16 = 5;

/// The most characters of a font's name that show.
const MAX_FAMILY: usize = 64;

/// The sections of a library, in the order they show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    Color,
    CharacterStyle,
    LayerStyle,
    Graphic,
}

impl Kind {
    const ALL: [Self; 4] = [Self::Color, Self::CharacterStyle, Self::LayerStyle, Self::Graphic];

    fn of(asset: &Asset) -> Self {
        match asset {
            Asset::Color { .. } => Self::Color,
            Asset::CharacterStyle { .. } => Self::CharacterStyle,
            Asset::LayerStyle { .. } => Self::LayerStyle,
            Asset::Graphic { .. } => Self::Graphic,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Color => tl!("Colors"),
            Self::CharacterStyle => tl!("Character styles"),
            Self::LayerStyle => tl!("Layer styles"),
            Self::Graphic => tl!("Graphics"),
        }
    }
}

/// The form that names a library.
#[derive(Clone, Debug, PartialEq)]
struct NameForm {
    /// The library to rename; `None` creates one.
    library: Option<String>,
    name: String,
}

/// What takes the keyboard focus when the panel shows another level, as what held it is gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Focus {
    /// The form's name field.
    Name,
    /// The link back to the list.
    Back,
    /// The list, or Create new library when there is none.
    List,
}

/// The passes a control asks for the focus in at most, until it holds it: a pass can be thrown away, with its request.
const FOCUS_PASSES: u8 = 6;

/// What the files said, and when they were read ([`LibrariesUi::now`]).
#[derive(Clone, Debug, Default, PartialEq)]
struct Contents {
    at: Option<(u64, u64, Option<String>)>,
    libraries: Vec<Library>,
    /// The open library's.
    items: Vec<LibraryItem>,
    problems: Vec<String>,
    /// They last only until the program ends.
    unsaved: bool,
}

/// The panel's state, for the session.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LibrariesUi {
    /// The library shown; `None` shows the list.
    open: Option<String>,
    /// The row of the list the keys are on: the library shown last, until they move.
    row: Option<String>,
    form: Option<NameForm>,
    /// The item selected in the open library.
    selected: Option<String>,
    closed: HashSet<Kind>,
    /// The control that asks for the focus, and the passes it still may.
    focus: Option<(Focus, u8)>,
    contents: Contents,
    /// One of the program's windows has the focus.
    in_front: bool,
    /// How often the user came back to the program. Counted, as a pass that only measures the panel reads the files
    /// too, and the one that draws it must still see that they are new.
    returns: u64,
}

/// What a pass of the panel asks the app for.
enum Act {
    /// The form's button.
    Submit(NameForm),
    /// The `type` of `library.add`, for the open library.
    Add(String, &'static str),
    /// An item of the open library, and what becomes of it.
    Use(String, LibraryItem, Use),
    Delete(DeleteAsk),
}

/// What a click, a double click or the menu of an item does with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Use {
    Apply,
    ColorOverlay,
    /// A color's.
    Edit,
}

/// What the items of a section were asked for in this pass.
#[derive(Default)]
struct Asked {
    /// The item selected now, when that changed.
    selected: Option<Option<String>>,
    delete: Option<String>,
    used: Option<(String, Use)>,
}

/// What the open question deletes: the library, or one item of it.
pub(crate) struct DeleteAsk {
    library: String,
    item: Option<String>,
}

impl LibrariesUi {
    fn library(&self) -> Option<&Library> {
        let id = self.open.as_deref()?;
        self.contents.libraries.iter().find(|library| library.id == id)
    }

    /// Shows a library, or the list.
    fn go(&mut self, library: Option<String>) {
        self.ask_focus(if library.is_some() { Focus::Back } else { Focus::List });
        self.row = library.clone().or_else(|| self.open.take()).or_else(|| self.row.take());
        (self.open, self.form, self.selected) = (library, None, None);
    }

    fn ask_name(&mut self, rename: Option<&Library>) {
        self.form = Some(NameForm { library: rename.map(|l| l.id.clone()), name: rename.map(|l| l.name.clone()).unwrap_or_default() });
        self.ask_focus(Focus::Name);
    }

    fn ask_focus(&mut self, focus: Focus) {
        self.focus = Some((focus, FOCUS_PASSES));
    }

    /// Whether `control` asks for the focus in this pass. A measuring run draws the panel too but moves no focus.
    fn asks(&self, ui: &Ui, control: Focus) -> bool {
        self.focus.is_some_and(|(focus, _)| focus == control) && !craft::ui::runtime::measure::active(ui.ctx())
    }

    /// All that tells whether the files may have changed, with the library that is open.
    fn now(&self) -> (u64, u64, Option<String>) {
        (libraries_revision(), self.returns, self.open.clone())
    }

    /// Reads the files again when they may have changed.
    fn refresh(&mut self, session: &Session) {
        if self.contents.at.as_ref() == Some(&self.now()) {
            return;
        }
        match Contents::read(session, self.open.as_deref()) {
            Ok(contents) => self.contents = contents,
            Err(problem) => {
                // What was read before stands, with the library that is open and the name that is being typed.
                if self.contents.at.as_ref().is_some_and(|(.., open)| *open != self.open) {
                    self.contents.items.clear();
                }
                (self.contents.problems, self.contents.at) = (vec![problem], Some(self.now()));
                return;
            }
        }
        if self.open.is_some() && self.library().is_none() {
            // Deleted meanwhile, not by the user here: the keyboard focus stays where it is.
            self.go(None);
            self.focus = None;
        }
        // The files read were those of the library that is open now.
        self.contents.at = Some(self.now());
        let (libraries, items) = (&self.contents.libraries, &self.contents.items);
        self.row = self.row.take().filter(|id| libraries.iter().any(|library| library.id == *id));
        self.selected = self.selected.take().filter(|id| items.iter().any(|item| item.id == *id));
    }
}

impl Contents {
    /// An error when nothing can be told about the libraries.
    fn read(session: &Session, open: Option<&str>) -> Result<Self, String> {
        let libraries = session.libraries().map_err(|e| e.to_string())?;
        let listing = libraries.list()?;
        let mut contents = Self { libraries: listing.found, problems: listing.problems, unsaved: !libraries.stored, ..Self::default() };
        // The list's problems are of every library; an open one shows its own.
        if let Some(id) = open.filter(|id| contents.libraries.iter().any(|library| library.id == *id)) {
            match libraries.items(id) {
                Ok(listing) => (contents.items, contents.problems) = (listing.found, listing.problems),
                Err(e) => contents.problems = vec![e],
            }
        }
        Ok(contents)
    }
}

/// What the panel shows besides the document and what commands change, for its dock region.
pub(crate) fn panel_key(app: &PhotocraftApp) -> impl std::hash::Hash + use<> {
    let state = &app.ui.libraries;
    let form = state.form.as_ref().map(|form| (form.library.clone(), form.name.clone()));
    (state.now(), form, state.selected.clone(), state.focus, type_tool::families_key())
}

/// Runs in every frame, also while the panel is hidden: another program may change the files while the user is in its
/// window, so they are read again after that. It runs once more after the panels, as those with a window of their own learn only
/// there that the user came to it.
pub(crate) fn tick(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    let windows: Vec<egui::ViewportId> = ctx.input(|i| i.raw.viewports.keys().copied().chain([egui::ViewportId::ROOT]).collect());
    let in_front = windows.into_iter().any(|window| ctx.input_for(window, |i| i.focused));
    if in_front != app.ui.libraries.in_front {
        if in_front {
            ctx.request_repaint();
            app.ui.libraries.returns += 1;
        }
        app.ui.libraries.in_front = in_front;
    }
}

/// A document window's part of [`tick`] (`ctx` draws it): the user can come back to that window too.
pub(crate) fn check_window(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if ctx.input(|i| i.events.iter().any(|event| matches!(event, egui::Event::WindowFocused(true)))) {
        app.ui.libraries.returns += 1;
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }
}

/// The panel body.
pub(crate) fn body(app: &mut PhotocraftApp, ui: &mut Ui) {
    let mut state = std::mem::take(&mut app.ui.libraries);
    state.refresh(&app.session);
    let act = state.show(app, ui);
    app.ui.libraries = state;
    match act {
        Some(Act::Submit(form)) => submit(app, form),
        Some(Act::Add(library, what)) => add(app, &library, what),
        Some(Act::Use(library, item, what)) => use_item(app, library, item, what),
        Some(Act::Delete(ask)) => ask_delete(app, ask),
        None => {}
    }
}

impl LibrariesUi {
    fn show(&mut self, app: &PhotocraftApp, ui: &mut Ui) -> Option<Act> {
        let asked = self.focus;
        let mut focusable = None;
        let act = if self.form.is_some() {
            self.show_form(ui, &mut focusable)
        } else if self.library().is_some() {
            self.show_library(app, ui, &mut focusable)
        } else {
            self.show_list(ui, &mut focusable)
        };
        // Unless the pass asked for another one.
        if let Some((focus, left)) = asked.filter(|asked| self.focus == Some(*asked)).filter(|_| !craft::ui::runtime::measure::active(ui.ctx())) {
            let held = focusable.is_some_and(|id| craft::ui::runtime::focus::is_focused(ui.ctx(), id)) && !ui.ctx().will_discard();
            self.focus = left.checked_sub(1).filter(|_| !held).map(|left| (focus, left));
            ui.ctx().request_repaint();
        }
        act
    }

    fn show_form(&mut self, ui: &mut Ui, focusable: &mut Option<egui::Id>) -> Option<Act> {
        let asks = self.asks(ui, Focus::Name);
        let form = self.form.as_mut()?;
        let (mut done, mut cancelled) = (false, false);
        let verb = if form.library.is_some() { tl!("Rename") } else { tl!("Create") };
        let _ = Panel::new(tl!("Libraries")).show(ui, |ui, _| {
            let mut field = TextField::new(tl!("Library name"), Bind::bound(&mut form.name))
                .placeholder(tl!("Library name"))
                .limit(MAX_LIBRARY_NAME)
                .submits()
                .keeps_on_escape()
                .select_all(asks)
                .sizing(Sizing::FillWidth);
            if asks {
                field = field.request_focus(FocusRequest::Take);
            }
            let shown = field.show(ui);
            *focusable = Some(shown.response.id);
            done = shown.submitted;
            // The field takes the Escape that ends its edit, so what is left of it is the key itself.
            cancelled = shown.escaped || (shown.text_lost_focus && ui.input(|i| i.raw.events.iter().any(is_escape)));
            let named = !form.name.trim().is_empty();
            let _ = Row::new().show(ui, |ui, _| {
                done |= clicked(&Button::new(verb).variant(Variant::PRIMARY).enabled(named).show(ui));
                cancelled |= clicked(&Button::new(tl!("Cancel")).variant(Variant::GHOST).show(ui));
            });
            done &= named;
        });
        if !cancelled && !done && crate::window_keys::take_escape(ui.ctx()) {
            cancelled = true;
        }
        if cancelled {
            let open = self.open.take();
            let selected = self.selected.take();
            self.go(open);
            self.selected = selected;
            return None;
        }
        done.then(|| self.form.clone()).flatten().map(Act::Submit)
    }

    fn show_list(&mut self, ui: &mut Ui, focusable: &mut Option<egui::Id>) -> Option<Act> {
        let asks = self.asks(ui, Focus::List);
        let (mut opened, mut create, mut row, mut delete) = (None, false, None, None);
        let libraries = &self.contents.libraries;
        let _ = Panel::new(tl!("Libraries")).show(ui, |ui, _| {
            self.notices(ui);
            if libraries.is_empty() {
                let _ = Notice::new(Tone::Neutral, tl!("Libraries keep colors, character styles, layer styles and graphics for use in every document."))
                    .icon(NoticeIcon::Custom(IconSpec::svg(IconId::new(ICON))))
                    .layout(NoticeLayout::Centred)
                    .show(ui);
            } else {
                let mut list = List::<String>::new(tl!("Libraries"))
                    .select(SelectMode::Single)
                    .selection(Bind::given(self.row.clone().map(Selection::single).unwrap_or_default()))
                    .activate(ActivateOn::Click)
                    .deletable(true)
                    .natural_height(true)
                    .sizing(Sizing::FillWidth);
                if asks {
                    list = list.request_focus(FocusRequest::Take);
                }
                let rows = Keyed(libraries.iter().map(|library| (library.id.as_str(), library.name.as_str())).collect());
                let shown = list.show_items(ui, &rows, &mut |id, _| ListRow::new(Label::from(rows.name(id).to_owned())));
                *focusable = Some(shown.response.id);
                for event in shown.events {
                    match event {
                        CollectionEvent::Activate(id) => opened = Some(id),
                        CollectionEvent::Delete(ids) => delete = ids.into_iter().next(),
                        CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } => row = keys.into_iter().next_back(),
                        _ => {}
                    }
                }
            }
            let mut button = Button::new(tl!("Create new library")).icon(IconSpec::svg(IconId::new("plus"))).sizing(Sizing::FillWidth);
            if asks && libraries.is_empty() {
                button = button.request_focus(FocusRequest::Take);
            }
            let button = button.show(ui);
            focusable.get_or_insert(button.response.id);
            create = clicked(&button);
        });
        if row.is_some() {
            self.row = row;
        }
        if create {
            self.ask_name(None);
        } else if opened.is_some() {
            self.go(opened);
        }
        delete.map(|library| Act::Delete(DeleteAsk { library, item: None }))
    }

    /// What the user must know of the files: which cannot be read, and that they are not kept.
    fn notices(&self, ui: &mut Ui) {
        if self.contents.unsaved {
            let _ = Notice::new(Tone::Warn, tl!("Libraries can't be saved now. They last until PhotoCraft closes.")).layout(NoticeLayout::Inline).show(ui);
        }
        if !self.contents.problems.is_empty() {
            let _ = Notice::new(Tone::Warn, tl!("Some library files can't be read. They are left as they are."))
                .lines(self.contents.problems.iter().map(|problem| Label::from(problem.clone())).collect::<Vec<_>>())
                .layout(NoticeLayout::Inline)
                .show(ui);
        }
    }

    fn show_library(&mut self, app: &PhotocraftApp, ui: &mut Ui, focusable: &mut Option<egui::Id>) -> Option<Act> {
        let asks = self.asks(ui, Focus::Back);
        let library = self.library()?.clone();
        let (mut back, mut trash, mut asked) = (false, false, Asked::default());
        let has_selected = self.selected.is_some();
        let document = app.session.active();
        let layer = document.and_then(|d| d.doc.layer(d.active_layer?));
        let mut chosen = None;
        let mut closed = std::mem::take(&mut self.closed);
        let _ = Panel::new(tl!("Libraries"))
            .pickable()
            .footer(|ui, _| {
                let add = FooterAction::new(IconId::new("plus"), tl!("Add elements")).enabled(document.is_some()).popup(PopupKind::Menu);
                let delete = FooterAction::new(IconId::new(crate::icons::FOOTER_DELETE), tl!("Delete")).enabled(has_selected);
                // From the end edge, where the trash stands in every panel.
                let bar = FooterBar::actions([delete, add]).show_footer(ui);
                trash = bar.picked == Some(0);
                if let Some(button) = bar.responses.get(1) {
                    let menu = Menu::new(tl!("Add elements")).opened_by(button, Trigger::Press);
                    chosen = menu.show(ui, |ui, _| add_rows(ui, &app.session, layer)).inner.flatten();
                }
            })
            .show(ui, |ui, cx| {
                if cx.surface_pressed() {
                    asked.selected = Some(None);
                }
                let mut link = Button::new(Label::from(library.name.clone()))
                    .icon(IconSpec::svg(IconId::new("chevron_left")))
                    .variant(Variant::GHOST)
                    .description(tl!("Back to the list of libraries"));
                if asks {
                    link = link.request_focus(FocusRequest::Take);
                }
                let link = link.show(ui);
                *focusable = Some(link.response.id);
                back = clicked(&link);
                self.notices(ui);
                if self.contents.items.is_empty() {
                    let _ = Notice::new(Tone::Neutral, tl!("Select a layer and use + to add its colors, its style or a graphic of it."))
                        .title(tl!("Start building a library"))
                        .layout(NoticeLayout::Centred)
                        .show(ui);
                }
                for kind in Kind::ALL {
                    let items: Vec<&LibraryItem> = self.contents.items.iter().filter(|item| Kind::of(&item.asset) == kind).collect();
                    if items.is_empty() {
                        continue;
                    }
                    let mut open = !closed.contains(&kind);
                    let _ = Section::new(kind.title()).open(Bind::bound(&mut open)).show(ui, |ui, _| {
                        self.tiles(app, ui, kind, &items, &mut asked);
                    });
                    if open {
                        closed.remove(&kind);
                    } else {
                        closed.insert(kind);
                    }
                }
            });
        self.closed = closed;
        if let Some(selected) = asked.selected {
            self.selected = selected;
        }
        if back {
            self.go(None);
            return None;
        }
        if let Some(what) = chosen {
            return Some(Act::Add(library.id, what));
        }
        if let Some((id, what)) = asked.used {
            let item = self.contents.items.iter().find(|item| item.id == id)?.clone();
            return Some(Act::Use(library.id, item, what));
        }
        let item = asked.delete.or_else(|| self.selected.clone().filter(|_| trash))?;
        Some(Act::Delete(DeleteAsk { library: library.id, item: Some(item) }))
    }

    /// The items of one section. A click uses an item, the arrow keys only select it: Space or its menu use it then, and Enter does
    /// what a double click does, which for a color is Edit. The
    /// Delete key is the panel's while the focus is on an item, or it would reach the document's layer.
    fn tiles(&self, app: &PhotocraftApp, ui: &mut Ui, kind: Kind, items: &[&LibraryItem], asked: &mut Asked) {
        let source = Keyed(items.iter().map(|item| (item.id.as_str(), item.name.as_str())).collect());
        let selected = self.selected.clone().filter(|id| items.iter().any(|item| item.id == *id));
        let conv = SwatchConv::new(&app.session);
        let grid = TileGrid::<String>::new(kind.title())
            .id_salt(("libraries", kind))
            .select(SelectMode::Single)
            .selection(Bind::given(selected.map(Selection::single).unwrap_or_default()))
            .deletable(true)
            .natural_height(true);
        let side = |points| ThumbSize::Custom(ThumbPoints::new(points));
        let grid = match kind {
            Kind::Color => grid.thumb_size(side(32)).caption(CaptionPlace::None),
            Kind::LayerStyle => grid.thumb_size(side(56)).caption(CaptionPlace::None),
            Kind::Graphic => grid.thumb_size(side(80)).caption(CaptionPlace::None),
            // One card fills the usual width of the panel, a wider one has more in a row.
            Kind::CharacterStyle => grid
                .thumb_size(side(100))
                .zoom(GridZoom::Fixed(2.2))
                .column_rule(ColumnRule::FillRow)
                .aspect(f32::from(SAMPLE_ASPECT))
                .caption(CaptionPlace::Below),
        };
        let out = grid.show_items(ui, &source, &mut |id, _| match items.iter().find(|item| item.id == *id) {
            Some(item) => tile(app, &conv, item),
            None => Tile::new(Label::default()),
        });
        // The click of a screen reader, and of `ui.click`, counts as a key there.
        let by_access = ui.input(|i| {
            let click = |event: &egui::Event| matches!(event, egui::Event::AccessKitActionRequest(request) if request.action == egui::accesskit::Action::Click);
            i.events.iter().any(click)
        });
        for event in &out.response.events {
            match event {
                CollectionEvent::Selection { change, by, .. } => match change {
                    SelectionChange::Set(keys) => {
                        let key = keys.last().cloned();
                        if *by == LeadSource::Pointer || by_access {
                            asked.used = key.clone().map(|key| (key, Use::Apply));
                        }
                        asked.selected = Some(key);
                    }
                    SelectionChange::Toggle(key) => asked.selected = Some(Some(key.clone()).filter(|key| self.selected.as_ref() != Some(key))),
                    _ => asked.selected = Some(None),
                },
                // The second click of a double click is one as well: the color's dialog goes before it.
                CollectionEvent::Picked { key, .. } if !matches!(asked.used, Some((_, Use::Edit))) => asked.used = Some((key.clone(), Use::Apply)),
                CollectionEvent::Activate(key) => asked.used = Some((key.clone(), if kind == Kind::Color { Use::Edit } else { Use::Apply })),
                CollectionEvent::ContextMenu(request) => asked.selected = Some(Some(request.key.clone())),
                CollectionEvent::Delete(keys) => asked.delete = keys.first().cloned(),
                _ => {}
            }
        }
        // A right click opens the menu and uses nothing itself.
        if out.response.events.iter().any(|event| matches!(event, CollectionEvent::ContextMenu(_))) {
            asked.used = None;
        }
        let Some(item) = out.response.menu.as_ref().map(|request| request.key.clone()) else { return };
        let chosen = Menu::context(kind.title(), &out.response.response).show(ui, |ui, _| use_rows(ui, &app.session, kind)).inner.flatten();
        if let Some(what) = chosen {
            asked.used = Some((item, what));
        }
    }
}

/// The rows of an item's menu. → what the one that ran does.
fn use_rows(ui: &mut Ui, session: &Session, kind: Kind) -> Option<Use> {
    let selected = || session.active().into_iter().flat_map(|d| d.selected_layers().iter().filter_map(|id| d.doc.layer(*id)));
    let (layer, text) = (selected().next().is_some(), selected().any(|layer| matches!(layer.content, photocraft_doc::LayerContent::Text(_))));
    let rows: &[_] = match kind {
        Kind::Color => &[(tl!("Set color"), true, Use::Apply), (tl!("Apply color overlay"), layer, Use::ColorOverlay), (tl!("Edit"), true, Use::Edit)],
        Kind::LayerStyle => &[(tl!("Apply layer style"), layer, Use::Apply)],
        Kind::CharacterStyle => &[(tl!("Apply character style"), text, Use::Apply)],
        Kind::Graphic => &[],
    };
    let mut ran = None;
    for (label, enabled, what) in rows {
        if MenuItem::new(*label).enabled(*enabled).show(ui).ran {
            ran = Some(*what);
        }
    }
    ran
}

/// The rows of the + button's menu: what the active layer has. → the `type` of `library.add` of the one that ran.
fn add_rows(ui: &mut Ui, session: &Session, layer: Option<&photocraft_doc::Layer>) -> Option<&'static str> {
    let conv = SwatchConv::new(session);
    let elements = elements(session, layer, &photocraft_engine::layer_multi_cmds::selected(session));
    let mut ran = None;
    for (element, color) in &elements {
        let (label, icon) = match element {
            Element::StrokeColor => (tl!("Layer effect stroke color"), None),
            Element::TextColor => (tl!("Text color"), None),
            Element::ForegroundColor => (tl!("Foreground color"), None),
            Element::LayerStyle => (tl!("Layer style"), Some("fx")),
            Element::CharacterStyle => (tl!("Character style"), Some("type")),
            Element::Graphic => (tl!("Graphic"), Some("image")),
        };
        let mut row = MenuItem::new(label);
        if let Some(icon) = icon {
            row = row.icon(IconSpec::svg(IconId::new(icon)));
        }
        if let Some(color) = color {
            let rgb = conv.rgb(color);
            let [r, g, b] = rgb8(rgb);
            let face = FacePaint::new(u64::from(u32::from_be_bytes([0, r, g, b])), move |cx, rect| {
                cx.data_shapes([Shape::rect_filled(rect, 0.0, Color32::from_rgb(r, g, b))]);
            });
            row = row.sample(ThumbAspect::SQUARE, face).description(hex(rgb).to_uppercase());
        }
        if row.show(ui).ran {
            ran = Some(element.id());
        }
    }
    // With the foreground colour alone it would say the same twice.
    if elements.len() > 1 && MenuItem::new(tl!("Add all")).show(ui).ran {
        ran = Some("all");
    }
    ran
}

fn rgb8(rgb: [f32; 3]) -> [u8; 3] {
    rgb.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// Rows and tiles by id, with the names typing finds them by.
struct Keyed<'a>(Vec<(&'a str, &'a str)>);

impl Keyed<'_> {
    fn name(&self, id: &str) -> &str {
        self.0.iter().find(|(key, _)| *key == id).map_or("", |(_, name)| name)
    }
}

impl DisplayOrder<String> for Keyed<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> String {
        self.0.get(at).map(|(id, _)| (*id).to_owned()).unwrap_or_default()
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.0.get(at).map(|(_, name)| Cow::Borrowed(*name))
    }
}

impl ItemSource<String> for Keyed<'_> {}

fn tile<'a>(app: &PhotocraftApp, conv: &SwatchConv, item: &'a LibraryItem) -> Tile<'a> {
    let name = item.name.as_str();
    // Renaming keeps the id and moves `modified`, as every other change to an item will.
    let key = move |what: &'static str| (what, item.id.clone(), item.modified);
    match &item.asset {
        Asset::Color { color } => {
            let rgb = conv.rgb(color);
            let value = hex(rgb).to_uppercase();
            let named = if value.eq_ignore_ascii_case(name) { value } else { format!("{name}, {value}") };
            let [r, g, b] = rgb8(rgb);
            Tile::new(Label::from(named.clone())).tooltip(Label::from(named)).thumb(ThumbAspect::SQUARE, move |cx, rect| {
                cx.data_shapes([Shape::rect_filled(rect, 0.0, Color32::from_rgb(r, g, b))]);
            })
        }
        Asset::CharacterStyle { attrs } => {
            let style = photocraft_doc::text_styles::apply_attrs(&CharStyle::default(), attrs).unwrap_or_default();
            // A file can hold a name of any length.
            let family = if style.font_family.is_empty() { photocraft_text::fonts::DEFAULT_FAMILY } else { &style.font_family };
            let family: String = family.chars().take(MAX_FAMILY).collect();
            let line = font_line(app, &family, &style);
            let spoken = if name == family { line.clone() } else { format!("{line}, {name}") };
            let fonts = type_tool::families_key();
            Tile::new(Label::from(line)).accessible_name(spoken).tooltip(Label::from(name.to_owned())).thumb(
                ThumbAspect::new(SAMPLE_ASPECT, 1),
                move |cx, rect| {
                    let high = (rect.height() * cx.painter.ctx().pixels_per_point()).round().clamp(1.0, 512.0) as u32;
                    let ink = cx.ink();
                    // While the fonts are read or a job holds them, the line under it stands alone.
                    let Some(mut engine) = free_fonts() else {
                        // Asked of the framework, which then draws the panel anew instead of replaying it.
                        craft::ui::runtime::frame::request_repaint_after(cx.painter.ctx(), 0.25);
                        return;
                    };
                    picture(cx, rect, (key("library-font"), high, ink, fonts), || sample(&mut engine, &family, &style, high, ink));
                },
            )
        }
        Asset::LayerStyle { preview, .. } => {
            Tile::new(Label::from(name.to_owned())).tooltip(Label::from(name.to_owned())).thumb(ThumbAspect::SQUARE, move |cx, rect| {
                picture(cx, rect, key("library-style"), || decode(preview).unwrap_or_else(clear));
            })
        }
        Asset::Graphic { preview, .. } => {
            Tile::new(Label::from(name.to_owned())).tooltip(Label::from(name.to_owned())).thumb(ThumbAspect::SQUARE, move |cx, rect| {
                // A graphic can have any color, and see-through parts.
                cx.checker(rect);
                picture(cx, rect, key("library-graphic"), || decode(preview).unwrap_or_else(clear));
            })
        }
    }
}

/// One clear pixel, for a picture that cannot be drawn.
fn clear() -> ColorImage {
    ColorImage::filled([1, 1], Color32::TRANSPARENT)
}

/// The font and size of a character style, as `Myriad Pro Bold — 48 px`.
fn font_line(app: &PhotocraftApp, family: &str, style: &CharStyle) -> String {
    let (factor, unit) = type_tool::type_unit(app);
    let size = (f64::from(style.size_pt) * factor * 100.0).round() / 100.0;
    format!("{family} {} — {size} {unit}", type_tool::style_label(&type_tool::selected_style(style)))
}

/// The fonts, unless their scan runs or a job that lays out type holds them: drawing waits for neither.
fn free_fonts() -> Option<MutexGuard<'static, TextEngine>> {
    match photocraft_text::try_shared()?.try_lock() {
        Ok(engine) => Some(engine),
        Err(TryLockError::Poisoned(engine)) => Some(engine.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}

/// The name of `family` drawn in `style`'s font, `high` pixels high.
pub(super) fn sample(engine: &mut TextEngine, family: &str, style: &CharStyle, high: u32, ink: Color32) -> ColorImage {
    // The face alone: the size, the colour and the lines of the style do not tell the font.
    let face = CharStyle {
        font_family: style.font_family.clone(),
        font_style: style.font_style.clone(),
        postscript_name: style.postscript_name.clone(),
        weight: style.weight,
        italic: style.italic,
        ..Default::default()
    };
    let wide = high * u32::from(SAMPLE_ASPECT);
    let mut size = high as f32 * 0.6;
    loop {
        let run = TextRun { len: family.len(), style: CharStyle { size_pt: size, ..face.clone() } };
        let mut text = photocraft_doc::TextLayer { text: family.to_owned(), runs: vec![run], ..Default::default() };
        text.sync_summary();
        let (_, drawn) = engine.render(&text, 72.0, photocraft_doc::PixelFormat::RGBA8);
        let area = drawn.rect;
        // A long name is drawn smaller, down to a third, then cut at its end.
        if area.width() as f32 > wide as f32 && size > high as f32 * 0.2 {
            size = (size * wide as f32 / area.width() as f32 * 0.98).max(high as f32 * 0.2);
            continue;
        }
        let mut image = ColorImage::filled([wide as usize, high as usize], Color32::TRANSPARENT);
        let (w, h) = (area.width().min(wide), area.height().min(high));
        let (left, top) = ((wide - w) / 2, (high - h) / 2);
        for y in 0..h {
            for x in 0..w {
                let [.., alpha] = drawn.surface.rgba(area.x0 + x as i32, area.y0 + y as i32);
                image[((left + x) as usize, (top + y) as usize)] = ink.gamma_multiply(alpha.clamp(0.0, 1.0));
            }
        }
        return image;
    }
}

/// The picture the record of a graphic or a layer style holds, in the middle of a clear square.
pub(super) fn decode(preview: &str) -> Option<ColorImage> {
    // The store writes far smaller ones; a file can claim any size.
    const SIDE: u32 = 1024;
    let limits = photocraft_codecs::Limits { max_width: SIDE, max_height: SIDE, max_pixels: u64::from(SIDE * SIDE), max_alloc: u64::from(SIDE * SIDE * 4) };
    let options = photocraft_codecs::DecodeOptions { limits, ..Default::default() };
    let png = photocraft_engine::paint::tile::b64_decode(preview)?;
    let image = photocraft_codecs::decode_with(&png, &options).ok()?.convert(photocraft_codecs::ChannelLayout::Rgba, photocraft_codecs::SampleType::U8);
    let (w, h) = (image.width() as usize, image.height() as usize);
    let side = w.max(h);
    let mut square = ColorImage::filled([side, side], Color32::TRANSPARENT);
    for (y, row) in image.data().chunks_exact((w * 4).max(1)).enumerate() {
        for (x, px) in row.as_chunks::<4>().0.iter().enumerate() {
            square[((side - w) / 2 + x, (side - h) / 2 + y)] = Color32::from_rgba_unmultiplied(px[0], px[1], px[2], px[3]);
        }
    }
    (side > 0).then_some(square)
}

fn is_escape(event: &egui::Event) -> bool {
    matches!(event, egui::Event::Key { key: egui::Key::Escape, pressed: true, .. })
}

/// Creates or renames the library, and shows it. A refusal leaves the form open.
fn submit(app: &mut PhotocraftApp, form: NameForm) {
    let ran = match &form.library {
        None => app.run("library.create", json!({"name": form.name})),
        Some(id) => app.run("library.rename", json!({"library": id, "name": form.name})),
    };
    match ran {
        Ok(reply) => {
            let id = form.library.or_else(|| reply["library"].as_str().map(str::to_owned));
            app.ui.libraries.go(id);
        }
        Err(e) => {
            app.ui.libraries.ask_focus(Focus::Name);
            alerts::report_error(app, e);
        }
    }
}

/// Adds what the active layer has, which leaves the layer as it is.
fn add(app: &mut PhotocraftApp, library: &str, what: &'static str) {
    match app.run("library.add", json!({"library": library, "type": what})) {
        Ok(_) => announce(app.ctx(), tl!("Added to the library").to_owned(), Politeness::Polite),
        Err(e) => {
            alerts::report_error(app, e);
        }
    }
}

/// Uses an item of `library`. A graphic is only selected.
fn use_item(app: &mut PhotocraftApp, library: String, item: LibraryItem, what: Use) {
    let color = match &item.asset {
        Asset::Color { color } => Some(*color),
        Asset::Graphic { .. } => return,
        _ => None,
    };
    if let (Some(color), Use::Edit) = (&color, what) {
        crate::color_picker_ui::open_library_color(app, library, item.id, color);
        return;
    }
    let mut params = json!({"library": library, "item": item.id, "colorOverlay": what == Use::ColorOverlay});
    let set_color = color.is_some() && what == Use::Apply;
    if let Some(edit) = &app.ui.text_edit {
        if set_color {
            // To the selected characters, in the edit's own step. The text of a Type Mask has no color.
            params["layers"] = json!([]);
            if let Some((layer, Some(range))) = type_tool::target(app).filter(|_| !edit.mask) {
                params["layers"] = json!([layer]);
                params["range"] = json!(range);
                params["coalesce"] = json!(edit.session);
            }
        } else if matches!(item.asset, Asset::CharacterStyle { .. }) {
            // The style goes to all the text of the layer, so what was typed is finished first.
            type_tool::commit(app);
        }
    }
    match app.run("library.applyItem", params) {
        Ok(_) if set_color => {
            type_tool::forget_new_type_color(app);
            announce(app.ctx(), tl!("Foreground color set").to_owned(), Politeness::Polite);
        }
        Ok(_) => announce(app.ctx(), tl!("Applied to the layer").to_owned(), Politeness::Polite),
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
        }
    }
}

/// Asks before a library, or the selected item, is deleted: neither can be brought back.
fn ask_delete(app: &mut PhotocraftApp, ask: DeleteAsk) {
    let contents = &app.ui.libraries.contents;
    let name = match &ask.item {
        Some(id) => contents.items.iter().find(|item| item.id == *id).map(|item| item.name.clone()),
        None => contents.libraries.iter().find(|library| library.id == ask.library).map(|library| library.name.clone()),
    };
    let Some(name) = name else { return };
    let prompt = StandardPrompt::custom(crate::i18n::fmt(tl!("Are you sure you want to delete \"{name}\"?"), &[("name", &name)]))
        .title(tl!("Libraries").to_owned())
        .button(PromptChoice::Proceed, tl!("Delete").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .tag(ask);
    // Refused only while another question is open: a new click asks again.
    let _ = alerts::open_prompt(app, prompt);
}

/// The `PROMPTS` entry: Delete deletes what the question named. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(ask) = answer.take_tag::<DeleteAsk>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    let ran = match &ask.item {
        Some(item) => app.run("library.removeItem", json!({"library": ask.library, "item": item})),
        None => app.run("library.delete", json!({"library": ask.library})),
    };
    if let Err(e) = ran {
        alerts::report_error(app, e);
        return true;
    }
    announce(ctx, tl!("Deleted").to_owned(), Politeness::Polite);
    if ask.item.is_none() {
        app.ui.libraries.go(None);
    } else {
        app.ui.libraries.ask_focus(Focus::Back);
    }
    true
}

// ------------------------------------------------------------------ The panel menu

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, CommandSet)]
#[command(prefix = "libraries")]
enum LibrariesCommand {
    #[command(label = "Create new library")]
    Create,
    #[command(label = "Rename library")]
    Rename,
    #[command(label = "Delete library")]
    Delete,
}

/// The menu's own rows. Rename and Delete are of the open library and grey without one, so that they can be given a shortcut then too.
pub(crate) fn panel_rows(_: &PhotocraftApp) -> Vec<PanelRow> {
    let rows = [LibrariesCommand::Create, LibrariesCommand::Rename, LibrariesCommand::Delete];
    rows.into_iter().map(|command| PanelRow::Command(CommandRef::from(command))).collect()
}

#[derive(MemoProps)]
struct MenuFacts {
    open: bool,
}

pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<crate::app::framework::SourceStates> {
    let facts = MenuFacts { open: app.ui.libraries.library().is_some() };
    crate::app::framework::derived_states(app, name, &facts, || {
        [(LibrariesCommand::Create, true), (LibrariesCommand::Rename, facts.open), (LibrariesCommand::Delete, facts.open)]
            .into_iter()
            .map(|(command, enabled)| (CommandRef::from(command), CommandState::new().enabled(enabled)))
            .collect()
    })
}

pub(crate) fn run_fired(app: &mut PhotocraftApp, ctx: &egui::Context, command: &CommandRef) -> bool {
    let Some(command) = LibrariesCommand::from_ref(command) else { return false };
    let library = app.ui.libraries.library().cloned();
    match (command, library) {
        (LibrariesCommand::Create, _) => app.ui.libraries.ask_name(None),
        (LibrariesCommand::Rename, Some(library)) => app.ui.libraries.ask_name(Some(&library)),
        (LibrariesCommand::Delete, Some(library)) => ask_delete(app, DeleteAsk { library: library.id, item: None }),
        _ => {}
    }
    ctx.request_repaint();
    true
}
