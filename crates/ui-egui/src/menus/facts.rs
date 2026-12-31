//! What the menu model shows, as the plain values and revisions it is built from: [`super::items::model`] builds the
//! model again only when these change. A rule the rows read is listed here through the signal of the state it reads:
//! a `Tracked` value's or a framework value's revision, an engine marker, or the plain value itself when it is small.
//! Nothing here grows with the documents, presets, recent files or layers, so an idle frame keys the same few bytes
//! whatever the model's size.

use photocraft_engine::actions_cmds::ActionsExt;
use photocraft_engine::color_cmds::ColorExt;
use photocraft_engine::presets::PresetsExt;
use std::sync::Arc;

use craft::ui::contract::{MemoProps, Revision, Tracked};
use photocraft_doc::DocId;
use photocraft_engine::DocState;

use crate::PhotocraftApp;

/// The facts of one state of the app ([`MenuFacts::of`]).
#[derive(MemoProps)]
pub(crate) struct MenuFacts<'a> {
    /// The UI language: labels and titles are translated when the model is built.
    language: &'static str,
    /// The keymap's overrides and catalog generations: the rows show its chords.
    keymap: (u64, u64),
    rules: RuleFacts<'a>,
    prefs: PrefFacts<'a>,
    shown: ShownFacts<'a>,
}

/// What the enable rules read ([`super::is_enabled`], `Session::is_enabled`): the documents, the session and the shell
/// state they ask about. A command source whose states follow the rules holds these; the menu model holds them with
/// what its rows show.
#[derive(MemoProps)]
pub(crate) struct RuleFacts<'a> {
    documents: Documents<'a>,
    session: SessionFacts,
    ui: UiRuleFacts<'a>,
}

/// The open documents and the active one.
#[derive(MemoProps)]
struct Documents<'a> {
    /// Moves when a document opens, closes or is renamed (the Window menu lists them by name).
    generation: u64,
    active_generation: u64,
    active_index: Option<usize>,
    /// The active document, by its `Tracked` revision, which moves with every change to it: its content, layers,
    /// selection, history, mode, mask and view state, which most rules read.
    active: Option<&'a Tracked<DocState>>,
    /// Every open document's revision in tab order, folded into one value: rules that read other documents than the
    /// active one (Merge Channels needs grayscale documents of the active one's size) follow their changes (#16252).
    all: u64,
    /// The scratch read-error generation: a tile that fails to read shows zeros through `&self`, and the real pixels
    /// again once it reads, without moving its document's revision. Rules that read pixels (the align commands read
    /// content bounds) follow both (#16252).
    scratch: u64,
    /// A running job greys the commands that would change its document.
    jobs: (bool, Option<u64>),
    /// Smart Objects › Edit Contents' parent: whether the active document is a smart object's contents.
    smart_child: bool,
    /// Edit › Fade: the document and revision of the step it fades.
    #[memo_props(hash = "a plain model id")]
    fade: Option<(DocId, u64)>,
    /// The proof setups (View › Proof Colors, Gamut Warning, the simulations).
    proofs: Revision,
    /// File › Automate › Generator Plug-Ins › Image Assets and View › Lock Slices.
    image_assets: &'a Tracked<Vec<DocId>>,
    locked_slices: &'a Tracked<Vec<DocId>>,
}

/// Session state outside the documents that rules read.
#[derive(MemoProps)]
struct SessionFacts {
    clipboard: Revision,
    style_clipboard: Revision,
    /// The path fill and stroke clipboards and the shape attributes one: Paste Shape Fill and Stroke, Paste Shape
    /// Attributes.
    path_clipboards: (bool, bool, bool),
    /// The copied path components, and whether they are newer than the pixel clipboard: Edit › Purge › Clipboard
    /// enables on them, and Edit › Paste when they were copied last.
    path_components: (bool, bool),
    presets: Revision,
    no_patterns: bool,
    measurement_log: bool,
    mask_targeted: bool,
    /// The Actions library: the list, recording and playing (library edits are undone from Edit › Undo).
    actions: (u64, Option<(usize, usize)>, u8),
    /// Edit › Undo's Actions-library or layer-opacity label, including the tool-history routing it follows.
    undo_label: Option<&'static str>,
    /// The installed plug-ins' revision: a plug-in's menu item needs it installed.
    plugins: u64,
    /// The shared font engine once its scan is done, by its generation: Type › OpenType rows read the features of the
    /// run's face, which are unknown before the scan ends and change when fonts are registered (#18314); and whether a
    /// row left to the engine waits for a job to release it, so the model is built again once it is free.
    fonts: (Option<u64>, u64),
}

/// The preferences the rows show.
#[derive(MemoProps)]
struct PrefFacts<'a> {
    language: &'a str,
    hidden: &'a Vec<String>,
    colors: &'a std::collections::BTreeMap<String, String>,
    show_menu_colors: bool,
    quick_export: (&'static str, &'static str),
    font_preview: &'static str,
    generator: bool,
    appearance: &'static str,
    favorite_themes: &'a Vec<String>,
}

/// The shell's state the rules read.
#[derive(MemoProps)]
struct UiRuleFacts<'a> {
    tool: u64,
    /// The open Free Transform: its undo steps' and phase's revision, Content-Aware Scale, its layer count and a
    /// running commit.
    transform: Option<(u64, bool, usize, bool)>,
    /// A layer's box is still being prepared (#29673).
    transform_preparing: bool,
    /// Whether the Warp grid's pick is an inner anchor (Remove Warp Split, #12942) and whether it is any split point
    /// (Convert Warp Anchor Point, #28381).
    warp_pick: (bool, bool),
    /// The typed text being edited: Cut and Copy follow its selection, the Type menu its style.
    text_edit: Option<&'a crate::state::TextEdit>,
    /// Type › Language Options' checks without a type layer: the next type's digits and roman alignment, and
    /// whether a chosen preset shows them in place of the selected layers'.
    language_options: (Option<&'a str>, Option<bool>, bool),
    /// The Pen draft's and the Crop tool's own Undo and Redo, and whether a crop is pending.
    pen: (Option<bool>, Option<bool>),
    crop: (Option<bool>, Option<bool>, bool),
    /// The undo steps' revision of the box Transform On Drop puts on a dropped patch.
    dropped_patch: Option<u64>,
    /// Perspective Crop blocks File and Window rows once a complete quad exists.
    perspective_crop: bool,
    /// View › Compare with Original: whether it is on, which holds most rows back, and whether it can start.
    compare: (bool, bool),
    /// Remove strokes waiting for Apply grey most rows.
    remove_strokes: bool,
    /// Mask targets the rules fill into a command's target, and a multi-channel colour target.
    targets: (bool, bool, bool, bool),
    /// Symmetry › Transform.
    symmetry: bool,
    /// The modal state the rows read: open dialogs, the discard prompt, a distort workspace, the shortcut recorder,
    /// a brush resize, a running Save All.
    modal: (usize, bool, Option<&'static str>, bool, bool, bool),
    /// The menu gate's modals outside the dialog host, which a label follows (Equalize…): the Keyboard Shortcuts and
    /// Menus dialog, and the choice of an editor for a Smart Object's contents.
    unhosted_modals: (bool, bool),
    selected_guide: bool,
    zoom_out_at_minimum: bool,
    zoom_in_at_maximum: bool,
    /// Save, Paste and Place Embedded ask which services this platform has: export, the clipboard image and files.
    services: (bool, bool, bool),
    /// File › Revert is greyed with no change to take back; a bend held under an open transform box counts as one (#29981).
    revert_changes_nothing: bool,
    /// File › Save is greyed with nothing to save; an open transform box with a change or a file changed on disk counts (#29977).
    nothing_to_save: bool,
    /// Paste's rows read what the OS clipboard holds: (text, an image to paste), probed on focus gain and own copies;
    /// a purge changes it too.
    clipboard_kinds: (bool, bool),
    /// Edit › Paste while editing type: on a host without a text probe it also follows what was copied last (#18977).
    type_edit_paste: bool,
    /// Edit › Paste Special › Paste Text Attributes follows the app's own copy of styled text, which moves no other fact.
    paste_text_attributes: bool,
    /// Help's manual update check needs an updater for this launch.
    updates_available: bool,
    /// Window › Agent shows with the suite's AI-MCP flag.
    agent_offered: bool,
    /// The locked workspace greys the panel commands that move, float or close panels.
    workspaces_locked: bool,
    /// Window › Arrange: the docked and floating document windows, and the views they show (a second window of a
    /// document joins a group without adding one, and 4-up and 6-up count it, #19909).
    document_windows: (usize, usize, usize),
    /// File › Automate › Batch: an action is selected in the Actions panel.
    batch_action: bool,
    /// Edit › Copy and Cut, in this order: anchors or components of a path are selected, so they act on it. A
    /// selected segment counts for Cut alone.
    path_selected: (bool, bool),
    /// View › Show: Target Path needs a path targeted (the Paths panel's pick moves no document revision) and Mesh and
    /// Selection Edges follow the pin warp session.
    path_targeted: bool,
    /// Edit: the Paths panel's selected path takes Free Transform and greys Content-Aware Scale and Puppet Warp (#29673).
    /// Then whether Rotate and Flip take that path too, which needs points (#29734), and whether Free Transform takes the selected anchors.
    panel_path: (bool, bool, bool),
    /// Edit › Cut and Clear run without a selection while a path is selected in the Paths panel (#29608).
    panel_path_selected: bool,
    /// Layer › Vector Mask › Current Path: a work or saved path is selected or drawn (#30657).
    current_path: bool,
    pin_warp: bool,
    warp_history: Option<(bool, bool)>,
}

/// The shell's state the rows show beside the rules: ticks, labels and the lists they name.
#[derive(MemoProps)]
struct ShownFacts<'a> {
    /// Transform menu ticks can change without changing the document or opening a box.
    last_transform_mode: Option<String>,
    move_transform_controls: bool,
    point_controls: Option<(u64, bool, bool)>,
    extras: crate::state::Extras,
    view: &'a crate::view_cmds::ViewOptions,
    /// View › Flip Horizontal's tick, the active view's own (#8461).
    flip_horizontal: bool,
    /// View › Show › Selection Edges keeps its check while a selection made with Extras off shows (#21684).
    selection_over_extras: bool,
    /// View › Pixel Aspect Ratio lists the saved ratios as items of their own (#9950).
    /// Each saved ratio's name and the bits of its factor.
    custom_pars: Vec<(&'a str, u32)>,
    artboard_names_hidden: bool,
    /// The options, status, menu and contextual task bars.
    bars: (bool, bool, bool, bool),
    palette: bool,
    theme: (&'a str, bool),
    #[memo_props(hash = "craft-behavior's document arrangement: a fieldless enum")]
    arrangement: Option<craft::behavior::dock::Arrangement>,
    /// The Window menu's ticks: which panels are shown ([`window_ticks`]).
    ticks: Arc<Vec<bool>>,
    recent_files: &'a Tracked<Vec<String>>,
    workspaces: &'a Tracked<crate::workspace_ui::Workspaces>,
    /// Edit › Free Transform's and Transform's names: they follow the targeted path, the anchors selected on it and the
    /// open box, UI state no document revision moves with (#16902, #19685, #29673).
    transform_names: Option<(&'static str, &'static str)>,
    /// View › Pixel Aspect Ratio's list: the deleted factory entries and the saved ratios, folded into one value.
    pixel_aspects: u64,
    /// The menu shown with every row for this open (#14333).
    show_all: Option<&'a str>,
    /// The host menu (`--host-menu`), by the revision that moves when it is set.
    host_menu: u64,
}

impl<'a> MenuFacts<'a> {
    /// The facts of `app`'s current state.
    pub(crate) fn of(app: &'a PhotocraftApp) -> MenuFacts<'a> {
        let prefs = app.session.prefs();
        let ui = &app.ui;
        MenuFacts {
            language: crate::i18n::current().code(),
            keymap: app.framework.keymap_inputs(),
            rules: RuleFacts::of(app),
            prefs: PrefFacts {
                language: &prefs.interface.language,
                hidden: &prefs.menus.hidden,
                colors: &prefs.menus.colors,
                show_menu_colors: prefs.interface.show_menu_colors,
                quick_export: (prefs.export.quick_export_format.name(), prefs.export.quick_export_location.name()),
                font_preview: prefs.type_.font_preview.name(),
                generator: prefs.plug_ins.generator_enabled,
                appearance: prefs.interface.appearance_mode.name(),
                favorite_themes: &prefs.interface.favorite_themes,
            },
            shown: ShownFacts {
                last_transform_mode: super::state::last_transform_mode(app),
                move_transform_controls: ui.tool_options.move_show_transform,
                point_controls: crate::canvas::PointBoxMemo::menu_state(app),
                extras: ui.extras,
                view: &ui.view,
                flip_horizontal: crate::view_cmds::flip_checked(app),
                selection_over_extras: app.active_show().selection_over_extras,
                custom_pars: ui.shell.custom_pars.iter().map(|c| (c.name.as_str(), c.ratio.to_bits())).collect(),
                artboard_names_hidden: prefs.artboard_names_hidden,
                bars: (ui.panels.options_bar, ui.panels.status_bar, ui.panels.menu_bar, ui.panels.context_task_bar),
                palette: ui.palette.open,
                theme: (ui.theme.id().as_str(), ui.theme.is_dark()),
                arrangement: ui.document_windows.arrangement,
                ticks: window_ticks(app),
                recent_files: &ui.recent_files,
                workspaces: &app.workspaces,
                transform_names: super::items::transform_names(app),
                pixel_aspects: crate::workspace_ui::pixel_aspect_list_key(app),
                show_all: app.menu_show_all.full.as_deref(),
                host_menu: app.host_menu.revision(),
            },
        }
    }
}

/// The revisions of `documents` in their order, folded into one value that moves when any of them changes or they
/// are reordered. A fixed size, so the key is the same few bytes however many documents are open.
fn all_revisions(documents: &[Tracked<DocState>]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    for document in documents {
        document.revision().hash(&mut hasher);
    }
    hasher.finish()
}

impl<'a> RuleFacts<'a> {
    /// What the rules read in `app`'s current state.
    pub(crate) fn of(app: &'a PhotocraftApp) -> RuleFacts<'a> {
        let s = &app.session;
        let active = s.active();
        let ui = &app.ui;
        RuleFacts {
            documents: Documents {
                generation: s.documents_generation(),
                active_generation: s.active_generation(),
                active_index: s.active_index(),
                active: s.active_tracked(),
                all: all_revisions(s.documents()),
                scratch: crate::scratch_reads::generation(),
                jobs: (s.has_jobs(), s.active_job().map(|job| job.id.0)),
                smart_child: active.is_some_and(|d| s.smart_links.iter().any(|link| link.child == d.doc.id)),
                fade: s.edit_state.fade.as_ref().map(|fade| (fade.doc, fade.revision)),
                proofs: s.color().proofs_revision(),
                image_assets: &s.file_menu.image_assets,
                locked_slices: s.documents_with_locked_slices(),
            },
            session: SessionFacts {
                clipboard: s.clipboard.revision(),
                style_clipboard: s.style_clipboard.revision(),
                path_clipboards: (s.path_fill_clipboard.is_some(), s.path_stroke_clipboard.is_some(), s.shape_attributes_clipboard.is_some()),
                path_components: (s.path_clipboard.is_some(), photocraft_engine::path_edit_cmds::components_copied_last(s)),
                presets: s.presets().revision(),
                no_patterns: s.patterns.items.is_empty(),
                measurement_log: s.analysis.log.is_empty(),
                mask_targeted: s.tools.mask_targeted,
                actions: (s.actions().list.revision(), s.recording.target, s.recording.playing),
                undo_label: super::state::undo_menu_label(app),
                plugins: photocraft_plugins::registry::revision(),
                fonts: (photocraft_text::shared_if_built().map(|_| photocraft_text::fonts::shared_generation()), crate::view_cmds::opentype_deferral()),
            },
            ui: UiRuleFacts {
                tool: ui.tool as u64,
                transform: ui
                    .transform
                    .as_ref()
                    .map(|t| (t.session.revision(), t.content_aware.is_some(), t.layers.len(), crate::transform_tool::committing(app).is_some())),
                transform_preparing: app.transform_preparing.is_some(),
                warp_pick: (crate::transform_tool::picked_inner_anchor(app), crate::transform_tool::picked_split_point(app)),
                text_edit: ui.text_edit.as_ref(),
                language_options: crate::type_tool::language_options::menu_facts(app),
                pen: (crate::vector_ui::pen_history_enabled(app, "edit.undo"), crate::vector_ui::pen_history_enabled(app, "edit.redo")),
                crop: (crate::crop_ui::is_enabled(app, "edit.undo"), crate::crop_ui::is_enabled(app, "edit.redo"), crate::crop_ui::pending(app)),
                dropped_patch: ui.cam_transform.as_ref().map(|t| t.session.revision()),
                perspective_crop: crate::perspective_crop_ui::menu_document(app).is_some(),
                compare: (crate::canvas::compare_split::on(app), crate::canvas::compare_split::available(app)),
                remove_strokes: crate::retouch_ui::bar::strokes_wait(app),
                targets: (app.filter_mask_targeted(), app.vector_mask_targeted(), app.layer_mask_targeted(), crate::canvas::multiple_color_target(app)),
                symmetry: crate::symmetry_ui::can_transform(app),
                modal: (
                    app.dialog_count(),
                    app.discard.is_some(),
                    crate::distort_ui::modal_workspace(app),
                    crate::prefs_ui::recording(app),
                    app.brush_resize.active(),
                    app.save_all.is_some(),
                ),
                unhosted_modals: (crate::prefs_ui::shortcuts_open(app), app.smart_svg.modal_open()),
                selected_guide: crate::guide_select::selected(app).is_some(),
                zoom_out_at_minimum: super::state::zoom_out_at_minimum(app),
                zoom_in_at_maximum: super::state::zoom_in_at_maximum(app),
                services: (app.services.export.is_some(), app.services.clipboard_get_image.is_some(), app.services.files.is_some()),
                revert_changes_nothing: super::state::revert_changes_nothing(app),
                nothing_to_save: {
                    let moved_on = super::state::own_file_moved_on(app);
                    super::state::nothing_to_save(app, || moved_on)
                },
                clipboard_kinds: super::state::clipboard_kinds(app),
                type_edit_paste: ui.text_edit.is_some() && super::state::type_edit_paste_enabled(app),
                paste_text_attributes: crate::canvas_tool_menu::paste_text_attributes_enabled(app),
                updates_available: app.updates_rt.available(),
                agent_offered: crate::agent_panel::offered(app),
                workspaces_locked: app.workspaces.set.locked,
                document_windows: (ui.document_windows.docked.len(), ui.document_windows.floating.len(), crate::canvas::tabs::view_count(app)),
                batch_action: crate::actions::selected_action(app).is_some(),
                path_selected: crate::path_components::copies_and_cuts(app),
                path_targeted: crate::view_cmds::active_path_targeted(app),
                panel_path: (
                    crate::vector_ui::panel_path(app).is_some(),
                    crate::vector_ui::selected_work_path(app).is_some_and(|path| path.control_bounds().is_some()),
                    crate::vector_ui::free_transform_points(app),
                ),
                panel_path_selected: app.path_selected(),
                current_path: crate::vector_ui::current_path_params(app).is_some(),
                pin_warp: app.distort.puppet.is_some(),
                warp_history: crate::distort_ui::session_history(app),
            },
        }
    }
}

/// Panels whose ticks the rows read besides the registry's: the dock, the Tools and Options bars, and panels the
/// analysis and workspace checks name.
const OTHER_PANELS: [&str; 6] = ["dock", "tools", "options", "modifierKeys", crate::analysis::MEASUREMENT_LOG, crate::analysis::NOTES];

/// Which panels the Window menu ticks, derived from the dock: its revision moves with every write (a column resize
/// included), so the ticks are worked out again then, and the menu model only when one of them changed.
fn window_ticks(app: &PhotocraftApp) -> Arc<Vec<bool>> {
    let key = (app.ui.docking.revision(), app.ui.flyout.as_deref());
    craft::ui::runtime::derived::derived(app.ctx(), egui::Id::unique("photocraft-window-ticks"), &key, || {
        let registry = crate::panels::registry::PANELS.iter().map(|panel| crate::panel_docking::window_menu_checked(app, panel.id));
        let others = OTHER_PANELS.iter().flat_map(|panel| {
            [crate::panel_docking::is_checked(app, panel), crate::panel_docking::window_menu_checked(app, panel), crate::panel_docking::is_shown(app, panel)]
        });
        registry.chain(others).collect()
    })
}

/// The key the model is derived on, for tests that check a change reaches the menus.
#[cfg(test)]
pub(crate) fn key(app: &PhotocraftApp) -> u128 {
    craft::ui::contract::MemoKey::of(&MenuFacts::of(app))
}
