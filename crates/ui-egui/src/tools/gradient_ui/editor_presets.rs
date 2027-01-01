//! The Presets box of the Gradient tool's Gradient Editor (#28939): the Gradients panel's presets in its folders, all
//! closed and nothing selected at opening. A click on a preset loads its name and stops into the dialog (only OK stores
//! them in the tool); a right-click only selects it. The gear menu at the box's top right holds the five views and
//! Append Default Gradients…, Import Gradients… and Export Selected Gradients…; a preset's and a folder's right-click
//! menus add Rename, Delete, New Gradient Preset… and New Gradient Group…. Delete Gradient… asks first.
//!
//! The dialog draws the box without the app, so the box holds what it shows ([`PresetsBox::refresh`], once a pass from
//! `editor::take`) and queues what needs the app ([`BoxAction`]), which `editor::take` runs ([`run`]).

use craft::behavior::{IconId, Selection};
use craft::color_ui::gradient::GradientStops;
use craft::ui::buttons::IconButton;
use craft::ui::contract::{Bind, Entry, Props as _, SelectMode, Show as _, Trigger};
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use craft::ui::menu::Menu;
use craft::ui::patterns::presets::{CellShape, DefaultOpen, PresetBrowser, PresetEvent, PresetRowMenu, PresetSource, PresetState};
use craft::ui::runtime::access::PopupKind;
use craft::ui::runtime::env::Env;
use photocraft_engine::presets::PresetsExt as _;
use serde_json::{Value, json};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};

use crate::PhotocraftApp;
use crate::gradient_ui::stops;
use crate::panels::preset_browser::{self, PresetKey};
use crate::panels::preset_panels::PickerView;

/// Where the box keeps its view in `PresetUi::picker_views`, apart from the tool's preset picker.
pub(crate) const VIEW_KEY: &str = "gradientEditor";
/// The least height of the box's presets, in points: two rows of small thumbnails.
const LEAST_ROOM: f32 = 64.0;

/// The commands of the box's row menus, as the menus report them.
mod menu {
    pub(super) const APPEND: &str = "append";
    pub(super) const IMPORT: &str = "import";
    pub(super) const EXPORT: &str = "export";
    pub(super) const RENAME: &str = "rename";
    pub(super) const DELETE: &str = "delete";
    pub(super) const NEW_PRESET: &str = "newPreset";
    pub(super) const NEW_GROUP: &str = "newGroup";
}

/// A row of the box's gear menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Gear {
    View(PickerView),
    AppendDefaults,
    Import,
    Export,
}

/// What the box asks of the app, run by `editor::take` ([`run`]).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum BoxAction {
    /// Append Default Gradients…: the panel's question, over the editor.
    AppendDefaults,
    /// Import Gradients…: the panel's `.grd` import.
    Import,
    /// Export Selected Gradients… over these rows.
    Export(Vec<PresetKey>),
    /// Rename Gradient… or Rename Group…: the row's inline rename in the box.
    Rename(PresetKey),
    /// Delete Gradient…: asks first ([`answer_delete`]).
    Delete(String),
    /// Delete Group…: as the Gradients panel deletes a folder.
    DeleteGroup(PresetKey),
    /// New Gradient Preset…: the edited gradient as a new preset, renamed in the box.
    NewPreset(GradientStops),
    /// New Gradient Group…: a new folder, renamed in the box.
    NewGroup,
    /// The gear menu's view.
    View(PickerView),
    /// A rename typed in the box, with the rows the box showed.
    Events(Vec<PresetEvent<PresetKey>>, Vec<PresetKey>),
    /// The New button (#28940): the edited gradient as a preset named `name`, after the last folder, selected in the
    /// box.
    New { name: String, stops: GradientStops },
}

/// A preset the box loaded into the editor: its name and its stops.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Loaded {
    pub(crate) name: String,
    pub(crate) stops: GradientStops,
}

/// The Presets box: what it shows (refreshed from the app when the library or the colours change), its view state and
/// selection, and the actions it queued for the app.
pub(crate) struct PresetsBox {
    source: PresetSource<'static, PresetKey>,
    /// The Gradients panel's folder names, which its commands take.
    names: Vec<String>,
    /// Each preset's row key, name and stops, resolved against the current colours.
    presets: Vec<Resolved>,
    /// What the box was last refreshed from.
    stamp: u64,
    /// Whether the rows the selection can export hold anything: the gear's and the menus' Export Selected Gradients….
    exportable: bool,
    view: PickerView,
    state: PresetState<PresetKey>,
    selection: Selection<PresetKey>,
    /// The row to scroll into view at the next pass: the one New or New Gradient Preset… added.
    reveal: Option<PresetKey>,
    pending: Vec<BoxAction>,
    /// The renames typed in the box and queued with [`pending`](Self::pending), and those handed to the app since the
    /// last refresh: the selection follows a renamed row to its new key once the library shows it.
    renames: Vec<(PresetKey, String)>,
    ran_renames: Vec<(PresetKey, String)>,
}

/// A preset of the box: its row key, its name and its stops, resolved against the current colours.
type Resolved = (String, String, GradientStops);

/// What the box's rows and thumbnails are built from: the library, the colours and the panel's folder order.
fn stamp(app: &PhotocraftApp) -> u64 {
    let mut hasher = DefaultHasher::new();
    app.session.presets().revision().hash(&mut hasher);
    for channel in app.session.tools.foreground.iter().chain(&app.session.tools.background) {
        channel.to_bits().hash(&mut hasher);
    }
    app.ui.presets_ui.group_order.get(preset_browser::GRADIENTS.id).hash(&mut hasher);
    hasher.finish()
}

impl PresetsBox {
    /// The box over the app's gradient presets: every folder closed, nothing selected (#28939).
    pub(crate) fn new(app: &PhotocraftApp) -> Self {
        let (names, source, presets) = snapshot(app);
        let mut state = PresetState::new();
        state.zoom = preset_browser::THUMB_RANGE.default_value();
        PresetsBox {
            source,
            names,
            presets,
            stamp: stamp(app),
            exportable: false,
            view: app.ui.presets_ui.picker_views.get(VIEW_KEY).copied().unwrap_or_default(),
            state,
            selection: Selection::default(),
            reveal: None,
            pending: Vec::new(),
            renames: Vec::new(),
            ran_renames: Vec::new(),
        }
    }

    /// Takes what the app holds now, when the library, the colours or the folder order changed, and whether the
    /// selection can be exported. Once a pass, from `editor::take`.
    pub(crate) fn refresh(&mut self, app: &PhotocraftApp) {
        let now = stamp(app);
        let renames = std::mem::take(&mut self.ran_renames);
        if now != self.stamp {
            let (names, source, presets) = snapshot(app);
            self.names = names;
            self.source = source;
            self.presets = presets;
            self.stamp = now;
            // A preset or folder that is gone leaves the selection.
            let ctx = app.ctx();
            let rows = self.source.rows(ctx, &Env::of_root(ctx));
            // A renamed row stays selected under its new key, when the rename went through.
            let selection = &mut self.selection;
            for (key, text) in &renames {
                for selected in selection.items.iter_mut().chain(selection.lead.iter_mut()).chain(selection.anchor.iter_mut()) {
                    if let Some(renamed) = preset_browser::renamed_gradient_key(key, text, selected).filter(|renamed| rows.iter().any(|row| row.key == *renamed)) {
                        *selected = renamed;
                    }
                }
            }
            self.selection.items.retain(|key| rows.iter().any(|row| row.key == *key));
        }
        self.exportable = preset_browser::gradient_keys_exportable(app, &self.selection.items);
        self.view = app.ui.presets_ui.picker_views.get(VIEW_KEY).copied().unwrap_or_default();
    }

    /// The actions queued since the last call.
    pub(crate) fn take_actions(&mut self) -> Vec<BoxAction> {
        self.ran_renames = std::mem::take(&mut self.renames);
        std::mem::take(&mut self.pending)
    }

    /// Queues the New button's preset (#28940).
    pub(crate) fn push_new(&mut self, name: String, stops: GradientStops) {
        self.pending.push(BoxAction::New { name, stops });
    }

    /// Selects the preset of row `key` alone and scrolls it into view, as New does with the preset it adds.
    pub(crate) fn select(&mut self, key: PresetKey) {
        self.reveal = Some(key.clone());
        self.selection = Selection::single(key);
    }

    /// Opens the folder of row `key` (every folder starts closed), so a preset added into it shows.
    pub(crate) fn open_folder(&mut self, key: PresetKey) {
        self.state.toggled.insert(key);
    }

    /// The rows selected in the box.
    #[cfg(test)]
    pub(crate) fn selected(&self) -> &[PresetKey] {
        &self.selection.items
    }

    /// Shows the box at most `room` high (its header included) and answers the preset a click loaded. `edited` is the
    /// gradient as edited, which New Gradient Preset… saves.
    pub(crate) fn show(&mut self, ui: &mut egui::Ui, room: f32, edited: &GradientStops) -> Option<Loaded> {
        let env = Env::of(ui);
        let (view, zoom, list_style) = preset_browser::picker_look(self.view, &env);
        self.state.view = view;
        self.state.zoom = zoom;
        let selected = !self.selection.items.is_empty();
        let exportable = self.exportable && selected;
        // Like the Gradients panel, Delete takes one row: with several selected it is greyed.
        let several = self.selection.items.len() > 1;
        let current_view = self.view;
        let mut gear = None;
        let heading = tl!("Presets").to_string();
        let mut browser = PresetBrowser::new(heading, Bind::bound(&mut self.state), &self.source)
            .selection(Bind::bound(&mut self.selection))
            .select(SelectMode::Multi)
            .select_groups(true)
            .cell_shape(CellShape::ratio(32, 18))
            .view_lock(view)
            .list_style(list_style)
            .default_open(DefaultOpen::None)
            .thumb_range(preset_browser::THUMB_RANGE)
            .toolbar(true)
            .search(false)
            .tools(|ui: &mut egui::Ui| gear = gear_menu(ui, current_view, exportable).or(gear))
            .delete_keys(false)
            .label_double_click_rename(true)
            .row_menu(PresetRowMenu::Host)
            .row_menu_needs_row(true)
            .row_items(move |key: &PresetKey| row_items(key, exportable, several))
            .host_version(u64::from(exportable))
            .room_height((room - LEAST_ROOM / 2.0).max(LEAST_ROOM))
            .browser_id(browser_id());
        if let Some(key) = self.reveal.take() {
            browser = browser.reveal(key);
        }
        let out = browser.show(ui);
        let mut loaded = None;
        let mut passed = Vec::new();
        for event in out.events {
            let activate = matches!(event, PresetEvent::Activate { .. });
            match event {
                // A click (or Enter) on a preset loads it; a right-click only selects it, which the browser reports as
                // a selection alone.
                PresetEvent::Select { key: PresetKey::Item(key), .. } | PresetEvent::Activate { key: PresetKey::Item(key), .. } => {
                    // A Ctrl-click that takes the row out of the selection loads nothing; Enter loads the focused row.
                    let selected = activate || self.selection.contains(&PresetKey::Item(key.clone()));
                    if let Some((_, name, stops)) = self.presets.iter().find(|(row, ..)| selected && *row == key) {
                        loaded = Some(Loaded { name: name.clone(), stops: stops.clone() });
                    }
                }
                PresetEvent::Menu { target, command, .. } => {
                    let targets = if self.selection.contains(&target) { self.selection.items.clone() } else { vec![target.clone()] };
                    let action = match (command.as_str(), &target) {
                        (menu::APPEND, _) => Some(BoxAction::AppendDefaults),
                        (menu::IMPORT, _) => Some(BoxAction::Import),
                        (menu::EXPORT, _) => Some(BoxAction::Export(targets)),
                        (menu::RENAME, _) => Some(BoxAction::Rename(target.clone())),
                        (menu::DELETE, PresetKey::Item(key)) => Some(BoxAction::Delete(key.clone())),
                        (menu::DELETE, PresetKey::Group(_)) => Some(BoxAction::DeleteGroup(target.clone())),
                        (menu::NEW_PRESET, _) => Some(BoxAction::NewPreset(edited.clone())),
                        (menu::NEW_GROUP, _) => Some(BoxAction::NewGroup),
                        _ => None,
                    };
                    self.pending.extend(action);
                }
                PresetEvent::Rename { ref key, ref text, .. } => {
                    self.renames.push((key.clone(), text.clone()));
                    passed.push(event);
                }
                // The browser keeps the selection and the open folders itself; the box has no other command.
                _ => {}
            }
        }
        if !passed.is_empty() {
            let rows = self.source.rows(ui.ctx(), &Env::of(ui)).iter().map(|row| row.key.clone()).collect();
            self.pending.push(BoxAction::Events(passed, rows));
        }
        match gear {
            Some(Gear::View(view)) => {
                self.view = view;
                self.pending.push(BoxAction::View(view));
            }
            Some(Gear::AppendDefaults) => self.pending.push(BoxAction::AppendDefaults),
            Some(Gear::Import) => self.pending.push(BoxAction::Import),
            Some(Gear::Export) => self.pending.push(BoxAction::Export(self.selection.items.clone())),
            None => {}
        }
        loaded
    }
}

/// The library as the box shows it: the folder names, the rows' source, and each preset's row key, name and stops.
fn snapshot(app: &PhotocraftApp) -> (Vec<String>, PresetSource<'static, PresetKey>, Vec<Resolved>) {
    let (fg, bg) = (app.session.tools.foreground, app.session.tools.background);
    let (names, source, presets) = preset_browser::gradient_editor_source(app);
    let presets = presets.into_iter().map(|(key, preset)| (key, preset.name.clone(), stops::of_preset(&preset, fg, bg))).collect();
    (names, source, presets)
}

/// The id of the box's browser, which its renames name.
pub(crate) fn browser_id() -> egui::Id {
    egui::Id::unique("photocraft.gradientTool.gradientEditor.presets")
}

/// The gear menu at the box's top right (#28939): the five views, then Append Default Gradients…, Import Gradients…
/// and Export Selected Gradients…, greyed while nothing exportable is selected.
fn gear_menu(ui: &mut egui::Ui, view: PickerView, exportable: bool) -> Option<Gear> {
    let label = tl!("Gradient Options").to_string();
    let gear = IconButton::new(IconId::new("settings")).label(label.clone()).tooltip(label.clone()).popup(PopupKind::Menu).show(ui);
    let mut entries: Vec<Entry<Gear>> = PickerView::ALL.map(|each| Entry::new(Gear::View(each), tl!(each.label()).to_string()).checked(each == view)).into();
    entries.extend([
        Entry::separator(),
        Entry::new(Gear::AppendDefaults, tl!("Append Default Gradients…").to_string()),
        Entry::new(Gear::Import, tl!("Import Gradients…").to_string()),
        Entry::new(Gear::Export, tl!("Export Selected Gradients…").to_string()).enabled(exportable),
    ]);
    Menu::new(label).opened_by(&gear, Trigger::Press).pick(ui, &entries).picked
}

/// A row's right-click menu (#28939): a preset's holds Rename Gradient… and Delete Gradient…, a folder's Rename
/// Group… and Delete Group…; both Append, Import and Export first and New Gradient Preset… and New Gradient Group…
/// last. A folder of an imported file's deeper levels has no name of its own to change.
fn row_items(key: &PresetKey, exportable: bool, several: bool) -> Vec<Entry<String>> {
    let item = |command: &str, label: &str| Entry::new(command.to_owned(), label.to_owned());
    let (rename, delete, editable) = match key {
        PresetKey::Item(_) => (tl!("Rename Gradient…"), tl!("Delete Gradient…"), true),
        PresetKey::Group(_) => (tl!("Rename Group…"), tl!("Delete Group…"), true),
        PresetKey::GradientFolder(_) => (tl!("Rename Group…"), tl!("Delete Group…"), false),
    };
    vec![
        item(menu::APPEND, tl!("Append Default Gradients…")),
        item(menu::IMPORT, tl!("Import Gradients…")),
        item(menu::EXPORT, tl!("Export Selected Gradients…")).enabled(exportable),
        item(menu::RENAME, rename).enabled(editable),
        item(menu::DELETE, delete).enabled(editable && !several),
        Entry::separator(),
        item(menu::NEW_PRESET, tl!("New Gradient Preset…")),
        item(menu::NEW_GROUP, tl!("New Gradient Group…")),
    ]
}

/// The prompt tag of Delete Gradient… in the editor: the preset's row key and name.
struct PendingEditorDelete {
    key: String,
    name: String,
}

/// What the box's actions leave for the editor ([`run`]): the row to select alone (the preset New or New Gradient
/// Preset… added), the folder to open for it, and the name New saved the gradient under.
#[derive(Debug, Default)]
pub(crate) struct Ran {
    pub(crate) select: Option<PresetKey>,
    pub(crate) open: Option<PresetKey>,
    pub(crate) saved: Option<String>,
}

/// Runs `actions` of the editor's box `dialog` with the app.
pub(crate) fn run(app: &mut PhotocraftApp, ctx: &egui::Context, dialog: craft::ui::dialog::DialogId, actions: Vec<BoxAction>) -> Ran {
    let mut ran = Ran::default();
    for action in actions {
        match action {
            BoxAction::AppendDefaults => preset_browser::ask_append_default_gradients(app, Some(dialog)),
            BoxAction::Import => preset_browser::import_gradients(app, Some(dialog)),
            BoxAction::Export(keys) => preset_browser::export_gradient_keys(app, &keys),
            BoxAction::Rename(key) => PresetBrowser::request_rename(ctx, browser_id(), &key),
            BoxAction::Delete(key) => ask_to_delete(app, dialog, key),
            BoxAction::DeleteGroup(key) => {
                let names = group_names(app);
                preset_browser::apply_gradient_events(app, ctx, &names, &[], vec![PresetEvent::Delete(key)]);
            }
            BoxAction::NewPreset(edited) => {
                let mut params = stops::new_preset_params(&edited);
                params["name"] = json!("Custom");
                if let Some((name, group)) = new_preset(app, params) {
                    let key = PresetKey::Item(preset_browser::gradient_component(&name));
                    PresetBrowser::request_rename(ctx, browser_id(), &key);
                    ran.open = group.map(|group| PresetKey::Group(preset_browser::gradient_component(&group)));
                    ran.select = Some(key);
                }
            }
            BoxAction::NewGroup => match app.run("gradient.presets.edit", json!({"action": "newGroup", "name": "Group"})) {
                Ok(reply) => {
                    if let Some(group) = reply.get("group").and_then(Value::as_str) {
                        PresetBrowser::request_rename(ctx, browser_id(), &PresetKey::Group(preset_browser::gradient_component(group)));
                    }
                }
                Err(error) => report(app, error),
            },
            BoxAction::View(view) => {
                if view == PickerView::default() {
                    app.ui.presets_ui.picker_views.remove(VIEW_KEY);
                } else {
                    app.ui.presets_ui.picker_views.insert(VIEW_KEY.to_string(), view);
                }
            }
            BoxAction::Events(events, rows) => {
                let names = group_names(app);
                preset_browser::apply_gradient_events(app, ctx, &names, &rows, events);
            }
            BoxAction::New { name, stops: edited } => {
                let mut params = stops::new_preset_params(&edited);
                params["outside"] = json!(true);
                if !name.trim().is_empty() {
                    params["name"] = json!(name);
                }
                if let Some((name, _)) = new_preset(app, params) {
                    // The box's selection changes away from the focus, which stays on New: a live region says so.
                    let note = crate::i18n::fmt(tl!("Gradient {name} added"), &[("name", &name)]);
                    craft::ui::runtime::access::announce(ctx, note, craft::ui::runtime::access::Politeness::Polite);
                    ran.select = Some(PresetKey::Item(preset_browser::gradient_component(&name)));
                    ran.saved = Some(name);
                }
            }
        }
    }
    ran
}

/// The Gradients panel's folder names, which its commands take.
fn group_names(app: &PhotocraftApp) -> Vec<String> {
    preset_browser::gradient_editor_source(app).0
}

/// Runs `gradient.presets.new` with `params` (no `action`) and answers the new preset's name and its folder (`None`
/// outside every folder).
fn new_preset(app: &mut PhotocraftApp, mut params: Value) -> Option<(String, Option<String>)> {
    if let Value::Object(fields) = &mut params {
        fields.remove("action");
    }
    match app.run("gradient.presets.new", params) {
        Ok(reply) => {
            let name = reply.get("name").and_then(Value::as_str)?.to_owned();
            Some((name, reply.get("group").and_then(Value::as_str).map(str::to_owned)))
        }
        Err(error) => {
            report(app, error);
            None
        }
    }
}

/// Delete Gradient… in the editor (#28939): asks "Delete the gradient “<name>”?" over the editor, with OK and Cancel.
fn ask_to_delete(app: &mut PhotocraftApp, dialog: craft::ui::dialog::DialogId, key: String) {
    let Some(name) = preset_browser::gradient_of_key(&app.session.presets().gradients, &key).map(|preset| preset.name.clone()) else {
        crate::dialogs::alerts::report_error(app, tl!("The gradient changed. Choose it again to delete it."));
        return;
    };
    let prompt = StandardPrompt::custom(crate::i18n::fmt(tl!("Delete the gradient “{name}”?"), &[("name", &name)]))
        .title(tl!("Gradient Editor").to_owned())
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .tag(PendingEditorDelete { key, name });
    if crate::dialogs::alerts::open_prompt_under(app, prompt, Some(dialog)).is_err() {
        crate::dialogs::alerts::report_error(app, tl!("Answer the open question first, then delete the gradient again."));
    }
}

/// The answer of Delete Gradient… in the editor: OK deletes the preset as the Gradients panel does, Cancel keeps it. A
/// preset renamed or removed while the question was open is not the one asked about, so OK deletes nothing.
pub(crate) fn answer_delete(app: &mut PhotocraftApp, ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(PendingEditorDelete { key, name }) = answer.take_tag::<PendingEditorDelete>() else { return false };
    if answer.choice == PromptChoice::Proceed {
        if preset_browser::gradient_of_key(&app.session.presets().gradients, &key).is_some_and(|preset| preset.name == name) {
            let names = group_names(app);
            preset_browser::apply_gradient_events(app, ctx, &names, &[], vec![PresetEvent::Delete(PresetKey::Item(key))]);
        } else {
            crate::dialogs::alerts::report_error(app, tl!("The gradient changed. Choose it again to delete it."));
        }
    }
    true
}

fn report(app: &mut PhotocraftApp, error: String) {
    app.ui.status_error = true;
    app.ui.status = error;
}
