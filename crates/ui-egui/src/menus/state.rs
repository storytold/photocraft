use craft::behavior::{canvas::ZoomScheme, kurbo::Size};
use craft::menu::{LANGUAGE_COMMAND, THEME_COMMAND};
use craft::ui::contract::Revision;
use photocraft_engine::color_cmds::ColorExt;

use super::invoke::{panel_alias, proof_preset, workspace_id};
use super::{DOCUMENT_ITEM, PhotocraftApp, Value};

#[cfg(test)]
#[path = "paste_enabled_by_clipboard_tests.rs"]
mod paste_enabled_by_clipboard_tests;

#[cfg(test)]
#[path = "close_others_enabled_tests.rs"]
mod close_others_enabled_tests;
#[cfg(test)]
#[path = "save_unchanged_file_tests.rs"]
mod save_unchanged_file_tests;
#[cfg(test)]
#[path = "transform_type_selection_tests.rs"]
mod transform_type_selection_tests;
#[cfg(test)]
#[path = "type_load_default_styles_tests.rs"]
mod type_load_default_styles_tests;
#[cfg(test)]
#[path = "type_menu_editing_greyed_tests.rs"]
mod type_menu_editing_greyed_tests;
#[cfg(test)]
#[path = "type_opentype_pixel_selection_tests.rs"]
mod type_opentype_pixel_selection_tests;
#[cfg(test)]
#[path = "type_paste_lorem_greyed_tests.rs"]
mod type_paste_lorem_greyed_tests;
#[cfg(test)]
#[path = "view_fit_enabled_tests.rs"]
mod view_fit_enabled_tests;

/// What the host's clipboard probes said, and for which state of the app's own clipboard.
#[derive(Clone, Copy)]
struct ClipboardKinds {
    revision: Revision,
    text: bool,
    image: bool,
}

fn kinds_id() -> egui::Id {
    egui::Id::unique("photocraft-clipboard-kinds")
}

fn purged_id() -> egui::Id {
    egui::Id::unique("photocraft-clipboard-purged")
}

fn may_be_newer_id() -> egui::Id {
    egui::Id::unique("photocraft-clipboard-may-be-newer")
}

/// Whether something else may have reached the OS clipboard since the app put its own copy there or last found it
/// empty of anything newer: the window was away, or the app copied text or another image (#29695).
pub(crate) fn os_clipboard_may_be_newer(app: &PhotocraftApp) -> bool {
    app.ctx().data(|d| d.get_temp(may_be_newer_id())).unwrap_or(false)
}

/// The app's own copy reached the OS clipboard: what the probes said before is outdated, and nothing newer is there.
pub(crate) fn note_clipboard_exported(app: &PhotocraftApp) {
    forget_clipboard_kinds(app.ctx());
    app.ctx().data_mut(|d| d.remove::<bool>(may_be_newer_id()));
}

/// Edit › Purge emptied the clipboard and no other application's image is on the OS clipboard: Paste stays grey until
/// the app copies again or [`forget_clipboard_kinds`] says something else may be there (#29695).
pub(crate) fn note_clipboard_purged(app: &PhotocraftApp) {
    let revision = app.session.clipboard.revision();
    app.ctx().data_mut(|d| {
        d.insert_temp(purged_id(), revision);
        d.remove::<bool>(may_be_newer_id());
    });
}

/// Whether the clipboard is known to be empty since a purge ([`note_clipboard_purged`]).
pub(crate) fn clipboard_purged(app: &PhotocraftApp) -> bool {
    let revision = app.session.clipboard.revision();
    app.session.clipboard.is_none() && app.ctx().data(|d| d.get_temp::<Revision>(purged_id())) == Some(revision)
}

/// Drop the probed clipboard kinds: the next menu read probes again. The shell calls it when the window gains focus,
/// the one moment another application's copy shows up (#18253). It ends the purged state for the same reason (#29695).
pub(crate) fn forget_clipboard_kinds(ctx: &egui::Context) {
    ctx.data_mut(|d| {
        d.remove::<ClipboardKinds>(kinds_id());
        d.remove::<Revision>(purged_id());
        d.insert_temp(may_be_newer_id(), true);
    });
}

/// [`forget_clipboard_kinds`] when this pass copied text or an image to the OS clipboard (Copy Color's Hex Code, a
/// copied system report, the runtime's own copies): the kinds probed before no longer describe it (#18253).
pub(crate) fn forget_clipboard_kinds_after_copy(app: &PhotocraftApp) {
    let ctx = app.ctx();
    let (text, image) = ctx.output(|o| {
        let copied = |kind: fn(&egui::OutputCommand) -> bool| o.commands.iter().any(kind);
        (copied(|c| matches!(c, egui::OutputCommand::CopyText(_))), copied(|c| matches!(c, egui::OutputCommand::CopyImage(_))))
    });
    if text {
        clipboard_text_may_be_newer(app);
    } else if image {
        forget_clipboard_kinds(ctx);
    }
}

fn newer_text_id() -> egui::Id {
    egui::Id::unique("photocraft-clipboard-newer-text")
}

/// The OS clipboard may hold text newer than the app's own copy: the app copied text, or the window was away and
/// another application may have. Forgets the probed kinds, and lets type-edit Paste through on a host without a text
/// probe until the app copies pixels or layers again (#18977).
pub(crate) fn clipboard_text_may_be_newer(app: &PhotocraftApp) {
    forget_clipboard_kinds(app.ctx());
    let revision = app.session.clipboard.revision();
    app.ctx().data_mut(|d| d.insert_temp(newer_text_id(), revision));
}

/// Whether type-edit Paste may find text on the OS clipboard. The host's text probe decides; a host without one (the
/// web build) knows only that a pixel or layer copy nothing has followed is not text (#18977).
pub(crate) fn type_edit_paste_enabled(app: &PhotocraftApp) -> bool {
    if app.services.clipboard_has_text.is_some() {
        return os_clipboard_has_text(app);
    }
    let revision = app.session.clipboard.revision();
    app.session.clipboard.is_none() || app.ctx().data(|d| d.get_temp::<Revision>(newer_text_id())) == Some(revision)
}

/// Whether the OS clipboard holds (text, an image to paste). The menu model is built from the answer (`MenuFacts`).
/// The image is the host's hint (copied image files and SVG source beside text), else today's "getter installed" rule,
/// except when the text probe says the clipboard holds text (#18253) or a purge emptied the clipboard (#29695).
pub(crate) fn clipboard_kinds(app: &PhotocraftApp) -> (bool, bool) {
    let (text, image) = probed_kinds(app);
    (text, !clipboard_purged(app) && (image || (app.services.clipboard_get_image.is_some() && !text)))
}

/// What the host's probes say: (text, content the image getter pastes beside text). They read the OS clipboard, so
/// the answer is kept until the window gains focus or the app's own copy changes: never on idle frames (#18253).
fn probed_kinds(app: &PhotocraftApp) -> (bool, bool) {
    let ctx = app.ctx();
    let revision = app.session.clipboard.revision();
    if let Some(kept) = ctx.data(|d| d.get_temp::<ClipboardKinds>(kinds_id())).filter(|kept| kept.revision == revision) {
        return (kept.text, kept.image);
    }
    let text = app.services.clipboard_has_text.as_ref().is_some_and(|probe| probe());
    let image = app.services.clipboard_has_image.as_ref().is_some_and(|probe| probe());
    ctx.data_mut(|d| d.insert_temp(kinds_id(), ClipboardKinds { revision, text, image }));
    (text, image)
}

/// Whether the OS clipboard reports pasteable text (#18253).
fn os_clipboard_has_text(app: &PhotocraftApp) -> bool {
    clipboard_kinds(app).0
}

/// Whether the OS clipboard should enable image paste (#18253).
fn os_clipboard_has_image(app: &PhotocraftApp) -> bool {
    clipboard_kinds(app).1
}

#[cfg(test)]
#[path = "../stack_mode_check_mark_tests.rs"]
mod stack_mode_check_mark_tests;

/// Whether View › Zoom Out has stopped at a document-specific minimum.
pub(crate) fn zoom_out_at_minimum(app: &PhotocraftApp) -> bool {
    let Some(document) = app.session.active() else { return false };
    let size = document.doc.size;
    let scheme = ZoomScheme::PHOTOSHOP;
    let minimum = scheme.min(Size::new(f64::from(size.width), f64::from(size.height)));
    // The lowest ladder stop stays available. Compare other minima in the view's precision:
    // 20% stored in the view is slightly above 20% stored in the scheme.
    minimum > scheme.rungs[0] && app.current_zoom() <= minimum as f32
}

/// Whether View › Zoom In has stopped at the greatest zoom, the same for every document (#32393).
pub(crate) fn zoom_in_at_maximum(app: &PhotocraftApp) -> bool {
    app.session.active().is_some() && app.current_zoom() >= ZoomScheme::PHOTOSHOP.max as f32
}

/// The layer-opacity History name belongs in Edit > Undo only when Undo reaches that document step.
pub(super) fn undo_menu_label(app: &PhotocraftApp) -> Option<&'static str> {
    if crate::vector_ui::pen_can_undo(app)
        || crate::transform_tool::is_enabled(app, "edit.undo").is_some()
        || crate::crop_ui::is_enabled(app, "edit.undo").is_some()
        || crate::cam_transform::is_enabled(app, "edit.undo").is_some()
        || crate::distort_ui::session_history(app).is_some()
        || crate::caf_ui::owns_history_shortcuts(app)
        || (app.ui.tool == crate::state::Tool::Remove && !app.remove_pending.is_empty())
    {
        return None;
    }
    if let Some(label) = crate::actions::library::edit_undo_label(app) {
        return Some(label);
    }
    if let Some(label) = crate::type_tool::insertion_style::plain_paste_undo_label(app) {
        return Some(label);
    }
    match app.session.active()?.history.undo_label()? {
        "Master Opacity Change" => Some("Undo Master Opacity Change"),
        _ => None,
    }
}

/// The Type menu convert slot's (label, enabled) and the engine command it should run.
/// A pending Crop greys the slot like the menus it greys, until it is committed or cancelled.
pub(crate) fn type_convert_slot(app: &PhotocraftApp) -> (String, bool) {
    let (label, enabled) = type_convert_slot_state(app);
    (label.to_string(), enabled && !crate::crop_ui::blocks(app, "type.convertTextShape"))
}

/// Which convert command the Type menu slot runs now (`type.convertToParagraphText` or
/// `type.convertToPointText`).
pub(crate) fn type_convert_command(app: &PhotocraftApp) -> &'static str {
    if type_convert_slot_state(app).0 == "Convert to Point Text" { "type.convertToPointText" } else { "type.convertToParagraphText" }
}

fn type_convert_slot_state(app: &PhotocraftApp) -> (&'static str, bool) {
    let active = photocraft_engine::type_extra_cmds::converts_to_paragraph(&app.session);
    // No point or paragraph type layer is selected: greyed, keeping this document's last label.
    let to_paragraph = active.or_else(|| last_type_convert(app)).unwrap_or(true);
    let (label, command) =
        if to_paragraph { ("Convert to Paragraph Text", "type.convertToParagraphText") } else { ("Convert to Point Text", "type.convertToPointText") };
    // The engine's own rule greys a locked type layer (#27912).
    (label, active.is_some() && app.session.is_enabled(command))
}

/// The last point or paragraph type layer of each open document, as `converts_to_paragraph` read it.
type TypeConvertMemory = std::collections::HashMap<(photocraft_doc::DocId, u64), bool>;

fn type_converts_id() -> egui::Id {
    egui::Id::unique("last-type-convert-layers")
}

/// Records the active type layer for the Type convert slot's greyed label (#18338), and drops closed or replaced
/// documents.
pub(crate) fn remember_type_convert(app: &PhotocraftApp) {
    let active = transform_document(app).zip(photocraft_engine::type_extra_cmds::converts_to_paragraph(&app.session));
    app.ctx().data_mut(|data| {
        let memory = data.get_temp_mut_or_default::<TypeConvertMemory>(type_converts_id());
        memory.retain(|(document, source), _| app.session.tracked(*document).is_some_and(|live| live.source() == *source));
        memory.extend(active);
    });
}

fn last_type_convert(app: &PhotocraftApp) -> Option<bool> {
    let document = transform_document(app)?;
    app.ctx().data_mut(|data| data.get_temp_mut_or_default::<TypeConvertMemory>(type_converts_id()).get(&document).copied())
}

/// The rows the text edit decides: Paste without Formatting while editing with text on the clipboard (#18250),
/// Paste Text Attributes as its right-click row (#29697), Paste Lorem Ipsum only while text is edited, Match Font only while it is not (as in the reference application).
fn type_edit_enabled(app: &PhotocraftApp, id: &str) -> Option<bool> {
    match id {
        crate::type_tool::insertion_style::PASTE_PLAIN => Some(crate::type_tool::insertion_style::plain_paste_enabled(app)),
        crate::canvas_tool_menu::PASTE_TEXT_ATTRIBUTES => Some(crate::canvas_tool_menu::paste_text_attributes_enabled(app)),
        "type.pasteLoremIpsum" => Some(app.ui.text_edit.is_some() && app.session.is_enabled(id)),
        crate::dialogs::match_font_ui::COMMAND => Some(crate::dialogs::match_font_ui::enabled(app)),
        // The reference greys Type > OpenType > Justification Alternates in every state measured, also with the
        // feature on (#18313). The engine command stays available to the CLI and MCP.
        "type.openType.justificationAlternates" => Some(false),
        _ => None,
    }
}

/// The first rules of [`is_enabled`], ahead of the history and layer rules: a pending Perspective Crop, waiting Remove
/// strokes, the shortcut-only and tool ids, and the items whose own state decides.
fn leading_rule(app: &PhotocraftApp, id: &str) -> Option<bool> {
    if crate::perspective_crop_ui::blocks_menu(app, id) || crate::retouch_ui::wait::blocks(app, id) || crate::canvas::compare_split::blocks(app, id) {
        return Some(false);
    }
    if id == "type.convertTextShape" {
        // The slot runs the engine convert command, so it is as enabled as that one: the crop, enable-rule and
        // transform checks grey it as they grey the two rows it replaced.
        return Some(type_convert_slot(app).1 && is_enabled(app, type_convert_command(app)));
    }
    // Shortcut-only: the tool host owns presses during a gesture.
    if id == "layer.selectUnderCursor" {
        return Some(app.session.active().is_some() && !app.brush_resize.active());
    }
    if crate::tool_shortcuts::tool(id).is_some() {
        return Some(true);
    }
    // Fit Artboard on Screen needs a selected board or a selected layer inside one, and Fit Layer(s) on Screen any
    // selected layer (#32389; the bridged view commands carry no engine rule).
    if id == "view.fitArtboardOnScreen" {
        return Some(app.session.active().is_some_and(|d| d.selected_layers().iter().any(|l| d.doc.artboard_of(*l).is_some())));
    }
    if id == "view.fitLayersOnScreen" && app.session.active().is_some_and(|d| d.selected_layers().is_empty()) {
        return Some(false);
    }
    if id == "ui.symmetryTransform" {
        return Some(crate::symmetry_ui::can_transform(app));
    }
    // Share only works on some systems; the item stays in the menu but is greyed.
    if id == "file.export.shareJpg" && !crate::export_dialog::share_supported() {
        return Some(false);
    }
    None
}

/// Whether the active document has a file and no change to it, so that File › Revert has nothing to do (#29981). A
/// recorded or scripted Revert still runs then.
pub(crate) fn revert_changes_nothing(app: &PhotocraftApp) -> bool {
    let Some(st) = app.session.active() else { return false };
    st.path.is_some() && !st.is_dirty() && crate::transform_tool::unsaved_transform(app) != Some(st.doc.id)
}

/// The reason for a Revert greyed only for want of a change while the document's file is gone: it names the file, as the
/// refusal of an enabled Revert does (#30124). It reads the disk, so never call it while something draws.
pub(crate) fn missing_file_refusal(app: &PhotocraftApp, id: &str) -> Option<String> {
    let held = || crate::crop_ui::blocks(app, id) || crate::retouch_ui::wait::blocks(app, id);
    let greyed = id == "file.revert" && !held() && app.session.is_enabled(id) && revert_changes_nothing(app);
    greyed.then(|| photocraft_engine::file_cmds::revert_refusal(&app.session)).flatten()
}

/// Undo, Redo and the like while a Free Transform box, a pending crop or a dropped patch's box is open: the open one
/// answers for `id`, else `None`.
fn open_box_enabled(app: &PhotocraftApp, id: &str) -> Option<bool> {
    crate::transform_tool::is_enabled(app, id)
        .or_else(|| crate::distort_ui::is_enabled(app, id))
        .or_else(|| crate::crop_ui::is_enabled(app, id))
        .or_else(|| crate::cam_transform::is_enabled(app, id))
}

pub fn is_enabled(app: &PhotocraftApp, id: &str) -> bool {
    is_enabled_outside_the_menu(app, id) && !image_menu_greyed_by_type_edit(app, id)
}

/// [`is_enabled`] without the Image menu's greying while type is being edited (#30411), for a control outside the menu
/// that runs an Image command: the Measurement Log's Record Measurements button keeps today's state (not measured).
pub(crate) fn is_enabled_outside_the_menu(app: &PhotocraftApp, id: &str) -> bool {
    can_run(app, id)
        && !crate::view_cmds::nothing_to_correct(app, id)
        && !crate::enable_rules::layer_mask_menu_blocks(app, id)
        && !(id == "file.save" && nothing_to_save(app, || own_file_moved_on(app)))
}

/// While a type layer is being edited the Image menu is greyed, all but Canvas Size, as in the reference (#30411). Only
/// in the document being edited: an edit left open in another document greys nothing here
/// ([`crate::enable_rules::editing_here`]). Only the menu's rows: a shortcut and a direct call still run as before, as
/// [`can_run`] says (not measured). On macOS the rows are laid out without their key equivalents then, so the press still reaches the app (`native_menu`).
pub(crate) fn image_menu_greyed_by_type_edit(app: &PhotocraftApp, id: &str) -> bool {
    id != "image.canvasSize"
        && crate::enable_rules::editing_here(app)
        && crate::menu_catalog::CATALOG.iter().any(|row| row.3 == id && row.0.first() == Some(&"Image"))
}

/// Whether the active document has nothing File › Save would write: a new document nobody changed (#26071), or one
/// unchanged since it was opened or saved (#29977). Its row is greyed then and its key quiet, as in the reference;
/// scripted and recorded steps still save. An open transform box with a change counts, since Save applies it first, and so does a Pen drawing the document lacks, which Save writes first. A document
/// whose file another app changed or removed (`moved_on`, asked only when it decides) can be saved, and so can one a
/// command made with content of its own (Split Channels, Edit Contents): it has no file yet.
pub(crate) fn nothing_to_save(app: &PhotocraftApp, moved_on: impl FnOnce() -> bool) -> bool {
    let Some(st) = app.session.active().filter(|st| !st.is_dirty()) else { return false };
    if crate::transform_tool::unsaved_transform(app) == Some(st.doc.id) || crate::vector_ui::draft_unsaved(app) {
        return false;
    }
    if st.path.is_some() {
        return !moved_on();
    }
    // Without a path: a new document, as its first History state tells, or one opened from bytes, which has its
    // source's name.
    st.history.entries().first().is_some_and(|first| first == "New") || st.source_filename.is_some()
}

/// [`PhotocraftApp::own_file_moved_on`] of the active document for the menus, which ask every frame: the disk is read
/// again only when the window gains or loses the focus, another document comes to the front or a new stamp is recorded.
/// Ask it every frame, also while an open transform box decides alone: a frame without it misses a focus change.
pub(crate) fn own_file_moved_on(app: &PhotocraftApp) -> bool {
    let Some(st) = app.session.active().filter(|st| !st.is_dirty()) else { return false };
    let Some(path) = st.path.as_deref() else { return false };
    let ctx = app.ctx();
    // The time as an offset from the epoch with its sign: a time before 1970 keeps its own key, not a shared one.
    let stamp = app.disk_stamps.get(&st.doc.id).map(|(_, stamp)| {
        let modified = stamp.modified.map(|at| match at.duration_since(std::time::UNIX_EPOCH) {
            Ok(after) => (false, after),
            Err(before) => (true, before.duration()),
        });
        (stamp.len, modified)
    });
    let key = (st.doc.id.0, path, stamp, ctx.input(|input| input.focused));
    *craft::ui::runtime::derived::derived(ctx, egui::Id::unique("photocraft-own-file-moved-on"), &key, || app.own_file_moved_on())
}

/// Whether a shortcut or a direct request may run `id`: [`is_enabled`], and two commands also while their rows are
/// greyed: Pixel Aspect Ratio Correction at a factor of 1, where the command still changes the stored switch (#27926),
/// and Save with nothing to save (#29977), which a script may still run; its key asks [`nothing_to_save`] itself. The
/// Layers panel's row menu and the Delete key on a targeted mask ask this too, so Layer › Layer Mask greyed as a whole
/// does not hold them (#30512).
pub(crate) fn can_run(app: &PhotocraftApp, id: &str) -> bool {
    !crate::enable_rules::pin_warp_blocks_edit(app, id)
        && !crate::transform_tool::greys_layer_menu(app, id)
        && !crate::view_cmds::opentype_greyed_by_pixel_layer(app, id)
        && is_enabled_after_transform(app, id)
}

/// [`is_enabled`] for a control that applies an open transform box before it runs `id` (a double-click on a Layers
/// panel row, #4821), so the box does not hold it; and for the Character panel's OpenType buttons, which format the
/// selected type layers also while a pixel layer selected beside them greys the menu's rows (#32344).
pub(crate) fn is_enabled_after_transform(app: &PhotocraftApp, id: &str) -> bool {
    if let Some(on) = leading_rule(app, id) {
        return on;
    }
    // Close Others has something to close only with more than one document open, as in the reference (#29985).
    // The engine's own check, which recorded and automated steps go through, stays as it is.
    if id == "file.closeOthers" && app.session.documents().len() < 2 {
        return false;
    }
    // Draft Pen points can be undone even when the document has no History entries; Redo would
    // put a finished Pen path back beside its own edited draft. Step Backward/Forward alike.
    if let Some(on) = crate::vector_ui::pen_history_enabled(app, id) {
        return on;
    }
    // Waiting Remove strokes can be taken back even when the document has no History entries (#12544).
    if crate::retouch_ui::wait::takes_back_stroke(id) && crate::retouch_ui::bar::strokes_wait(app) {
        return true;
    }
    if id == "edit.undo" && crate::actions::library::edit_undo_label(app).is_some() {
        return true;
    }
    // Photoshop greys these for the Background layer, other layer kinds or single-layer documents.
    if crate::enable_rules::disabled(app, id) {
        return false;
    }
    // A pending crop greys what Photoshop greys during one (#1918).
    if crate::crop_ui::blocks(app, id) {
        return false;
    }
    // These commands already dispatch to the editor's working layer. A Type Mask keeps that
    // layer inactive, so checking the selected pixel layer would disable its formatting controls.
    if crate::type_tool::active_edit(app).is_some_and(|edit| edit.mask)
        && (super::invoke::formats_type(id) || super::invoke::steps_type_size(id) || id == "type.resetParagraph")
    {
        return crate::type_tool::target_text(app).is_some() && app.session.active_job().is_none();
    }
    // Filters and the pin warp stay live on a type layer: choosing one asks to rasterize it (#4303, #29675).
    if crate::rasterize_prompt::filter_needs(app, id).is_some() || crate::rasterize_prompt::pin_warp_needs(app, id).is_some() {
        return true;
    }
    // Pattern Preview is greyed in a document with artboards (#32399). While it is on it can still be turned off there.
    if id == "view.patternPreview" && !crate::view_cmds::pattern_preview_on(app) && app.session.active().is_some_and(|st| st.doc.has_artboards()) {
        return false;
    }
    // Rulers, Snap, Flip Horizontal, Pattern Preview, Extras and Pixel Aspect Ratio are greyed with no document open (#19551,
    // #32394).
    if crate::view_cmds::needs_document(id) && id != crate::canvas::compare_split::COMMAND {
        return app.session.active().is_some();
    }
    // The full-window preview needs a readable source, which can be a mask on a layer without pixels.
    if matches!(id, photocraft_engine::distort_cmds::LIQUIFY | photocraft_engine::lens_cmds::RAW) && crate::distort_ui::dialog_source(app, id).is_err() {
        return false;
    }
    // Grid, Guides and Show Extras Options… are not `view_cmds::handles` ids (#18528).
    if id.starts_with("view.show.")
        && let Some(e) = crate::view_cmds::is_enabled(app, id)
    {
        return e;
    }
    if let Some(e) = crate::workspace_ui::is_enabled(app, id) {
        return e;
    }
    if let Some(enabled) = crate::analysis::enabled(app, id) {
        return enabled;
    }
    if type_edit_greys(app, id) {
        return false;
    }
    // The view command wrapper otherwise uses the engine's document-level availability.
    if let Some(enabled) = type_edit_enabled(app, id) {
        return enabled;
    }
    if let Some(e) = crate::view_cmds::is_enabled(app, id) {
        return e;
    }
    if let Some(e) = crate::plugin_ui::is_enabled(app, id) {
        return e;
    }
    if let Some(e) = open_box_enabled(app, id) {
        return e;
    }
    if let Some(e) = crate::type_tool::edit_steps::is_enabled(app, id) {
        return e;
    }
    match id {
        "window.panel.activate" | "window.panel.layout" | "ui.dock" => true,
        "window.panel.group"
        | "window.panel.move"
        | "window.panel.float"
        | "window.panel.window"
        | "window.panel.dock"
        | "window.panel.close"
        | "window.panel.closeGroup"
        | "window.panel.closeOthers"
        | "window.panel.minimize"
        | "window.panel.iconic" => !app.workspaces.set.locked,
        "file.open" | "file.exit" | "file.clearRecent" | "file.removeRecent" | "help.about" | "help.systemInfo" | "edit.search" | "updates.status" => true,
        "help.performanceReport" => cfg!(not(target_arch = "wasm32")),
        "help.checkForUpdates" => app.updates_rt.available(),
        crate::agent_panel::COMMAND => crate::agent_panel::offered(app),
        i if i.starts_with("file.openRecent.") => true,
        i if i.starts_with(DOCUMENT_ITEM) => true,
        i if i.starts_with(super::SHOW_ALL_ITEM) => true,
        i if crate::links::url_for(i).is_some() => true,
        // Interface brightness works with or without a document, as in Photoshop.
        "view.darkenInterface" | "view.lightenInterface" => true,
        // Appearance and Language rows: the theme and the language change with or without a document.
        THEME_COMMAND | LANGUAGE_COMMAND => true,
        "file.save" | "file.saveAs" | "file.export.exportAs" | "file.export.quickExportAsPng" | "file.export.shareJpg" => {
            app.session.active().is_some() && app.services.export.is_some()
        }
        crate::dialogs::save_all::COMMAND => crate::dialogs::save_all::enabled(app),
        "file.revert" => app.session.is_enabled(id) && !revert_changes_nothing(app),
        i if i.starts_with("window.toggle.") => true,
        "window.togglePanels" => true,
        // With one document open the key stays quiet, as in Photoshop, rather than reporting why.
        "window.nextDocument" | "window.previousDocument" => app.session.active().is_some(),
        // Home over the open documents, or back to them (the Home rail's Home row fires it, #16802). With no document
        // open there is nothing behind Home.
        "window.home" => !app.session.documents().is_empty(),
        i if panel_alias(i).is_some() || workspace_id(i).is_some() => true,
        i if proof_preset(i).is_some() => app.session.active().is_some(),
        // "Custom…" is the full Proof Setup dialog.
        "view.proofSetup.custom" => app.session.active().is_some(),
        "view.rulers" | "view.lockGuides" => true,
        "view.editSelectedGuides" | "view.clearSelectedGuides" => crate::guide_select::selected(app).is_some(),
        "edit.cut" | "edit.copy" if app.ui.text_edit.is_some() => crate::type_tool::selected_range(app).is_some(),
        "select.all" if app.ui.text_edit.is_some() => true,
        // Paste while editing type only when the clipboard holds text, not pixels or layers (#18253). Where the host
        // can probe the OS clipboard, its text decides: text copied after an earlier pixel or layer copy replaced
        // it, and the session's copy is stale.
        "edit.paste" if app.ui.text_edit.is_some() => type_edit_paste_enabled(app),
        "edit.pasteSpecial.pasteInPlace" | "edit.pasteSpecial.pasteInto" | "edit.pasteSpecial.pasteOutside" if app.ui.text_edit.is_some() => false,
        // Path components selected or copied last (#7321): Copy, Cut and Paste act on them.
        "edit.copy" | "edit.cut" if crate::path_components::takes(app, id) => true,
        "edit.paste" | "edit.pasteSpecial.pasteInPlace" if crate::path_components::pastes(app) => true,
        // An image copied in another app can only be seen by reading the OS clipboard, which happens
        // on an explicit paste or purge. The two Edit commands require an open document; New from Clipboard
        // does not. Text-only OS content greys these; unmeasured image kinds keep today's enablement (#18253).
        "edit.paste" | "edit.pasteSpecial.pasteInPlace" => app.session.is_enabled(id) || (os_clipboard_has_image(app) && app.session.active().is_some()),
        "file.newFromClipboard" => app.session.is_enabled(id) || os_clipboard_has_image(app),
        "select.selectAndMask" => app.session.is_enabled("select.refineEdge"),
        "type.editText" => app
            .session
            .active()
            .and_then(|s| s.active_layer.and_then(|id| s.doc.layer(id)))
            .is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Text(_))),
        "select.transformSelection" => app.ui.transform.is_none() && app.session.is_enabled("select.transformSelection"),
        // ⇧[ / ⇧] only step the hardness of a tool that paints with the brush tip, as in Photoshop,
        // and of the Selection Brush's own tip (#20341).
        "tools.decreaseBrushHardness" | "tools.increaseBrushHardness" => app.ui.tool.is_brushlike() || app.ui.tool == crate::state::Tool::SelectionBrush,
        "view.zoomOut" => app.session.active().is_some() && !zoom_out_at_minimum(app),
        "view.zoomIn" => app.session.active().is_some() && !zoom_in_at_maximum(app),
        i if (i.starts_with("view.zoom") || (i.starts_with("view.") && crate::shortcut_dispatch::is_bridged(i))) || i == "window.newWindowForDocument" => {
            app.session.active().is_some()
        }
        "edit.freeTransformCopy" => app.ui.transform.is_none() && app.session.active().and_then(|s| s.active_layer).is_some(),
        "edit.freeTransform"
        | "edit.transform.scale"
        | "edit.transform.rotate"
        | "edit.transform.skew"
        | "edit.transform.distort"
        | "edit.transform.perspective" => match &app.ui.transform {
            Some(t) => t.session.warp().is_none(),
            None => app.session.active().and_then(|s| s.active_layer).is_some(),
        },
        // `enable_rules::disabled` greys it with no Warp grid drawn.
        "edit.transform.toggleWarpGuides" => true,
        "edit.defineCustomShape" => define_custom_shape_enabled(app),
        // Rename Layer with no layer selected takes the top eligible layer instead (#30553),
        // after every guard above, including the pending-crop and mode/Background ones.
        "layer.renameLayer" if rename_no_selection_enabled(app) => true,
        // A targeted layer mask enables what edits it (Invert on an adjustment layer's mask).
        i => app.session.is_enabled_with(i, &app.with_mask_target(i, Value::Null)),
    }
}

/// Whether a text edit greys `id` (#30411): the Type-wide updates while text is being edited.
fn type_edit_greys(app: &PhotocraftApp, id: &str) -> bool {
    app.ui.text_edit.is_some() && matches!(id, "type.updateAllTextLayers" | "type.replaceAllMissingFonts" | "type.resolveMissingFonts")
}

/// Whether Rename Layer's no-selection fallback applies: a top eligible layer exists and no
/// background job holds the document, which the journaled rename would be refused for.
fn rename_no_selection_enabled(app: &PhotocraftApp) -> bool {
    rename_no_selection_target(app).is_some() && app.session.job_conflict_reason("layer.renameLayer").is_none()
}

/// The top layer Rename Layer falls back to with no layer selected: the top root layer,
/// unless it is a group, an artboard or the Background, which keep today's behaviour, or
/// the Layers panel's filter does not list it (it has no row for a name field then).
pub(crate) fn rename_no_selection_target(app: &PhotocraftApp) -> Option<photocraft_doc::LayerId> {
    let st = app.session.active()?;
    if !st.selected_layers().is_empty() {
        return None;
    }
    let top = st.doc.layers.last()?;
    let eligible = !top.is_group() && top.artboard().is_none() && !st.doc.is_background(top.id);
    let listed = crate::layer_filter_ui::listed_layers(app).is_none_or(|listed| listed.contains(&top.id));
    (eligible && listed).then_some(top.id)
}

/// Image › Mode items that carry a checkmark.
const MODE_CHECKS: [&str; 11] = ["rgb", "grayscale", "cmyk", "lab", "multichannel", "indexedColor", "bitmap", "duotone", "bits8", "bits16", "bits32"];

/// `window.panel.*` ids that are commands on a panel, not panels.
const PANEL_VERBS: [&str; 13] =
    ["activate", "layout", "group", "move", "float", "window", "dock", "close", "closeGroup", "closeOthers", "minimize", "iconic", "modifierKeys"];

/// The dock panel a Window menu id shows or hides.
fn panel_of(id: &str) -> Option<&str> {
    if let Some(toggle) = id.strip_prefix("window.toggle.") {
        // The toggle names are the dock panel ids (`toolbar` is the Tools panel); `dock` is not a panel.
        return (toggle != "dock").then_some(toggle);
    }
    let panel = id.strip_prefix("window.panel.")?;
    (!PANEL_VERBS.contains(&panel)).then_some(panel)
}

/// The tracked source distinguishes a reopened document even when its saved DocId is reused.
type TransformModeMemory = std::collections::HashMap<(photocraft_doc::DocId, u64), String>;

fn transform_modes_id() -> egui::Id {
    egui::Id::unique("last-transform-menu-modes")
}

fn transform_document(app: &PhotocraftApp) -> Option<(photocraft_doc::DocId, u64)> {
    let document = app.session.active()?.doc.id;
    Some((document, app.session.tracked(document)?.source()))
}

pub(super) fn remember_transform_mode(app: &PhotocraftApp, ctx: &egui::Context, command: &str) {
    if let Some(document) = transform_document(app) {
        ctx.data_mut(|data| data.get_temp_mut_or_default::<TransformModeMemory>(transform_modes_id()).insert(document, command.to_owned()));
    }
}

/// Drop only closed or replaced document lifetimes; switching tabs and ordinary edits keep theirs.
pub(crate) fn retain_transform_modes(app: &PhotocraftApp) {
    app.ctx().data_mut(|data| {
        data.get_temp_mut_or_default::<TransformModeMemory>(transform_modes_id())
            .retain(|(document, source), _| app.session.tracked(*document).is_some_and(|live| live.source() == *source));
    });
}

/// The last transform menu mode for this document, kept only for this UI session.
pub(super) fn last_transform_mode(app: &PhotocraftApp) -> Option<String> {
    let document = transform_document(app)?;
    app.ctx().data_mut(|data| data.get_temp_mut_or_default::<TransformModeMemory>(transform_modes_id()).get(&document).cloned())
}

/// The layout a Type › Convert to Dynamic Text row names.
fn dynamic_layout(name: &str) -> Option<photocraft_doc::text::DynamicLayout> {
    use photocraft_doc::text::DynamicLayout as L;
    Some(match name {
        "block" => L::Block,
        "circle" => L::Circle,
        "arch" => L::Arch,
        "bow" => L::Bow,
        _ => return None,
    })
}

/// Is a UI-level toggle currently on (for checkmarks)?
pub(super) fn checked(app: &PhotocraftApp, id: &str) -> Option<bool> {
    use photocraft_doc::{ColorMode, LayerContent, SampleType, StackMode};
    // Plugins › Plugins Panel opens and closes its panel without a check mark, unlike the Window menu's panels (#30805).
    if id == super::plugin_ui::PANEL_COMMAND {
        return None;
    }
    if let Some(c) = crate::view_cmds::checked(app, id) {
        return Some(c);
    }
    if let Some(c) = crate::analysis::checked(app, id).or_else(|| crate::workspace_ui::checked(app, id)).or_else(|| crate::file_ui::checked(app, id)) {
        return Some(c);
    }
    if let Some(alias) = panel_alias(id) {
        return checked(app, alias);
    }
    // Check items stay check items with no document open (`Some(false)`, not `None`): a native
    // menu can't change an item's kind in place, so a change would rebuild the whole menu.
    // Isolate Layers is the Layers panel filter's Selected type (#10882): checked while the active document's filter is it
    // and switched on (#18186).
    if id == "select.isolateLayers" {
        return Some(app.session.active().is_some() && crate::layer_filter_ui::selected::isolating(&app.ui));
    }
    // View › Show Active Layer Only is the active document's view (#9705).
    if id == "view.showActiveLayerOnly" {
        return Some(app.session.active().is_some_and(|d| d.active_layer_only));
    }
    // Select › Edit in Quick Mask Mode carries a check while the active document is in Quick Mask;
    // the mode is the document's, so switching documents switches the mark (#17792).
    if id == "select.editInQuickMaskMode" {
        return Some(app.session.active().is_some_and(|d| d.doc.quick_mask.is_some()));
    }
    if matches!(
        id,
        "edit.freeTransform"
            | "edit.transform.scale"
            | "edit.transform.rotate"
            | "edit.transform.skew"
            | "edit.transform.distort"
            | "edit.transform.perspective"
    ) {
        // Keep the selected menu mode after Done or Cancel, independently of enablement.
        // The menu id, not the session's mode, says which item was picked last.
        let last = last_transform_mode(app);
        let free_controls = last.is_none() && crate::canvas::transform_controls_frame(app).is_some();
        return Some(last.is_some_and(|command| command == id) || (free_controls && id == "edit.freeTransform"));
    }
    // Type › Convert to Dynamic Text checks the layout the active type layer has.
    if let Some(layout) = id.strip_prefix("type.dynamicText.").and_then(dynamic_layout) {
        let active = app.session.active().and_then(|st| st.doc.layer(st.active_layer?));
        return Some(active.is_some_and(|l| matches!(&l.content, LayerContent::Text(t) if t.dynamic.is_some_and(|d| d.layout == layout))));
    }
    // Edit › Transform › Warp is checked while its Warp session is open (#18200).
    if id == "edit.transform.warp" {
        return Some(app.ui.transform.as_ref().is_some_and(|t| t.session.warp().is_some()));
    }
    // Layer › Layer Style carries a check mark in front of each effect the active layer has (#14844).
    // Several instances of one kind are allowed, so an entry is checked while the layer holds at
    // least one of that kind, switched on or off. The mark follows the active layer. The submenu's
    // other entries (Blending Options…, Copy Layer Style, …) name no effect and keep the state they
    // have today.
    if let Some(kind) = id.strip_prefix("layer.layerStyle.").filter(|k| crate::layer_style::KINDS.iter().any(|(known, _)| *known == *k)) {
        let active = app.session.active().and_then(|s| s.active_layer.and_then(|id| s.doc.layer(id)));
        return Some(active.is_some_and(|l| l.effects.items.iter().any(|e| photocraft_engine::layer_style::kind_of(e) == kind)));
    }
    if let Some(mode) = id.strip_prefix("layer.smartObjects.stackMode.").and_then(StackMode::from_id) {
        let active_layer = app.session.active().and_then(|d| d.doc.layer(d.active_layer?));
        return Some(matches!(active_layer.map(|layer| &layer.content), Some(LayerContent::Smart(smart)) if smart.stack_mode == Some(mode)));
    }
    if id == "view.proofColors" || id == "view.gamutWarning" {
        let Some(d) = app.session.active() else { return Some(false) };
        let pv = app.session.color().proof(d.doc.id);
        return Some(if id == "view.proofColors" { pv.enabled } else { pv.gamut_warning });
    }
    if let Some(rest) = id.strip_prefix("window.workspace.") {
        let set = &app.workspaces.set;
        let want = workspace_id(id).or_else(|| set.saved.iter().find(|w| w.id == rest).map(|w| w.id.as_str()))?;
        return Some(set.current == want);
    }
    if let Some(m) = id.strip_prefix("image.mode.") {
        let Some(d) = app.session.active().map(|s| &s.doc) else {
            return MODE_CHECKS.contains(&m).then_some(false);
        };
        return match m {
            "rgb" => Some(d.mode == ColorMode::Rgb),
            "grayscale" => Some(d.mode == ColorMode::Grayscale),
            "cmyk" => Some(d.mode == ColorMode::Cmyk),
            "lab" => Some(d.mode == ColorMode::Lab),
            "multichannel" => Some(d.mode == ColorMode::Multichannel),
            "indexedColor" => Some(d.mode == ColorMode::Indexed),
            "bitmap" => Some(d.mode == ColorMode::Bitmap),
            "duotone" => Some(d.mode == ColorMode::Duotone),
            "bits8" => Some(d.depth == SampleType::U8),
            "bits16" => Some(d.depth == SampleType::U16),
            "bits32" => Some(d.depth == SampleType::F32),
            _ => None,
        };
    }
    let e = &app.ui.extras;
    match id {
        "view.rulers" => return Some(e.rulers),
        "view.show.grid" => return Some(app.active_show().grid),
        "view.show.guides" => return Some(app.active_show().guides),
        "view.snap" => return Some(app.active_snap()),
        "view.lockGuides" => return Some(e.lock_guides),
        _ => {}
    }
    let shown = |panel: &str| crate::panel_docking::is_checked(app, panel);
    Some(match id {
        "window.toggle.dock" => shown("dock"),
        "window.togglePanels" => ["tools", "options", "dock"].into_iter().any(shown),
        // A panel's row is ticked while it is the active tab of its group (#19813).
        _ => return panel_of(id).map(|panel| crate::panel_docking::window_menu_checked(app, panel)),
    })
}

/// "Reveal in Finder" named after the file manager the engine opens on this platform (UI-217-19):
/// Explorer on Windows, a plain folder elsewhere (xdg-open, the web). English action key; each
/// display translates it.
pub(crate) fn reveal_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Reveal in Finder"
    } else if cfg!(windows) {
        "Reveal in Explorer"
    } else {
        "Show in Folder"
    }
}

/// Window › Workspace's reset entry for the built-in workspace with the English `name`: the switcher's text around the
/// name, both translated, not the command id's Reset Workspace (#27190).
pub(super) fn translated_reset_label(lang: crate::i18n::Lang, name: &str) -> String {
    crate::i18n::tr(lang, "Reset {}").replacen("{}", crate::i18n::tr(lang, name), 1)
}

/// Translate the fixed command label and substitute the currently configured export format.
/// Reuse the existing translated PNG sentence, so dynamic formats work in every UI language.
pub(super) fn translated_menu_label(lang: crate::i18n::Lang, id: &str, label: &str) -> String {
    // A document's name is shown as it is.
    if id.starts_with(DOCUMENT_ITEM) {
        return label.to_string();
    }
    if id == "file.export.quickExportAsPng"
        && let Some(fmt) = label.strip_prefix("Quick Export as ")
    {
        let (format, ellipsis) = fmt.strip_suffix('…').map_or((fmt, ""), |format| (format, "…"));
        // The catalog key is shared with the version that exports without a dialog.
        let mut translated = crate::i18n::tr_id(lang, id, "Quick Export as PNG").replace("PNG", format);
        translated.push_str(ellipsis);
        return translated;
    }
    if id == "window.arrange.newWindowForDocument"
        && let Some(name) = label.strip_prefix("New Window for ")
    {
        return crate::i18n::fmt(crate::i18n::tr(lang, "New Window for {name}"), &[("name", name)]);
    }
    // Its own text, not the command id's Free Transform (#19685).
    if id == "edit.freeTransform" && label == super::items::FREE_TRANSFORM_PATH {
        return crate::i18n::tr(lang, label).to_string();
    }
    if id == "edit.fade" {
        return translated_fade_label(lang, label);
    }
    // The name of the filter it repeats, as the filter's own entry reads (#30205).
    if id == "filter.lastFilter" && label != LAST_FILTER {
        return translated_last_filter_name(lang, label);
    }
    // The command's own translation names Free Transform; Free Transform Points is the label's (#16902).
    if id == "edit.freeTransform" && label == super::items::FREE_TRANSFORM_POINTS {
        return crate::i18n::tr(lang, label).to_string();
    }
    if id == "edit.undo"
        && let Some(step) = label.strip_prefix("Undo ").filter(|step| *step == "Master Opacity Change")
    {
        return format!("{} {}", crate::i18n::tr_id(lang, id, "Undo"), crate::i18n::tr(lang, step));
    }
    crate::i18n::tr_id(lang, id, label).to_string()
}

/// Edit › Fade's `label` translated: `Fade Invert…` is the translated "Fade…" around the step's own
/// history name (#13803), plain `Fade…` just the translation.
pub(super) fn translated_fade_label(lang: crate::i18n::Lang, label: &str) -> String {
    match label.strip_prefix("Fade ").and_then(|l| l.strip_suffix('…')) {
        Some(step) => crate::i18n::tr_id(lang, "edit.fade", "Fade…").replace('…', &format!(" {step}…")),
        None => crate::i18n::tr_id(lang, "edit.fade", label).to_string(),
    }
}

/// Filter › Last Filter's own label, before any filter has run.
const LAST_FILTER: &str = "Last Filter";

/// The filter Last Filter repeats, as its entry reads in English (#30205): the filter's name without its ellipsis
/// ("Gaussian Blur", "Filter Gallery"), or "Last Filter" before any filter has run.
pub(super) fn last_filter_name(app: &crate::PhotocraftApp) -> String {
    photocraft_engine::filters::last_filter(&app.session)
        .and_then(|(id, _)| photocraft_engine::commands::find(&id))
        .map_or_else(|| LAST_FILTER.into(), |spec| spec.label.trim_end_matches('…').to_string())
}

/// The English filter `name` of the Last Filter entry in `lang`: the label of the filter's command, translated by the
/// command id (so a name without an ellipsis, like Clouds, and an `@id`-only entry translate too), without its ellipsis.
fn translated_last_filter_name(lang: crate::i18n::Lang, name: &str) -> String {
    let spec = photocraft_engine::command_specs().iter().find(|spec| spec.id.starts_with("filter.") && spec.label.trim_end_matches('…') == name);
    match spec {
        Some(spec) => crate::i18n::tr_id(lang, spec.id, spec.label).trim_end_matches('…').to_string(),
        None => crate::i18n::tr(lang, name).to_string(),
    }
}

/// Filter › Last Filter's label as the menus show it, translated (#30205). The selection right-click menu shows the same.
pub fn last_filter_label(app: &crate::PhotocraftApp) -> String {
    let lang = crate::i18n::current();
    match last_filter_name(app).as_str() {
        LAST_FILTER => crate::i18n::tr_id(lang, "filter.lastFilter", LAST_FILTER).to_string(),
        name => translated_last_filter_name(lang, name),
    }
}

/// Edit › Fade's label as the menus show it, translated (#13803): `Fade Invert…` while Fade can
/// run, `Fade…` when it can't. The selection right-click menu shows the same. Read from the engine,
/// not from the menu rows, so hiding Fade in Edit › Menus does not change the right-click menu.
pub fn fade_label(app: &crate::PhotocraftApp) -> String {
    translated_fade_label(crate::i18n::current(), &photocraft_engine::edit_menu_cmds::fade_menu_label(&app.session))
}

/// The path Define Custom Shape takes from the Paths panel: `"work"` or the name of the targeted saved path, when it
/// has anything to define. The layer's own path row (`"layer"`) is the shape-layer case, not a targeted path. A saved
/// path may also be named `layer`; it counts as targeted when the Paths panel shows no layer row of its own to share the
/// name (CodeRabbit on #16186).
pub(crate) fn targeted_custom_shape_path(app: &PhotocraftApp) -> Option<String> {
    let s = app.session.active()?;
    let ok = |p: &photocraft_doc::Path| !p.subpaths.is_empty();
    let name = app.ui.selected_path.as_deref()?;
    let found = match name {
        "layer" if crate::vector_ui::has_layer_row(&s.doc, s.active_layer) => false,
        "work" => s.doc.work_path.as_ref().is_some_and(ok),
        name => s.doc.paths.iter().any(|n| n.name == name && ok(&n.path)),
    };
    found.then(|| name.to_owned())
}

/// Define Custom Shape, as in Photoshop (#14285): a saved path or the Work Path targeted in the
/// Paths panel enables it with any tool. Otherwise only a shape layer or a layer with a vector
/// mask does, and only with a path tool, Move or Type. Tools the reference wasn't measured with
/// keep the engine's rule.
fn define_custom_shape_enabled(app: &PhotocraftApp) -> bool {
    use crate::state::Tool;
    let Some(s) = app.session.active() else {
        return false;
    };
    let ok = |p: &photocraft_doc::Path| !p.subpaths.is_empty();
    let targeted = targeted_custom_shape_path(app).is_some();
    if targeted {
        return true;
    }
    // Tools whose enabled state was not measured keep the engine's rule, whatever the layer is (CodeRabbit on #16186).
    let measured = matches!(
        app.ui.tool,
        Tool::PathSelection
            | Tool::DirectSelection
            | Tool::Pen
            | Tool::FreeformPen
            | Tool::CurvaturePen
            | Tool::AddAnchorPoint
            | Tool::Rectangle
            | Tool::EllipseShape
            | Tool::Triangle
            | Tool::Polygon
            | Tool::Star
            | Tool::Line
            | Tool::CustomShape
            | Tool::Move
            | Tool::Type
            | Tool::RectMarquee
            | Tool::EllipseMarquee
            | Tool::Lasso
            | Tool::Brush
            | Tool::Eraser
            | Tool::Crop
            | Tool::Eyedropper
            | Tool::Hand
            | Tool::Zoom
    );
    if !measured {
        return app.session.is_enabled("edit.defineCustomShape");
    }
    let layer_path = s
        .active_layer
        .and_then(|id| s.doc.layer(id))
        .is_some_and(|l| matches!(&l.content, photocraft_doc::LayerContent::Shape(sh) if ok(&sh.path)) || l.vector_mask.as_ref().is_some_and(|v| ok(&v.path)));
    if !layer_path {
        return false;
    }
    match app.ui.tool {
        Tool::PathSelection
        | Tool::DirectSelection
        | Tool::Pen
        | Tool::FreeformPen
        | Tool::CurvaturePen
        | Tool::AddAnchorPoint
        | Tool::Rectangle
        | Tool::EllipseShape
        | Tool::Triangle
        | Tool::Polygon
        | Tool::Star
        | Tool::Line
        | Tool::CustomShape
        | Tool::Move
        | Tool::Type => true,
        Tool::RectMarquee | Tool::EllipseMarquee | Tool::Lasso | Tool::Brush | Tool::Eraser | Tool::Crop | Tool::Eyedropper | Tool::Hand | Tool::Zoom => false,
        _ => app.session.is_enabled("edit.defineCustomShape"),
    }
}

#[cfg(test)]
#[path = "transform_mode_check_tests.rs"]
mod transform_mode_check_tests;

#[cfg(test)]
#[path = "view_pattern_preview_artboards_tests.rs"]
mod view_pattern_preview_artboards_tests;

#[cfg(test)]
#[path = "layer_menu_transform_greying_tests.rs"]
mod layer_menu_transform_greying_tests;
