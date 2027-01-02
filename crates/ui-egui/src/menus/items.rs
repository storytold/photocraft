use craft::i18n::Words;
use craft::keymap::{Chord, CommandRef, Mods};
use craft::menu::{
    Alternate, Customization, ItemKind, ItemRole, LanguageChoice, LanguageLabels, LanguageMenu, LayoutOptions, MenuBar, MenuRole, Node, Platforms, Row, Target,
    ThemeLabels, from_items, layout,
};
use std::collections::HashMap;
use std::sync::Arc;

use craft::ui::contract::Tracked;
use craft::ui::runtime::derived::derived;
use serde_json::json;

use super::facts::MenuFacts;
use super::invoke::{panel_alias, proof_preset, workspace_id};
use super::state::{checked, is_enabled, reveal_label, translated_menu_label, translated_reset_label};
use super::{DOCUMENT_ITEM, PhotocraftApp, TOP_MENUS, UI_COMMANDS};

/// Is `id` implemented by the engine or the shell (a live menu item)? Shared by the menus and
/// the parity report ([`crate::parity`]). The command gate asks this for every command a pass
/// resolves, framework commands included, so the hash lookups and prefix tests come first and
/// the scans of the bridged rows and the workspace commands last.
pub fn is_live(id: &str) -> bool {
    static UI_IDS: std::sync::OnceLock<std::collections::HashSet<&'static str>> = std::sync::OnceLock::new();
    photocraft_engine::commands::find(id).is_some()
        || UI_IDS.get_or_init(|| UI_COMMANDS.iter().map(|c| c.0).collect()).contains(id)
        || id.starts_with(super::DOCUMENT_ITEM)
        || id.starts_with(SHOW_ALL_ITEM)
        || id == "view.proofSetup.custom"
        || id == "type.convertTextShape"
        || crate::tool_shortcuts::tool(id).is_some()
        || panel_alias(id).is_some()
        || crate::panel_docking::toggle_panel(id).is_some()
        || workspace_id(id).is_some()
        || proof_preset(id).is_some()
        || crate::analysis::handles(id)
        || crate::view_cmds::handles(id)
        || crate::shortcut_dispatch::is_bridged(id)
        || crate::workspace_ui::handles(id)
}

/// Commands outside the catalogue that belong right after a catalogue item: `(id, after)`.
/// The command takes that item's submenu path, so it joins the catalogue's submenu rather than
/// opening a second one spelled from its own id (Filter › Other).
const PLACE_AFTER: &[(&str, &str)] = &[
    ("file.newFromClipboard", "file.new"),
    ("filter.render.relight", "filter.render.lightingEffects"),
    ("view.rotateLeft", "view.flipHorizontal"),
    ("view.rotateRight", "view.rotateLeft"),
    ("view.resetView", "view.rotateRight"),
    ("filter.other.colorToAlpha", "filter.other.offset"),
];

/// Show All Menu Items (#14333): the row ending a menu that lost items to Edit › Menus. Its id is this prefix and the
/// menu's path of English titles joined by [`SHOW_ALL_PATH_SEP`] (`menus.showAll:Edit > Transform`).
pub(crate) const SHOW_ALL_ITEM: &str = "menus.showAll:";
const SHOW_ALL_PATH_SEP: &str = " > ";

/// The menu path a [`SHOW_ALL_ITEM`] row ends.
pub(crate) fn show_all_path(id: &str) -> Option<Vec<String>> {
    let path = id.strip_prefix(SHOW_ALL_ITEM)?;
    (!path.is_empty()).then(|| path.split(SHOW_ALL_PATH_SEP).map(str::to_owned).collect())
}

/// The top-level menu shown with every row, the hidden ones too, for one open: Show All Menu Items chosen in it or a
/// ⌘-click (Ctrl+click) on its title. The in-window bar forgets it once its menus close; the macOS bar, whose opens
/// the app does not see, once another command runs.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ShowAll {
    /// The menu's English title.
    pub(crate) full: Option<String>,
    /// The in-window bar opens that menu again (Show All Menu Items closed it) up to this pass: a few passes, since a
    /// pass egui discards drops the open; none once the bar shows a menu.
    pub(crate) reopen: Option<u64>,
    /// The menu has shown as its own title's menu in this open: the overflow menu opening then takes its place. A menu
    /// folded into "…" never has, so it stays whole there.
    pub(crate) shown_as_title: bool,
}

/// The menu rows of one state of the app, built once and kept until a fact they show changes
/// ([`MenuFacts`]): building them asks every command whether it can run, which on a document with
/// thousands of layers costs far more than a frame.
pub struct MenuModel {
    built: Arc<Built>,
    /// The menus laid out for this platform, titles as shown, each translated title and label with its English name.
    /// A rebuild that lays out the same menus keeps the held value, so the bar's key stays.
    pub bar: Tracked<MenuBar>,
}

impl MenuModel {
    /// The tagged, translated menus before any platform layout: what the native bar and the Help search lay out
    /// themselves, so a bar is never laid out twice.
    pub fn source(&self) -> &MenuBar {
        &self.built.source
    }
}

impl MenuModel {
    /// The rows with labels as shown, after the user's Edit › Menus customization; each translated label carries its
    /// English name.
    pub fn rows(&self) -> &[Row] {
        &self.built.rows
    }
}

/// One build of the model: the rows and the bar laid out from them.
struct Built {
    rows: Vec<Row>,
    source: MenuBar,
    bar: MenuBar,
}

/// `shown` with the English name of each item and submenu whose label `english`, the same node built in English,
/// words differently.
fn with_english(mut shown: Node, english: &Node) -> Node {
    fn name(node: &mut Node, english: &Node) {
        match (node, english) {
            (Node::Item(item), Node::Item(en)) => {
                if item.label != en.label {
                    item.english = Some(en.label.clone());
                }
            }
            (Node::Submenu { label, english, children, .. }, Node::Submenu { label: en_label, children: en_children, .. }) => {
                if label != en_label {
                    *english = Some(en_label.clone());
                }
                children.iter_mut().zip(en_children).for_each(|(child, en)| name(child, en));
            }
            _ => {}
        }
    }
    name(&mut shown, english);
    shown
}

/// The id the model is derived under.
pub(crate) fn model_id() -> egui::Id {
    egui::Id::unique("photocraft-menu-model")
}

/// The model for the app's current state: derived from its [`MenuFacts`], so it is built again only when one of them
/// changed. The held bar is replaced only when the new build lays out different menus.
pub fn model<'a>(app: &'a mut PhotocraftApp, ctx: &egui::Context) -> &'a MenuModel {
    let built = {
        let app = &*app;
        derived(ctx, model_id(), &MenuFacts::of(app), || build(app))
    };
    let held = app.menu_model.get_or_insert_with(|| MenuModel { bar: Tracked::new(built.bar.clone()), built: Arc::clone(&built) });
    if !Arc::ptr_eq(&held.built, &built) {
        if *held.bar != built.bar {
            *held.bar = built.bar.clone();
        }
        held.built = built;
    }
    held
}

/// The row that runs `id`.
pub fn row<'a>(rows: &'a [Row], id: &str) -> Option<&'a Row> {
    rows.iter().find(|r| r.command.id == id)
}

fn find<'a>(rows: &'a mut [Row], id: &str) -> Option<&'a mut Row> {
    rows.iter_mut().find(|r| r.command.id == id)
}

/// Layer › Layer Mask's last two entries say in one word what a pick does to the active layer's mask; without one they
/// read Enable and Unlink, greyed (#30526). The Layers panel's menus keep their longer labels.
fn name_layer_mask_rows(app: &PhotocraftApp, rows: &mut [Row]) {
    let mask = app.session.active().and_then(|s| s.active_layer.and_then(|id| s.doc.layer(id))).and_then(|l| l.mask.as_ref());
    let enable = if mask.is_some_and(|m| m.enabled) { tl_en!("Disable") } else { tl_en!("Enable") };
    let link = if mask.is_none_or(|m| m.linked) { tl_en!("Unlink") } else { tl_en!("Link") };
    for (id, label) in [("layer.layerMask.enabled", enable), ("layer.layerMask.linked", link)] {
        if let Some(item) = find(rows, id) {
            item.label = label.into();
        }
    }
}

/// Layer › Vector Mask names what a pick does to the active layer's mask; without one it reads Enable and Unlink,
/// greyed (#27091).
fn name_vector_mask_rows(app: &PhotocraftApp, rows: &mut [Row]) {
    let vector_mask = app.session.active().and_then(|s| s.active_layer.and_then(|id| s.doc.layer(id))).and_then(|l| l.vector_mask.as_ref());
    let enable = crate::panels::layers_tree::vector_mask_toggle_label(vector_mask.is_some_and(|m| m.enabled));
    let link = if vector_mask.is_none_or(|m| m.linked) { tl_en!("Unlink Vector Mask") } else { tl_en!("Link Vector Mask") };
    for (id, label) in [("layer.vectorMask.enabled", enable), ("layer.vectorMask.linked", link)] {
        if let Some(item) = find(rows, id) {
            item.label = label.into();
            item.enabled = item.enabled && vector_mask.is_some();
        }
    }
}

fn name_smart_filter_rows(app: &PhotocraftApp, rows: &mut [Row]) {
    let layer = app.session.active().and_then(|s| s.active_layer.and_then(|id| s.doc.layer(id)));
    let Some(photocraft_doc::LayerContent::Smart(smart)) = layer.map(|l| &l.content) else { return };
    if !smart.filters_enabled
        && let Some(item) = find(rows, "layer.smartFilter.disableSmartFilters")
    {
        item.label = tl_en!("Enable Smart Filters").into();
    }
    if smart.filter_mask.as_ref().is_some_and(|mask| !mask.enabled)
        && let Some(item) = find(rows, "layer.smartFilter.disableFilterMask")
    {
        item.label = tl_en!("Enable Filter Mask").into();
    }
}

/// Layer › Video Layers › Hide Altered Video reads Show Altered Video while the active video layer hides its altered
/// frames (#30676).
fn name_altered_video_row(app: &PhotocraftApp, rows: &mut [Row]) {
    let layer = app.session.active().and_then(|s| s.active_layer.and_then(|id| s.doc.layer(id)));
    if layer.and_then(|l| l.video.as_ref()).is_some_and(|video| !video.show_altered)
        && let Some(item) = find(rows, "layer.videoLayers.showAlteredVideo")
    {
        item.label = tl_en!("Show Altered Video").into();
    }
}

/// Edit › Free Transform and Transform read Free Transform Path and Transform Path while they would transform a Work Path
/// or saved path (#19685, #29673), and with no document open, as in the reference. Any
/// anchor Direct Selection has selected, even one that spans no area and so still transforms the whole path today, is
/// the Free Transform Points case (#13209, #19684), and the paths of shape layers and vector masks keep the plain
/// label: the reference wasn't measured there.
fn free_transform_reads_path(app: &PhotocraftApp) -> bool {
    if app.session.active().is_none() {
        return true;
    }
    let ds = &app.ui.direct_selection;
    let anchors_selected = app.ui.tool == crate::state::Tool::DirectSelection && !ds.anchors.is_empty() && crate::direct_select::still_valid(app, ds);
    !anchors_selected && crate::vector_ui::transforms_document_path(app)
}

/// A live row shows the chord the runtime's keymap runs its command for (`commands::chord`: overrides included, a
/// key another command wins left out); a catalogue row shows its text.
fn shortcut_of(app: &PhotocraftApp, id: &str, catalogue: Option<&str>) -> Option<Chord> {
    // Quick Mask has a key binding without a hint in the Select menu.
    if id == crate::panels::QUICK_MASK {
        return None;
    }
    // The legacy channel keys change only what the keys run: 100% still shows ⌘1, as in the reference application.
    if crate::shortcut_dispatch::legacy_channel_keys_on(app) && photocraft_engine::prefs::replaced_by_legacy_channel_keys(id) {
        return crate::shortcuts::effective_shortcut(app, id, crate::shortcuts::default_shortcut(id).as_deref()).and_then(|text| Chord::parse(&text).ok());
    }
    if is_live(id) {
        return craft::ui::runtime::commands::chord(app.ctx(), &crate::shortcut_dispatch::keymap_command(id));
    }
    let text = catalogue?;
    match Chord::parse(text) {
        Ok(chord) => Some(chord),
        Err(e) => {
            log::warn!("menu shortcut {text:?} of {id} does not parse: {e:?}");
            None
        }
    }
}

pub(super) fn with_state(app: &PhotocraftApp, id: &str, mut row: Row) -> Row {
    // A View › Show item that is on while Extras hides it draws the dash in place of its check (#18536), and so does a
    // Type › OpenType item that is on in only some of the selected type layers (#32341).
    if crate::view_cmds::show_dashed(app, id) || crate::view_cmds::opentype_dashed(app, id) {
        row = row.kind(ItemKind::Mixed);
    } else if let Some(on) = checked(app, id) {
        // While View › Snap is off, a checked Snap To target shows the mixed dash instead of a check (#19608).
        let dashed = on && id.starts_with("view.snapTo.") && !app.active_snap();
        row = row.kind(if dashed { ItemKind::Mixed } else { ItemKind::Check(on) });
    }
    row
}

/// The tooltip and the Alt alternate a row carries.
fn decorate(row: &mut Row) {
    let id = row.command.id.clone();
    match id.as_str() {
        "image.mode.bits8" | "image.mode.bits16" => row.tooltip = Some("Integer".into()),
        "image.mode.bits32" => row.tooltip = Some("Floating point".into()),
        _ => {}
    }
    // ⌥ while choosing an Image › Adjustments item opens it at its last settings (#8900).
    if crate::adjust_dialog::has_dialog(&id) {
        row.alternate = Some(Alternate::new(Mods::ALT, CommandRef::with_params(id, json!({"lastSettings": true}))));
    } else if let Some(stamp) = photocraft_engine::stamp_cmds::alt_variant(&id) {
        row.alternate = Some(Alternate::new(Mods::ALT, CommandRef::new(stamp)));
    }
}

/// Type › Convert Point/Paragraph: one slot; engine still registers both convert ids for
/// automation, so drop their Type-menu rows here (#18338).
fn apply_type_convert_slot(app: &PhotocraftApp, rows: &mut Vec<Row>) {
    rows.retain(|r| !matches!(r.command.id.as_str(), "type.convertToParagraphText" | "type.convertToPointText"));
    if let Some(item) = find(rows, "type.convertTextShape") {
        let (label, enabled) = super::state::type_convert_slot(app);
        item.label = label;
        // The row's own state already asked every rule, a running job's included.
        item.enabled = item.enabled && enabled;
    }
}

/// Window › Workspace: saved workspaces form a block above the presets, by name, checked while current. Built-in
/// workspaces the user deleted are not listed.
fn workspace_rows(app: &PhotocraftApp, rows: &mut Vec<Row>, perspective_crop: bool) {
    let set = &app.workspaces.set;
    if !set.saved.is_empty()
        && let Some(first) = rows.iter().position(|i| i.path == ["Window", "Workspace"])
    {
        let wp = ["Window", "Workspace"];
        let entries = crate::workspace_ui::saved_by_name(set).into_iter().map(|w| {
            let id = format!("window.workspace.{}", w.id);
            Row::new(&wp, id.as_str(), w.name.clone()).kind(ItemKind::Check(set.current == w.id)).enabled(!perspective_crop)
        });
        // The separator parts them from the built-in ones, while any of those is left.
        let separator = app.workspaces.listed_builtin().next().map(|_| Row::separator(&wp));
        for (k, it) in entries.chain(separator).enumerate() {
            rows.insert(first + k, it);
        }
    }
    if !app.workspaces.deleted_builtin.is_empty() {
        rows.retain(|row| !row.command.id.strip_prefix("window.workspace.").is_some_and(|id| app.workspaces.is_hidden(id)));
    }
}

/// Image › Adjustments › Equalize reads Equalize… while it asks first, which it does with a selection (#30382). Greyed,
/// by its own state or by the menu gate (an open dialog), it keeps the plain name.
fn name_equalize_row(app: &PhotocraftApp, rows: &mut [Row]) {
    if let Some(item) = find(rows, crate::equalize_ui::COMMAND)
        && item.enabled
        && crate::equalize_ui::asks(app)
        && super::allows(app, &item.command)
    {
        item.label.push('…');
    }
}

/// Equalize's `label` translated. The ellipsis goes after the translated name: the catalogues have the name only without it.
pub(super) fn translated_equalize_label(lang: crate::i18n::Lang, label: &str) -> String {
    let id = crate::equalize_ui::COMMAND;
    match label.strip_suffix('…') {
        Some(name) => translated_menu_label(lang, id, name) + "…",
        None => translated_menu_label(lang, id, label),
    }
}

/// Layer › Rasterize › Layer reads Layers with several layers selected, also while greyed (#30597).
fn name_rasterize_layer_row(app: &PhotocraftApp, rows: &mut [Row]) {
    if app.session.active().is_some_and(|st| st.selected_layers().len() > 1)
        && let Some(item) = find(rows, "layer.rasterize.layer")
    {
        item.label = "Layers".into();
    }
}

/// Filter › Last Filter names the filter a click repeats (#30205), as the selection menu's row does.
fn name_last_filter_row(app: &PhotocraftApp, rows: &mut [Row]) {
    if let Some(item) = find(rows, "filter.lastFilter") {
        item.label = super::state::last_filter_name(app);
    }
}

/// The rows before Edit › Menus customization: every command with its label, shortcut and state.
/// The Keyboard Shortcuts Menus tab reads these, so hidden rows can be unhidden.
pub fn base_rows(app: &PhotocraftApp) -> Vec<Row> {
    // 1) Photoshop's full menu tree, in Photoshop order; live where we implement the command.
    let perspective_crop = crate::perspective_crop_ui::menu_document(app).is_some();
    let mut rows: Vec<Row> = crate::menu_catalog::CATALOG
        .iter()
        .map(|&(path, label, sc, id)| {
            if label == "---" {
                return Row::separator(path);
            }
            // Keyboard Shortcuts also belongs to Edit; only its duplicate Workspace row is disabled.
            let workspace_shortcuts = perspective_crop && id == "edit.keyboardShortcuts" && path == ["Window", "Workspace"];
            let mut row = Row::new(path, id, label).enabled(!workspace_shortcuts && is_live(id) && is_enabled(app, id));
            // Window › Workspace › Keyboard Shortcuts & Menus… shows no key; Edit's row keeps it (#14332).
            let keyless = path == ["Window", "Workspace"] && id == "edit.keyboardShortcuts";
            if !keyless && let Some(chord) = shortcut_of(app, id, sc) {
                row = row.shortcut(chord);
            }
            with_state(app, id, row)
        })
        .collect();
    // 2) Our commands that Photoshop's tree doesn't list (or lists under another id).
    let mut extra: Vec<Row> = Vec::new();
    for &(id, label, path, sc) in UI_COMMANDS {
        let mut row = Row::new(path, id, label).enabled(is_enabled(app, id));
        if let Some(chord) = shortcut_of(app, id, sc) {
            row = row.shortcut(chord);
        }
        extra.push(with_state(app, id, row));
    }
    for c in photocraft_engine::command_specs().iter().filter(|c| !c.menu.is_empty()) {
        let mut row = Row::new(c.menu, c.id, c.label).enabled(is_enabled(app, c.id));
        if let Some(chord) = shortcut_of(app, c.id, c.shortcut) {
            row = row.shortcut(chord);
        }
        extra.push(row);
    }
    for mut e in extra {
        let dup = rows.iter().any(|i| i.command.id == e.command.id || (i.path == e.path && i.label.trim_end_matches('…') == e.label.trim_end_matches('…')));
        if !dup {
            // Insert after the item it belongs next to, else after the last item of the same
            // top-level menu, keeping menus contiguous.
            let top = e.path.first().cloned();
            let after = PLACE_AFTER.iter().find(|(id, _)| *id == e.command.id).and_then(|(_, a)| rows.iter().position(|i| i.command.id == *a));
            if let Some(path) = after.and_then(|a| rows.get(a)).map(|i| i.path.clone()) {
                e.path = path;
            }
            let at = after.or_else(|| rows.iter().rposition(|i| i.path.first() == top.as_ref())).map_or(rows.len(), |p| p + 1);
            rows.insert(at, e);
        }
    }
    crate::plugin_ui::rows(app, &mut rows);
    name_layer_mask_rows(app, &mut rows);
    name_vector_mask_rows(app, &mut rows);
    name_smart_filter_rows(app, &mut rows);
    name_altered_video_row(app, &mut rows);
    name_layer_selection_rows(app, &mut rows);
    // Layer › Merge Layers reads Merge Group with just a group selected, as in Photoshop (#3832).
    if let Some(st) = app.session.active()
        && st.selected_layers().len() <= 1
        && st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Group(_)))
        && let Some(item) = find(&mut rows, "layer.mergeLayers")
    {
        item.label = "Merge Group".into();
    }
    // And Merge Clipping Mask with just the base of a clip group selected (#18481).
    if let Some(st) = app.session.active()
        && st.selected_layers().len() <= 1
        && st.active_layer.is_some_and(|id| photocraft_engine::layer_multi_cmds::merges_clipping_mask(&st.doc, id))
        && let Some(item) = find(&mut rows, "layer.mergeLayers")
    {
        item.label = "Merge Clipping Mask".into();
    }
    name_delete_row(app, &mut rows);
    name_rasterize_layer_row(app, &mut rows);
    // Edit › Fade names the step it fades (#13803).
    if let Some(item) = find(&mut rows, "edit.fade") {
        item.label = photocraft_engine::edit_menu_cmds::fade_menu_label(&app.session);
    }
    // The File quick-export command uses the format selected in Export Preferences.
    // On the web it intentionally downloads PNG until the quick-export service supports
    // the other formats; the Layer quick-export command also always produces PNG.
    if let Some(item) = find(&mut rows, "file.export.quickExportAsPng") {
        let prefs = app.session.prefs();
        let format = quick_export_format_name(cfg!(target_arch = "wasm32"), prefs.export.quick_export_format, prefs.export.png_smaller_file);
        // An ellipsis when the item opens a save dialog first (#17123).
        let ellipsis = if crate::export_dialog::quick_export_asks_for_path(&app.session) { "…" } else { "" };
        item.label = format!("Quick Export as {format}{ellipsis}");
    }
    // Smart Objects › Reveal in Finder names this platform's file manager (UI-217-19).
    if let Some(item) = find(&mut rows, "layer.smartObjects.revealInFinder") {
        item.label = reveal_label().into();
    }
    // Window › Arrange › New Window names the active document (#16888).
    if let Some(st) = app.session.active()
        && let Some(item) = find(&mut rows, "window.arrange.newWindowForDocument")
    {
        item.label = format!("New Window for {}", st.doc.name);
    }
    // Type › Convert Point/Paragraph: one slot; engine still registers both convert ids for
    // automation, so drop their Type-menu rows here (#18338).
    apply_type_convert_slot(app, &mut rows);
    // File › Open Recent: a dynamic submenu of recently opened files, after Open as Smart Object… (#14053).
    if let Some(after) = rows.iter().position(|i| i.command.id == "file.openAsSmartObject").or_else(|| rows.iter().position(|i| i.command.id == "file.openAs"))
    {
        let rp = ["File", "Open Recent"];
        let mut recent: Vec<Row> = app
            .ui
            .recent_files
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let name = std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.clone());
                // Entries are numbered from 0, like the reference application (#25912).
                let label = format!("{i} {name}");
                Row::new(&rp, format!("file.openRecent.{i}").as_str(), label).enabled(!perspective_crop)
            })
            .collect();
        if !recent.is_empty() {
            recent.push(Row::separator(&rp));
        }
        recent.push(Row::new(&rp, "file.clearRecent", "Clear Recent File List").enabled(!perspective_crop && !app.ui.recent_files.is_empty()));
        for (k, it) in recent.into_iter().enumerate() {
            rows.insert(after + 1 + k, it);
        }
    }
    workspace_rows(app, &mut rows, perspective_crop);
    pixel_aspect_rows(app, &mut rows);
    // Keep the update command with the links, ahead of System Info and About.
    if let Some(at) = rows.iter().position(|i| i.command.id == "help.checkForUpdates") {
        let update = rows.remove(at);
        let before =
            rows.iter().position(|i| matches!(i.command.id.as_str(), "help.performanceReport" | "help.systemInfo" | "help.about")).unwrap_or(rows.len());
        rows.insert(before, update);
    }
    // Help: the link items and update check, a separator, then System Info and About.
    if let Some(at) = rows.iter().position(|i| matches!(i.command.id.as_str(), "help.performanceReport" | "help.systemInfo" | "help.about")) {
        rows.insert(at, Row::separator(&["Help"]));
    }
    // Window: number the documents in opening order and keep their commands keyed to current tab positions.
    if let Some(last) = rows.iter().rposition(|i| i.path.first().map(String::as_str) == Some("Window")) {
        let active = app.session.active_index();
        let tabs: HashMap<_, _> = app.session.documents().iter().enumerate().map(|(i, st)| (st.doc.id, (i, st))).collect();
        let docs = app.session.document_opening_order().iter().filter_map(|id| tabs.get(id)).enumerate().map(|(ordinal, &(i, st))| {
            let current = active == Some(i);
            Row::new(&["Window"], format!("{DOCUMENT_ITEM}{i}").as_str(), format!("{} {}", ordinal + 1, st.doc.name))
                .kind(ItemKind::Check(current))
                .enabled(!perspective_crop || current)
        });
        let listed: Vec<Row> = std::iter::once(Row::separator(&["Window"])).chain(docs).collect();
        if listed.len() > 1 {
            rows.splice(last + 1..last + 1, listed);
        }
    }
    // Layer › Create Clipping Mask is Photoshop's one Create / Release item: when its shortcut
    // would release ([`crate::shortcut_dispatch::clip_key_releases`]) it reads Release Clipping
    // Mask and runs it, keeping that shortcut. The engine's own Release item lives in that slot.
    rows.retain(|i| i.command.id != "layer.releaseClippingMask");
    // Window › Agent only with the suite's AI-MCP flag.
    if !crate::agent_panel::offered(app) {
        rows.retain(|i| i.command.id != crate::agent_panel::COMMAND);
    }
    if crate::shortcut_dispatch::clip_key_releases(app)
        && let Some(item) = find(&mut rows, "layer.createClippingMask")
    {
        item.command = CommandRef::new("layer.releaseClippingMask");
        item.label = "Release Clipping Mask".into();
        item.enabled = is_enabled(app, "layer.releaseClippingMask");
    }
    // Edit › Undo names the most recent change, a document's or the Actions library's.
    if let Some(label) = super::state::undo_menu_label(app)
        && let Some(row) = rows.iter_mut().find(|row| row.command.id == "edit.undo")
    {
        row.label = label.into();
    }
    legacy_undo_block(app, &mut rows);
    for row in &mut rows {
        decorate(row);
    }
    rows
}

/// The more specific Merge Group and Merge Clipping Mask names follow this pass.
fn name_layer_selection_rows(app: &PhotocraftApp, rows: &mut [Row]) {
    let Some(st) = app.session.active() else { return };
    let selected = st.selected_layers();
    let mut name = |id: &str, label: &str| {
        if let Some(item) = find(rows, id) {
            item.label = label.into();
        }
    };
    // The command falls back to the active layer's slice when another selected layer can't take one.
    if selected.len() > 1
        && selected.iter().all(|id| st.doc.layer(*id).is_some_and(|layer| !layer.is_group()))
        && photocraft_engine::slice_cmds::layer_based_bounds(&app.session, &json!({})).is_ok_and(|bounds| bounds.len() > 1)
    {
        name("layer.newLayerBasedSlice", "New Layer Based Slices");
    }
    let [id] = selected else { return };
    let Some(layer) = st.doc.layer(*id) else { return };
    if let photocraft_doc::LayerContent::Group(group) = &layer.content {
        // A frame is stored as a group but is not one, so it keeps the layer names.
        if layer.visible && layer.frame.is_none() {
            if group.artboard.is_some() {
                name("layer.renameLayer", "Rename Artboard…");
                name("layer.ungroupLayers", "Ungroup Artboards");
                name("layer.hideLayers", "Hide Artboard");
            } else {
                name("layer.renameLayer", "Rename Group…");
                name("layer.hideLayers", "Hide Group");
            }
        }
    } else if !layer.visible {
        name("layer.hideLayers", "Show Layers");
    } else if let Some(item) = find(rows, "layer.mergeLayers")
        && item.enabled
    {
        item.label = "Merge Down".into();
    }
}

#[cfg(test)]
#[path = "layer_menu_label_tests.rs"]
mod layer_menu_label_tests;

/// Layer › Delete's first entry names what it deletes: Group for one plain group, Layer for one other layer, and Layers
/// for several or none (#30493). An artboard and no open document were not measured and keep Layer.
fn name_delete_row(app: &PhotocraftApp, rows: &mut [Row]) {
    let Some(st) = app.session.active() else { return };
    if let Some(item) = find(rows, "layer.delete") {
        item.label = match st.selected_layers() {
            [id] if st.doc.layer(*id).is_some_and(crate::layer_menu_ui::plain_group) => "Group",
            [_] => "Layer",
            _ => "Layers",
        }
        .into();
    }
}

/// Edit › Free Transform's label while ⌘T would transform the selected anchors (#16902).
pub(crate) const FREE_TRANSFORM_POINTS: &str = "Free Transform Points";

/// Edit › Transform's title then.
pub(crate) const TRANSFORM_POINTS: &str = "Transform Points";

/// Edit › Free Transform's label and Edit › Transform's title while they transform a path (#19685, #29673).
pub(super) const FREE_TRANSFORM_PATH: &str = "Free Transform Path";
pub(super) const TRANSFORM_PATH: &str = "Transform Path";

/// What Edit › Free Transform and the Transform submenu read now, when it is not their catalogue names. An open box is
/// named for what it holds; one still being prepared is a layer's.
pub(super) fn transform_names(app: &PhotocraftApp) -> Option<(&'static str, &'static str)> {
    let (points, path) = if let Some(open) = &app.ui.transform {
        let params = open.path.as_ref()?;
        let document_path = params["name"].is_string() && (params["name"] != "layer" || params["saved"] == true);
        (params.get("anchors").is_some(), document_path)
    } else if app.transform_preparing.is_some() {
        return None;
    } else {
        (crate::vector_ui::free_transform_points(app), free_transform_reads_path(app))
    };
    if points { Some((FREE_TRANSFORM_POINTS, TRANSFORM_POINTS)) } else { path.then_some((FREE_TRANSFORM_PATH, TRANSFORM_PATH)) }
}

/// Renames Edit › Transform in a menu path to the title it shows now ([`transform_names`]).
fn name_transform_submenu(path: &mut [String], title: &str) {
    if let [top, submenu, ..] = path
        && top == "Edit"
        && submenu == "Transform"
    {
        *submenu = title.into();
    }
}

/// `path`, by the catalogue's titles, as [`menu_rows`] names it now (#16902).
pub(super) fn shown_path(app: &PhotocraftApp, mut path: Vec<String>) -> Vec<String> {
    if let Some((_, title)) = transform_names(app) {
        name_transform_submenu(&mut path, title);
    }
    path
}

/// View › Pixel Aspect Ratio lists the user's list: deleted factory entries go, renamed ones show their new name in
/// place, and saved ratios follow the rest.
fn pixel_aspect_rows(app: &PhotocraftApp, rows: &mut Vec<Row>) {
    let deleted = &app.ui.shell.deleted_pars;
    rows.retain(|r| r.command.id.strip_prefix("view.pixelAspectRatio.").is_none_or(|k| !deleted.iter().any(|d| d == k)));
    let path = ["View", "Pixel Aspect Ratio"];
    let (added, renamed): (Vec<_>, Vec<_>) = crate::workspace_ui::pixel_aspect_entries(app)
        .into_iter()
        .filter(|entry| entry.saved.is_some())
        .partition(|entry| entry.command.starts_with(crate::workspace_ui::SAVED_PAR));
    for entry in renamed {
        if let Some(row) = find(rows, &entry.command) {
            row.label = entry.label;
        }
    }
    let saved: Vec<Row> = added
        .into_iter()
        .map(|entry| {
            let mut row = Row::new(&path, entry.command.as_str(), entry.label).enabled(is_live(&entry.command) && is_enabled(app, &entry.command));
            if let Some(chord) = shortcut_of(app, &entry.command, None) {
                row = row.shortcut(chord);
            }
            with_state(app, &entry.command, row)
        })
        .collect();
    if saved.is_empty() {
        return;
    }
    let Some(last) = rows.iter().rposition(|r| r.path == path) else { return };
    rows.splice(last + 1..last + 1, saved);
}

/// A run started with Use Legacy Undo Shortcuts (#18435): Edit's top block is the ⌘Z entry, named for what it
/// undoes or redoes, then Step Forward and Step Backward, with no separate Undo and Redo.
fn legacy_undo_block(app: &PhotocraftApp, rows: &mut Vec<Row>) {
    if !app.session.prefs().legacy_undo_keys {
        return;
    }
    rows.retain(|row| !matches!(row.command.id.as_str(), "edit.undo" | "edit.redo"));
    let Some(at) = rows.iter().position(|row| row.command.id == "edit.toggleLastState") else { return };
    rows[at].label = photocraft_engine::edit_cmds::legacy_toggle_label(&app.session);
    for (k, (id, label)) in [("history.stepForward", "Step Forward"), ("history.stepBackward", "Step Backward")].into_iter().enumerate() {
        let mut row = Row::new(&["Edit"], id, label).enabled(is_enabled(app, id));
        if let Some(chord) = shortcut_of(app, id, None) {
            row = row.shortcut(chord);
        }
        rows.insert(at + 1 + k, with_state(app, id, row));
    }
}

/// [`base_rows`] as the menus show them: of the Background and the filter mask entries only the one that applies, then
/// Edit › Menus applied (hidden rows and the rows of hidden submenus dropped, and the chosen colours set).
pub fn menu_rows(app: &PhotocraftApp) -> Vec<Row> {
    let mut rows = base_rows(app);
    name_equalize_row(app, &mut rows);
    // Layer › New lists Layer from Background… while the document has a Background (or none is open) and Background
    // from Layer while it has none, in the same slot (#16761). The Keyboard Shortcuts dialog keeps both.
    let background = app.session.active().is_none_or(|st| st.doc.background().is_some());
    let other = if background { "layer.new.backgroundFromLayer" } else { "layer.new.layerFromBackground" };
    rows.retain(|r| r.command.id != other);
    // Layer › Smart Filter lists Add Filter Mask in Delete Filter Mask's slot while there is no mask to delete (#30607).
    let other = if adds_filter_mask(app) { "layer.smartFilter.deleteFilterMask" } else { "layer.smartFilter.addFilterMask" };
    rows.retain(|r| r.command.id != other);
    // Window › Workspace's reset entry names the built-in workspace it resets, as the switcher's does (#27190). A saved
    // workspace's name in it was not measured, so it and the command lists keep "Reset Workspace".
    if let Some(label) = crate::workspace_ui::reset_label(&app.workspaces.set)
        && let Some(item) = find(&mut rows, "workspace.reset")
    {
        item.label = label;
    }
    // Each menu that lost an item ends with Show All Menu Items, but the one shown whole (#14333).
    let show_all = |path: &[String]| {
        let at: Vec<&str> = path.iter().map(String::as_str).collect();
        Row::new(&at, format!("{SHOW_ALL_ITEM}{}", path.join(SHOW_ALL_PATH_SEP)).as_str(), "Show All Menu Items")
    };
    menu_customization(app).apply_showing(&mut rows, app.menu_show_all.full.as_deref(), show_all);
    // Layer › Layer Style › Hide All Effects reads Show All Effects, and runs it, after it ran (#30523): the
    // document says so, so undo, redo and another document each have their own. After Edit › Menus: a hidden
    // Hide All Effects stays hidden.
    if app.session.active().is_some_and(|st| st.doc.effects_hidden)
        && let Some(item) = find(&mut rows, "layer.layerStyle.hideAllEffects")
    {
        item.command = CommandRef::new("layer.layerStyle.showAllEffects");
        item.label = "Show All Effects".into();
        item.enabled = is_enabled(app, "layer.layerStyle.showAllEffects");
        // Hide All Effects' key still runs Hide All Effects, so the row shows Show All Effects' own key, if any.
        item.shortcut = shortcut_of(app, "layer.layerStyle.showAllEffects", None);
    }
    // With anchors selected in Direct Selection, Add or Delete Anchor Point, ⌘T transforms only them: Edit › Free Transform reads
    // Free Transform Points and the Transform submenu Transform Points, as in the reference (#16902); with a path
    // selected both name the path (#29673).
    // After Edit › Menus is applied, which names the submenu by its catalogue title.
    if let Some((label, title)) = transform_names(app) {
        for row in &mut rows {
            if row.command.id == "edit.freeTransform" {
                row.label = label.into();
            }
            name_transform_submenu(&mut row.path, title);
        }
    }
    name_last_filter_row(app, &mut rows);
    rows
}

/// Whether the active layer is a smart object with smart filters and no filter mask.
fn adds_filter_mask(app: &PhotocraftApp) -> bool {
    app.session.active().and_then(|st| st.doc.layer(st.active_layer?)).is_some_and(
        |layer| matches!(&layer.content, photocraft_doc::LayerContent::Smart(smart) if !smart.smart_filters.is_empty() && smart.filter_mask.is_none()),
    )
}

/// Edit › Menus as the menus apply it: the hidden items and submenus (submenu ids, "Edit > Paste Special", #14338)
/// that can be hidden, and the colours while Show Menu Colors is on. A submenu's colour is for its own row
/// ([`Customization::tint_submenus`]). A mark stored for a recent file's id has no effect: the id names a place in the
/// list, so the mark would move to another file, and the Menus tab has no row to take it back (#27031).
pub(crate) fn menu_customization(app: &PhotocraftApp) -> Customization {
    use photocraft_engine::prefs::MenuCustomization;
    let prefs = app.session.prefs();
    let path = |id: &String| MenuCustomization::submenu_path(id).map(|p| p.into_iter().map(str::to_owned).collect::<Vec<_>>());
    let fixed = |id: &str| !id.starts_with("file.openRecent.");
    let hideable = prefs.menus.hidden.iter().filter(|id| fixed(id) && MenuCustomization::hideable(id));
    let hidden = hideable.clone().filter(|id| path(id).is_none()).cloned();
    let hidden_submenus = hideable.filter_map(path);
    let mut colors = Vec::new();
    let mut submenu_colors = Vec::new();
    if prefs.interface.show_menu_colors {
        for (id, name) in prefs.menus.colors.iter().filter(|(id, _)| fixed(id)) {
            let Some(tint) = menu_tint(name) else { continue };
            match path(id) {
                Some(path) => submenu_colors.push((path, tint.into())),
                None => colors.push((id.clone(), tint.into())),
            }
        }
    }
    Customization::new(hidden, colors).with_submenus(hidden_submenus, submenu_colors)
}

/// Background tint of an Edit › Menus colour name.
pub(crate) fn menu_tint(name: &str) -> Option<egui::Color32> {
    Some(match name {
        "red" => egui::Color32::from_rgb(190, 60, 60),
        "orange" => egui::Color32::from_rgb(200, 120, 40),
        "yellow" => egui::Color32::from_rgb(190, 170, 40),
        "green" => egui::Color32::from_rgb(60, 150, 70),
        // The reference application's four further colours (#14336), with the hue it measures.
        "seafoam" => egui::Color32::from_rgb(60, 170, 160),
        "blue" => egui::Color32::from_rgb(50, 110, 200),
        "indigo" => egui::Color32::from_rgb(70, 75, 200),
        "magenta" => egui::Color32::from_rgb(200, 60, 125),
        "fuchsia" => egui::Color32::from_rgb(180, 60, 180),
        "violet" => egui::Color32::from_rgb(130, 80, 190),
        "gray" => egui::Color32::from_rgb(120, 120, 120),
        _ => return None,
    })
}

/// Translates the titles of menus and submenus, each translated one keeping its English title.
fn translate_titles(bar: &mut MenuBar, lang: crate::i18n::Lang, align_to_selection: bool) {
    /// `title` as shown in `lang`, and its English name when the two differ.
    fn translate(title: &mut String, english: &mut Option<String>, lang: crate::i18n::Lang) {
        let shown = crate::i18n::tr(lang, title).to_string();
        if shown != *title {
            *english = Some(std::mem::replace(title, shown));
        }
    }
    fn level(nodes: &mut [Node], lang: crate::i18n::Lang, align_to_selection: bool) {
        for node in nodes {
            if let Node::Submenu { label, english, children, .. } = node {
                if align_to_selection && label.as_str() == "Align" {
                    let shown = tl!("Align Layers to Selection");
                    *label = shown.into();
                    *english = (shown != "Align Layers to Selection").then(|| "Align Layers to Selection".into());
                } else {
                    translate(label, english, lang);
                }
                level(children, lang, false);
            }
        }
    }
    for menu in &mut bar.menus {
        let layer = menu.title == "Layer";
        if menu.role != MenuRole::App {
            translate(&mut menu.title, &mut menu.english, lang);
        }
        level(&mut menu.children, lang, layer && align_to_selection);
    }
}

/// Window › Workspace's neighbour: the Appearance and Language submenus go after it. The layouts
/// move them to the Mac app menu by their roles.
fn put_in_window(bar: &mut MenuBar, node: Node) {
    let Some(menu) = bar.menus.iter_mut().find(|m| m.role == MenuRole::Window) else { return };
    let at = menu.children.iter().position(|n| matches!(n, Node::Submenu { label, .. } if label == "Workspace")).map_or(menu.children.len(), |p| p + 1);
    menu.children.insert(at, node);
}

/// The bar a build from `app`'s state lays out now, for trials that check the held model is never stale.
#[cfg(test)]
pub(crate) fn fresh_bar(app: &PhotocraftApp) -> MenuBar {
    build(app).bar
}

/// The platform the menus are laid out for: the shell's, so a test can run the macOS layout on any build.
pub(crate) fn target(ctx: &egui::Context) -> Target {
    Target::of_shell(&craft::ui::runtime::windows::shell_of(ctx, egui::ViewportId::ROOT))
}

/// Both menu bars read the explicit availability of the scale submenu. AppKit cannot infer
/// it from the disabled children, so follow the same state as the two rows.
fn set_scale_submenu_availability(bar: &mut MenuBar) {
    use crate::analysis::{DEFAULT_SCALE, SET_SCALE};

    let Some(image) = bar.menus.iter_mut().find(|menu| menu.title == "Image") else { return };
    let Some(analysis) = image.children.iter_mut().find_map(|node| match node {
        Node::Submenu { label, children, .. } if label == "Analysis" => Some(children),
        _ => None,
    }) else {
        return;
    };
    for node in analysis {
        if let Node::Submenu { children, enabled, .. } = node
            && children.iter().any(|child| matches!(child, Node::Item(item) if matches!(item.command.id.as_str(), DEFAULT_SCALE | SET_SCALE)))
        {
            *enabled = children.iter().any(|child| matches!(child, Node::Item(item) if item.enabled));
            break;
        }
    }
}

/// Whether `node` is available, and with it every submenu below that has none of its rows available is greyed.
fn settle(node: &mut Node) -> bool {
    match node {
        Node::Item(item) => item.enabled,
        Node::Submenu { children, enabled, .. } => {
            // Every child is settled, so no nested submenu is skipped.
            let any = children.iter_mut().fold(false, |any, child| settle(child) | any);
            *enabled = *enabled && any;
            *enabled
        }
        _ => false,
    }
}

/// While a text edit is open in the active document the Layer menu greys the submenus of whole-layer commands (New Fill
/// Layer, Arrange, Align, ...) row by row (#32918). The native menu reads only each submenu's own state, so it would keep
/// such a submenu open with every row greyed inside: grey each Layer submenu that has no row available, as the in-window
/// bar does by itself. Layer Mask is greyed as a whole outside a text edit too (#30512), and Rasterize whenever none of
/// its rows is available, such as in a document with only a Background (#30594).
fn layer_submenu_availability(app: &PhotocraftApp, bar: &mut MenuBar) {
    let editing = super::enable_rules::editing_here(app);
    let no_masks = super::enable_rules::layer_mask_menu_blocks(app, "layer.layerMask.");
    let Some(menu) = bar.menus.iter_mut().find(|menu| menu.title == "Layer") else { return };
    for node in &mut menu.children {
        match node {
            // Show All Menu Items, listed while one of its rows is hidden, does not hold the entry open.
            Node::Submenu { label, enabled, .. } if no_masks && label == "Layer Mask" => *enabled = false,
            // Greyed too when every row is off for another cause, as with no document open.
            Node::Submenu { label, english, .. } if editing || label == "Layer Mask" || english.as_deref().unwrap_or(label) == "Rasterize" => _ = settle(node),
            _ => {}
        }
    }
}

/// While type is being edited in the active document every Image row but Canvas Size is greyed (#30411). The native menu reads only each
/// submenu's own state, so grey each Image submenu (Mode, Adjustments, Image Rotation, Analysis, ...) that has no row
/// available, as the in-window bar does by itself.
fn image_submenu_availability(app: &PhotocraftApp, bar: &mut MenuBar) {
    if !super::enable_rules::editing_here(app) {
        return;
    }
    let Some(menu) = bar.menus.iter_mut().find(|menu| menu.title == "Image") else { return };
    for node in &mut menu.children {
        if matches!(node, Node::Submenu { .. }) {
            settle(node);
        }
    }
}

/// Type › OpenType is available while one of its rows is (#18314), and so is each of its own submenus (Numerals,
/// Stylistic Sets) while one of theirs is. The in-window bar greys a submenu whose rows are all greyed by itself, but
/// the native menu reads only each submenu's own state: it would keep a submenu open with every row greyed inside,
/// for a font that offers none of its features to the text.
fn opentype_submenu_availability(bar: &mut MenuBar) {
    let Some(menu) = bar.menus.iter_mut().find(|menu| menu.title == "Type") else { return };
    for node in &mut menu.children {
        if let Node::Submenu { label, children, enabled, .. } = node
            && label == "OpenType"
        {
            *enabled = children.iter_mut().fold(false, |any, child| settle(child) | any);
            break;
        }
    }
}

/// File › Automate › Generator Plug-Ins is available while its one row, Image Assets, is (#29973), for the native menu as
/// in [`opentype_submenu_availability`].
fn generator_submenu_availability(bar: &mut MenuBar) {
    fn submenu<'a>(nodes: &'a mut [Node], name: &str) -> Option<(&'a mut Vec<Node>, &'a mut bool)> {
        nodes.iter_mut().find_map(|node| match node {
            Node::Submenu { label, children, enabled, .. } if label == name => Some((children, enabled)),
            _ => None,
        })
    }
    let Some(menu) = bar.menus.iter_mut().find(|menu| menu.title == "File") else { return };
    if let Some((automate, _)) = submenu(&mut menu.children, "Automate")
        && let Some((rows, enabled)) = submenu(automate, "Generator Plug-Ins")
    {
        *enabled = rows.iter().any(|row| matches!(row, Node::Item(item) if item.enabled));
    }
}

/// What decides which commands each menu holds beyond the preferences (Edit › Menus' hidden rows, the favourite
/// themes) and the active document: the state on which [`base_rows`] and [`menu_rows`] add, drop or swap a row. The
/// menu bar registers every title's commands for the command palette's callout (`commands::holds`) in each pass, open
/// or closed, so the title bar's version holds this while no menu is open, in place of the model's whole input
/// ([`MenuFacts`]), which moves with every layer click and command. A rule there that adds, drops or swaps a row on
/// other state joins this key; a label or an enabled state does not (a closed menu shows neither).
pub(crate) fn holdings(app: &PhotocraftApp) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    // The Window menu's document rows target tab positions.
    app.session.documents_generation().hash(&mut hasher);
    app.ui.recent_files.len().hash(&mut hasher);
    for workspace in &app.workspaces.set.saved {
        workspace.id.hash(&mut hasher);
        // Replacing a workspace can change the case of its name and keeps its id.
        workspace.name.hash(&mut hasher);
    }
    app.workspaces.deleted_builtin.hash(&mut hasher);
    // A deleted workspace stays listed while it is current.
    app.workspaces.set.current.hash(&mut hasher);
    photocraft_plugins::registry::revision().hash(&mut hasher);
    // Layer › New's Background entry and Layer › Create / Release Clipping Mask.
    app.session.active().is_none_or(|st| st.doc.background().is_some()).hash(&mut hasher);
    crate::shortcut_dispatch::clip_key_releases(app).hash(&mut hasher);
    // Layer › Layer Style › Hide / Show All Effects.
    app.session.active().is_some_and(|st| st.doc.effects_hidden).hash(&mut hasher);
    // Layer › Smart Filter's filter mask entry.
    adds_filter_mask(app).hash(&mut hasher);
    // Window › Agent.
    crate::agent_panel::offered(app).hash(&mut hasher);
    hasher.finish()
}

fn build(app: &PhotocraftApp) -> Built {
    let lang = crate::i18n::current();
    let mut rows = menu_rows(app);
    for row in &mut rows {
        if row.label == "---" {
            continue;
        }
        // The existing command's localized name describes the whole submenu, not its Custom row.
        let shown = if row.command.id == crate::analysis::SET_SCALE {
            crate::i18n::tr(lang, &row.label).to_string()
        } else if row.command.id == "workspace.reset"
            && let Some(name) = crate::workspace_ui::reset_name(&app.workspaces.set)
        {
            // The built-in workspace's name is translated here, in the language the menu is built in.
            translated_reset_label(lang, name)
        } else if row.command.id == crate::equalize_ui::COMMAND {
            translated_equalize_label(lang, &row.label)
        } else {
            translated_menu_label(lang, &row.command.id, &row.label)
        };
        let shown = if row.command.id.starts_with("view.pixelAspectRatio.") {
            crate::workspace_ui::shown_par_label(app, &row.command.id, &row.label, shown)
        } else {
            shown
        };
        if shown != row.label {
            row.english = Some(std::mem::replace(&mut row.label, shown));
        }
        if let Some(tip) = row.tooltip.take() {
            row.tooltip = Some(crate::i18n::tr(lang, &tip).to_string());
        }
    }
    let mut bar = from_items(&TOP_MENUS, &rows);
    // A coloured submenu's own row, while the titles are still the English ones its id names.
    let mut customization = menu_customization(app);
    // The Transform submenu's colour goes with it while it reads Transform Points (#16902) or Transform Path.
    if let Some((_, title)) = transform_names(app)
        && let Some(color) = customization.submenu_colors.remove(&["Edit", "Transform"].map(String::from)[..])
    {
        customization.submenu_colors.insert(["Edit", title].map(String::from).to_vec(), color);
    }
    customization.tint_submenus(&mut bar);
    set_scale_submenu_availability(&mut bar);
    opentype_submenu_availability(&mut bar);
    generator_submenu_availability(&mut bar);
    layer_submenu_availability(app, &mut bar);
    image_submenu_availability(app, &mut bar);
    // The native menu needs the submenu itself disabled, even when every child is disabled.
    if app.ui.text_edit.is_some()
        && let Some(menu) = bar.menus.iter_mut().find(|menu| menu.title == "Type")
        && let Some(enabled) = menu.children.iter_mut().find_map(|node| match node {
            Node::Submenu { label, enabled, .. } if label == "Font Preview Size" => Some(enabled),
            _ => None,
        })
    {
        *enabled = false;
    }
    // Show All Menu Items stays last when the layout ends a menu with Preferences, Exit or About (#14333).
    for row in rows.iter().filter(|row| row.command.id.starts_with(SHOW_ALL_ITEM)) {
        bar.tag_item(&row.command, ItemRole::ShowAllMenuItems);
    }
    bar.tag_item(&CommandRef::new("help.about"), ItemRole::About);
    bar.tag_item(&CommandRef::new("file.exit"), ItemRole::Quit);
    for (title, role) in [("File", MenuRole::File), ("Edit", MenuRole::Edit), ("View", MenuRole::View), ("Window", MenuRole::Window), ("Help", MenuRole::Help)]
    {
        bar.tag_menu(title, role);
    }
    if app.session.active().is_none()
        && let Some(view) = bar.menus.iter_mut().find(|menu| menu.role == MenuRole::View)
    {
        for child in &mut view.children {
            if let Node::Submenu { label, enabled, .. } = child
                && matches!(label.as_str(), "Snap To" | "Guides")
            {
                *enabled = false;
            }
        }
    }
    bar.tag_submenu(MenuRole::Edit, "Preferences", ItemRole::Settings);
    // The labels of the two menus come from the language the rest of the model uses.
    let i18n = crate::i18n::framework_i18n();
    let words = Words::from_i18n(i18n.clone(), i18n.from_code(lang.code()).unwrap_or_else(|| i18n.system_lang()));
    let themes = |labels: &ThemeLabels| crate::prefs_ui::theme_submenu(app, labels);
    put_in_window(&mut bar, with_english(themes(&words.set::<ThemeLabels>()), &themes(&Words::english().set::<ThemeLabels>())));
    // Production shows Language only in the macOS app menu.
    let pref = &app.session.prefs().interface.language;
    let choice = if pref == "auto" { LanguageChoice::Automatic } else { LanguageChoice::Code(pref.clone()) };
    let language = LanguageMenu::from_i18n(i18n, choice).submenu(&words.set::<LanguageLabels>()).platforms(Platforms::MAC);
    put_in_window(&mut bar, language);
    let label = |s: &'static str| crate::i18n::tr(lang, s).to_string();
    let keys = |chord: &Chord| craft::ui::runtime::commands::holder(app.ctx(), chord);
    let options = LayoutOptions::new(crate::native_menu::APP_NAME).label(&label).keys(&keys);
    let align_to_selection = app.session.active().and_then(|state| state.doc.selection.as_ref()).is_some_and(|mask| !mask.content_bounds().is_empty());
    translate_titles(&mut bar, lang, align_to_selection);
    let laid = layout(&bar, target(app.ctx()), &options).bar;
    Built { rows, source: bar, bar: laid }
}

#[cfg(test)]
#[path = "background_entry_swap_tests.rs"]
mod background_entry_swap_tests;

#[cfg(test)]
#[path = "view_snap_to_enabled_tests.rs"]
mod view_snap_to_enabled_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "layer_align_selection_label_tests.rs"]
mod layer_align_selection_label_tests;

#[cfg(test)]
#[path = "layer_delete_label_tests.rs"]
mod layer_delete_label_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "quick_mask_shortcut_text_tests.rs"]
mod quick_mask_shortcut_text_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "show_all_menu_items_tests.rs"]
mod show_all_menu_items_tests;

#[cfg(test)]
#[path = "layer_mask_labels_tests.rs"]
mod layer_mask_labels_tests;

/// The format Quick Export's menu item names. The web downloads a PNG whatever the format preference is
/// and, through the Export As path it takes, never a palette PNG, so its label is always PNG; desktop
/// names the chosen format, PNG-8 for a PNG with Smaller File on (#13785).
pub(crate) fn quick_export_format_name(browser: bool, format: photocraft_engine::prefs::QuickExportFormat, smaller_file: bool) -> &'static str {
    use photocraft_engine::prefs::QuickExportFormat;
    match format {
        _ if browser => "PNG",
        QuickExportFormat::Png if smaller_file => "PNG-8",
        QuickExportFormat::Png => "PNG",
        QuickExportFormat::Jpg => "JPG",
        QuickExportFormat::Gif => "GIF",
        QuickExportFormat::Webp => "WebP",
        QuickExportFormat::Exr => "EXR",
    }
}

#[cfg(test)]
#[path = "filter_mask_entry_tests.rs"]
mod filter_mask_entry_tests;
#[cfg(test)]
#[path = "smart_filter_labels_tests.rs"]
mod smart_filter_labels_tests;
