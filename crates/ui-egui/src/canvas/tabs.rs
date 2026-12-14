//! The main window's document tab strip: one framework `DocumentTabs` over the docked documents and the files still
//! opening, the tab menu, and the title a document's tab and canvas show.

use craft::ui::contract::overlay::Anchor;
use craft::ui::contract::{Bind, BodyCx, Entry, Remember as _, Trigger};
use craft::ui::menu::Menu;
use craft::ui::tabs::{DocumentTab, DocumentTabs, DocumentTabsEvent, DocumentTabsOutput};
use egui::{Pos2, Response};
use photocraft_doc::DocId;
use photocraft_engine::jobs::JobId;

use super::document_windows::{activate_view, close_view, front_key, view_of, views_of};
use super::{PhotocraftApp, fmt_zoom, mode_label};
use crate::file_open::DropTo;
use crate::state::ViewKey;
use serde_json::json;

/// A tab of the document strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum DocTab {
    /// A view of an open document: a document with a second view (New Window for Document) has two tabs.
    View(ViewKey),
    /// A file still opening in the background (#210): its job.
    Opening(JobId),
}

/// The tab menu while it is open: the view it was asked for and where it hangs. It names the view, not its place on
/// the strip, so a reorder while the menu is open cannot point it at another tab.
#[derive(Clone, Debug, Default)]
struct TabMenu(Option<(ViewKey, Pos2)>);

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
    if let Some(menu) = apply(app, &ctx, out) {
        cx.keep::<TabMenu>().0 = Some(menu);
    }
    tab_menu(app, ui, cx, &response);
}

/// The tab strip: a tab per docked view, in document order (a document's views side by side), then one per file
/// still opening. The tab of the view the main canvas shows is selected, or the opening file whose progress is shown.
/// A document's views carry the same title, each with its own zoom.
pub(super) fn tabs(app: &PhotocraftApp, ui: &mut egui::Ui) -> DocumentTabsOutput<DocTab> {
    let docs = app.session.documents();
    let mut tabs: Vec<DocumentTab<DocTab>> = docked_view_keys(app)
        .into_iter()
        .filter_map(|(i, key)| {
            let st = docs.get(i)?;
            let zoom = view_of(app, key).map_or(100.0, |v| v.zoom * 100.0);
            Some(DocumentTab::new(DocTab::View(key), tab_title_at(app, i, zoom)).modified(st.is_dirty()).spaced_mark(true))
        })
        .collect();
    tabs.extend(
        crate::jobs_ui::open_tabs(app)
            .into_iter()
            .map(|(job, name, fraction)| DocumentTab::new(DocTab::Opening(job), name).progress(fraction).close_label(tl!("Cancel opening"))),
    );
    let selected = app.jobs.focus.map(DocTab::Opening).or_else(|| main_canvas_key(app).map(DocTab::View));
    let mut strip =
        DocumentTabs::new(tl!("Documents"), &tabs).reorderable(true).tear_off(true).large(app.session.prefs().workspace.large_tabs).takes_files(true);
    if let Some(tab) = selected {
        strip = strip.selected(tab);
    }
    strip.show(ui)
}

/// Applies what the user did on the strip this pass. The strip reports only the input its own pass received, so a
/// second pass of a frame applies nothing twice. Returns the tab menu a right click asked for.
pub(super) fn apply(app: &mut PhotocraftApp, ctx: &egui::Context, out: DocumentTabsOutput<DocTab>) -> Option<(ViewKey, Pos2)> {
    let mut menu = None;
    // A Move-tool drag over a tab turns into a layer transfer to that document (`layer_transfer`).
    if let Some(DocTab::View(key)) = out.hovered
        && crate::layer_transfer::pointer_if_armed(app, ctx).is_some()
    {
        crate::layer_transfer::over_tab(app, ctx, key);
    }
    for event in out.events {
        match event {
            DocumentTabsEvent::Selected(tab) | DocumentTabsEvent::Picked(tab) | DocumentTabsEvent::Activated(tab) => show_tab(app, tab),
            DocumentTabsEvent::CloseRequested(DocTab::View(key)) => close_tab(app, ctx, key),
            DocumentTabsEvent::CloseRequested(DocTab::Opening(job)) => {
                let _ = crate::jobs_ui::cancel(app, job);
            }
            DocumentTabsEvent::Reordered { documents, before, .. } => reorder(app, ctx, &documents, before),
            DocumentTabsEvent::TornOff { documents, at, .. } => {
                for tab in documents {
                    if let DocTab::View(key) = tab {
                        run(app, ctx, "window.arrange.floatInWindow", json!({"document": key.doc.0, "view": key.view, "position": [at.x, at.y]}));
                    }
                }
            }
            DocumentTabsEvent::FilesDropped { files, before, .. } => {
                // The files open before the tab they were dropped in front of, or after every document.
                let slot = match before {
                    Some(DocTab::View(key)) => document_index(app, key.doc),
                    _ => None,
                }
                .unwrap_or(app.session.documents().len());
                app.open_dropped(ctx, files, DropTo::Slot(slot));
            }
            DocumentTabsEvent::ContextMenu(request) => {
                if let DocTab::View(key) = request.key {
                    menu = Some((key, request.at));
                }
            }
            _ => {}
        }
    }
    menu
}

/// Closes an open document, showing its unsaved-changes prompt when needed.
pub(super) fn close_document(app: &mut PhotocraftApp, ctx: &egui::Context, id: DocId) {
    if let Some(index) = document_index(app, id) {
        let _ = crate::menus::invoke(app, ctx, "file.close", json!({"document": index}));
    }
}

/// The close affordance shared by the tab strip and a tiled document's title: one of two views of a document closes
/// alone, leaving the document open; a document's last view closes the document through the guarded close. A
/// complete Perspective Crop quad keeps every view of its document open. A view no tab, pane or window holds any more
/// (closed a moment before) closes nothing.
pub(super) fn close_tab(app: &mut PhotocraftApp, ctx: &egui::Context, key: ViewKey) {
    if !views_of(app, key.doc).contains(&key) {
        return;
    }
    if perspective_crop_keeps(app, key) {
        return;
    }
    if !close_view(app, key) {
        close_document(app, ctx, key.doc);
    }
}

/// Whether a complete Perspective Crop quad on the active document keeps `key`, a view of it, open against a close.
pub(super) fn perspective_crop_keeps(app: &PhotocraftApp, key: ViewKey) -> bool {
    app.ui.tool == crate::Tool::PerspectiveCrop
        && app.session.active().is_some_and(|document| document.doc.id == key.doc)
        && crate::perspective_crop_ui::quad(app).is_some()
}

/// A chosen tab: a view's tab shows that view of its document, an opening tab its progress.
fn show_tab(app: &mut PhotocraftApp, tab: DocTab) {
    match tab {
        DocTab::View(key) => {
            if document_index(app, key.doc).is_some() {
                activate_view(app, key);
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
        DocTab::View(key) => document_index(app, key.doc),
        DocTab::Opening(_) => None,
    }) else {
        return;
    };
    let visible = docked_document_indices(app);
    let remaining: Vec<usize> = visible.iter().copied().filter(|&d| d != from).collect();
    let before = match before {
        Some(DocTab::View(key)) => document_index(app, key.doc),
        _ => None,
    };
    // A document's views stay side by side: a view dropped beside another view of its document moves nothing.
    if before == Some(from) {
        return;
    }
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
/// when an entry runs, when it is dismissed and when its document is gone.
fn tab_menu(app: &mut PhotocraftApp, ui: &mut egui::Ui, cx: &mut BodyCx<'_>, strip: &Response) {
    let Some((key, at)) = cx.keep::<TabMenu>().0 else { return };
    let id = key.doc;
    // The menu goes with its view: a closed view's menu would name another view of the document, or the document.
    let Some(index) = document_index(app, id).filter(|_| views_of(app, id).contains(&key)) else {
        cx.keep::<TabMenu>().0 = None;
        return;
    };
    let count = app.session.documents().len();
    let has_path = app.session.documents()[index].path.is_some();
    let items = tab_context_items(id, index, count, view_count(app), has_path);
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
        cx.keep::<TabMenu>().0 = None;
    }
    if let Some((_, command, params, _)) = picked.and_then(|row| items.into_iter().nth(row)) {
        tab_item(app, ui.ctx(), key, command, params);
    }
}

/// Runs the tab menu's `command` (with `params`) for the tab of the view `key`. When its document has another view,
/// Close closes this view through the tab's guarded close ([`close_tab`]) and Move to New Window floats it; a
/// document's last view closes through `file.close`, as the menu bar's Close does. A view that is gone runs nothing.
pub(super) fn tab_item(app: &mut PhotocraftApp, ctx: &egui::Context, key: ViewKey, command: &'static str, params: serde_json::Value) {
    if !views_of(app, key.doc).contains(&key) {
        return;
    }
    let others = views_of(app, key.doc).len() > 1;
    match command {
        "file.close" if others => close_tab(app, ctx, key),
        "window.arrange.floatInWindow" if others => run(app, ctx, command, json!({"document": key.doc.0, "view": key.view})),
        _ => run(app, ctx, command, params),
    }
}

/// How many views the tabs, panes and windows show, at least one per open document: two views of one document are two
/// places for Consolidate All to gather.
pub(crate) fn view_count(app: &PhotocraftApp) -> usize {
    let windows = &app.ui.document_windows;
    let views: usize = windows.docked.iter().chain(windows.floating.iter().map(|(group, _)| group)).map(|group| group.documents.len()).sum();
    views.max(app.session.documents().len())
}

/// Rows of the document tab menu after which a separator is drawn: after Move to New Window and
/// after Open Document…, as in the reference (#11403).
pub(crate) const TAB_MENU_SEPARATORS_AFTER: [usize; 2] = [4, 6];

pub(crate) type TabMenuItem = (&'static str, &'static str, serde_json::Value, bool);

/// All tab actions go through the same guarded commands as the menu bar, including the
/// unsaved-changes prompt. The clicked tab's document `doc` (at `index` in the session's list now) is explicit even when
/// another document is active: the file commands name it by its index, Move to New Window by its id. `count` is the
/// number of open documents and `views` that of their tabs, panes and windows (a second view of a document, #16893,
/// counts): Consolidate All has something to gather with two views of one document.
/// Order and separators follow the reference application (#11403); see [`TAB_MENU_SEPARATORS_AFTER`].
pub(crate) fn tab_context_items(doc: DocId, index: usize, count: usize, views: usize, has_path: bool) -> [TabMenuItem; 8] {
    [
        ("Consolidate All to Here", "window.arrange.consolidateAllToTabs", json!({}), views > 1),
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

/// The documents with a tab in the main window, in document order: every one with a view not floating in its own
/// window.
pub(super) fn docked_document_indices(app: &PhotocraftApp) -> Vec<usize> {
    app.session.documents().iter().enumerate().filter(|(_, st)| !crate::view_cmds::document_is_floating(app, st.doc.id)).map(|(i, _)| i).collect()
}

/// Whether the view `key` shows in a floating window.
pub(crate) fn view_floats(app: &PhotocraftApp, key: ViewKey) -> bool {
    app.ui.document_windows.floating.iter().any(|(group, _)| group.documents.contains(&key))
}

/// The docked views of document `idx`, in the order of their groups: the views a tab shows. A document no group
/// holds yet (opened this pass) shows its front view.
fn docked_views_of(app: &PhotocraftApp, idx: usize) -> Vec<ViewKey> {
    let Some(st) = app.session.documents().get(idx) else { return Vec::new() };
    let views: Vec<ViewKey> = views_of(app, st.doc.id).into_iter().filter(|key| !view_floats(app, *key)).collect();
    if views.is_empty() { front_key(app, idx).into_iter().collect() } else { views }
}

/// The tabs of the main window's strip: each docked document's docked views, with the document's index, in document
/// order.
pub(crate) fn docked_view_keys(app: &PhotocraftApp) -> Vec<(usize, ViewKey)> {
    docked_document_indices(app).into_iter().flat_map(|i| docked_views_of(app, i).into_iter().map(move |key| (i, key))).collect()
}

/// The document the main window's single canvas shows: the active one, or the first docked one while the active
/// document floats.
pub(crate) fn main_canvas_document(app: &PhotocraftApp) -> Option<usize> {
    let active = app.session.active()?;
    if !crate::view_cmds::document_is_floating(app, active.doc.id) {
        return app.session.active_index();
    }
    docked_document_indices(app).into_iter().next()
}

/// The view the main window's single canvas shows, of [`main_canvas_document`]: its front view while that is docked,
/// else its first docked view.
pub(crate) fn main_canvas_key(app: &PhotocraftApp) -> Option<ViewKey> {
    docked_key_of(app, main_canvas_document(app)?)
}

/// The view of document `idx` the main window shows: its front view while that is docked, else its first docked view.
pub(super) fn docked_key_of(app: &PhotocraftApp, idx: usize) -> Option<ViewKey> {
    let front = front_key(app, idx)?;
    if !view_floats(app, front) {
        return Some(front);
    }
    docked_views_of(app, idx).into_iter().next()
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
