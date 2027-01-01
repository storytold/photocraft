//! The Adjustments panel's tabs and its Presets tab (#27430): the presets by group, each a tile that shows the preset
//! on a sample picture drawn in code. A click on a tile, or Enter on the one the arrow keys reached, runs `adjustment.presets.apply`, which adds
//! the preset's group of adjustment layers in one history state. A preset the document does not take is disabled:
//! its picture is veiled and crossed by a diagonal line, and its tooltip says why.
//!
//! The recipes, their names and the sample picture are PhotoCraft's own (`photocraft_engine::cmd::adjustment_presets_cmds`).
//!
//! Own presets and groups (#27438): the buttons above the grid save the selected adjustment layers as a preset, add a
//! group and delete the selected preset or group; a right click on a tile, or on a group header or its "…" button,
//! offers Rename and Delete. Delete asks first. Groups nest: a group's groups follow its presets, indented.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

use craft::behavior::{DisplayOrder, IconId, ItemSource, Selection, SelectionChange};
use craft::ui::buttons::IconButton;
use craft::ui::contract::overlay::{Anchor, Trigger};
use craft::ui::contract::{ActivateOn, Bind, CollectionEvent, Entry, Props as _, SelectMode, Show as _, ShowCollection as _, TooltipSpec};
use craft::ui::list::{ThumbAspect, ThumbPoints, ThumbSize};
use craft::ui::menu::Menu;
use craft::ui::runtime::access::{Politeness, announce};
use craft::ui::runtime::env::Label;
use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
use craft::ui::tabs::{Tab, TabKind, TabStrip};
use craft::ui::tile_grid::{CaptionPlace, GridEvent, Tile, TileGrid, TileGroup};
use photocraft_color::ColorMode;
use photocraft_engine::cmd::adjustment_presets_cmds::{
    APPLY, GROUPS, LibGroup, LibPreset, NEW_GROUP, Preset, SAVE, decode_picture, layer_commands, layer_label, library, savable, save_refusal, thumbnail,
    unavailable_preset,
};
use serde_json::json;

use crate::PhotocraftApp;
use crate::dialogs::adjustment_preset_dialogs::{Made, Naming, ask_delete, ask_name, made_id};

/// The panel's pages, in the order of their tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Page {
    Presets,
    Single,
}

/// Whether the Presets tab is the one shown, kept across sessions. Off until picked: which tab a new profile opens
/// on is not measured, so the panel opens on the single adjustments it has always shown.
const PRESETS_SHOWN: SaveKey = SaveKey::new("photocraft.adjustments.presetsTab");

/// The side of a tile's picture, in points.
const TILE_SIDE: u16 = 60;

/// The side of the pictures as rendered, in pixels: twice the tile, for a display of two pixels to the point.
const PICTURE_SIDE: u32 = 120;

/// The two tabs, in order.
struct Pages;

impl DisplayOrder<usize> for Pages {
    fn len(&self) -> usize {
        2
    }
    fn key(&self, at: usize) -> usize {
        at
    }
    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < 2).then_some(*key)
    }
    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(tab_name(at)))
    }
}

impl ItemSource<usize> for Pages {}

fn tab_name(at: usize) -> &'static str {
    if at == 0 { tl!("Presets") } else { tl!("Single adjustments") }
}

/// Shows the panel's tab strip and returns the page to draw under it.
pub(super) fn tabs(ui: &mut egui::Ui) -> Page {
    let mut presets = saved_value::<bool>(ui.ctx(), &PRESETS_SHOWN);
    let strip = TabStrip::new(Label::from(tl!("Adjustments pages")))
        .kind(TabKind::Text)
        .shown(usize::from(!presets))
        .show_items(ui, &Pages, &mut |key, _| Tab::new(Label::from(tab_name(*key))));
    for event in strip.response.events {
        if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
            && let Some(key) = keys.into_iter().last()
            && presets != (key == 0)
        {
            presets = key == 0;
            set_saved_value(ui.ctx(), &PRESETS_SHOWN, presets);
            ui.ctx().request_repaint();
        }
    }
    if presets { Page::Presets } else { Page::Single }
}

/// Whether each built-in group was closed, as the Presets tab kept it before groups had ids: read while the map of
/// [`CLOSED`] has no entry for the group.
static OLD_CLOSED: [SaveKey; 4] = [
    SaveKey::new("photocraft.adjustments.presets.closed.tone"),
    SaveKey::new("photocraft.adjustments.presets.closed.color"),
    SaveKey::new("photocraft.adjustments.presets.closed.monochrome"),
    SaveKey::new("photocraft.adjustments.presets.closed.stylized"),
];

/// Which groups are closed, by group id, kept across sessions. A group with no entry is open: a built-in one, and one
/// made without the panel; a group made in the panel starts closed ([`take_made`]).
const CLOSED: SaveKey = SaveKey::new("photocraft.adjustments.presets.closedGroups");

/// A tile: a preset as the grid shows it.
struct Item {
    id: String,
    name: String,
    /// The built-in preset, whose picture is drawn from its recipe.
    builtin: Option<&'static Preset>,
    /// Why the active document does not take it.
    reason: Option<String>,
}

/// A group header as the grid shows it.
struct Header {
    id: String,
    name: String,
}

/// The library as the grid takes it: the groups depth first, each header followed by its presets, then by the groups
/// in it. The groups of a closed group are left out.
struct Shown {
    items: Vec<Item>,
    headers: Vec<Header>,
    groups: Vec<TileGroup<usize>>,
}

/// A group's name as shown: a built-in group's own name translated.
fn group_name(group: &LibGroup) -> String {
    if group.builtin_name() { tl!(&group.name).to_string() } else { group.name.clone() }
}

/// A preset's name as its tile, its tooltip and a screen reader give it: a built-in preset's own name translated.
fn preset_name(preset: &LibPreset) -> String {
    if preset.builtin_name() { tl!(&preset.name).to_string() } else { preset.name.clone() }
}

/// Whether the group is closed.
fn is_closed(ctx: &egui::Context, closed: &BTreeMap<String, bool>, group: &LibGroup) -> bool {
    closed.get(&group.id).copied().unwrap_or_else(|| {
        let old = group.builtin.and_then(|name| GROUPS.iter().position(|known| *known == name)).and_then(|at| OLD_CLOSED.get(at));
        old.is_some_and(|key| saved_value::<bool>(ctx, key))
    })
}

impl Shown {
    fn new(app: &PhotocraftApp, ctx: &egui::Context) -> Self {
        let closed = pruned_closed(app, ctx);
        let mut shown = Shown { items: Vec::new(), headers: Vec::new(), groups: Vec::new() };
        let mut runs = Vec::new();
        shown.walk(app, ctx, &closed, &library(&app.session).groups, 0, &mut runs);
        let tiles = shown.items.len();
        shown.groups = runs
            .into_iter()
            .enumerate()
            .map(|(at, (start, count, open, depth))| {
                let title = shown.headers.get(at).map(|header| header.name.clone()).unwrap_or_default();
                TileGroup::new(tiles + at, start, count, title).open(open).depth(depth)
            })
            .collect();
        shown
    }

    fn walk(
        &mut self,
        app: &PhotocraftApp,
        ctx: &egui::Context,
        closed: &BTreeMap<String, bool>,
        groups: &[LibGroup],
        depth: usize,
        runs: &mut Vec<(usize, usize, bool, usize)>,
    ) {
        for group in groups {
            let open = !is_closed(ctx, closed, group);
            runs.push((self.items.len(), group.presets.len(), open, depth));
            self.headers.push(Header { id: group.id.clone(), name: group_name(group) });
            for preset in &group.presets {
                let reason = greyed_reason(app, preset);
                self.items.push(Item { id: preset.id.clone(), name: preset_name(preset), builtin: preset.builtin(), reason });
            }
            // The library caps how deep groups nest.
            if open {
                self.walk(app, ctx, closed, &group.groups, depth + 1, runs);
            }
        }
    }

    /// The key of a tile or header by the id of its preset or group.
    fn key_of(&self, picked: &Picked) -> Option<usize> {
        match picked {
            Picked::Preset(id) => self.items.iter().position(|item| item.id == *id),
            Picked::Group(id) => self.headers.iter().position(|header| header.id == *id).map(|at| self.items.len() + at),
        }
    }
}

impl DisplayOrder<usize> for Shown {
    fn len(&self) -> usize {
        self.items.len()
    }
    fn key(&self, at: usize) -> usize {
        at
    }
    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.items.len()).then_some(*key)
    }
    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.items.get(at).map(|item| Cow::Borrowed(item.name.as_str()))
    }
}

impl ItemSource<usize> for Shown {}

/// What is selected in the panel: where a new preset or group goes, and what the trash deletes.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Picked {
    Preset(String),
    Group(String),
}

fn picked_id() -> egui::Id {
    egui::Id::unique("photocraft.adjustments.presets.picked")
}

/// The selection, when the library still holds it.
fn picked(app: &PhotocraftApp, ctx: &egui::Context) -> Option<Picked> {
    let picked = ctx.data(|data| data.get_temp::<Option<Picked>>(picked_id())).flatten()?;
    let library = library(&app.session);
    let held = match &picked {
        Picked::Preset(id) => library.preset(id).is_some(),
        Picked::Group(id) => library.group(id).is_some(),
    };
    held.then_some(picked)
}

fn set_picked(ctx: &egui::Context, picked: Option<Picked>) {
    ctx.data_mut(|data| data.insert_temp(picked_id(), picked));
}

/// Drops the pick when it is a preset.
fn clear_preset_pick(ctx: &egui::Context) {
    let preset = ctx.data(|data| data.get_temp::<Option<Picked>>(picked_id())).flatten().is_some_and(|picked| matches!(picked, Picked::Preset(_)));
    if preset {
        set_picked(ctx, None);
    }
}

/// The group a new preset or group goes in: the selected group, or the selected preset's.
fn target_group(app: &PhotocraftApp, picked: Option<&Picked>) -> Option<String> {
    match picked? {
        Picked::Group(id) => Some(id.clone()),
        Picked::Preset(id) => library(&app.session).preset(id).map(|(group, _)| group.id.clone()),
    }
}

/// Which groups are closed, without the entries of groups the library no longer holds: an id is made anew when the
/// stored presets fail to load, so a leftover entry would close another group. Not pruned before the stored presets are
/// loaded, when the library holds only what was made since.
fn pruned_closed(app: &PhotocraftApp, ctx: &egui::Context) -> BTreeMap<String, bool> {
    fn ids(groups: &[LibGroup], out: &mut std::collections::HashSet<String>) {
        for group in groups {
            out.insert(group.id.clone());
            ids(&group.groups, out);
        }
    }
    let mut closed = saved_value::<BTreeMap<String, bool>>(ctx, &CLOSED);
    let library = library(&app.session);
    // Before the load the states of the groups made since are the ones kept for this session.
    closed.extend(ctx.data(|data| data.get_temp::<BTreeMap<String, bool>>(early_closed_id())).unwrap_or_default());
    if library.is_attached() {
        let mut held = std::collections::HashSet::new();
        ids(&library.groups, &mut held);
        let before = closed.len();
        closed.retain(|id, _| held.contains(id));
        if closed.len() != before {
            set_saved_value(ctx, &CLOSED, closed.clone());
        }
    }
    closed
}

/// Records that the group is closed or open. While the stored presets load, an id the panel or a command made may name
/// another group once they do, so its state is kept for this session only, and moves to the group's new id at the load.
fn set_closed(ctx: &egui::Context, id: &str, closed: bool) {
    let waiting = ctx.data(|data| data.get_temp::<bool>(waiting_id())).unwrap_or(false);
    if waiting && (id.starts_with("own.") || id.starts_with("group.")) {
        ctx.data_mut(|data| data.get_temp_mut_or_default::<BTreeMap<String, bool>>(early_closed_id()).insert(id.to_owned(), closed));
    } else {
        let mut map = saved_value::<BTreeMap<String, bool>>(ctx, &CLOSED);
        map.insert(id.to_owned(), closed);
        set_saved_value(ctx, &CLOSED, map);
    }
    ctx.request_repaint();
}

/// The first of "Preset 1", "Preset 2"… (or "Group …") no preset or group is named.
fn first_free_name(app: &PhotocraftApp, word: &str) -> String {
    fn names(groups: &[LibGroup], out: &mut std::collections::HashSet<String>) {
        for group in groups {
            out.insert(group.name.clone());
            out.extend(group.presets.iter().map(|preset| preset.name.clone()));
            names(&group.groups, out);
        }
    }
    let mut taken = std::collections::HashSet::new();
    names(&library(&app.session).groups, &mut taken);
    (1..).map(|n| format!("{word} {n}")).find(|name| !taken.contains(name)).unwrap_or_else(|| format!("{word} 1"))
}

/// The pictures, by preset id: a built-in preset's drawn from its recipe, an own preset's from the picture it keeps.
/// Made once per preset: a preset's picture never changes, and an id is not reused, except across the load of the stored
/// presets ([`forget_ids_on_load`]).
fn pictures(ctx: &egui::Context, app: &PhotocraftApp, items: &[Item]) -> HashMap<String, Option<egui::TextureHandle>> {
    let id = pictures_id();
    let mut pictures = ctx.data(|data| data.get_temp::<HashMap<String, Option<egui::TextureHandle>>>(id)).unwrap_or_default();
    // A deleted preset's picture goes; a preset in a closed group keeps its own.
    fn ids(groups: &[LibGroup], out: &mut std::collections::HashSet<String>) {
        for group in groups {
            out.extend(group.presets.iter().map(|preset| preset.id.clone()));
            ids(&group.groups, out);
        }
    }
    let mut live = std::collections::HashSet::new();
    ids(&library(&app.session).groups, &mut live);
    let before = pictures.len();
    pictures.retain(|id, _| live.contains(id));
    let mut made = pictures.len() != before;
    for item in items {
        if pictures.contains_key(&item.id) {
            continue;
        }
        let image = match item.builtin {
            Some(preset) => {
                let side = PICTURE_SIDE as usize;
                thumbnail(Some(preset), PICTURE_SIDE).ok().filter(|rgba| rgba.len() == side * side * 4).map(|rgba| ([side, side], rgba))
            }
            None => library(&app.session)
                .preset(&item.id)
                .and_then(|(_, preset)| preset.picture().cloned())
                .and_then(|png| decode_picture(&png))
                .map(|(width, height, rgba)| ([width as usize, height as usize], rgba)),
        };
        let texture = image.map(|(size, rgba)| {
            ctx.load_texture(format!("adjustment-preset-{}", item.id), egui::ColorImage::from_rgba_unmultiplied(size, &rgba), egui::TextureOptions::LINEAR)
        });
        pictures.insert(item.id.clone(), texture);
        made = true;
    }
    if made {
        ctx.data_mut(|data| data.insert_temp(id, pictures.clone()));
    }
    pictures
}

/// The ids of the groups that hold the group `id`, outermost first; `None` when no group is `id`.
fn holders(groups: &[LibGroup], id: &str) -> Option<Vec<String>> {
    groups.iter().find_map(|group| {
        if group.id == id {
            return Some(Vec::new());
        }
        let mut path = holders(&group.groups, id)?;
        path.insert(0, group.id.clone());
        Some(path)
    })
}

/// Takes what the name dialog just made: it becomes the selection. A new group starts closed; the group a new preset
/// or group went in opens, with the groups that hold it, so it shows.
fn take_made(app: &PhotocraftApp, ctx: &egui::Context) {
    let Some(made) = ctx.data_mut(|data| data.remove_temp::<Option<Made>>(made_id())).flatten() else { return };
    let picked = match made.command {
        SAVE => Picked::Preset(made.id),
        NEW_GROUP => {
            set_closed(ctx, &made.id, true);
            Picked::Group(made.id)
        }
        _ => return,
    };
    if let Some(group) = &made.group {
        let groups = &library(&app.session).groups;
        for holder in holders(groups, group).unwrap_or_default().iter().chain(std::iter::once(group)) {
            set_closed(ctx, holder, false);
        }
    }
    set_picked(ctx, Some(picked));
}

/// Why the tile of `preset` is greyed: the document does not take it, or the app greys one of its adjustments, as the
/// single adjustments page does (an open transform box greys the Layer menu, for one).
fn greyed_reason(app: &PhotocraftApp, preset: &LibPreset) -> Option<String> {
    unavailable_preset(&app.session, preset).or_else(|| {
        let id = layer_commands(preset).into_iter().find(|id| !crate::menus::is_enabled(app, id))?;
        let mode = app.session.active().map_or(ColorMode::Rgb, |state| state.doc.mode);
        Some(format!("{}: {}", layer_label(preset, &id, mode), tl!(&crate::shortcut_dispatch::disabled_reason(app, &id))))
    })
}

/// Ids made before the stored presets loaded are made anew when they load, and the stored presets may use them for
/// other entries: what the panel keeps by id (the selection, the pictures, a menu, the states of groups made since, a
/// group or preset just made) starts over or moves to the new id then. A session with no store to load keeps its ids.
fn forget_ids_on_load(app: &PhotocraftApp, ctx: &egui::Context) {
    let id = egui::Id::unique("photocraft.adjustments.presets.generation");
    let library = library(&app.session);
    let generation = library.generation();
    ctx.data_mut(|data| data.insert_temp(waiting_id(), !library.is_attached()));
    if ctx.data(|data| data.get_temp::<u32>(id)).is_some_and(|before| before != generation) {
        set_picked(ctx, None);
        ctx.data_mut(|data| {
            data.remove::<HashMap<String, Option<egui::TextureHandle>>>(pictures_id());
            data.insert_temp::<Option<GroupMenu>>(group_menu_id(), None);
            data.insert_temp::<Option<String>>(tile_menu_id(), None);
        });
        // A group or preset just made keeps its selection under its new id.
        if let Some(made) = ctx.data_mut(|data| data.remove_temp::<Option<Made>>(made_id())).flatten() {
            let moved = library.remapped(&made.id).map(|new| Made { id: new, group: made.group.as_deref().and_then(|group| library.remapped(group)), ..made });
            ctx.data_mut(|data| data.insert_temp(made_id(), moved));
        }
        // The states of the groups made before the load go to their new ids; the stored groups keep theirs.
        let early = ctx.data_mut(|data| data.remove_temp::<BTreeMap<String, bool>>(early_closed_id())).unwrap_or_default();
        if !early.is_empty() {
            let mut closed = saved_value::<BTreeMap<String, bool>>(ctx, &CLOSED);
            for (old, state) in early {
                if let Some(new) = library.remapped(&old) {
                    closed.insert(new, state);
                }
            }
            set_saved_value(ctx, &CLOSED, closed);
        }
    }
    ctx.data_mut(|data| data.insert_temp(id, generation));
}

fn waiting_id() -> egui::Id {
    egui::Id::unique("photocraft.adjustments.presets.waiting")
}

fn early_closed_id() -> egui::Id {
    egui::Id::unique("photocraft.adjustments.presets.closedBeforeLoad")
}

/// The preset a tile menu was opened on, so a menu left open across the load does not act on another preset.
fn tile_menu_id() -> egui::Id {
    egui::Id::unique("photocraft.adjustments.presets.tileMenu")
}

fn pictures_id() -> egui::Id {
    egui::Id::unique("photocraft.adjustments.presets.pictures")
}

/// The three buttons above the grid: New Preset, New Group and Delete.
fn buttons(app: &mut PhotocraftApp, ui: &mut egui::Ui, picked: Option<&Picked>) {
    ui.horizontal(|ui| {
        let save = IconButton::new(IconId::new("plus"))
            .label(Label::from(tl!("Create a new preset")))
            .tooltip(tl!("Create a new preset"))
            .enabled(savable(&app.session))
            .show(ui);
        let group =
            IconButton::new(IconId::new("folder")).label(Label::from(tl!("Create a new preset group"))).tooltip(tl!("Create a new preset group")).show(ui);
        let delete = IconButton::new(IconId::new("trash")).label(Label::from(tl!("Delete"))).tooltip(tl!("Delete")).enabled(picked.is_some()).show(ui);
        if save.clicked() {
            // Save's refusal of these layers is shown now, not after a name is typed.
            if let Some(reason) = save_refusal(&app.session) {
                app.ui.status = reason;
                app.ui.status_error = true;
            } else {
                let name = first_free_name(app, tl!("Preset"));
                ask_name(app, Naming::Preset { group: target_group(app, picked) }, name);
            }
        }
        if group.clicked() {
            // A full library or a loading one that keeps no more changes is said now, not after a name is typed.
            if let Some(reason) = library(&app.session).refusal(NEW_GROUP) {
                app.ui.status = reason;
                app.ui.status_error = true;
            } else {
                let name = first_free_name(app, tl!("Group"));
                ask_name(app, Naming::Group { parent: target_group(app, picked) }, name);
            }
        }
        if delete.clicked()
            && let Some(picked) = picked
        {
            ask_delete_picked(app, picked);
        }
    });
}

fn ask_delete_picked(app: &mut PhotocraftApp, picked: &Picked) {
    let library = library(&app.session);
    let (name, group) = match picked {
        Picked::Preset(id) => (library.preset(id).map(|(_, preset)| preset_name(preset)), false),
        Picked::Group(id) => (library.group(id).map(group_name), true),
    };
    let Some(name) = name else { return };
    let id = match picked {
        Picked::Preset(id) | Picked::Group(id) => id.clone(),
    };
    ask_delete(app, id, &name, group);
}

fn ask_rename(app: &mut PhotocraftApp, picked: &Picked) {
    let library = library(&app.session);
    let (name, group) = match picked {
        Picked::Preset(id) => (library.preset(id).map(|(_, preset)| preset_name(preset)), false),
        Picked::Group(id) => (library.group(id).map(group_name), true),
    };
    let Some(name) = name else { return };
    let id = match picked {
        Picked::Preset(id) | Picked::Group(id) => id.clone(),
    };
    ask_name(app, Naming::Rename { id, group }, name);
}

const MENU_RENAME: &str = "rename";
const MENU_DELETE: &str = "delete";

fn menu_entries() -> [Entry<String>; 2] {
    [Entry::new(MENU_RENAME.to_owned(), tl!("Rename…").to_string()), Entry::new(MENU_DELETE.to_owned(), tl!("Delete…").to_string())]
}

fn run_menu_row(app: &mut PhotocraftApp, row: &str, picked: &Picked) {
    match row {
        MENU_RENAME => ask_rename(app, picked),
        MENU_DELETE => ask_delete_picked(app, picked),
        _ => {}
    }
}

/// The open menu of a group: its id and where it hangs.
#[derive(Clone, Debug, PartialEq)]
struct GroupMenu {
    group: String,
    at: egui::Pos2,
}

fn group_menu_id() -> egui::Id {
    egui::Id::unique("photocraft.adjustments.presets.groupMenu")
}

/// The side of a group header's "…", in points.
const MORE_SIDE: f32 = 20.0;

/// Where a header's "…" is: at its end.
fn more_rect(header: egui::Rect) -> egui::Rect {
    egui::Rect::from_center_size(egui::pos2(header.right() - MORE_SIDE * 0.5 - 4.0, header.center().y), egui::vec2(MORE_SIDE, MORE_SIDE))
}

/// The Presets page: the three buttons and the groups with their tiles. A pick on a tile the document takes applies
/// its preset; a right click on a tile, or on a group header or its "…" button, offers Rename and Delete.
pub(super) fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    forget_ids_on_load(app, &ctx);
    take_made(app, &ctx);
    let picked = picked(app, &ctx);
    buttons(app, ui, picked.as_ref());
    let shown = Shown::new(app, &ctx);
    let pictures = pictures(&ctx, app, &shown.items);
    let selection = picked.as_ref().and_then(|picked| shown.key_of(picked)).map_or_else(Selection::default, Selection::single);
    let grid = TileGrid::<usize>::new(tl!("Adjustment presets"))
        .thumb_size(ThumbSize::Custom(ThumbPoints::new(TILE_SIDE)))
        .caption(CaptionPlace::Below)
        .name_lines(2)
        .select(SelectMode::Single)
        .selection(Bind::given(selection))
        .activate(ActivateOn::Click)
        .groups(&shown.groups)
        .collapsible()
        .natural_height(true);
    let out = grid.show_items(ui, &shown, &mut |key, _| {
        let Some(item) = shown.items.get(*key) else { return Tile::new(Label::Empty) };
        let name = item.name.clone();
        let texture = pictures.get(&item.id).cloned().flatten();
        let refused = item.reason.is_some();
        let mut tooltip = TooltipSpec::new(name.clone());
        let mut tile = Tile::new(name.clone());
        if let Some(reason) = &item.reason {
            let reason = tl!(reason).to_string();
            tooltip = tooltip.disabled_text(crate::i18n::fmt(tl!("{name} (not available: {reason})"), &[("name", &name), ("reason", &reason)]));
            tile = tile.enabled(false).description(reason);
        }
        tile.tooltip(tooltip).thumb(ThumbAspect::SQUARE, move |cx, rect| {
            if let Some(texture) = &texture {
                // An own preset's picture keeps its document's proportions, centred in the square.
                let size = texture.size_vec2();
                let scale = (rect.width() / size.x.max(1.0)).min(rect.height() / size.y.max(1.0));
                let inner = egui::Rect::from_center_size(rect.center(), size * scale);
                cx.picture(texture.id(), inner, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), 0.0);
            }
            if refused {
                // More than colour: a veil in the surface's colour and a line from corner to corner.
                let tokens = crate::theme::Tokens::get(cx.painter.ctx());
                cx.painter.rect_filled(rect, 0.0, tokens.dock.gamma_multiply(0.6));
                cx.painter.line_segment([rect.left_bottom(), rect.right_top()], egui::Stroke::new(1.5, tokens.text));
            }
        })
    });
    let header_of = |group: usize| shown.headers.get(group).map(|header| header.id.clone());
    for event in &out.events {
        match event {
            GridEvent::GroupOpen { group, open } => {
                if let Some(id) = header_of(*group) {
                    set_closed(&ctx, &id, !open);
                }
            }
            GridEvent::GroupPicked { group, .. } => {
                let Some(id) = header_of(*group) else { continue };
                let header = out.headers.iter().find(|(at, _)| at == group).map(|(_, rect)| *rect);
                // Only a click reaches the "…": a pick by the keyboard toggles the group wherever the pointer rests.
                let clicked = ctx.input(|input| input.pointer.primary_released());
                let on_more = header.zip(ctx.input(|input| input.pointer.interact_pos())).filter(|(rect, at)| clicked && more_rect(*rect).contains(*at));
                if let Some((rect, _)) = on_more {
                    set_picked(&ctx, Some(Picked::Group(id.clone())));
                    ctx.data_mut(|data| data.insert_temp(group_menu_id(), Some(GroupMenu { group: id, at: more_rect(rect).left_bottom() })));
                    continue;
                }
                // A click anywhere on the header toggles the group and selects it.
                let closed = shown.groups.get(*group).is_some_and(|group| !group.open);
                set_closed(&ctx, &id, !closed);
                set_picked(&ctx, Some(Picked::Group(id)));
            }
            GridEvent::GroupMenu { group, at, .. } => {
                if let Some(id) = header_of(*group) {
                    set_picked(&ctx, Some(Picked::Group(id.clone())));
                    ctx.data_mut(|data| data.insert_temp(group_menu_id(), Some(GroupMenu { group: id, at: *at })));
                }
            }
            _ => {}
        }
    }
    // Each header shown ends in a "…" that opens the same menu (a click on it, not a toggle of the group). The selected
    // group's header is outlined.
    let visible = out.response.response.rect;
    let tokens = crate::theme::Tokens::get(&ctx);
    let painter = ui.painter().with_clip_rect(visible);
    for (group, rect) in &out.headers {
        let Some(header) = shown.headers.get(*group) else { continue };
        if picked.as_ref() == Some(&Picked::Group(header.id.clone())) {
            painter.rect_stroke(rect.shrink(1.0), 2.0, egui::Stroke::new(1.5, tokens.accent), egui::StrokeKind::Inside);
        }
        let more = more_rect(*rect);
        for dot in [-5.0, 0.0, 5.0] {
            painter.circle_filled(more.center() + egui::vec2(dot, 0.0), 1.5, tokens.text);
        }
    }
    for event in out.response.events {
        match event {
            // A cleared selection clears the pick, so Delete has no target the user dropped.
            // (a header pick made in this pass stays: only a preset pick is dropped).
            CollectionEvent::Selection { change: SelectionChange::Clear, .. } => clear_preset_pick(&ctx),
            CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } if keys.is_empty() => clear_preset_pick(&ctx),
            CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } => {
                if let Some(item) = keys.into_iter().last().and_then(|key| shown.items.get(key)) {
                    set_picked(&ctx, Some(Picked::Preset(item.id.clone())));
                }
            }
            CollectionEvent::ContextMenu(request) => {
                if let Some(item) = shown.items.get(request.key) {
                    set_picked(&ctx, Some(Picked::Preset(item.id.clone())));
                    ctx.data_mut(|data| data.insert_temp::<Option<String>>(tile_menu_id(), Some(item.id.clone())));
                }
            }
            CollectionEvent::Activate(key) => {
                let Some(item) = shown.items.get(key) else { continue };
                set_picked(&ctx, Some(Picked::Preset(item.id.clone())));
                if item.reason.is_some() {
                    continue;
                }
                match app.run(APPLY, json!({"preset": item.id})) {
                    // The group lands in the Layers panel, away from the focus: a screen reader hears it.
                    Ok(_) => announce(&ctx, crate::i18n::fmt(tl!("Preset {name} applied."), &[("name", &item.name)]), Politeness::Polite),
                    Err(err) => {
                        app.ui.status = err;
                        app.ui.status_error = true;
                    }
                }
            }
            _ => {}
        }
    }
    // A tile's menu shows while the grid reports its request.
    let menu_for = ctx.data(|data| data.get_temp::<Option<String>>(tile_menu_id())).flatten();
    if let Some(item) = out.response.menu.as_ref().and_then(|request| shown.items.get(request.key)).filter(|item| menu_for.as_ref() == Some(&item.id)) {
        let picked = Picked::Preset(item.id.clone());
        let entries = menu_entries();
        if let Some(row) = Menu::context(tl!("Preset"), &out.response.response).pick(ui, &entries).picked {
            run_menu_row(app, &row, &picked);
        }
    }
    group_menu(app, ui, &out.response.response);
}

/// The open group menu, hanging where it was asked for.
fn group_menu(app: &mut PhotocraftApp, ui: &mut egui::Ui, grid: &egui::Response) {
    let ctx = ui.ctx().clone();
    let Some(menu) = ctx.data(|data| data.get_temp::<Option<GroupMenu>>(group_menu_id())).flatten() else { return };
    if library(&app.session).group(&menu.group).is_none() {
        ctx.data_mut(|data| data.insert_temp::<Option<GroupMenu>>(group_menu_id(), None));
        return;
    }
    let mut open = true;
    let entries = menu_entries();
    let shown = Menu::new(tl!("Preset group")).opened_by(grid, Trigger::Manual).anchor(Anchor::Point(menu.at)).open(Bind::bound(&mut open)).pick(ui, &entries);
    if let Some(row) = shown.picked {
        ctx.data_mut(|data| data.insert_temp::<Option<GroupMenu>>(group_menu_id(), None));
        run_menu_row(app, &row, &Picked::Group(menu.group));
    } else if !open || shown.closed.is_some() {
        ctx.data_mut(|data| data.insert_temp::<Option<GroupMenu>>(group_menu_id(), None));
    }
}

#[cfg(test)]
#[path = "adjustment_presets_tab_tests.rs"]
mod adjustment_presets_tab_tests;

#[cfg(test)]
#[path = "adjustment_presets_save_ui_tests.rs"]
mod adjustment_presets_save_ui_tests;
