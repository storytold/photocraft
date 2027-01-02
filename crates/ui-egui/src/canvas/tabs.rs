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

use super::document_windows::{activate_tab, active_key, close_view, front_key, view_of, views_of};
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

/// The main strip's menu while it is open: the view it was asked for and where it hangs. It names the view, not its
/// place on the strip, so a reorder while the menu is open cannot point it at another tab.
#[derive(Clone, Debug, Default)]
struct TabMenu {
    asked: Option<(ViewKey, Pos2)>,
    /// What the right click was on.
    on: MenuOn,
    /// Whether the secondary button is held from a press on the strip's empty part.
    pressed_here: bool,
}

/// What a right click on a strip was on: it decides which rows of [`tab_context_items`] the menu shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum MenuOn {
    /// A tab: every row, for that tab's view.
    #[default]
    Tab,
    /// The empty part of the main window's bar (#27776): the rows for the bar as a whole, for the active view while the
    /// menu is open.
    EmptyBar,
}

/// The index of document `id` in the session's document list.
pub(crate) fn document_index(app: &PhotocraftApp, id: DocId) -> Option<usize> {
    app.session.documents().iter().position(|st| st.doc.id == id)
}

/// The body of the canvas panel's tabs region: the strip, what the user did on it, and the menu a right click on a tab
/// or on the empty part of the bar asked for.
pub(super) fn strip(app: &mut PhotocraftApp, ui: &mut egui::Ui, cx: &mut BodyCx<'_>) {
    let ctx = ui.ctx().clone();
    let out = tabs(app, ui);
    let response = out.response.clone();
    // A floating document window's title bar dropped on the strip docks it (`document_windows`).
    if response.rect.is_positive() {
        app.dock_drop_rect = Some(response.rect);
    }
    let mut menu = cx.keep::<TabMenu>().clone();
    // The strip reports where the button came up; a drag that began elsewhere (a brush resize on the canvas, a tab) and
    // ends over the bar asks for no menu.
    let began_here = follow_secondary(&ctx, &response, out.hovered.is_some(), out.empty_context_release, &mut menu.pressed_here);
    let empty = out.empty_context_release.filter(|_| began_here);
    if let Some(asked) = apply(app, &ctx, out) {
        menu.asked = Some(asked);
        menu.on = MenuOn::Tab;
    } else if let Some(at) = empty
        && let Some(key) = active_key(app).filter(|&key| !view_floats(app, key))
    {
        menu.asked = Some((key, at));
        menu.on = MenuOn::EmptyBar;
    }
    // The bar's menu works on the active view: when another one becomes active, it closes instead of acting on the
    // view that was active when it opened.
    if menu.on == MenuOn::EmptyBar && menu.asked.is_some_and(|(key, _)| active_key(app) != Some(key)) {
        menu.asked = None;
    }
    tab_menu(app, ui, &mut menu.asked, menu.on, &response);
    *cx.keep::<TabMenu>() = menu;
}

/// Follows the secondary button through this pass's input, in order. `pressed_here` holds, from pass to pass,
/// whether it is held from a press on the empty part of `bar`: not on a tab or its close button (`over_tab`: the
/// strip reports a tab under the pointer at the end of this pass), nor on a menu or window over the bar. Returns
/// whether the press that the release at `release` ended was one: a pass can hold another press after that release.
fn follow_secondary(ctx: &egui::Context, bar: &Response, over_tab: bool, release: Option<Pos2>, pressed_here: &mut bool) -> bool {
    let latest = ctx.input(|i| i.pointer.latest_pos());
    let events: Vec<(Pos2, bool)> = ctx.input(|i| {
        let secondary = i.events.iter().filter_map(|event| match event {
            egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, .. } => Some((*pos, *pressed)),
            _ => None,
        });
        let mut events: Vec<_> = secondary.collect();
        if events.is_empty() {
            let frame = craft::ui::runtime::pointer::frame(ctx);
            let press = frame.press.filter(|press| press.button == craft::behavior::PointerButton::Secondary).map(|press| press.origin);
            let release = (frame.release == Some(craft::behavior::PointerButton::Secondary)).then_some(frame.pick_pos).flatten();
            // The frame does not order its press and release. With the button still down at the end of the pass, the
            // press is the later edge (the release ended a click of an earlier pass); with it up, the release is.
            let release_first = press.is_some() && release.is_some() && frame.buttons.contains(craft::behavior::Buttons::SECONDARY);
            if release_first && let Some(pos) = release {
                events.push((pos, false));
            }
            if let Some(pos) = press {
                events.push((pos, true));
            }
            if !release_first && let Some(pos) = release {
                events.push((pos, false));
            }
        }
        events
    });
    let mut began_here = false;
    for (pos, pressed) in events {
        if pressed {
            // The strip names the tab under the pointer where this pass left it: a press elsewhere in the pass (the
            // pointer moved on before the pass ended) has no answer, and counts for nothing.
            let off_tab = latest == Some(pos) && !over_tab;
            *pressed_here = off_tab && bar.rect.contains(pos) && ctx.layer_id_at(pos) == Some(bar.layer_id);
        } else {
            // A release whose press this strip never saw finds nothing left from an earlier click.
            let held = std::mem::take(pressed_here);
            if release == Some(pos) {
                began_here = held;
            }
        }
    }
    began_here
}

/// The tab strip: a tab per docked view, in document order (a document's views side by side), then one per file
/// still opening. The tab of the view the main canvas shows is selected, or the opening file whose progress is shown.
/// A document's views carry the same title, each with its own zoom.
pub(super) fn tabs(app: &PhotocraftApp, ui: &mut egui::Ui) -> DocumentTabsOutput<DocTab> {
    let selected = app.jobs.focus.map(DocTab::Opening).or_else(|| main_canvas_key(app).map(DocTab::View));
    show_tabs(app, ui, &docked_view_keys(app), true, selected)
}

/// The tab strip of pane `group` of Window › Arrange's n-up or Tile panes (docked group `group`): a tab per view of
/// that group, in document order, with the one the pane shows selected. The first pane's strip also holds the files
/// still opening, as the documents they open into join it.
pub(super) fn pane_tabs(app: &PhotocraftApp, ui: &mut egui::Ui, group: usize) -> DocumentTabsOutput<DocTab> {
    let Some(docked) = app.ui.document_windows.docked.get(group) else { return show_tabs(app, ui, &[], false, None) };
    let mut views: Vec<(usize, ViewKey)> = docked.documents.iter().filter_map(|&key| Some((document_index(app, key.doc)?, key))).collect();
    // A stable sort keeps a document's views side by side in the group's order.
    views.sort_by_key(|&(i, _)| i);
    let selected = docked.shown.or_else(|| docked.documents.first().copied()).map(DocTab::View);
    show_tabs(app, ui, &views, group == 0, selected)
}

/// A strip over the views at `views` (with their documents' session indices, in the order shown), then the files still
/// opening when `opening`, with `selected` selected.
fn show_tabs(app: &PhotocraftApp, ui: &mut egui::Ui, views: &[(usize, ViewKey)], opening: bool, selected: Option<DocTab>) -> DocumentTabsOutput<DocTab> {
    let docs = app.session.documents();
    let mut tabs: Vec<DocumentTab<DocTab>> = views
        .iter()
        .filter_map(|&(i, key)| {
            let st = docs.get(i)?;
            let zoom = view_of(app, key).map_or(100.0, |v| v.zoom * 100.0);
            let title = tab_title_at(app, i, zoom);
            let tab = DocumentTab::new(DocTab::View(key), title.clone()).tooltip(title).modified(st.is_dirty()).spaced_mark(true);
            // The overflow list names the document alone (#27808). Views of one document in the same bar keep their
            // titles there, which tell them apart by zoom.
            let shares_bar = views.iter().any(|&(_, other)| other.doc == key.doc && other != key);
            Some(if shares_bar { tab } else { tab.list_label(titled_name(app, st)) })
        })
        .collect();
    if opening {
        tabs.extend(
            crate::jobs_ui::open_tabs(app)
                .into_iter()
                .map(|(job, name, fraction)| DocumentTab::new(DocTab::Opening(job), name).progress(fraction).close_label(tl!("Cancel opening"))),
        );
    }
    let mut strip = DocumentTabs::new(tl!("Documents"), &tabs).reorderable(true).tear_off(true).large(crate::prefs_ui::large_tabs(app)).takes_files(true);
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
    let mut menu = ctx.data(|data| data.get_temp::<Option<(ViewKey, Pos2)>>(menu_key)).flatten();
    if let Some(asked) = apply(app, &ctx, out) {
        menu = Some(asked);
    }
    tab_menu(app, ui, &mut menu, MenuOn::Tab, &response);
    ctx.data_mut(|data| {
        if menu.is_some() {
            data.insert_temp(menu_key, menu);
        } else {
            data.remove::<Option<(ViewKey, Pos2)>>(menu_key);
        }
    });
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
                    menu = Some((key, request.pointer.unwrap_or(request.at)));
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
                activate_tab(app, key);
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

/// The menu for the document a right click (or the menu key) named, at the place the request gave, with the rows for
/// what the click was `on`. It closes when an entry runs, when it is dismissed and when its document is gone; the bar's
/// menu also closes when another view becomes active (`strip`). `menu` is the strip's open menu.
fn tab_menu(app: &mut PhotocraftApp, ui: &mut egui::Ui, menu: &mut Option<(ViewKey, Pos2)>, on: MenuOn, strip: &Response) {
    let Some((key, at)) = *menu else { return };
    let id = key.doc;
    // The menu goes with its view: a closed view's menu would name another view of the document, or the document.
    let Some(index) = document_index(app, id).filter(|_| views_of(app, id).contains(&key)) else {
        *menu = None;
        return;
    };
    let count = app.session.documents().len();
    let st = &app.session.documents()[index];
    let (has_path, credentials) = (st.path.is_some(), st.doc.content_credentials);
    let busy = app.ui.transform.is_some() || app.session.job_on(id).is_some();
    let items = tab_context_items(id, index, count, can_consolidate(app), has_path, credentials, busy);
    let mut entries = Vec::with_capacity(items.len() + TAB_MENU_SEPARATORS_AFTER.len());
    let mut separate = false;
    for (row, (label, command, _, enabled)) in items.iter().enumerate() {
        if on == MenuOn::Tab || !TAB_ONLY_COMMANDS.contains(command) {
            if std::mem::take(&mut separate) {
                entries.push(Entry::separator());
            }
            entries.push(Entry::new(row, tl!(*label)).enabled(*enabled));
        }
        separate |= TAB_MENU_SEPARATORS_AFTER.contains(&row);
    }
    let name = match on {
        MenuOn::Tab => tl!("Document Tab"),
        MenuOn::EmptyBar => tl!("Documents"),
    };
    let mut open = true;
    let picked = Menu::new(name).opened_by(strip, Trigger::Manual).anchor(Anchor::Point(at)).open(Bind::bound(&mut open)).pick(ui, &entries).picked;
    if !open || picked.is_some() {
        *menu = None;
    }
    if let Some((_, command, params, _)) = picked.and_then(|row| items.into_iter().nth(row)) {
        tab_item(app, ui.ctx(), key, command, params);
    }
}

/// Runs the tab menu's `command` (with `params`) for the tab of the view `key`. When its document has another view,
/// Close closes this view through the tab's guarded close ([`close_tab`]) and Move to New Window floats it; a
/// document's last view closes through `file.close`, as the menu bar's Close does. A view that is gone runs nothing.
pub(crate) fn tab_item(app: &mut PhotocraftApp, ctx: &egui::Context, key: ViewKey, command: &'static str, params: serde_json::Value) {
    if !views_of(app, key.doc).contains(&key) {
        return;
    }
    let others = views_of(app, key.doc).len() > 1;
    match command {
        "file.close" if others => close_tab(app, ctx, key),
        // Turning them off asks first; a script or an automation request runs the command itself.
        "file.setContentCredentials" if params["enabled"] == false => crate::dialogs::content_credentials_prompt::ask(app, key.doc),
        "window.arrange.floatInWindow" if others => run(app, ctx, command, json!({"document": key.doc.0, "view": key.view})),
        "file.closeAll" | "file.closeOthers" => {
            app.close_from_tab_menu = true;
            run(app, ctx, command, params);
            app.close_from_tab_menu = false;
        }
        _ => run(app, ctx, command, params),
    }
}

/// How many views the tabs, panes and windows show, at least one per open document: two views of one document are two
/// places for Consolidate All to gather.
pub(crate) fn view_count(app: &PhotocraftApp) -> usize {
    let windows = &app.ui.document_windows;
    let groups = || windows.docked.iter().chain(windows.floating.iter().map(|(group, _)| group));
    let views: usize = groups().map(|group| group.documents.len()).sum();
    // A document no group lists yet (before the document area's first layout) still has its one view, also while
    // another document's second view is already listed.
    let unlisted = app.session.documents().iter().filter(|st| !groups().any(|group| group.documents.iter().any(|k| k.doc == st.doc.id))).count();
    views + unlisted
}

/// Whether Consolidate All to Here has something to gather: two or more views that stand in several panes or with a
/// floating window among them. Tabs that all share one bar are gathered already (#27789).
pub(crate) fn can_consolidate(app: &PhotocraftApp) -> bool {
    let windows = &app.ui.document_windows;
    view_count(app) > 1 && (windows.docked.len() > 1 || !windows.floating.is_empty())
}

/// Rows of the document tab menu after which a separator is drawn: after Move to New Window, after
/// Open Document… (#11403) and before the Content Credentials entry (#27779), as in the reference.
pub(crate) const TAB_MENU_SEPARATORS_AFTER: [usize; 3] = [4, 6, 7];

/// The rows about one tab, which the menu on the empty part of the bar leaves out (#27776).
const TAB_ONLY_COMMANDS: [&str; 2] = ["window.arrange.floatInWindow", "file.revealInFinder"];

pub(crate) type TabMenuItem = (&'static str, &'static str, serde_json::Value, bool);

/// All tab actions go through the same guarded commands as the menu bar, including the
/// unsaved-changes prompt. The clicked tab's document `doc` (at `index` in the session's list now) is explicit even when
/// another document is active: the file commands name it by its index, Move to New Window by its id. `count` is the
/// number of open documents and `consolidate` whether there is something to gather (see [`can_consolidate`]).
/// `credentials` is the clicked document's own Content Credentials state, which the last entry switches (#27779); while
/// `busy`, a free transform in whichever document or a job running on the clicked one, that entry alone is greyed.
/// Order and separators follow the reference application (#11403); see [`TAB_MENU_SEPARATORS_AFTER`].
pub(crate) fn tab_context_items(doc: DocId, index: usize, count: usize, consolidate: bool, has_path: bool, credentials: bool, busy: bool) -> [TabMenuItem; 9] {
    let switch = if credentials { "Disable Content Credentials" } else { "Enable Content Credentials" };
    [
        ("Consolidate All to Here", "window.arrange.consolidateAllToTabs", json!({"keepFrontTab": true}), consolidate),
        ("Close", "file.close", json!({"document": index}), true),
        ("Close All", "file.closeAll", json!({}), true),
        ("Close Others", "file.closeOthers", json!({"document": index}), count > 1),
        ("Move to New Window", "window.arrange.floatInWindow", json!({"document": doc.0}), true),
        ("New Document…", "file.new", json!({}), true),
        ("Open Document…", "file.open", json!({}), true),
        (crate::menus::reveal_label(), "file.revealInFinder", json!({"document": index}), has_path),
        (switch, "file.setContentCredentials", json!({"document": index, "enabled": !credentials}), !busy),
    ]
}

/// Photoshop's tab title: "name @ 50% (Layer 1, RGB/8)" at `zoom` percent, with "(Layer 1, Layer Mask/8)" when the
/// mask is targeted, "(Layer 1, Quick Mask/8)" in Quick Mask mode and "(Layer 1, Red/8)" or "(Layer 1, Alpha 1/8)"
/// when a single colour or alpha channel is; "(Layer 1, Red/8...)" names the first of several targeted colour channels
/// (#28561), "(Cyan/8...)" the first of a Multichannel document's inks when all are targeted, "(Ink/8)" a spot channel
/// in a flat RGB document (#28473), and "(Layer 1, Filter Mask/8)" a smart filter mask in an 8- or 16-bit document
/// (#28512; a 32-bit document keeps the layer's title). The Background layer is named only with the composite targeted
/// in a document with other layers, "(Background, RGB/8)". No layer is named while several are selected and none of
/// these is the target. "[scaled]" follows while Pixel Aspect Ratio Correction stretches the view (#27921). The tab's
/// modified mark shows unsaved changes, so the text carries none.
pub(crate) fn tab_title_at(app: &PhotocraftApp, i: usize, zoom: f32) -> String {
    let scaled = if app.ui.view.display_aspect() == 1.0 { String::new() } else { format!(" {}", tl!("[scaled]")) };
    title_with(app, i, zoom, &scaled, true)
}

/// [`tab_title_at`] without "[scaled]" and without the proof's name, for a place that does not show the view: Print's
/// label.
pub(crate) fn unscaled_title_at(app: &PhotocraftApp, i: usize, zoom: f32) -> String {
    title_with(app, i, zoom, "", false)
}

/// The short name View › Proof Setup adds to the title while Proof Colors is on, "/Cyan" without the slash: "CMYK" for
/// Working CMYK, a plate's ink, "CMY", "Macintosh", the colour blindness type, else the proof profile's description
/// (Custom…). Internet Standard RGB and Monitor RGB show the profile's description until the choice is remembered
/// (#27959). `None` with Proof Colors off.
fn proof_name(app: &PhotocraftApp, doc: photocraft_doc::DocId) -> Option<String> {
    use photocraft_engine::color_cmds::ColorExt as _;
    use photocraft_engine::proof_sim::ProofKind;
    let view = app.session.color().proof_ref(doc).filter(|view| view.enabled)?;
    Some(match view.setup.kind {
        ProofKind::Plate(0) => tl!("Cyan").to_string(),
        ProofKind::Plate(1) => tl!("Magenta").to_string(),
        ProofKind::Plate(2) => tl!("Yellow").to_string(),
        ProofKind::Plate(_) => tl!("Black").to_string(),
        ProofKind::CmyPlate => tl!("CMY").to_string(),
        ProofKind::LegacyMacintoshRgb => tl!("Macintosh").to_string(),
        ProofKind::Protanopia => tl!("Protanopia").to_string(),
        ProofKind::Deuteranopia => tl!("Deuteranopia").to_string(),
        ProofKind::Profile if matches!(view.setup.name.as_str(), "working-cmyk" | "workingCmyk") => tl!("CMYK").to_string(),
        ProofKind::Profile => view.setup.profile.description.clone(),
    })
}

/// The title of [`tab_title_at`] with `scaled` after the mode part, before a save's progress; `proof` adds the proof's
/// name after the mode and depth.
fn title_with(app: &PhotocraftApp, i: usize, zoom: f32, scaled: &str, proof: bool) -> String {
    use photocraft_engine::channel_cmds::ChannelTarget;
    let zoom = super::tools::display_zoom(app, i).map_or(zoom, |zoom| zoom * 100.0);
    let Some(st) = app.session.documents().get(i) else { return String::new() };
    // Quick Mask mode targets the mask, not the layer (see `paint_target`): painting and Free
    // Transform change the red overlay, so the tab names it after the layer, as Photoshop's does.
    let quick_mask = st.channel_view.quick_mask_targeted(&st.doc);
    let active_layer = st.active_layer.and_then(|id| st.doc.layer(id)).filter(|l| !st.doc.is_background(l.id));
    let mask = app.session.active_index() == Some(i) && app.ui.mask_target && active_layer.is_some_and(|l| l.mask.is_some());
    // The Background stays out of `active_layer`: it is only named beside the composite, among other layers.
    let background = st
        .active_layer
        .and_then(|id| st.doc.layer(id))
        .filter(|l| st.doc.is_background(l.id) && st.doc.layers.len() > 1 && !quick_mask && st.channel_view.target == ChannelTarget::Composite);
    // A pending crop in default mode names the Crop Preview layer at depth 8 whatever the document's depth, as
    // Photoshop does (#17662). Measured on RGB and Lab documents with the composite targeted; the other modes and
    // targets keep the active layer.
    let crop_preview = app.session.active_index() == Some(i)
        && crate::crop_ui::previews_layer(app)
        && !mask
        && !quick_mask
        && st.channel_view.target == ChannelTarget::Composite
        && matches!(st.doc.mode, photocraft_doc::ColorMode::Rgb | photocraft_doc::ColorMode::Lab);
    // The Crop Preview layer keeps its title over a smart object whose filter mask is the target. The filter mask's
    // title was measured at 8 and 16 bits (#28512); a 32-bit document keeps the title it had.
    let filter_mask_target = !crop_preview && app.session.active_index() == Some(i) && app.filter_mask_targeted_for_document(st);
    let filter_mask = filter_mask_target && matches!(st.doc.depth.bits(), 8 | 16);
    let several = st.selected_layers().len() > 1 && !mask && !filter_mask_target && !quick_mask && st.channel_view.target == ChannelTarget::Composite;
    let layer = if crop_preview {
        format!("{}, ", tl!("Crop Preview"))
    } else {
        active_layer.or(background).filter(|_| !several).map(|l| format!("{}, ", l.name)).unwrap_or_default()
    };
    let bits = st.doc.depth.bits();
    let mode = if quick_mask {
        // Indexed Quick Mask omits the bit depth (#19009).
        let name = tl!("Quick Mask");
        if st.doc.mode == photocraft_doc::ColorMode::Indexed { name.to_string() } else { format!("{name}/{bits}") }
    } else if mask {
        format!("{}/{bits}", tl!("Layer Mask"))
    } else if filter_mask {
        format!("{}/{bits}", tl!("Filter Mask"))
    } else if crop_preview {
        format!("{}/8", mode_label(&st.doc))
    } else {
        st.tab_mode_and_depth()
    };
    // "RGB/8*" while the document's profile isn't the working space (#14240); the Assign Profile preview counts.
    let mark = if !quick_mask && !mask && !filter_mask && profile_mismatch(app, st) { "*" } else { "" };
    // A save in progress: "name @ 100% (Layer 1, RGB/16) - Saving 45%", as Photoshop does (#3389).
    let saving = crate::jobs_ui::save_progress(app, st.doc.id).map(|s| format!(" - {s}")).unwrap_or_default();
    let preview = if app.session.active_index() == Some(i) && crate::filter_dialog::convert_profile_previewing(app) {
        format!("/{}", tl!("Preview"))
    } else {
        String::new()
    };
    // The name follows the plain composite title only: a mask, a channel, Quick Mask, a pending crop and the Convert to
    // Profile preview keep their titles (not measured, #27962).
    let plain = !quick_mask && !mask && !filter_mask_target && !crop_preview && preview.is_empty() && st.channel_view.target == ChannelTarget::Composite;
    let proof = proof.then(|| proof_name(app, st.doc.id)).flatten().filter(|_| plain).map(|name| format!("/{name}")).unwrap_or_default();
    format!("{} @ {}% ({layer}{mode}{mark}{proof}{preview}){scaled}{saving}", titled_name(app, st), fmt_zoom(crate::i18n::framework_i18n(), zoom))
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

/// A document can have a docked tab and a second view in a floating window.
fn is_docked(app: &PhotocraftApp, doc: DocId) -> bool {
    app.ui.document_windows.docked.iter().any(|group| group.documents.iter().any(|key| key.doc == doc))
}

/// The documents with a tab in the main window, in document order: every one with a view not floating in its own
/// window.
pub(super) fn docked_document_indices(app: &PhotocraftApp) -> Vec<usize> {
    app.session.documents().iter().enumerate().filter(|(_, st)| is_docked(app, st.doc.id)).map(|(i, _)| i).collect()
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

/// The document the main window's single canvas shows: the active one, or while the active document floats the docked
/// one the strip showed last (its group's `shown`: Float in Window leaves the last tab there, #16892), else the first
/// docked one.
pub(crate) fn main_canvas_document(app: &PhotocraftApp) -> Option<usize> {
    let active = app.session.active()?;
    if is_docked(app, active.doc.id) {
        return app.session.active_index();
    }
    let docked = docked_document_indices(app);
    let shown = app.ui.document_windows.docked.first().and_then(|group| group.shown).and_then(|key| document_index(app, key.doc));
    shown.filter(|idx| docked.contains(idx)).or_else(|| docked.first().copied())
}

/// The strip's group keeps the docked view the strip shows (the active document's front view), so it stays on that tab
/// once the active document floats ([`main_canvas_document`]).
pub(super) fn remember_shown_tab(app: &mut PhotocraftApp) {
    let Some(active) = app.session.active_index().and_then(|idx| front_key(app, idx)) else { return };
    if let Some(group) = app.ui.document_windows.docked.iter_mut().find(|group| group.documents.contains(&active))
        && group.shown != Some(active)
    {
        group.shown = Some(active);
    }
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
#[path = "proof_title_tests.rs"]
mod proof_title_tests;

#[cfg(test)]
#[path = "../canvas_scaled_title_tests.rs"]
mod canvas_scaled_title_tests;

#[cfg(test)]
#[path = "../file_info_copyright_title_tests.rs"]
mod file_info_copyright_title_tests;

#[cfg(test)]
#[path = "document_tab_overflow_names_tests.rs"]
mod document_tab_overflow_names_tests;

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
#[path = "../tab_title_filter_mask_tests.rs"]
mod tab_title_filter_mask_tests;

#[cfg(test)]
#[path = "../tab_title_channel_target_tests.rs"]
mod tab_title_channel_target_tests;

#[cfg(test)]
#[path = "../tab_title_several_channels_tests.rs"]
mod tab_title_several_channels_tests;

#[cfg(test)]
#[path = "../tab_title_ink_target_tests.rs"]
mod tab_title_ink_target_tests;

#[cfg(test)]
#[path = "convert_profile_preview_title_tests.rs"]
mod convert_profile_preview_title_tests;

#[cfg(test)]
#[path = "tab_title_multichannel_tests.rs"]
mod tab_title_multichannel_tests;

#[cfg(test)]
#[path = "tab_unsaved_mark_spacing_tests.rs"]
mod tab_unsaved_mark_spacing_tests;

#[cfg(test)]
#[path = "document_tab_shrink_tests.rs"]
mod document_tab_shrink_tests;

#[cfg(test)]
#[path = "document_tab_background_title_tests.rs"]
mod document_tab_background_title_tests;

#[cfg(test)]
#[path = "tab_switch_scroll_range_tests.rs"]
mod tab_switch_scroll_range_tests;

#[cfg(test)]
#[path = "document_tab_tooltip_tests.rs"]
mod document_tab_tooltip_tests;

#[cfg(test)]
#[path = "document_tab_zoom_separator_tests.rs"]
mod document_tab_zoom_separator_tests;
