//! The main window's document tab strips: one framework `DocumentTabs` over the docked documents and the files still
//! opening, or, while Window › Arrange's n-up or Tile panes show, one in each pane over that pane's documents; the tab
//! menu, and the title a document's tab and canvas show.

use craft::ui::contract::overlay::Anchor;
use craft::ui::contract::{Bind, BodyCx, Entry, Remember as _, Trigger};
use craft::ui::menu::Menu;
use craft::ui::tabs::{DocumentTab, DocumentTabs, DocumentTabsEvent, DocumentTabsOutput};
use egui::{Pos2, Response};
use photocraft_doc::DocId;
use photocraft_engine::jobs::JobId;

use super::{PhotocraftApp, fmt_zoom, mode_label};
use crate::file_open::DropTo;
use serde_json::json;

/// A tab of the document strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum DocTab {
    /// An open document.
    Doc(DocId),
    /// A file still opening in the background (#210): its job.
    Opening(JobId),
}

/// The tab menu while it is open: the document it was asked for and where it hangs. It names the document, not its
/// place on the strip, so a reorder while the menu is open cannot point it at another tab.
#[derive(Clone, Debug, Default)]
struct TabMenu(Option<(DocId, Pos2)>);

/// The index of document `id` in the session's document list.
pub(crate) fn document_index(app: &PhotocraftApp, id: DocId) -> Option<usize> {
    app.session.documents().iter().position(|st| st.doc.id == id)
}

/// The body of the canvas panel's tabs region: the strip, what the user did on it, and the tab menu a right click
/// asked for.
pub(super) fn strip(app: &mut PhotocraftApp, ui: &mut egui::Ui, cx: &mut BodyCx<'_>) {
    let ctx = ui.ctx().clone();
    let out = tabs(app, ui);
    let response = out.response.clone();
    // A floating document window's title bar dropped on the strip docks it (`document_windows`).
    if response.rect.is_positive() {
        app.dock_drop_rect = Some(response.rect);
    }
    let mut menu = cx.keep::<TabMenu>().0;
    if let Some(asked) = apply(app, &ctx, out) {
        menu = Some(asked);
    }
    tab_menu(app, ui, &mut menu, &response);
    cx.keep::<TabMenu>().0 = menu;
}

/// The tab strip: a tab per docked document, in document order, then one per file still opening. The tab of the
/// document the main canvas shows is selected, or the opening file whose progress is shown.
pub(super) fn tabs(app: &PhotocraftApp, ui: &mut egui::Ui) -> DocumentTabsOutput<DocTab> {
    let docs = app.session.documents();
    let selected = app.jobs.focus.map(DocTab::Opening).or_else(|| main_canvas_document(app).and_then(|i| docs.get(i)).map(|st| DocTab::Doc(st.doc.id)));
    show_tabs(app, ui, &docked_document_indices(app), true, selected)
}

/// The tab strip of pane `group` of Window › Arrange's n-up or Tile panes (docked group `group`): a tab per document
/// of that group, in document order, with the one the pane shows selected. The first pane's strip also holds the files
/// still opening, as the documents they open into join it.
pub(super) fn pane_tabs(app: &PhotocraftApp, ui: &mut egui::Ui, group: usize) -> DocumentTabsOutput<DocTab> {
    let Some(docked) = app.ui.document_windows.docked.get(group) else { return show_tabs(app, ui, &[], false, None) };
    let mut documents: Vec<usize> = docked.documents.iter().filter_map(|&id| document_index(app, id)).collect();
    documents.sort_unstable();
    let selected = docked.shown.or_else(|| docked.documents.first().copied()).map(DocTab::Doc);
    show_tabs(app, ui, &documents, group == 0, selected)
}

/// A strip over the documents at `documents` (session indices, in the order shown), then the files still opening when
/// `opening`, with `selected` selected.
fn show_tabs(app: &PhotocraftApp, ui: &mut egui::Ui, documents: &[usize], opening: bool, selected: Option<DocTab>) -> DocumentTabsOutput<DocTab> {
    let docs = app.session.documents();
    let mut tabs: Vec<DocumentTab<DocTab>> = documents
        .iter()
        .filter_map(|&i| {
            let st = docs.get(i)?;
            let zoom = app.ui.views.get(i).map_or(100.0, |v| v.zoom * 100.0);
            Some(DocumentTab::new(DocTab::Doc(st.doc.id), tab_title_at(app, i, zoom)).modified(st.is_dirty()).spaced_mark(true))
        })
        .collect();
    if opening {
        tabs.extend(
            crate::jobs_ui::open_tabs(app)
                .into_iter()
                .map(|(job, name, fraction)| DocumentTab::new(DocTab::Opening(job), name).progress(fraction).close_label(tl!("Cancel opening"))),
        );
    }
    let mut strip =
        DocumentTabs::new(tl!("Documents"), &tabs).reorderable(true).tear_off(true).large(app.session.prefs().workspace.large_tabs).takes_files(true);
    if let Some(tab) = selected {
        strip = strip.selected(tab);
    }
    strip.show(ui)
}

/// Applies what the user did on a pane's strip ([`pane_tabs`]) through [`apply`], and shows the tab menu a right click
/// on it asked for, which the context keeps under `menu_key` between passes.
pub(super) fn apply_pane(app: &mut PhotocraftApp, ui: &mut egui::Ui, out: DocumentTabsOutput<DocTab>, menu_key: egui::Id) {
    let ctx = ui.ctx().clone();
    let response = out.response.clone();
    let mut menu = ctx.data(|data| data.get_temp::<Option<(DocId, Pos2)>>(menu_key)).flatten();
    if let Some(asked) = apply(app, &ctx, out) {
        menu = Some(asked);
    }
    tab_menu(app, ui, &mut menu, &response);
    ctx.data_mut(|data| {
        if menu.is_some() {
            data.insert_temp(menu_key, menu);
        } else {
            data.remove::<Option<(DocId, Pos2)>>(menu_key);
        }
    });
}

/// Applies what the user did on the strip this pass. The strip reports only the input its own pass received, so a
/// second pass of a frame applies nothing twice. Returns the tab menu a right click asked for.
pub(super) fn apply(app: &mut PhotocraftApp, ctx: &egui::Context, out: DocumentTabsOutput<DocTab>) -> Option<(DocId, Pos2)> {
    let mut menu = None;
    // A Move-tool drag over a tab turns into a layer transfer to that document (`layer_transfer`).
    if let Some(DocTab::Doc(id)) = out.hovered
        && crate::layer_transfer::pointer_if_armed(app, ctx).is_some()
        && let Some(i) = document_index(app, id)
    {
        crate::layer_transfer::over_tab(app, ctx, i);
    }
    for event in out.events {
        match event {
            DocumentTabsEvent::Selected(tab) | DocumentTabsEvent::Picked(tab) | DocumentTabsEvent::Activated(tab) => show_tab(app, tab),
            DocumentTabsEvent::CloseRequested(DocTab::Doc(id)) => close_tab(app, ctx, id),
            DocumentTabsEvent::CloseRequested(DocTab::Opening(job)) => {
                let _ = crate::jobs_ui::cancel(app, job);
            }
            DocumentTabsEvent::Reordered { documents, before, .. } => reorder(app, ctx, &documents, before),
            DocumentTabsEvent::TornOff { documents, at, .. } => {
                for tab in documents {
                    if let DocTab::Doc(id) = tab {
                        run(app, ctx, "window.arrange.floatInWindow", json!({"document": id.0, "position": [at.x, at.y]}));
                    }
                }
            }
            DocumentTabsEvent::FilesDropped { files, before, .. } => {
                // The files open before the tab they were dropped in front of, or after every document.
                let slot = match before {
                    Some(DocTab::Doc(id)) => document_index(app, id),
                    _ => None,
                }
                .unwrap_or(app.session.documents().len());
                app.open_dropped(ctx, files, DropTo::Slot(slot));
            }
            DocumentTabsEvent::ContextMenu(request) => {
                if let DocTab::Doc(id) = request.key {
                    menu = Some((id, request.at));
                }
            }
            _ => {}
        }
    }
    menu
}

/// The close affordance shared by the tab strip and a tiled document's title.
pub(super) fn close_tab(app: &mut PhotocraftApp, ctx: &egui::Context, id: DocId) {
    if app.ui.tool == crate::Tool::PerspectiveCrop
        && app.session.active().is_some_and(|document| document.doc.id == id)
        && crate::perspective_crop_ui::quad(app).is_some()
    {
        return;
    }
    close_document(app, ctx, id);
}

/// Closes an open document, showing its unsaved-changes prompt when needed.
pub(super) fn close_document(app: &mut PhotocraftApp, ctx: &egui::Context, id: DocId) {
    if let Some(index) = document_index(app, id) {
        let _ = crate::menus::invoke(app, ctx, "file.close", json!({"document": index}));
    }
}

/// A chosen tab: a document tab shows that document, an opening tab its progress.
fn show_tab(app: &mut PhotocraftApp, tab: DocTab) {
    match tab {
        DocTab::Doc(id) => {
            if let Some(i) = document_index(app, id) {
                app.session.set_active(i);
                app.jobs.focus = None;
            }
        }
        DocTab::Opening(job) => app.jobs.focus = Some(job),
    }
}

/// A dragged document tab now sits before `before` (last when `None` or an opening file's tab): `document.move` to
/// the matching place in the document list, floating documents keeping theirs.
fn reorder(app: &mut PhotocraftApp, ctx: &egui::Context, moved: &[DocTab], before: Option<DocTab>) {
    let Some(from) = moved.iter().find_map(|tab| match tab {
        DocTab::Doc(id) => document_index(app, *id),
        DocTab::Opening(_) => None,
    }) else {
        return;
    };
    let visible = docked_document_indices(app);
    let remaining: Vec<usize> = visible.iter().copied().filter(|&d| d != from).collect();
    let before = match before {
        Some(DocTab::Doc(id)) => document_index(app, id),
        _ => None,
    };
    let to = before.and_then(|b| remaining.iter().position(|&d| d == b)).unwrap_or(remaining.len());
    let target = move_target_after_filter(&visible, from, to, app.session.documents().len());
    if target != from {
        run(app, ctx, "document.move", json!({"document": from, "to": target}));
    }
}

/// Runs a tab command through the menus' guarded path; a refusal goes to the status line.
fn run(app: &mut PhotocraftApp, ctx: &egui::Context, id: &'static str, params: serde_json::Value) {
    if let Err(e) = crate::menus::invoke(app, ctx, id, params) {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

/// The tab menu for the document a right click (or the menu key) named, at the place the request gave. It closes
/// when an entry runs, when it is dismissed and when its document is gone. `menu` is the strip's open menu.
fn tab_menu(app: &mut PhotocraftApp, ui: &mut egui::Ui, menu: &mut Option<(DocId, Pos2)>, strip: &Response) {
    let Some((id, at)) = *menu else { return };
    let Some(index) = document_index(app, id) else {
        *menu = None;
        return;
    };
    let count = app.session.documents().len();
    let has_path = app.session.documents()[index].path.is_some();
    let items = tab_context_items(id, index, count, has_path);
    let mut entries = Vec::with_capacity(items.len() + TAB_MENU_SEPARATORS_AFTER.len());
    for (row, (label, _, _, enabled)) in items.iter().enumerate() {
        entries.push(Entry::new(row, tl!(*label)).enabled(*enabled));
        if TAB_MENU_SEPARATORS_AFTER.contains(&row) {
            entries.push(Entry::separator());
        }
    }
    let mut open = true;
    let picked =
        Menu::new(tl!("Document Tab")).opened_by(strip, Trigger::Manual).anchor(Anchor::Point(at)).open(Bind::bound(&mut open)).pick(ui, &entries).picked;
    if !open || picked.is_some() {
        *menu = None;
    }
    if let Some((_, command, params, _)) = picked.and_then(|row| items.into_iter().nth(row)) {
        run(app, ui.ctx(), command, params);
    }
}

/// Rows of the document tab menu after which a separator is drawn: after Move to New Window and
/// after Open Document…, as in the reference (#11403).
pub(crate) const TAB_MENU_SEPARATORS_AFTER: [usize; 2] = [4, 6];

pub(crate) type TabMenuItem = (&'static str, &'static str, serde_json::Value, bool);

/// All tab actions go through the same guarded commands as the menu bar, including the
/// unsaved-changes prompt. The clicked tab's document `doc` (at `index` in the session's list now) is explicit even when
/// another document is active: the file commands name it by its index, Move to New Window by its id.
/// Order and separators follow the reference application (#11403); see [`TAB_MENU_SEPARATORS_AFTER`].
pub(crate) fn tab_context_items(doc: DocId, index: usize, count: usize, has_path: bool) -> [TabMenuItem; 8] {
    [
        ("Consolidate All to Here", "window.arrange.consolidateAllToTabs", json!({}), count > 1),
        ("Close", "file.close", json!({"document": index}), true),
        ("Close All", "file.closeAll", json!({}), true),
        ("Close Others", "file.closeOthers", json!({"document": index}), count > 1),
        ("Move to New Window", "window.arrange.floatInWindow", json!({"document": doc.0}), true),
        ("New Document…", "file.new", json!({}), true),
        ("Open Document…", "file.open", json!({}), true),
        (crate::menus::reveal_label(), "file.revealInFinder", json!({"document": index}), has_path),
    ]
}

/// Photoshop's tab title: "name @ 50% (Layer 1, RGB/8)" at `zoom` percent, with "(Layer 1, Layer Mask/8)" when the
/// mask is targeted, "(Layer 1, Quick Mask/8)" in Quick Mask mode and "(Layer 1, Red/8)" or "(Layer 1, Alpha 1/8)"
/// when a single colour or alpha channel is; the Background layer's name is omitted. The tab's modified mark shows
/// unsaved changes, so the text carries none.
pub(crate) fn tab_title_at(app: &PhotocraftApp, i: usize, zoom: f32) -> String {
    use photocraft_engine::channel_cmds::{self, ChannelTarget};
    let zoom = super::tools::display_zoom(app, i).map_or(zoom, |zoom| zoom * 100.0);
    let Some(st) = app.session.documents().get(i) else { return String::new() };
    // Quick Mask mode targets the mask, not the layer (see `paint_target`): painting and Free
    // Transform change the red overlay, so the tab names it after the layer, as Photoshop's does.
    let quick_mask = st.doc.quick_mask.is_some() && st.channel_view.target == ChannelTarget::Composite;
    let active_layer = st.active_layer.and_then(|id| st.doc.layer(id)).filter(|l| !st.doc.is_background(l.id));
    let mask = app.session.active_index() == Some(i) && app.ui.mask_target && active_layer.is_some_and(|l| l.mask.is_some());
    // A single channel target names that channel, as Photoshop does (#17711): the Channels panel's
    // colour names ("Red", "Cyan", "Lightness") or the alpha channel's own name. Two colour
    // channels together, and the Background active, are not measured: they keep the mode's name.
    let alone = |k: usize| st.channel_view.selected_colors.iter().all(|&c| c == k);
    // A Multichannel document is its inks on a Background: the composite target means every ink
    // is active, and the tab names the first one, "(Cyan/8)" (#19854).
    let multichannel = st.doc.mode == photocraft_doc::ColorMode::Multichannel;
    let channel = match st.channel_view.target {
        ChannelTarget::Composite if multichannel => st.doc.channels.iter().find(|c| c.spot.is_some()).map(|c| c.name.clone()),
        _ if active_layer.is_none() && !multichannel => None,
        ChannelTarget::Alpha(k) => st.doc.channels.get(k).map(|c| c.name.clone()),
        ChannelTarget::Color(k) if alone(k) => channel_cmds::color_names(st.doc.mode).get(k).map(|name| (*name).to_string()),
        _ => None,
    };
    let model = if quick_mask {
        tl!("Quick Mask").to_string()
    } else if mask {
        tl!("Layer Mask").to_string()
    } else if let Some(name) = &channel {
        name.clone()
    } else {
        mode_label(&st.doc).to_string()
    };
    // A pending crop in default mode names the Crop Preview layer at depth 8 whatever the document's depth, as
    // Photoshop does (#17662). Measured on RGB and Lab documents with the composite targeted; the other modes and
    // targets keep the active layer.
    let crop_preview = app.session.active_index() == Some(i)
        && crate::crop_ui::previews_layer(app)
        && !mask
        && !quick_mask
        && st.channel_view.target == ChannelTarget::Composite
        && matches!(st.doc.mode, photocraft_doc::ColorMode::Rgb | photocraft_doc::ColorMode::Lab);
    let layer = if crop_preview { format!("{}, ", tl!("Crop Preview")) } else { active_layer.map(|l| format!("{}, ", l.name)).unwrap_or_default() };
    let bits = if crop_preview { 8 } else { st.doc.depth.bits() };
    // An Indexed or Bitmap document names only its mode, with no bit depth: "(Index)",
    // "(Bitmap)" (#17607). Indexed Quick Mask also omits the bit depth (#19009).
    let mode = match (mask, quick_mask, st.doc.mode) {
        (_, true, photocraft_doc::ColorMode::Indexed) => model,
        (false, false, photocraft_doc::ColorMode::Indexed) => "Index".to_string(),
        (false, false, photocraft_doc::ColorMode::Bitmap) => "Bitmap".to_string(),
        _ => format!("{model}/{bits}"),
    };
    // "RGB/8*" while the document's profile isn't the working space (#14240); the Assign Profile preview counts.
    let mark = if !quick_mask && !mask && profile_mismatch(app, st) { "*" } else { "" };
    // A save in progress: "name @ 100% (Layer 1, RGB/16) - Saving 45%", as Photoshop does (#3389).
    let saving = crate::jobs_ui::save_progress(app, st.doc.id).map(|s| format!(" - {s}")).unwrap_or_default();
    let preview = if app.session.active_index() == Some(i) && crate::filter_dialog::convert_profile_previewing(app) {
        format!("/{}", tl!("Preview"))
    } else {
        String::new()
    };
    format!("{} @ {}% ({layer}{mode}{mark}{preview}){saving}", titled_name(app, st), fmt_zoom(zoom))
}

/// Whether the tab marks `st`'s profile as other than the working space: a tagged 8- or 16-bit RGB document whose
/// profile, or the one the Assign Profile dialog previews on it, differs in colour from the working RGB. Untagged,
/// 32-bit, CMYK, Gray and other documents keep the tab as it was (not measured, #14240).
fn profile_mismatch(app: &PhotocraftApp, st: &photocraft_engine::DocState) -> bool {
    use photocraft_color::{ColorMode, SampleType};
    use photocraft_engine::color_cmds::ColorExt;
    if st.doc.mode != ColorMode::Rgb || st.doc.depth == SampleType::F32 {
        return false;
    }
    let previewed = app.filter_preview.as_ref().filter(|p| p.key.doc == st.doc.id && p.key.command == "edit.assignProfile").and_then(|p| p.result.as_ref());
    let tag = match previewed {
        Some(proxy) => proxy.icc_profile.as_ref(),
        None => st.doc.icc_profile.as_ref(),
    };
    tag.is_some_and(|tag| app.session.color().differs_from_working(st.doc.mode, tag))
}

/// The document's name as its tab and window title show it: "© name" when File Info marks it
/// Copyrighted, as Photoshop does (#13821).
pub(crate) fn titled_name(app: &PhotocraftApp, st: &photocraft_engine::DocState) -> String {
    format!("{}{}", copyright_prefix(app, st), st.doc.name)
}

/// "© " when File Info marks the document Copyrighted, otherwise nothing.
pub(crate) fn copyright_prefix(app: &PhotocraftApp, st: &photocraft_engine::DocState) -> &'static str {
    if app.doc_queries.copyrighted(&app.session, st) { "\u{a9} " } else { "" }
}

/// The documents with a tab in the main window, in document order: every one not floating in its own window.
pub(super) fn docked_document_indices(app: &PhotocraftApp) -> Vec<usize> {
    app.session.documents().iter().enumerate().filter(|(_, st)| !crate::view_cmds::document_is_floating(app, st.doc.id)).map(|(i, _)| i).collect()
}

/// The document the main window's single canvas shows: the active one, or while the active document floats the docked
/// one the strip showed last (its group's `shown`: Float in Window leaves the last tab there, #16892), else the first
/// docked one.
pub(crate) fn main_canvas_document(app: &PhotocraftApp) -> Option<usize> {
    let active = app.session.active()?;
    if !crate::view_cmds::document_is_floating(app, active.doc.id) {
        return app.session.active_index();
    }
    let docked = docked_document_indices(app);
    let shown = app.ui.document_windows.docked.first().and_then(|group| group.shown).and_then(|id| document_index(app, id));
    shown.filter(|idx| docked.contains(idx)).or_else(|| docked.first().copied())
}

/// The strip's group keeps the docked document the strip shows, so it stays on that tab once the active document
/// floats ([`main_canvas_document`]).
pub(super) fn remember_shown_tab(app: &mut PhotocraftApp) {
    let Some(active) = app.session.active().map(|st| st.doc.id) else { return };
    if let Some(group) = app.ui.document_windows.docked.iter_mut().find(|group| group.documents.contains(&active))
        && group.shown != Some(active)
    {
        group.shown = Some(active);
    }
}

/// Convert a final tab index in the visible (docked-only) strip to the document list index,
/// keeping hidden floating documents in their existing relative order.
pub(super) fn move_target_after_filter(visible: &[usize], from: usize, to: usize, document_count: usize) -> usize {
    let remaining: Vec<usize> = visible.iter().copied().filter(|&doc| doc != from).collect();
    match remaining.get(to) {
        Some(&doc) if doc > from => doc - 1,
        Some(&doc) => doc,
        None => document_count.saturating_sub(1),
    }
}

#[cfg(test)]
#[path = "../file_info_copyright_title_tests.rs"]
mod file_info_copyright_title_tests;

#[cfg(test)]
#[path = "crop_preview_title_tests.rs"]
mod crop_preview_title_tests;

#[cfg(test)]
#[path = "../quick_mask_indexed_tab_title_tests.rs"]
mod quick_mask_indexed_tab_title_tests;

#[cfg(test)]
#[path = "tab_indexed_bitmap_label_tests.rs"]
mod tab_indexed_bitmap_label_tests;

#[cfg(test)]
#[path = "tabs_perspective_crop_close_tests.rs"]
mod tabs_perspective_crop_close_tests;

#[cfg(test)]
#[path = "../tab_title_channel_target_tests.rs"]
mod tab_title_channel_target_tests;

#[cfg(test)]
#[path = "convert_profile_preview_title_tests.rs"]
mod convert_profile_preview_title_tests;

#[cfg(test)]
#[path = "tab_title_multichannel_tests.rs"]
mod tab_title_multichannel_tests;

#[cfg(test)]
#[path = "tab_unsaved_mark_spacing_tests.rs"]
mod tab_unsaved_mark_spacing_tests;
