use std::cell::RefCell;
use std::rc::Rc;

use craft::menu::{Backend, CommandRef, Dispatch, Event, ItemRole, MenuBar, MenuRole, Node};
use egui_kittest::Harness;
use serde_json::json;

use super::*;

type Synced = Rc<RefCell<Vec<MenuBar>>>;
type Events = Rc<RefCell<Vec<Event>>>;

struct Fake {
    synced: Synced,
    events: Events,
}

impl Backend for Fake {
    fn sync(&mut self, bar: &MenuBar) {
        self.synced.borrow_mut().push(bar.clone());
    }
    fn drain(&mut self) -> Vec<Event> {
        std::mem::take(&mut *self.events.borrow_mut())
    }
    fn attach(&mut self, _dispatch: Dispatch) {}
}

fn app(doc: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    if doc {
        app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        app.sync_views();
    }
    app
}

/// The whole app on its own context, with a Mac menu over a fake backend.
fn harness(doc: bool) -> (Harness<'static, Box<PhotocraftApp>>, Synced, Events) {
    let (synced, events): (Synced, Events) = Default::default();
    let backend = Fake { synced: synced.clone(), events: events.clone() };
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        if doc {
            app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
            app.sync_views();
        }
        app.services.native_menu = Some(NativeMenu::new(Box::new(backend)));
        app
    });
    h.run_steps(2);
    (h, synced, events)
}

/// A menu click: the event the backend reports, polled before the frame like the app's input hook does.
fn click(h: &mut Harness<'static, Box<PhotocraftApp>>, events: &Events, id: &str) {
    events.borrow_mut().push(Event::Click(CommandRef::new(id)));
    let ctx = h.ctx.clone();
    poll(h.state_mut(), &ctx);
    h.run_steps(3);
}

fn laid(app: &mut PhotocraftApp) -> Layout {
    let ctx = app.ctx().clone();
    laid_out(app, &ctx)
}

/// Native sync uses the committed preference even if the current pass built an English menu model.
#[test]
fn native_menu_sync_uses_the_selected_language() {
    let Some(lang) = crate::i18n::Lang::from_code("zh-hans") else { return };
    let (mut h, synced, _) = harness(true);
    let ctx = h.ctx.clone();
    let app = h.state_mut();
    app.run("prefs.set", json!({"values": {"interface.language": "en"}})).unwrap();
    sync(app, &ctx);
    app.run("prefs.set", json!({"values": {"interface.language": "zh-hans"}})).unwrap();
    crate::i18n::with_language(crate::i18n::Lang::EN, || {
        assert_eq!(items::model(app, &ctx).bar.menu(MenuRole::Window).unwrap().title, "Window");
        sync(app, &ctx);
        assert_eq!(crate::i18n::current(), crate::i18n::Lang::EN);
    });

    let bars = synced.borrow();
    let bar = bars.last().unwrap();
    assert_eq!(bar.menu(MenuRole::Window).unwrap().title, "窗口");
    let menu = bar.menu(MenuRole::App).unwrap();
    let labels: Vec<&str> = menu
        .children
        .iter()
        .filter_map(|node| match node {
            Node::Item(item) => Some(item.label.as_str()),
            Node::Submenu { label, .. } | Node::Standard { label, .. } => Some(label.as_str()),
            _ => None,
        })
        .collect();
    for (source, translated) in [("Settings", "设置"), ("Services", "服务"), ("Hide Others", "隐藏其他"), ("Show All", "全部显示")] {
        assert_eq!(labels.iter().filter(|&&label| label == translated).count(), 1, "{translated}: {labels:?}");
        assert!(!labels.contains(&source), "stale English label {source}: {labels:?}");
    }
    for template in ["About {app}", "Hide {app}", "Quit {app}"] {
        let expected = crate::i18n::fmt(crate::i18n::tr(lang, template), &[("app", APP_NAME)]);
        assert_eq!(labels.iter().filter(|&&label| label == expected).count(), 1, "{expected}: {labels:?}");
    }
}

/// The ThemeMenu submenu lands in the app menu's Appearance, the current theme checked.
#[test]
fn themes_move_to_the_app_menus_appearance() {
    let mut a = app(false);
    // The menu's checked row is the saved choice, which picking a theme sets.
    let ctx = a.ctx().clone();
    let classic = crate::theme::AppTheme::classic().command();
    crate::menus::invoke(&mut a, &ctx, &classic.id, classic.params.clone()).unwrap();
    let layout = laid(&mut a);
    let app_menu = layout.bar.menu(MenuRole::App).unwrap();
    let appearance = app_menu.children.iter().find(|n| matches!(n, Node::Submenu { role: Some(ItemRole::Appearance), .. }));
    assert!(appearance.is_some(), "an Appearance submenu in the app menu");
    let checked = |c: CommandRef| layout.bar.find(&c).and_then(|it| it.kind.checked());
    assert_eq!(checked(crate::theme::AppTheme::classic().command()), Some(true));
    assert_eq!(checked(crate::theme::AppTheme::pro().command()), Some(false));
    let window = layout.bar.menu(MenuRole::Window).unwrap();
    assert!(window.children.iter().all(|n| !matches!(n, Node::Submenu { role: Some(ItemRole::Appearance), .. })), "Theme left the Window menu");
}

/// A Language row fires `app.language {lang}`: the preference is stored, the old `sr` id still
/// switches, and an unknown code is an error.
#[test]
fn the_app_menu_switches_the_ui_language() {
    // The offered languages are the embedded catalogs'.
    if !crate::i18n::needs_catalogs() {
        return;
    }
    let mut a = app(false);
    let ctx = a.ctx().clone();
    // PLAN: assumed the fired command is `app.language` with `{"lang": code}` (top-w12's `LanguageChoice` handling in `invoke`).
    let set = |a: &mut PhotocraftApp, code: &str| crate::menus::invoke(a, &ctx, "app.language", json!({"lang": code}));
    set(&mut a, "fr").unwrap();
    assert_eq!(a.session.prefs().interface.language, "fr");
    set(&mut a, "sr").unwrap();
    assert_eq!(a.session.prefs().interface.language, "sr-latn", "the old Serbian id still switches");
    set(&mut a, "auto").unwrap();
    assert_eq!(a.session.prefs().interface.language, "auto");
    assert!(set(&mut a, "xx-nope").is_err(), "an unknown code is an error");
}

/// #1354: a dialog is modal for the menu bar too. Its rows are greyed (view navigation aside), and
/// a click that arrives anyway doesn't run under the dialog.
#[test]
fn an_open_dialog_blocks_menu_clicks_except_view_navigation() {
    let (mut h, synced, events) = harness(true);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "image.imageSize", json!({})).unwrap();
    h.run_steps(2);
    assert!(h.state().dialog_open(), "Image Size opened its dialog");
    let size = |app: &PhotocraftApp| app.session.active().map(|d| (d.doc.size.width, d.doc.size.height));
    let zoom = h.state().ui.views[0].zoom;
    click(&mut h, &events, "image.imageRotation.90cw");
    click(&mut h, &events, "view.zoomIn");
    assert_eq!(size(h.state()), Some((64, 48)), "the rotation didn't run under the dialog");
    assert!(h.state().ui.views[0].zoom > zoom, "Zoom In still works under a dialog");
    let find = |id: &str| synced.borrow().last().and_then(|b| b.find(&CommandRef::new(id)).map(|it| it.enabled));
    assert_eq!(find("image.imageRotation.90cw"), Some(false));
    assert_eq!(find("view.zoomIn"), Some(true));
    // With the dialog closed the rows come back.
    let id = h.state().framework.dialogs.stack().top().unwrap();
    h.state_mut().framework.dialogs.cancel_by_id(&ctx, id);
    h.run_steps(3);
    assert_eq!(find("image.imageRotation.90cw"), Some(true));
}

fn type_layer(app: &mut PhotocraftApp, ctx: &egui::Context) -> photocraft_doc::LayerId {
    let id = photocraft_doc::LayerId(app.run("type.create", json!({"text": "Hello", "size": 12, "x": 4, "y": 24})).unwrap()["layer"].as_u64().unwrap());
    crate::menus::invoke(app, ctx, "type.editText", json!({})).unwrap();
    id
}

fn type_text(app: &PhotocraftApp, id: photocraft_doc::LayerId) -> String {
    match &app.session.active().unwrap().doc.layer(id).unwrap().content {
        photocraft_doc::LayerContent::Text(t) => t.text.clone(),
        _ => panic!("type layer changed kind"),
    }
}

/// Edit › Cut while editing type cuts the editor's selection (#1355): the click is fired `edit.cut`
/// and the focused editor takes it.
#[test]
fn cut_selected_type_from_native_menu_matches_keyboard_cut() {
    let (mut h, synced, events) = harness(true);
    let ctx = h.ctx.clone();
    let id = type_layer(h.state_mut(), &ctx);
    h.run_steps(2);
    let edit = h.state().ui.text_edit.as_ref().unwrap();
    assert_eq!((edit.anchor, edit.caret), (0, 5));
    assert_eq!(synced.borrow().last().unwrap().find(&CommandRef::new("edit.cut")).map(|it| it.enabled), Some(true), "Cut is enabled for selected characters");
    click(&mut h, &events, "edit.cut");
    assert!(type_text(h.state(), id).is_empty());
    let edit = h.state().ui.text_edit.as_ref().unwrap();
    assert_eq!((edit.anchor, edit.caret), (0, 0));
    assert!(h.state().session.clipboard.is_none(), "text Cut must not copy rendered pixels");
    assert_eq!(synced.borrow().last().unwrap().find(&CommandRef::new("edit.cut")).map(|it| it.enabled), Some(false), "Cut is disabled at an empty caret");
}

/// Select › All, Edit › Copy and Edit › Paste work on the text being typed, not on pixels (#2893).
#[test]
fn copy_and_paste_type_from_native_menu() {
    let (mut h, synced, events) = harness(true);
    let ctx = h.ctx.clone();
    let id = type_layer(h.state_mut(), &ctx);
    if let Some(e) = h.state_mut().ui.text_edit.as_mut() {
        (e.anchor, e.caret) = (5, 5);
    }
    let layers = h.state().session.active().unwrap().doc.layers.len();
    click(&mut h, &events, "select.all");
    let edit = h.state().ui.text_edit.as_ref().unwrap();
    assert_eq!((edit.anchor, edit.caret), (0, 5), "Select › All selects the characters");
    let enabled = |c: &str| synced.borrow().last().unwrap().find(&CommandRef::new(c)).map(|it| it.enabled);
    assert_eq!((enabled("edit.copy"), enabled("edit.paste")), (Some(true), Some(true)));
    click(&mut h, &events, "edit.copy");
    assert!(h.state().session.clipboard.is_none(), "text Copy must not copy rendered pixels");
    // The window answers Paste's request with the clipboard text; it replaces the selection.
    h.event(egui::Event::Paste("World".into()));
    h.run_steps(3);
    assert_eq!(type_text(h.state(), id), "World");
    assert_eq!(h.state().session.active().unwrap().doc.layers.len(), layers, "no pixel layer was pasted");
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
}

/// Without a type edit, Cut is the pixel clipboard command.
#[test]
fn native_cut_without_type_edit_keeps_pixel_clipboard_behavior() {
    let (mut h, synced, events) = harness(false);
    h.state_mut().run("file.new", json!({"width": 4, "height": 4, "background": "transparent"})).unwrap();
    h.state_mut().run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    h.state_mut().run("select.all", json!({})).unwrap();
    h.run_steps(2);
    assert_eq!(synced.borrow().last().unwrap().find(&CommandRef::new("edit.cut")).map(|it| it.enabled), Some(true));
    click(&mut h, &events, "edit.cut");
    assert_eq!(h.state_mut().run("document.pixel", json!({"x": 1, "y": 1})).unwrap(), json!([0.0, 0.0, 0.0, 0.0]));
    let clip = h.state().session.clipboard.as_ref().unwrap();
    assert_eq!((clip.bounds.width(), clip.bounds.height()), (4, 4));
    let mut px = vec![[0u8; 4]; 16];
    clip.surface.read_rgba8_into(clip.bounds, &mut px);
    assert_eq!(px, vec![[255u8, 0, 0, 255]; 16]);
    assert!(h.state().ui.text_edit.is_none());
}

#[test]
fn opening_or_closing_a_workspace_without_input_rebuilds_the_menus() {
    let mut app = app(true);
    let ctx = app.ctx().clone();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#808080"})).unwrap();
    let closed = crate::menus::facts::key(&app);
    crate::gallery_ui::open(&mut app).unwrap();
    let open = crate::menus::facts::key(&app);
    assert_ne!(open, closed, "the menus grey out when an agent opens Filter Gallery");
    let id = app.framework.dialogs.stack().top().unwrap();
    app.framework.dialogs.cancel_by_id(&ctx, id);
    assert_eq!(crate::menus::facts::key(&app), closed, "and come back when it is cancelled");
}

/// The Contextual Task Bar's tick follows the bar when its Hide bar or `ui.set` turns it off without a menu click
/// (#15489).
#[test]
fn the_task_bar_tick_follows_the_bar_hidden_without_a_menu_click() {
    let (mut h, synced, _) = harness(true);
    let ticked = |synced: &Synced| {
        let bar = synced.borrow().last().cloned().expect("menus synced");
        bar.find(&CommandRef::new("window.panel.contextualTaskBar")).and_then(|it| it.kind.checked())
    };
    assert_eq!(ticked(&synced), Some(true));
    h.state_mut().ui.panels.context_task_bar = false;
    h.run_steps(2);
    assert_eq!(ticked(&synced), Some(false), "unticked once the bar is hidden");
    h.state_mut().ui.panels.context_task_bar = true;
    h.run_steps(2);
    assert_eq!(ticked(&synced), Some(true), "ticked again once it shows");
}

/// The menus follow the preferences they show, even when they change without input (settings merged from another
/// instance), and not the tool and colour preferences the app saves on every change.
#[test]
fn the_menu_state_follows_the_preferences_the_rows_show() {
    let mut app = app(false);
    let shown = crate::menus::facts::key(&app);
    app.session.edit_prefs(|p| {
        p.selected_tool = json!("Brush");
        p.tool_colors = Default::default();
    });
    assert_eq!(crate::menus::facts::key(&app), shown, "the saved tool and colours are not in the menus");

    app.session.edit_prefs(|p| p.menus.hidden.push("filter.blur.gaussian".into()));
    let hidden = crate::menus::facts::key(&app);
    assert_ne!(hidden, shown, "Edit › Menus hides a row");
    app.session.edit_prefs(|p| p.export.quick_export_format = photocraft_engine::prefs::QuickExportFormat::Jpg);
    assert_ne!(crate::menus::facts::key(&app), hidden, "the Quick Export label names the format");
}

/// ⌘H Hides PhotoCraft (opt-in): Hide takes ⌘H and View › Extras moves to ⌃⌘H, in the menu and in the keymap, with
/// no input (a `prefs.set`); a key the user gives Extras still wins. Off, Extras keeps ⌘H. The keymap is
/// the host's: the Mac's rule is checked on every host in `hide_takes_cmd_h_only_from_the_moved_extras`.
#[test]
#[cfg(target_os = "macos")]
fn cmd_h_hides_photocraft_and_extras_moves() {
    let (mut h, synced, _) = harness(true);
    let shortcut = |synced: &Synced, id: CommandRef| synced.borrow().last().cloned().expect("menus synced").find(&id).and_then(|it| it.shortcut);
    let extras = || crate::shortcut_dispatch::keymap_command("view.extras");
    let hide = || craft::menu::Builtin::Hide.command();
    let key = |s: &str| craft::menu::Chord::parse(s).unwrap();
    assert_eq!(shortcut(&synced, extras()), Some(key("Cmd+H")), "off by default");
    assert_eq!(shortcut(&synced, hide()), Some(key("Ctrl+Cmd+H")), "by default");
    assert_eq!(holder(&h.ctx, &key("Cmd+H")), Some(extras()), "the key runs Extras");

    h.state_mut().session.edit_prefs(|p| p.interface.cmd_h_hides_app = true);
    h.run_steps(3);
    assert_eq!(shortcut(&synced, extras()), Some(key("Ctrl+Cmd+H")));
    assert_eq!(shortcut(&synced, hide()), Some(key("Cmd+H")));
    assert_eq!(holder(&h.ctx, &key("Ctrl+Cmd+H")), Some(extras()), "the key runs Extras");
    // Content-Aware Fill's Hide Sampling Area keeps ⌘H inside its workspace; it doesn't keep Hide off ⌘H.
    assert!(holder(&h.ctx, &key("Cmd+H")).is_none_or(|c| c.id.starts_with("fill.")), "no app-wide command has ⌘H");

    h.state_mut().run("edit.keyboardShortcuts", json!({"set": {"view.extras": "Cmd+H"}, "allowUnknown": true})).unwrap();
    h.run_steps(3);
    assert_eq!(shortcut(&synced, hide()), Some(key("Ctrl+Cmd+H")));
    assert_eq!(shortcut(&synced, extras()), Some(key("Cmd+H")));
}

/// Off macOS the preference does nothing, even set anyway: Extras keeps its key in the menu and in the keymap, where
/// Ctrl is Cmd, so the Mac layout's Hide never takes it.
#[test]
#[cfg(not(target_os = "macos"))]
fn cmd_h_hides_photocraft_does_nothing_off_macos() {
    let (mut h, synced, _) = harness(true);
    let shortcut = |synced: &Synced, id: CommandRef| synced.borrow().last().cloned().expect("menus synced").find(&id).and_then(|it| it.shortcut);
    let extras = || crate::shortcut_dispatch::keymap_command("view.extras");
    let hide = || craft::menu::Builtin::Hide.command();
    let key = |s: &str| craft::menu::Chord::parse(s).unwrap();
    for on in [false, true] {
        h.state_mut().session.edit_prefs(|p| p.interface.cmd_h_hides_app = on);
        h.run_steps(3);
        assert_eq!(shortcut(&synced, extras()), Some(key("Cmd+H")), "pref {on}");
        assert_eq!(holder(&h.ctx, &key("Cmd+H")), Some(extras()), "pref {on}: the key runs Extras");
        assert_ne!(shortcut(&synced, hide()), Some(key("Cmd+H")), "pref {on}");
    }
}

/// The Mac menu's rule, on any host: the layout over a keymap as a Mac has it, with and without the preference, and
/// with keys of the user's.
#[test]
fn hide_takes_cmd_h_only_from_the_moved_extras() {
    use craft::menu::{Builtin, Chord, Item, Menu};
    let key = |s: &str| Chord::parse(s).unwrap();
    let extras = || crate::shortcut_dispatch::keymap_command("view.extras");
    // Hide's key in a bar whose Extras has `extras_key`, with `user_cmd_h` as `keys_under` takes it.
    let hide = |extras_key: Option<&str>, user_cmd_h: Option<Option<CommandRef>>, held: &[(&str, CommandRef)]| {
        let held: Vec<(Chord, CommandRef)> = held.iter().map(|(k, c)| (key(k), c.clone())).chain(extras_key.map(|k| (key(k), extras()))).collect();
        let keys = keys_under(user_cmd_h, |chord| held.iter().find(|(k, _)| k == chord).map(|(_, c)| c.clone()));
        let mut row = Item::new(extras(), "Extras");
        row.shortcut = extras_key.map(key);
        let bar = MenuBar::new(vec![Menu::new("View", vec![row.into()])]);
        let bar = mac_layout(&bar, &LayoutOptions::new(APP_NAME).keys(&keys)).bar;
        assert_eq!(bar.find(&extras()).and_then(|it| it.shortcut), extras_key.map(key), "the layout leaves Extras its key");
        bar.find(&Builtin::Hide.command()).and_then(|it| it.shortcut)
    };
    let tint = || CommandRef::new("fill.hide_tint");
    let fill = [("Cmd+H", tint())];
    let no_own = Some(None);

    // Off: Extras has ⌘H, by default, and Hide moves to ⌃⌘H.
    assert_eq!(hide(Some("Cmd+H"), None, &[]), Some(key("Ctrl+Cmd+H")));
    // On: Extras moved to ⌃⌘H and Hide has ⌘H, also while a workspace's scoped command holds it.
    assert_eq!(hide(Some("Ctrl+Cmd+H"), no_own.clone(), &[]), Some(key("Cmd+H")));
    assert_eq!(hide(Some("Ctrl+Cmd+H"), no_own.clone(), &fill), Some(key("Cmd+H")));
    // On, Extras unbound or on a key of the user's that isn't ⌘H: Hide has ⌘H.
    assert_eq!(hide(None, no_own.clone(), &[]), Some(key("Cmd+H")));
    assert_eq!(hide(Some("Cmd+Alt+E"), no_own, &[]), Some(key("Cmd+H")));
    // On, ⌘H given back to Extras or to another command by the user: Hide keeps off it.
    assert_eq!(hide(Some("Cmd+H"), Some(Some(extras())), &[]), Some(key("Ctrl+Cmd+H")));
    let other = || CommandRef::new("layer.hide");
    assert_eq!(hide(Some("Ctrl+Cmd+H"), Some(Some(other())), &[("Cmd+H", other())]), None, "both keys are the user's or Extras'");
}

/// [`user_cmd_h`] finds ⌘H among the keys the user set, as a main or a further key, however it is spelled.
#[test]
fn user_cmd_h_reads_the_users_own_keys() {
    let mut p = photocraft_engine::prefs::Preferences::default();
    assert_eq!(user_cmd_h(&p), None, "a default is not the user's key");
    p.shortcuts.insert("layer.hide".into(), "command+h".into());
    assert_eq!(user_cmd_h(&p), Some(crate::shortcut_dispatch::keymap_command("layer.hide")));
    p.shortcuts.clear();
    p.alternate_shortcuts.insert("edit.copy".into(), vec!["F9".into(), "Cmd+H".into()]);
    assert_eq!(user_cmd_h(&p), Some(crate::shortcut_dispatch::keymap_command("edit.copy")));
}

/// The standard Mac items (the app menu's Services, Hide, Hide Others, Show All; the Window menu's Minimize, Zoom, Bring
/// All to Front) appear once in the Mac model, which the layout builds from the source bar in one pass.
#[test]
fn the_mac_model_lists_each_standard_item_once() {
    fn count(nodes: &[Node], found: &mut Vec<String>) {
        for node in nodes {
            match node {
                Node::Standard { kind, .. } => found.push(format!("{kind:?}")),
                Node::Item(item) if item.command.id.starts_with("craft-menu.") => found.push(item.command.id.clone()),
                Node::Submenu { children, .. } => count(children, found),
                _ => {}
            }
        }
    }
    let mut a = app(false);
    craft::ui::testing::windows::set_os(a.ctx(), craft::host::target::Os::Mac);
    let ctx = a.ctx().clone();
    let held = (*crate::menus::items::model(&mut a, &ctx).bar).clone();
    for layout in [laid(&mut a).bar, held] {
        let mut found = Vec::new();
        layout.menus.iter().for_each(|menu| count(&menu.children, &mut found));
        assert!(found.len() >= 6, "the Mac layout adds the system items: {found:?}");
        let mut unique = found.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), found.len(), "a system item listed twice: {found:?}");
    }
}

/// Help search and the command palette list each open document once.
#[test]
fn help_search_lists_each_open_document_once() {
    let mut a = app(true);
    a.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    a.sync_views();
    let ctx = a.ctx().clone();
    let entries = crate::menus::help_entries(&mut a, &ctx);
    let mut ids: Vec<String> = entries.iter().map(|e| e.command().id.clone()).filter(|id| id.starts_with(crate::menus::DOCUMENT_ITEM)).collect();
    assert_eq!(ids.len(), 2, "one entry per open document: {ids:?}");
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 2);
}

/// #27926: the Mac row greyed at square pixels has no key equivalent while its command may still run, so AppKit has no
/// item to swallow a ⌘ shortcut assigned to it; at another ratio the row is enabled and shows the shortcut.
#[test]
fn the_greyed_correction_row_gives_up_its_key_equivalent_at_square_pixels() {
    const CORRECTION: &str = "view.pixelAspectRatioCorrection";
    let (mut h, synced, _) = harness(true);
    h.state_mut().session.edit_prefs(|prefs| {
        prefs.shortcuts.insert(CORRECTION.into(), "Cmd+Alt+Shift+J".into());
    });
    h.run_steps(3);
    let row = |synced: &Synced| {
        let bar = synced.borrow().last().cloned().expect("menus synced");
        let it = bar.find(&CommandRef::new(CORRECTION)).expect("the item is in the menu");
        (it.enabled, it.shortcut)
    };
    assert_eq!(row(&synced), (false, None), "Square: greyed, no shortcut");

    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "view.pixelAspectRatio.anamorphic2To1", json!({})).unwrap();
    h.run_steps(3);
    let (enabled, shortcut) = row(&synced);
    assert!(enabled && shortcut.is_some(), "another ratio: enabled with its shortcut");

    crate::menus::invoke(h.state_mut(), &ctx, "view.pixelAspectRatio.square", json!({})).unwrap();
    h.run_steps(3);
    assert_eq!(row(&synced), (false, None), "back at Square the shortcut goes again");
}

/// #9950: View › Pixel Aspect Ratio lists the saved ratios, so adding or deleting one, even one
/// not in use, rebuilds the menus.
#[test]
fn saving_or_deleting_a_pixel_aspect_ratio_rebuilds_the_menus() {
    let mut app = app(true);
    let ctx = egui::Context::default();
    let before = crate::menus::facts::key(&app);
    crate::menus::invoke(&mut app, &ctx, "view.pixelAspectRatio.custom", json!({"name": "Cinema", "ratio": 1.25})).unwrap();
    crate::menus::invoke(&mut app, &ctx, "view.pixelAspectRatio.square", json!({})).unwrap();
    let saved = crate::menus::facts::key(&app);
    assert_ne!(saved, before, "a saved ratio is a new menu item");
    crate::menus::invoke(&mut app, &ctx, "view.pixelAspectRatio.custom", json!({"delete": "Cinema"})).unwrap();
    assert_ne!(crate::menus::facts::key(&app), saved, "deleting a ratio not in use removes its item");
}
