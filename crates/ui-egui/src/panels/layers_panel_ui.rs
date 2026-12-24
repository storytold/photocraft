//! The Layers panel's menu rows, Panel Options and Lock Layers dialogs, and the saved display options.
//! UI options do not edit document pixels or add history steps.
use craft::keymap::CommandRef;
use craft::layers::ui::options::{LayersOptionsDialog, LayersSettings};
use craft::layers::ui::panel::{LayersMenuAction, LayersPanelCommands, LayersPanelWords};
use craft::layers::ui::thumbs::ThumbContents;
use craft::ui::contract::Bind;
use craft::ui::dialog::{DialogId, DialogResult};
use craft::ui::list::ThumbSize;
use craft::ui::menu::PanelRow;
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::commands::{CommandSet, CommandState};
use craft::ui::runtime::env::Env;
use photocraft_doc::Document;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const OPTIONS_PREF: &str = "ui.layersPanelOptions";
const CLIP_PREF: &str = "interface.clipThumbnailsToLayerBounds";
const LOCK_LAYERS: &str = "layer.lockLayers";
const DUPLICATE: &str = "layer.duplicate";

/// The Layers panel menu's own commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft::ui::contract::CommandSet)]
#[command(prefix = "layers")]
pub(crate) enum LayersMenuCommand {
    /// Opens the Lock Layers dialog with All ticked, as production's panel and row menus do; Layer › Lock Layers… and
    /// Cmd+/ (`layer.lockLayers`) lock All directly.
    #[command(label = "Lock Layers…")]
    LockLayersDialog,
}

/// The saved name of a thumbnail size: the one rule both the saved entry and the panel's row menu use.
pub(crate) fn size_key(size: ThumbSize) -> &'static str {
    match size {
        ThumbSize::None => "none",
        ThumbSize::Small => "small",
        ThumbSize::Large => "large",
        _ => "medium",
    }
}

/// The size a saved name stands for; `None` for a name that is no size.
pub(crate) fn size_of_key(key: &str) -> Option<ThumbSize> {
    ThumbSize::ALL.into_iter().find(|size| size_key(*size) == key)
}

/// The saved entry. The engine reads these camelCase keys (`layer_panel_option`), so the entry is not the serialized
/// `LayersSettings`; Thumbnail Contents is not in it, the clip preference holds it.
fn options_value(settings: &LayersSettings) -> Value {
    let o = &settings.options;
    json!({
        "thumbnailSize": size_key(o.thumbnail_size),
        "showFilters": settings.show_filters,
        "useDefaultMasksOnFillLayers": o.use_default_masks_on_fill_layers,
        "expandNewEffects": o.expand_new_effects,
        "addCopyToCopiedLayersAndGroups": o.add_copy_to_copied_layers_and_groups,
        "previewOnCanvasWhenReorderingLayers": o.preview_on_canvas_when_reordering,
        "showLayerMaskBadges": o.show_layer_mask_badges,
    })
}

/// The settings a saved entry holds; a missing key takes its default.
fn settings_of(saved: &Value) -> LayersSettings {
    let mut settings = LayersSettings::default();
    let flag = |key: &str, into: &mut bool| {
        if let Some(on) = saved.get(key).and_then(Value::as_bool) {
            *into = on;
        }
    };
    if let Some(size) = saved.get("thumbnailSize").and_then(Value::as_str).and_then(size_of_key) {
        settings.options.thumbnail_size = size;
    }
    flag("showFilters", &mut settings.show_filters);
    flag("useDefaultMasksOnFillLayers", &mut settings.options.use_default_masks_on_fill_layers);
    flag("expandNewEffects", &mut settings.options.expand_new_effects);
    flag("addCopyToCopiedLayersAndGroups", &mut settings.options.add_copy_to_copied_layers_and_groups);
    flag("previewOnCanvasWhenReorderingLayers", &mut settings.options.preview_on_canvas_when_reordering);
    flag("showLayerMaskBadges", &mut settings.options.show_layer_mask_badges);
    settings
}

/// Save independently of Workspace > Remember Workspace Changes, as Photoshop does. A pick of the
/// current value writes nothing unless the saved entry is missing or stale.
pub fn persist_options(app: &mut PhotocraftApp) {
    let value = options_value(&app.ui.layers_settings);
    if app.session.prefs().dialogs.get(OPTIONS_PREF) == Some(&value) {
        return;
    }
    app.session.prefs.edit(|p| {
        p.dialogs.insert(OPTIONS_PREF.into(), value);
    });
}

/// Restore independently from a saved workspace. Older preferences retain the defaults.
pub fn restore_options(app: &mut PhotocraftApp) {
    let saved = app.session.prefs().dialogs.get(OPTIONS_PREF).map(settings_of);
    if let Some(settings) = saved {
        app.ui.layers_settings = settings;
    }
}

/// Thumbnail Contents as the shared preference has it: Layer Bounds is Clip Thumbnails to Layer
/// Bounds (#4281), which frames each layer's pixels instead of the canvas.
pub fn thumbnail_contents(app: &PhotocraftApp) -> ThumbContents {
    if app.session.prefs().interface.clip_thumbnails_to_layer_bounds { ThumbContents::LayerBounds } else { ThumbContents::EntireDocument }
}

/// Writes Thumbnail Contents into the clip preference when it differs.
fn set_contents(app: &mut PhotocraftApp, contents: ThumbContents) -> Result<(), String> {
    if contents == thumbnail_contents(app) {
        return Ok(());
    }
    app.run("prefs.set", json!({"path": CLIP_PREF, "value": contents == ThumbContents::LayerBounds})).map(|_| ())
}

fn report(app: &mut PhotocraftApp, result: Result<(), String>) {
    if let Err(e) = result {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

/// The rows of the Layers panel menu, above the framework's own rows (Filter Options, Panel Options…, Collapse All Groups,
/// Clip Thumbnails to Layer Bounds). Animation Options is not offered: PhotoCraft has no frame-unification buttons.
pub(crate) fn panel_rows(app: &PhotocraftApp) -> Vec<PanelRow> {
    rows_for(app, false)
}

/// All layer commands offered across document and selection states.
pub(crate) fn shortcut_rows(app: &PhotocraftApp) -> Vec<PanelRow> {
    rows_for(app, true)
}

fn rows_for(app: &PhotocraftApp, all: bool) -> Vec<PanelRow> {
    // A pending crop's panel menu has nothing for its rows, only Tab Group (#17661).
    if !all && crate::layer_row_ui::CropRows::of(app).is_some() {
        return crop_rows();
    }
    let command = |id: &str| PanelRow::Command(CommandRef::new(id));
    // Transparent Indexed documents have an Index layer rather than an opaque Background.
    if !all
        && app.session.active().is_some_and(|st| {
            st.doc.mode == photocraft_doc::ColorMode::Indexed
                && st.active_layer.is_some_and(|id| !crate::layer_menu_ui::menu_background(&st.doc, id) && st.doc.layer(id).is_some_and(|l| !l.is_group()))
                && st.selected_layers().len() == 1
        })
    {
        let mut rows = vec![
            command("layer.quickExportAsPng"),
            command("layer.exportAs"),
            PanelRow::Separator,
            command("layer.new.artboardFromLayers"),
            PanelRow::Separator,
        ];
        let words = Env::of_root(app.ctx()).words::<LayersPanelWords>();
        rows.extend(craft::layers::ui::panel::panel_rows(&words));
        return rows;
    }
    let any_hidden = app.session.active().is_some_and(|st| st.selected_layers().iter().any(|id| st.doc.layer(*id).is_some_and(|l| !l.visible)));
    // With the Background active the menu starts with Layer from Background…, the Layer › New entry (#16765).
    let background_active = app.session.active().is_some_and(|st| st.active_layer.is_some_and(|id| st.doc.is_background(id)));
    let st = app.session.active();
    let active = st.and_then(|st| st.active_layer.and_then(|id| st.doc.layer(id)));
    let group_active = active.is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Group(_)));
    let adjustment = active.is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Adjustment(_)));
    let clip_releases = crate::shortcut_dispatch::clip_key_releases(app);
    let merge_id = "layer.mergeLayers";
    let merge_live = crate::menus::is_enabled(app, merge_id);
    // A row that runs its own command and shows the key of the Layer menu command it stands for (#18479): Lock Layers…
    // opens the dialog and shows Lock Layers' key, Show Layers shows the visibility key. No key: the row shows none.
    let keyed = |row: CommandRef, key_of: &str| match crate::shortcuts::shortcut_label(app, key_of) {
        Some(key) => PanelRow::Shortcut(row, key.into()),
        None => PanelRow::Command(row),
    };
    let mut rows = if all || background_active { vec![command("layer.new.layerFromBackground"), PanelRow::Separator] } else { Vec::new() };
    rows.extend([
        command("layer.new.layer"),
        command("layer.new.group"),
        // Duplicate Layer… opens the Duplicate Layer dialog, like Layer › Duplicate Layer… (#14615).
        command(DUPLICATE),
        command("layer.new.groupFromLayers"),
    ]);
    // Ungroup Layers, exports, Merge, Merge Visible and Create/Release Clipping Mask (#18480).
    if all || group_active {
        rows.push(command("layer.ungroupLayers"));
    }
    if all || !adjustment {
        rows.push(command("layer.quickExportAsPng"));
        rows.push(command("layer.exportAs"));
    }
    rows.push(PanelRow::Separator);
    if all || merge_live {
        rows.push(command(merge_id));
    }
    if all {
        rows.push(command("layer.releaseClippingMask"));
        rows.push(command("layer.new.artboardFromLayers"));
    }
    rows.extend([
        command("layer.mergeVisible"),
        command("layer.flattenImage"),
        PanelRow::Separator,
        // One Create / Release entry, as the Layer menu's: it reads Release while Create's key would release.
        if !all && clip_releases {
            keyed(CommandRef::new("layer.releaseClippingMask"), "layer.createClippingMask")
        } else {
            command("layer.createClippingMask")
        },
        PanelRow::Separator,
        keyed(CommandRef::from(LayersMenuCommand::LockLayersDialog), LOCK_LAYERS),
        command("layer.renameLayer"),
        if !all && any_hidden { keyed(CommandRef::new("layer.showLayers"), "layer.hideLayers") } else { command("layer.hideLayers") },
        PanelRow::Separator,
    ]);
    if all {
        rows.push(command("layer.showLayers"));
    }
    // The reference's Harmonize (#19634) follows the Hide block on one pixel layer or smart object (not the Background).
    let single = st.is_some_and(|st| st.selected_layers().len() == 1);
    if all || (!background_active && active.is_some_and(|l| crate::layer_menu_ui::offers_blend_into_scene(l, !single))) {
        rows.extend([command(photocraft_engine::layer_menu_cmds::blend_into_scene::ID), PanelRow::Separator]);
    }
    rows.extend([command("layer.new.artboard"), PanelRow::Separator]);
    let words = Env::of_root(app.ctx()).words::<LayersPanelWords>();
    rows.extend(craft::layers::ui::panel::panel_rows(&words));
    rows
}

/// The Layers panel menu during a pending crop: the Tab Group submenu of the commands that act on the panel's tab group.
fn crop_rows() -> Vec<PanelRow> {
    use craft::ui::docking::DockCommands;
    let rows = [DockCommands::FloatGroup, DockCommands::CloseGroup, DockCommands::ToggleMinimized, DockCommands::StepGroupUp, DockCommands::StepGroupDown]
        .map(|command| PanelRow::Command(CommandRef::from(command)));
    vec![PanelRow::Submenu(tl!("Tab Group").to_string().into(), rows.to_vec())]
}

/// The states of the framework's settings rows: Show Filters and Clip Thumbnails are checked when on. Duplicate Layer…
/// reads Duplicate Layers… with several layers selected (#14615).
pub(crate) fn command_states(app: &PhotocraftApp) -> Vec<(CommandRef, CommandState)> {
    let row = |command: LayersPanelCommands, state: CommandState| (CommandRef::from(command), state);
    let mut states = vec![
        row(LayersPanelCommands::ShowFilters, CommandState::new().checked(app.ui.layers_settings.show_filters)),
        row(LayersPanelCommands::ClipThumbnails, CommandState::new().checked(thumbnail_contents(app) == ThumbContents::LayerBounds)),
        row(LayersPanelCommands::CollapseAll, CommandState::new().enabled(app.session.is_enabled("layer.setExpanded"))),
        (CommandRef::from(LayersMenuCommand::LockLayersDialog), CommandState::new().enabled(app.session.is_enabled(LOCK_LAYERS))),
    ];
    if app.session.active().is_some_and(|st| st.selected_layers().len() > 1) {
        let duplicate = CommandState::new().enabled(crate::menus::is_enabled(app, DUPLICATE)).title(tl!("Duplicate Layers…"));
        states.push((CommandRef::new(DUPLICATE), duplicate));
    }
    // Merge Layers reads as the Layer menu's (#18480): Merge Group with just a group selected (#3832), Merge Clipping
    // Mask with just the base of a clipping group (#18481).
    if let Some(st) = app.session.active()
        && st.selected_layers().len() <= 1
        && let Some(id) = st.active_layer
    {
        let group = st.doc.layer(id).is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Group(_)));
        let title = if photocraft_engine::layer_multi_cmds::merges_clipping_mask(&st.doc, id) {
            Some(tl!("Merge Clipping Mask"))
        } else if group {
            Some(tl!("Merge Group"))
        } else {
            None
        };
        if let Some(title) = title {
            states.push((CommandRef::new("layer.mergeLayers"), CommandState::new().enabled(crate::menus::is_enabled(app, "layer.mergeLayers")).title(title)));
        }
    }
    // The other Layer menu rows grey as they do there (#24209): New Layer… in Indexed Color would only show an error.
    for row in panel_rows(app) {
        if let PanelRow::Command(c) | PanelRow::Shortcut(c, _) = row
            && crate::menu_catalog::CATALOG.iter().any(|m| m.3 == c.id)
            && !states.iter().any(|(set, _)| *set == c)
        {
            let enabled = crate::menus::is_enabled(app, &c.id);
            states.push((c, CommandState::new().enabled(enabled)));
        }
    }
    states
}

/// What [`command_states`] reads: the rules (the document's selection among them), the filter bar, the clip
/// preference's value and the UI language, which Duplicate Layers…' title is translated into.
#[derive(craft::ui::contract::MemoProps)]
struct StatesFacts<'a> {
    rules: crate::menus::facts::RuleFacts<'a>,
    language: &'static str,
    show_filters: bool,
    clip: bool,
}

/// [`command_states`], derived from [`StatesFacts`].
pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<crate::app::framework::SourceStates> {
    let facts = StatesFacts {
        rules: crate::menus::facts::RuleFacts::of(app),
        language: crate::i18n::current().code(),
        show_filters: app.ui.layers_settings.show_filters,
        clip: app.session.prefs().interface.clip_thumbnails_to_layer_bounds,
    };
    crate::app::framework::derived_states(app, name, &facts, || command_states(app))
}

/// Runs a fired settings command of the panel menu. `false` for every other command: PhotoCraft's `layer.arrange.*`
/// bindings stay the one path of the stacking keys, and the catalogue commands run through the menus.
pub(crate) fn run_fired(app: &mut PhotocraftApp, _ctx: &egui::Context, command: &CommandRef) -> bool {
    if LayersMenuCommand::from_ref(command).is_some() {
        open_lock_layers(app);
        return true;
    }
    let Some(which) = LayersPanelCommands::from_ref(command) else { return false };
    // The field is set only in a panel pass, so it is read from the preference before a toggle.
    app.ui.layers_settings.options.thumbnail_contents = thumbnail_contents(app);
    let Some(action) = which.settings_action(&mut app.ui.layers_settings) else { return false };
    match action {
        LayersMenuAction::SettingsChanged => {
            persist_options(app);
            if which == LayersPanelCommands::ClipThumbnails {
                let contents = app.ui.layers_settings.options.thumbnail_contents;
                let result = set_contents(app, contents);
                report(app, result);
            }
        }
        LayersMenuAction::OpenOptions => {
            open_options(app);
        }
        LayersMenuAction::CollapseAll => {
            let result = app.run("layer.setExpanded", json!({"all": true, "expanded": false})).map(|_| ());
            report(app, result);
        }
        _ => {}
    }
    true
}

/// Opens the Panel Options dialog over the current options.
pub(crate) fn open_options(app: &mut PhotocraftApp) -> DialogId {
    let mut options = app.ui.layers_settings.options.clone();
    options.thumbnail_contents = thumbnail_contents(app);
    app.framework.dialogs.open(LayersOptionsDialog::new(options))
}

/// Takes the Panel Options dialog's answer: OK saves the options and sets Thumbnail Contents in the shared preference;
/// Cancel changes nothing.
pub(crate) fn take(app: &mut PhotocraftApp, _ctx: &egui::Context) {
    let Some(DialogResult::Ok(options)) = app.framework.dialogs.take::<LayersOptionsDialog>() else { return };
    let contents = options.thumbnail_contents;
    app.ui.layers_settings.options = options;
    persist_options(app);
    let result = set_contents(app, contents);
    report(app, result);
}

/// The Lock Layers dialog's check boxes: parameter key, label, opening value.
fn lock_params() -> Vec<Param> {
    vec![
        Param::new("transparency", tl!("Transparency"), ParamKind::bool(false)),
        Param::new("pixels", tl!("Image"), ParamKind::bool(false)),
        Param::new("position", tl!("Position"), ParamKind::bool(false)),
        Param::new("artboard", tl!("Prevent Auto-Nesting"), ParamKind::bool(false)),
        Param::new("all", tl!("All"), ParamKind::bool(true)),
    ]
}

/// Opens the Lock Layers dialog with All ticked ([`LayersMenuCommand::LockLayersDialog`]).
pub(crate) fn open_lock_layers(app: &mut PhotocraftApp) -> DialogId {
    let dialog = HostedParamDialog::new(app.ctx(), LOCK_LAYERS, DialogFields::new(), |fields| {
        ParamDialog::new(LOCK_LAYERS, tl!("Lock Layers"), lock_params()).values(Bind::bound(fields))
    });
    app.framework.dialogs.open(dialog)
}

/// Whether the parameter dialog `key` is the Lock Layers dialog (its `ParamFamily` row).
pub(crate) fn owns(key: &str) -> bool {
    key == LOCK_LAYERS
}

/// Runs the Lock Layers dialog's OK.
pub(crate) fn run(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let on = |key: &str| result.fields.bool(key).unwrap_or(false);
    let params = json!({"transparency": on("transparency"), "pixels": on("pixels"), "position": on("position"), "artboard": on("artboard"), "all": on("all")});
    let outcome = app.run(LOCK_LAYERS, params).map(|_| ());
    report(app, outcome);
}

/// Preview cache recomputes only when hovering a new target, not each pointer frame.
/// Compositor sees it as a temporary document and never commits it to history.
pub(crate) struct ReorderPreview {
    pub source: photocraft_doc::DocId,
    pub revision: u64,
    pub signature: u64,
    pub key: u64,
    pub document: std::sync::Arc<Document>,
    /// The key of what the canvas showed before this preview (the previous preview, or 0 for the
    /// document) and the area where the two differ (`step_damage`): moving to this preview redraws
    /// only that area. `None` when it isn't known.
    pub from: Option<(u64, photocraft_geom::Rect)>,
}

/// Canvases of this many pixels or more (about 67 MP) show a drop's preview once the pointer rests
/// on the target for [`SETTLE_MS`].
const SETTLE_FROM_PX: u64 = 1 << 26;
/// How long the pointer rests on a drop target before a large canvas shows the layers moved there.
const SETTLE_MS: f64 = 150.0;

/// Cache the on-canvas preview of the layer drop in `payload` (a `layer.moveTo` request), unless Preview on Canvas is off.
/// Marks the destination as hovered every frame; the preview itself is rebuilt only when the target changes. On a large
/// canvas a target the pointer only passes over isn't previewed: each preview was composited in a frame of 50–120 ms on
/// a storyboard, so the drop line lagged behind the pointer. The last preview stays until the pointer rests on the new
/// target for [`SETTLE_MS`].
pub(crate) fn preview_reorder(app: &mut PhotocraftApp, ctx: &egui::Context, payload: &serde_json::Value) {
    if !app.ui.layers_settings.options.preview_on_canvas_when_reordering {
        app.reorder_preview = None;
        return;
    }
    // Mark the destination as hovered even if the cached preview already matches.
    app.reorder_preview_hit = true;
    let Some(st) = app.session.active() else { return };
    let signature = reorder_signature(payload, st.doc.id, st.revision);
    // The target under the pointer and since when, kept even while the preview shown is already
    // this target's: back from another target, the wait starts again.
    let now = crate::gpu_canvas::now_ms();
    let since = match app.reorder_hover {
        Some((hovered, since)) if hovered == signature => since,
        _ => now,
    };
    app.reorder_hover = Some((signature, since));
    if app.reorder_preview.as_ref().is_some_and(|cache| cache.signature == signature) {
        return;
    }
    if u64::from(st.doc.size.width) * u64::from(st.doc.size.height) >= SETTLE_FROM_PX {
        let waited = now - since;
        if waited < SETTLE_MS {
            // No input arrives while the pointer rests: a frame comes when it has rested long enough.
            ctx.request_repaint_after(std::time::Duration::from_secs_f64((SETTLE_MS - waited) / 1000.0));
            return;
        }
    }
    let Some(st) = app.session.active() else { return };
    let (source, revision) = (st.doc.id, st.revision);
    let add_copy = app.ui.layers_settings.options.add_copy_to_copied_layers_and_groups;
    let Some(document) = photocraft_engine::layer_multi_cmds::preview_move(&st.doc, payload, add_copy) else {
        app.reorder_preview = None;
        return;
    };
    // What the canvas shows now: the previous preview, or the document. Each preview redrew the
    // whole storyboard (1.1 GP, about a second) where only the layers changing places differ.
    let (from_key, before) = match app.reorder_preview.as_ref().filter(|p| p.source == source && p.revision == revision) {
        Some(p) => (p.key, p.document.clone()),
        None => (0, st.doc.clone()),
    };
    let from = photocraft_engine::layer_multi_cmds::step_damage(&before, &document).map(|area| (from_key, area));
    let key = reorder_key(signature);
    let document = std::sync::Arc::new(document);
    app.reorder_shown = Some((source, revision, key, document.clone()));
    app.reorder_preview = Some(ReorderPreview { source, revision, signature, key, document, from });
}

/// The drop in `payload` (a `layer.moveTo` request) on document `doc` at `revision`.
fn reorder_signature(payload: &serde_json::Value, doc: photocraft_doc::DocId, revision: u64) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    payload.to_string().hash(&mut hasher);
    doc.0.hash(&mut hasher);
    revision.hash(&mut hasher);
    hasher.finish()
}

/// The compositor cache key of the preview of the drop with `signature` ([`reorder_signature`]).
fn reorder_key(signature: u64) -> u64 {
    (1u64 << 60) | (signature & ((1u64 << 60) - 1))
}

/// The area of document `doc` (at `revision`) that differs between what its canvas showed at
/// `seen_revision` (`seen`: a drop preview's key, or 0 for the document) and what it shows now
/// (`now`): from one drop preview to the next, from the document to a preview, or from the last
/// preview back to the document when the drag is cancelled or the drop lands (the next revision).
/// A drop that lands on the preview shown redraws only where the document differs from it, normally
/// nothing; one that lands elsewhere (a large canvas still showing the previous target's preview)
/// redraws where that preview and the document differ. `None` (the whole canvas) for anything else.
pub(crate) fn reorder_damage(app: &PhotocraftApp, doc: &Document, seen_revision: u64, revision: u64, seen: u64, now: u64) -> Option<photocraft_geom::Rect> {
    if seen == now {
        return None;
    }
    if let Some(p) = app.reorder_preview.as_ref().filter(|p| p.source == doc.id && p.revision == revision && p.key == now)
        && let Some((from, area)) = p.from
        && from == seen
        && seen_revision == revision
    {
        return Some(area);
    }
    let (source, shown_revision, key, shown) = app.reorder_shown.as_ref()?;
    let landed_or_cancelled = seen_revision == *shown_revision && (revision == *shown_revision || revision == *shown_revision + 1);
    if *source != doc.id || !landed_or_cancelled || *key != seen || now != 0 {
        return None;
    }
    photocraft_engine::layer_multi_cmds::step_damage(shown, doc)
}

/// What the canvas shows of the reorder preview, for its version (`region_versions::canvas`): its key changes with the
/// drop target, which can change while the hovered layer stays the same (above or below one row).
pub(crate) fn reorder_canvas_key(app: &PhotocraftApp) -> Option<u64> {
    app.reorder_preview.as_ref().map(|cache| cache.key)
}

/// The cached reorder preview and its compositor cache key for document `index`, if it was built for that document's current revision.
pub(crate) fn display_reorder(app: &PhotocraftApp, index: usize) -> Option<(std::sync::Arc<Document>, u64)> {
    if !app.ui.layers_settings.options.preview_on_canvas_when_reordering {
        return None;
    }
    let st = app.session.documents().get(index)?;
    let cached = app.reorder_preview.as_ref()?;
    (cached.source == st.doc.id && cached.revision == st.revision).then(|| (cached.document.clone(), cached.key))
}

#[cfg(test)]
#[path = "layers_reorder_canvas_key_tests.rs"]
mod layers_reorder_canvas_key_tests;

#[cfg(test)]
#[path = "layers_menu_duplicate_tests.rs"]
mod layers_menu_duplicate_tests;

#[cfg(test)]
#[path = "flyout_layer_from_background_tests.rs"]
mod flyout_layer_from_background_tests;

#[cfg(test)]
#[path = "layers_panel_menu_merge_export_clip_tests.rs"]
mod layers_panel_menu_merge_export_clip_tests;

#[cfg(test)]
#[path = "layers_panel_menu_lock_show_hints_tests.rs"]
mod layers_panel_menu_lock_show_hints_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_engine::Session;

    /// A document of `width` × `height` with layers "a" and "b" over the Background, and the
    /// drop of "a" above "b" as the Layers panel sends it.
    fn reorder_app(width: u32, height: u32) -> (Box<PhotocraftApp>, serde_json::Value) {
        let mut session = photocraft_engine::Session::new();
        session.execute("file.new", json!({"width": width, "height": height})).unwrap();
        let a = session.execute("layer.new.layer", json!({"name": "a"})).unwrap()["layer"].as_u64().unwrap();
        let b = session.execute("layer.new.layer", json!({"name": "b"})).unwrap()["layer"].as_u64().unwrap();
        (PhotocraftApp::new(session, crate::Services::default()), json!({"layer": a, "target": b, "position": "above"}))
    }

    /// Painted layers on a 1024 × 1024 canvas, bottom to top: `a` (red, (100, 100)-(300, 300)), `b` (blue,
    /// (200, 200)-(400, 400)) and `c` (green, (50, 50)-(150, 150)), and the drop that puts `a` above `b`. Changing the
    /// order of two of them changes the pixels where they overlap: [`AB`] or [`AC`]. Also `c`'s id.
    fn painted_reorder_app() -> (Box<PhotocraftApp>, serde_json::Value, u64) {
        let mut session = photocraft_engine::Session::new();
        session.execute("file.new", json!({"width": 1024, "height": 1024})).unwrap();
        let mut square = |name: &str, at: i32, side: u32, color: &str| {
            let id = session.execute("layer.new.layer", json!({"name": name})).unwrap()["layer"].as_u64().unwrap();
            session.execute("select.rect", json!({"x": at, "y": at, "width": side, "height": side})).unwrap();
            session.execute("edit.fill", json!({"contents": "color", "color": color})).unwrap();
            session.execute("select.deselect", json!({})).unwrap();
            id
        };
        let a = square("a", 100, 200, "#ff0000");
        let b = square("b", 200, 200, "#0000ff");
        let c = square("c", 50, 100, "#00ff00");
        (PhotocraftApp::new(session, crate::Services::default()), json!({"layer": a, "target": b, "position": "above"}), c)
    }

    /// Where [`painted_reorder_app`]'s `a` and `b` overlap.
    const AB: photocraft_geom::Rect = photocraft_geom::Rect::new(200, 200, 300, 300);
    /// Where [`painted_reorder_app`]'s `a` and `c` overlap.
    const AC: photocraft_geom::Rect = photocraft_geom::Rect::new(100, 100, 150, 150);

    /// A reorder redraws where the layers changing places overlap, and not the whole canvas.
    fn redraws_the_overlap(damage: Option<photocraft_geom::Rect>, overlap: photocraft_geom::Rect, what: &str) {
        let r = damage.unwrap_or_else(|| panic!("{what}: the whole canvas"));
        assert!(r.contains_rect(&overlap), "{what}: {r:?} misses the overlap {overlap:?}");
        assert!(!r.contains_rect(&photocraft_geom::Rect::new(0, 0, 1024, 1024)), "{what}: {r:?} is the whole canvas");
    }

    /// With painted layers, each change between the document and drop previews redraws where their order shows: the
    /// document to a preview, one preview to the next, and the last preview back to the document when the drag is
    /// cancelled.
    #[test]
    fn painted_layers_redraw_their_overlap_between_previews() {
        let ctx = egui::Context::default();
        let (mut app, above, c) = painted_reorder_app();
        let (doc, revision) = {
            let st = app.session.active().unwrap();
            (st.doc.clone(), st.revision)
        };
        preview_reorder(&mut app, &ctx, &above);
        let first = app.reorder_preview.as_ref().expect("a preview of the drop above").key;
        redraws_the_overlap(reorder_damage(&app, &doc, revision, revision, 0, first), AB, "document to preview");
        // On to the drop that puts `a` above `c` too: from the first preview, `a` comes over `c`'s corner.
        let mut top = above.clone();
        top["target"] = json!(c);
        preview_reorder(&mut app, &ctx, &top);
        let second = app.reorder_preview.as_ref().expect("a preview of the drop above c").key;
        assert_ne!(first, second);
        redraws_the_overlap(reorder_damage(&app, &doc, revision, revision, first, second), AC, "preview to preview");
        // Back to the first, then the drag is cancelled.
        preview_reorder(&mut app, &ctx, &above);
        app.reorder_preview = None;
        redraws_the_overlap(reorder_damage(&app, &doc, revision, revision, first, 0), AB, "preview back to the document");
    }

    /// Going from the document to a drop preview, and back to the document when the drag is
    /// cancelled, redraws only where the two differ, not the whole canvas.
    #[test]
    fn a_drop_preview_redraws_only_where_it_differs() {
        let ctx = egui::Context::default();
        let (mut app, drop) = reorder_app(64, 64);
        preview_reorder(&mut app, &ctx, &drop);
        let st = app.session.active().unwrap();
        let (doc, revision) = (st.doc.clone(), st.revision);
        let p = app.reorder_preview.as_ref().expect("a preview");
        let (key, there) = (p.key, photocraft_engine::layer_multi_cmds::step_damage(&doc, &p.document));
        assert!(there.is_some(), "a reorder's damage is known");
        assert_eq!(reorder_damage(&app, &doc, revision, revision, 0, key), there);
        // The drag is cancelled: the canvas goes back to the document.
        app.reorder_preview = None;
        let back = photocraft_engine::layer_multi_cmds::step_damage(&app.reorder_shown.as_ref().unwrap().3, &doc);
        assert_eq!(reorder_damage(&app, &doc, revision, revision, key, 0), back);
        assert_eq!(reorder_damage(&app, &doc, revision, revision + 2, key, 0), None, "not once the document has changed again");
    }

    /// A drop that lands on the preview the canvas shows redraws only where the document differs from it (nothing),
    /// not the moved layers' area as the command's damage has it.
    #[test]
    fn a_drop_that_lands_on_its_preview_redraws_nothing() {
        let ctx = egui::Context::default();
        let (mut app, drop, _) = painted_reorder_app();
        preview_reorder(&mut app, &ctx, &drop);
        let (seen_revision, key) = (app.session.active().unwrap().revision, app.reorder_preview.as_ref().expect("a preview").key);
        app.reorder_preview = None;
        app.session.execute("layer.moveTo", drop).unwrap();
        let st = app.session.active().unwrap();
        let landed = reorder_damage(&app, &st.doc, seen_revision, st.revision, key, 0);
        assert!(landed.is_some_and(|r| r.is_empty()), "the canvas already shows the landed drop: {landed:?}");
    }

    /// On a large canvas the drop's preview waits until the pointer rests on the target, so
    /// passing over rows doesn't composite a preview for each; a small canvas shows it at once.
    #[test]
    fn a_large_canvas_previews_a_drop_once_the_pointer_rests_on_it() {
        let ctx = egui::Context::default();
        let (mut small, drop) = reorder_app(64, 64);
        preview_reorder(&mut small, &ctx, &drop);
        assert!(small.reorder_preview.is_some(), "a small canvas previews at once");

        let (mut large, drop) = reorder_app(9000, 8000);
        preview_reorder(&mut large, &ctx, &drop);
        assert!(large.reorder_preview.is_none(), "not while the pointer passes over the target");
        assert!(large.reorder_preview_hit, "the target still counts as hovered");
        std::thread::sleep(std::time::Duration::from_millis((SETTLE_MS as u64) + 50));
        preview_reorder(&mut large, &ctx, &drop);
        assert!(large.reorder_preview.is_some(), "the preview once it has rested there");
    }

    /// On a large canvas a drop on a new target before its preview is built doesn't count as shown: the canvas still
    /// shows the previous target's preview, and once the drop lands it has to be redrawn to the document.
    #[test]
    fn a_drop_on_a_target_whose_preview_isnt_built_yet_is_not_taken_as_shown() {
        let ctx = egui::Context::default();
        let (mut app, first) = reorder_app(9000, 8000);
        preview_reorder(&mut app, &ctx, &first);
        std::thread::sleep(std::time::Duration::from_millis((SETTLE_MS as u64) + 50));
        preview_reorder(&mut app, &ctx, &first);
        let (seen_revision, key) = (app.session.active().unwrap().revision, app.reorder_preview.as_ref().expect("the rested target's preview").key);
        let mut next = first.clone();
        next["position"] = json!("below");
        preview_reorder(&mut app, &ctx, &next);
        assert!(app.reorder_shown.as_ref().is_some_and(|s| s.2 == key), "the previous preview is still on the canvas");
        app.reorder_preview = None;
        app.session.execute("layer.moveTo", next).unwrap();
        let st = app.session.active().unwrap();
        let shown = app.reorder_shown.as_ref().unwrap().3.clone();
        assert_eq!(
            reorder_damage(&app, &st.doc, seen_revision, st.revision, key, 0),
            photocraft_engine::layer_multi_cmds::step_damage(&shown, &st.doc),
            "the drop lands on something else: where the previous target's preview and the document differ"
        );
    }

    /// The last preview's copy of its document stays while the drop's damage may need it (the drop itself) and goes
    /// once the document moves further, even with the Layers panel not drawn: the copy would otherwise keep every
    /// tile a later edit replaces.
    #[test]
    fn the_last_previews_document_goes_once_the_document_moves_on_without_the_panel() {
        let ctx = egui::Context::default();
        let (mut app, drop) = reorder_app(64, 64);
        preview_reorder(&mut app, &ctx, &drop);
        assert!(app.reorder_shown.is_some(), "the preview shown is kept");
        app.reorder_preview = None;
        app.session.execute("layer.moveTo", drop).unwrap();
        app.sync_views();
        assert!(app.reorder_shown.is_some(), "kept for the drop's damage");
        app.session.execute("layer.new.layer", json!({"name": "later"})).unwrap();
        app.sync_views();
        assert!(app.reorder_shown.is_none(), "gone once the document moved past the drop, with no Layers panel drawn");
    }

    fn app_with_document() -> Box<PhotocraftApp> {
        let mut session = Session::new();
        session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        PhotocraftApp::new(session, crate::Services::default())
    }

    fn fired(command: LayersPanelCommands) -> CommandRef {
        CommandRef::from(command)
    }

    /// #4281: Thumbnail Contents and Clip Thumbnails to Layer Bounds are one setting: the menu row and the dialog's OK
    /// both set the preference, and the saved entry never holds it.
    #[test]
    fn thumbnail_contents_is_clip_thumbnails_to_layer_bounds() {
        let mut app = app_with_document();
        let ctx = app.ctx().clone();
        assert_eq!(thumbnail_contents(&app), ThumbContents::EntireDocument);
        assert!(run_fired(&mut app, &ctx, &fired(LayersPanelCommands::ClipThumbnails)));
        assert!(app.session.prefs().interface.clip_thumbnails_to_layer_bounds);
        assert_eq!(thumbnail_contents(&app), ThumbContents::LayerBounds);
        assert!(app.session.prefs().dialogs[OPTIONS_PREF].get("thumbnailContents").is_none(), "saved once, in the shared preference");
        // The dialog opens on Layer Bounds; the menu row then clears the preference; the dialog's OK sets it again.
        open_options(&mut app);
        assert!(run_fired(&mut app, &ctx, &fired(LayersPanelCommands::ClipThumbnails)));
        assert!(!app.session.prefs().interface.clip_thumbnails_to_layer_bounds);
        assert!(app.framework.dialogs.confirm::<LayersOptionsDialog>(&ctx));
        take(&mut app, &ctx);
        assert!(app.session.prefs().interface.clip_thumbnails_to_layer_bounds);
        assert!(app.session.prefs().dialogs[OPTIONS_PREF].get("thumbnailContents").is_none());
    }

    /// With the option off a new fill layer has no mask and the mask is not targeted; with it on the new layer's mask is targeted.
    #[test]
    fn disabling_default_fill_masks_never_targets_an_absent_mask() {
        let mut session = Session::new();
        session.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
        let mut app = PhotocraftApp::new(session, crate::Services::default());
        app.ui.layers_settings.options.use_default_masks_on_fill_layers = false;
        persist_options(&mut app);
        app.run("layer.newFillLayer.solidColor", json!({"color": "#778899"})).unwrap();
        let layer = app.session.active().and_then(|st| st.active_layer.and_then(|id| st.doc.layer(id))).unwrap();
        assert!(layer.mask.is_none());
        assert!(!app.ui.mask_target && !app.ui.vector_mask_target);
        app.ui.layers_settings.options.use_default_masks_on_fill_layers = true;
        persist_options(&mut app);
        app.run("layer.newFillLayer.gradient", json!({})).unwrap();
        let layer = app.session.active().and_then(|st| st.active_layer.and_then(|id| st.doc.layer(id))).unwrap();
        assert!(layer.mask.is_some());
        assert!(app.ui.mask_target);
    }

    /// Every switch goes to the preferences under the camelCase keys the engine reads, and comes back from them; a
    /// missing entry is written again.
    #[test]
    fn prefs_options_save_and_restore_all_switches() {
        let mut app = app_with_document();
        let mut saved = LayersSettings::default();
        saved.options.thumbnail_size = ThumbSize::Large;
        saved.show_filters = false;
        saved.options.use_default_masks_on_fill_layers = false;
        saved.options.expand_new_effects = false;
        saved.options.add_copy_to_copied_layers_and_groups = false;
        saved.options.preview_on_canvas_when_reordering = false;
        saved.options.show_layer_mask_badges = true;
        app.ui.layers_settings = saved.clone();
        persist_options(&mut app);
        let entry = app.session.prefs().dialogs[OPTIONS_PREF].clone();
        assert_eq!(entry["showLayerMaskBadges"], true);
        assert_eq!(entry["thumbnailSize"], "large");
        assert_eq!(entry["previewOnCanvasWhenReorderingLayers"], false);
        assert_eq!(entry["useDefaultMasksOnFillLayers"], false);
        app.ui.layers_settings = LayersSettings::default();
        restore_options(&mut app);
        assert_eq!(app.ui.layers_settings, saved);
        app.session.prefs.edit(|p| {
            p.dialogs.remove(OPTIONS_PREF);
        });
        persist_options(&mut app);
        assert_eq!(app.session.prefs().dialogs.get(OPTIONS_PREF), Some(&entry), "a missing entry is written again");
    }

    /// Preferences saved before an option existed still load, with the default for the missing ones.
    #[test]
    fn panel_options_missing_fields_deserialize_with_defaults() {
        let mut app = app_with_document();
        for (entry, size) in [(json!({}), ThumbSize::Small), (json!({"thumbnailSize": "large"}), ThumbSize::Large)] {
            app.session.prefs.edit(|p| {
                p.dialogs.insert(OPTIONS_PREF.into(), entry.clone());
            });
            app.ui.layers_settings = LayersSettings::default();
            app.ui.layers_settings.show_filters = false;
            restore_options(&mut app);
            let mut want = LayersSettings::default();
            want.options.thumbnail_size = size;
            assert_eq!(app.ui.layers_settings, want, "{entry}");
        }
    }

    fn groups_open(s: &Session) -> Vec<bool> {
        s.active()
            .unwrap()
            .doc
            .walk()
            .into_iter()
            .filter_map(|(_, _, l)| if let photocraft_doc::LayerContent::Group(g) = &l.content { Some(g.expanded) } else { None })
            .collect()
    }

    /// Two open groups, one inside the other, over "Loose".
    fn nested() -> Session {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
        s.execute("layer.new.layer", json!({"name": "Inner"})).unwrap();
        s.execute("layer.groupLayers", json!({"name": "In"})).unwrap();
        s.execute("layer.groupLayers", json!({"name": "Out"})).unwrap();
        s.execute("layer.new.layer", json!({"name": "Loose"})).unwrap();
        s.execute("layer.setExpanded", json!({"all": true, "expanded": true})).unwrap();
        s
    }

    /// #143: Collapse All Groups closes every group, and the closed state survives a PSD and a .pcraft round trip.
    #[test]
    fn collapse_all_groups_closes_every_group_and_it_is_saved() {
        let mut app = PhotocraftApp::new(nested(), crate::Services::default());
        let ctx = app.ctx().clone();
        assert!(groups_open(&app.session).iter().all(|o| *o));
        assert!(run_fired(&mut app, &ctx, &fired(LayersPanelCommands::CollapseAll)));
        let open = groups_open(&app.session);
        assert_eq!(open.len(), 2);
        assert!(open.iter().all(|o| !o), "every group closed: {open:?}");
        let doc = (*app.session.active().unwrap().doc).clone();
        for name in ["c.psd", "c.pcraft"] {
            let bytes = photocraft_io::export(&doc, name, &Default::default()).unwrap().bytes;
            let back = photocraft_io::import(name, &bytes).unwrap().document;
            let mut s = Session::new();
            s.add_document(back, None);
            assert!(groups_open(&s).iter().all(|o| !o), "{name}: groups stay closed");
        }
    }

    /// Photoshop's panel menu has New Group… and New Group from Layers… just above Collapse All Groups; both open the
    /// one New Group dialog.
    #[test]
    fn the_new_group_rows_open_the_one_new_group_dialog() {
        let app = PhotocraftApp::new(nested(), crate::Services::default());
        let rows = panel_rows(&app);
        let at = |id: &str| rows.iter().position(|r| matches!(r, PanelRow::Command(c) if c.id == id)).unwrap_or_else(|| panic!("no row {id}"));
        let collapse = at(fired(LayersPanelCommands::CollapseAll).id.as_str());
        for command in [crate::new_group_ui::NEW_GROUP, crate::new_group_ui::FROM_LAYERS] {
            assert!(at(command) < collapse, "{command} comes before Collapse All Groups");
            let mut app = PhotocraftApp::new(nested(), crate::Services::default());
            let app_ctx = app.ctx().clone();
            crate::menus::invoke(&mut app, &app_ctx, command, json!({})).unwrap();
            assert!(app.dialog_open(), "{command} opens the New Group dialog");
        }
    }
}
