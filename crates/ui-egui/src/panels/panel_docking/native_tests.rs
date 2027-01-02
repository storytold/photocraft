//! Floating panels in their own OS windows. A stand-in for the window system runs each native
//! window's frame on the harness's context with its own input and desktop rect, as eframe does, around
//! the whole app's frame.

use super::*;
use craft::behavior::monitor::{Monitor, MonitorKey};
use craft::menu::{Backend, Chord, Dispatch, Event as MenuEvent, MenuBar};
use craft::ui::patterns::presets::PresetBrowser;
use craft::window::system::FakeSystem;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, ViewportId, pos2, vec2};
use egui_kittest::Harness;
use serde_json::json;
use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

/// Where the main window's content sits on the desktop.
const ORIGIN: Pos2 = pos2(200.0, 100.0);

struct Window {
    rect: Rect,
    events: Vec<Event>,
    /// The window asked for the clipboard text.
    paste_requested: bool,
    hidden: bool,
    /// The window's access tree nodes, as of its last pass.
    nodes: HashMap<egui::accesskit::NodeId, egui::accesskit::Node>,
    /// Physical pixels per point of the monitor the window is on.
    scale: f32,
}

#[derive(Default)]
struct Host {
    windows: HashMap<ViewportId, Window>,
    /// The window with the keyboard; `None` is the main window.
    focus: Option<ViewportId>,
    time: f64,
    size: egui::Vec2,
}

impl Host {
    fn infos(&self) -> egui::ViewportIdMap<egui::ViewportInfo> {
        let info = |rect: Rect, focused: bool, scale: f32| egui::ViewportInfo {
            inner_rect: Some(rect),
            outer_rect: Some(rect),
            focused: Some(focused),
            native_pixels_per_point: Some(scale),
            ..Default::default()
        };
        std::iter::once((ViewportId::ROOT, info(Rect::from_min_size(ORIGIN, self.size), self.focus.is_none(), 1.0)))
            .chain(self.windows.iter().map(|(id, window)| (*id, info(window.rect, self.focus == Some(*id), window.scale))))
            .collect()
    }

    fn render(host: &RefCell<Self>, ctx: &egui::Context, mut viewport: egui::ImmediateViewport<'_>) {
        let id = viewport.ids.this;
        let input = {
            let mut host = host.borrow_mut();
            let builder = &viewport.builder;
            let rect = Rect::from_min_size(builder.position.unwrap_or_default(), builder.inner_size.unwrap_or(vec2(300.0, 200.0)));
            host.windows.entry(id).or_insert(Window { rect, events: Vec::new(), paste_requested: false, hidden: false, nodes: HashMap::new(), scale: 1.0 });
            let (viewports, focused, time) = (host.infos(), host.focus == Some(id), host.time);
            let window = host.windows.get_mut(&id).expect("just added");
            egui::RawInput {
                viewport_id: id,
                viewports,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, window.rect.size())),
                events: std::mem::take(&mut window.events),
                focused,
                time: Some(time),
                ..Default::default()
            }
        };
        let mut full = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
        full.textures_delta.clear();
        let mut host = host.borrow_mut();
        if let (Some(update), Some(window)) = (full.platform_output.accesskit_update.take(), host.windows.get_mut(&id)) {
            window.nodes.extend(update.nodes);
        }
        for (target, output) in &full.viewport_output {
            if output.commands.contains(&egui::ViewportCommand::Focus) && host.focus.is_none_or(|f| host.windows.contains_key(&f)) {
                host.focus = (*target != ViewportId::ROOT).then_some(*target);
            }
            let Some(window) = host.windows.get_mut(target) else { continue };
            for command in &output.commands {
                match command {
                    egui::ViewportCommand::OuterPosition(pos) => window.rect = Rect::from_min_size(*pos, window.rect.size()),
                    egui::ViewportCommand::InnerSize(size) => window.rect = Rect::from_min_size(window.rect.min, *size),
                    egui::ViewportCommand::RequestPaste => window.paste_requested = true,
                    _ => {}
                }
            }
        }
    }
}

struct Desktop {
    h: Harness<'static, Box<PhotocraftApp>>,
    host: Rc<RefCell<Host>>,
}

impl Desktop {
    /// The whole app in an eframe harness whose floated panels open OS windows on the stand-in host.
    fn new(app: Box<PhotocraftApp>) -> Self {
        Self::on(app, None)
    }

    /// [`Desktop::new`] on a desktop whose window system lists `monitors` from the app's first frame,
    /// as the desktop app's (`embed::listed_monitors`) lists winit's.
    fn with_monitors(app: Box<PhotocraftApp>, monitors: Vec<Monitor>) -> Self {
        let system = FakeSystem::new();
        system.set_monitors(monitors);
        Self::on(app, Some(Arc::new(system)))
    }

    /// [`Desktop::new`] with the window system `windows` (`None`: the headless default).
    fn on(app: Box<PhotocraftApp>, windows: Option<Arc<FakeSystem>>) -> Self {
        Self::built(move |_| app, windows)
    }

    /// [`Desktop::on`] with an app that `make` builds on the harness's own context, for what reads the app's context.
    fn built(make: impl FnOnce(egui::Context) -> Box<PhotocraftApp> + 'static, windows: Option<Arc<FakeSystem>>) -> Self {
        let size = vec2(1400.0, 900.0);
        let host = Rc::new(RefCell::new(Host { size, ..Default::default() }));
        let shared = host.clone();
        egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| Host::render(&shared, ctx, viewport));
        let make = std::cell::Cell::new(Some(make));
        let h = Harness::builder().with_size(size).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
            match &windows {
                Some(windows) => PhotocraftApp::setup_context_with(&cc.egui_ctx, Default::default(), windows.clone()),
                None => PhotocraftApp::setup_context(&cc.egui_ctx, Default::default()),
            }
            cc.egui_ctx.set_embed_viewports(false);
            make.take().expect("one app")(cc.egui_ctx.clone())
        });
        let mut desktop = Self { h, host };
        desktop.steps(4);
        desktop
    }

    fn steps(&mut self, n: usize) {
        for _ in 0..n {
            let (infos, main_focused) = {
                let mut host = self.host.borrow_mut();
                host.time += 1.0 / 60.0;
                (host.infos(), host.focus.is_none())
            };
            let input = self.h.input_mut();
            input.viewports = infos;
            input.focused = main_focused;
            self.h.step();
            // A command sent to a window from the main window's pass is in the main pass's output;
            // one sent from the window's own pass is in that pass's output (`Host::render`).
            let mut host = self.host.borrow_mut();
            for (id, output) in &self.h.output().viewport_output {
                if output.commands.contains(&egui::ViewportCommand::Focus) && host.focus.is_none_or(|f| host.windows.contains_key(&f)) {
                    host.focus = (*id != ViewportId::ROOT).then_some(*id);
                }
                if let Some(window) = host.windows.get_mut(id) {
                    window.paste_requested |= output.commands.contains(&egui::ViewportCommand::RequestPaste);
                    for command in &output.commands {
                        if let egui::ViewportCommand::Visible(visible) = command {
                            window.hidden = !visible;
                        }
                    }
                }
            }
        }
    }

    /// The OS window the dock showed `panel`'s floating window in, as the dock reported it on the last pass.
    fn window(&self, panel: &str) -> Option<ViewportId> {
        probe::native_viewport(&self.h.ctx, panel)
    }

    /// The Close header button of the floating window `viewport`, in the window's coordinates: found by its
    /// label in the window's access tree.
    fn close_button(&self, viewport: ViewportId) -> Pos2 {
        let host = self.host.borrow();
        let nodes = &host.windows[&viewport].nodes;
        let close = nodes
            .values()
            .find(|node| node.role() == egui::accesskit::Role::Button && node.label() == Some("Close"))
            .expect("the floating window has a Close button");
        let bounds = close.bounds().expect("the Close button has bounds");
        pos2(((bounds.x0 + bounds.x1) / 2.0) as f32, ((bounds.y0 + bounds.y1) / 2.0) as f32)
    }

    /// Give `events` to the native window `viewport` and run two frames.
    fn send(&mut self, viewport: ViewportId, events: Vec<Event>) {
        self.host.borrow_mut().windows.get_mut(&viewport).expect("a native window").events.extend(events);
        self.steps(2);
    }

    fn click(&mut self, viewport: ViewportId, at: Pos2) {
        let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        self.send(viewport, vec![Event::PointerMoved(at), button(true)]);
        self.send(viewport, vec![button(false)]);
    }

    fn key(&mut self, viewport: ViewportId, key: Key, modifiers: Modifiers) {
        let event = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
        self.send(viewport, vec![event(true)]);
        self.send(viewport, vec![event(false)]);
    }

    /// Floats `panel`'s group into its own OS window and gives that window the keyboard.
    fn float_and_focus(&mut self, panel: &str) -> ViewportId {
        self.h.state_mut().run("window.panel.window", json!({"panel": panel})).unwrap();
        self.steps(3);
        let viewport = self.window(panel).unwrap_or_else(|| panic!("{panel} floats in its own OS window"));
        self.host.borrow_mut().focus = Some(viewport);
        viewport
    }
}

fn app_with_document() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app
}

/// A key pressed in a panel's own window reaches PhotoCraft's shortcut dispatch: the runtime routes each
/// window's input, and the dispatch must not read the main window only.
#[test]
fn keys_pressed_in_a_panel_window_run_photocrafts_shortcuts() {
    let mut desktop = Desktop::new(app_with_document());
    let viewport = desktop.float_and_focus("layers");
    desktop.h.state_mut().ui.tool = crate::state::Tool::Move;
    desktop.key(viewport, Key::B, Modifiers::NONE);
    assert_eq!(desktop.h.state().ui.tool, crate::state::Tool::Brush, "B in the Layers window picks the Brush");

    let layers = |desktop: &Desktop| desktop.h.state().session.active().unwrap().doc.layers.len();
    let before = layers(&desktop);
    desktop.h.state_mut().run("layer.new.layer", json!({})).unwrap();
    assert_eq!(layers(&desktop), before + 1);
    desktop.key(viewport, Key::Z, Modifiers::COMMAND);
    assert_eq!(layers(&desktop), before, "⌘Z in the Layers window undoes");
}

/// #28596: with every document docked, Ctrl+Shift+Backspace and Ctrl+Shift+Delete pressed in a floating panel's window do
/// nothing while text is edited, and reach the shortcuts again in the first input after the edit ended.
#[cfg(not(target_os = "macos"))]
#[test]
fn ctrl_shift_deletes_in_a_panel_window_do_nothing_while_text_is_edited() {
    const CTRL_SHIFT: Modifiers = Modifiers { ctrl: true, command: true, shift: true, ..Modifiers::NONE };
    let mut desktop = Desktop::new(app_with_document());
    let ctx = desktop.h.ctx.clone();
    desktop.h.state_mut().run("type.create", json!({"text": "ONE", "x": 5, "y": 30, "size": 24, "color": "#000000"})).unwrap();
    let viewport = desktop.float_and_focus("layers");
    crate::type_tool::edit_active(desktop.h.state_mut(), &ctx).unwrap();
    let state = |desktop: &Desktop| {
        let st = desktop.h.state().session.active().unwrap();
        (st.revision, st.history.past_len())
    };
    let before = state(&desktop);
    for key in [Key::Backspace, Key::Delete] {
        // The first key comes in the first input after the edit opened.
        desktop.key(viewport, key, CTRL_SHIFT);
        assert!(desktop.h.state().ui.text_edit.is_some(), "{key:?}: still editing");
        assert_eq!(state(&desktop), before, "{key:?} in the Layers window");
    }
    crate::type_tool::cancel(desktop.h.state_mut());
    let ended = state(&desktop);
    desktop.key(viewport, Key::Backspace, CTRL_SHIFT);
    assert_ne!(state(&desktop), ended, "outside the edit the chord fills the layer");
}

/// #26467: clicking a control in a native floating panel must not steal the main shell's
/// screen-mode shortcuts. The View › Screen Mode rows pick their mode from the menu bar and from automation too, and Full
/// Screen Mode from the menu still asks first (#27051).
#[test]
fn screen_mode_shortcuts_and_rows_work_with_the_keyboard_in_a_floating_panel() {
    use craft::ui::shell::ScreenMode;
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;

    let mut desktop = Desktop::new(app_with_document());
    let history = desktop.h.state().session.active().unwrap().history.past_len();
    let viewport = desktop.float_and_focus("color");
    desktop.click(viewport, pos2(140.0, 100.0));
    desktop.key(viewport, Key::F, Modifiers::NONE);
    assert_eq!(desktop.h.state().ui.view.screen_mode, ScreenMode::FullScreenWithMenuBar);
    desktop.key(viewport, Key::F, Modifiers::SHIFT);
    assert_eq!(desktop.h.state().ui.view.screen_mode, ScreenMode::Standard);

    let ctx = desktop.h.ctx.clone();
    for (id, mode) in [
        ("view.screenMode.fullScreenWithMenuBar", ScreenMode::FullScreenWithMenuBar),
        ("view.screenMode.standard", ScreenMode::Standard),
        ("view.screenMode.cycle", ScreenMode::FullScreenWithMenuBar),
        ("view.screenMode.cycleBack", ScreenMode::Standard),
    ] {
        crate::menus::invoke(desktop.h.state_mut(), &ctx, id, json!({})).unwrap();
        desktop.steps(2);
        assert_eq!(desktop.h.state().ui.view.screen_mode, mode, "{id}");
    }

    desktop.host.borrow_mut().focus = None;
    desktop.steps(2);
    for (modifiers, mode) in [(Modifiers::NONE, ScreenMode::FullScreenWithMenuBar), (Modifiers::SHIFT, ScreenMode::Standard)] {
        for pressed in [true, false] {
            desktop.h.input_mut().events.push(Event::Key { key: Key::F, physical_key: None, pressed, repeat: false, modifiers });
            desktop.steps(2);
        }
        assert_eq!(desktop.h.state().ui.view.screen_mode, mode, "back in the main window");
    }
    assert_eq!(desktop.h.state().session.active().unwrap().history.past_len(), history, "screen modes change the view, without editing the document");
    desktop.host.borrow_mut().focus = Some(viewport);
    desktop.steps(2);

    for row in ["View", "Screen Mode"] {
        desktop.h.get_by_role_and_label(Role::MenuItem, row).click();
        desktop.steps(4);
    }
    desktop.h.get_by_label("Full Screen Mode").click();
    desktop.steps(4);
    assert!(desktop.h.state().dialog_open(), "the menu's Full Screen Mode asks");
    assert_eq!(desktop.h.state().ui.view.screen_mode, ScreenMode::Standard, "and waits for the answer");
}

/// #27051: F typed into a text field of a floating panel is text.
#[test]
fn f_in_a_floating_panels_text_field_types() {
    use craft::ui::shell::ScreenMode;

    let mut desktop = Desktop::new(app_with_document());
    let viewport = desktop.float_and_focus("color");
    desktop.steps(2);
    let hex = |desktop: &Desktop| {
        let host = desktop.host.borrow();
        host.windows[&viewport]
            .nodes
            .values()
            .find(|node| node.role() == egui::accesskit::Role::TextInput && node.label() == Some("Hex color"))
            .expect("the Color panel has a hex field")
            .clone()
    };
    let at = hex(&desktop).bounds().expect("the field has bounds");
    desktop.click(viewport, pos2(((at.x0 + at.x1) / 2.0) as f32, ((at.y0 + at.y1) / 2.0) as f32));
    desktop.send(
        viewport,
        vec![Event::Key { key: Key::F, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }, Event::Text("f".into())],
    );
    assert_eq!(hex(&desktop).value(), Some("f"), "the field holds the letter");
    assert_eq!(desktop.h.state().ui.view.screen_mode, ScreenMode::Standard);
}

/// #15638: a key pressed in a floating document window (Window › Arrange › Float in Window) reaches
/// PhotoCraft's shortcut dispatch: V picks the Move tool, S the Clone Stamp, and ⌘Z undoes in the floated document. F
/// and Shift+F cycle the application's screen mode, pressed in that window or in the main one (#27051).
#[test]
fn keys_pressed_in_a_floating_document_window_run_photocrafts_shortcuts() {
    use crate::state::Tool;
    use craft::ui::shell::ScreenMode;
    let mut app = app_with_document();
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    let mut desktop = Desktop::new(app);
    let windows = |desktop: &Desktop| desktop.host.borrow().windows.keys().copied().collect::<Vec<_>>();
    assert!(windows(&desktop).is_empty(), "no OS window before the float");
    let floated = desktop.h.state().session.documents()[0].doc.id.0;
    let ctx = desktop.h.ctx.clone();
    let floats = crate::menus::invoke(desktop.h.state_mut(), &ctx, "window.arrange.floatInWindow", json!({"document": floated, "position": [600.0, 200.0]}));
    assert!(floats.is_ok(), "the document floats: {floats:?}");
    desktop.h.state_mut().session.set_active(0);
    desktop.steps(3);
    let [viewport] = windows(&desktop)[..] else { panic!("the floated document has its own OS window: {:?}", windows(&desktop)) };

    desktop.host.borrow_mut().focus = Some(viewport);
    desktop.steps(2);

    desktop.h.state_mut().ui.tool = Tool::Brush;
    desktop.key(viewport, Key::V, Modifiers::NONE);
    assert_eq!(desktop.h.state().ui.tool, Tool::Move, "V in the floating document window picks the Move tool");
    desktop.key(viewport, Key::S, Modifiers::NONE);
    assert_eq!(desktop.h.state().ui.tool, Tool::CloneStamp, "S in the floating document window picks the Clone Stamp");

    let layers = |desktop: &Desktop| desktop.h.state().session.documents()[0].doc.layers.len();
    let before = layers(&desktop);
    desktop.h.state_mut().run("layer.new.layer", json!({})).unwrap();
    assert_eq!(layers(&desktop), before + 1);
    desktop.key(viewport, Key::Z, Modifiers::COMMAND);
    assert_eq!(layers(&desktop), before, "⌘Z in the floating document window undoes in its document");

    desktop.h.state_mut().ui.tool = Tool::Move;
    desktop.click(viewport, pos2(100.0, 100.0));
    for (modifiers, mode) in [(Modifiers::NONE, ScreenMode::FullScreenWithMenuBar), (Modifiers::SHIFT, ScreenMode::Standard)] {
        desktop.key(viewport, Key::F, modifiers);
        assert_eq!(desktop.h.state().ui.view.screen_mode, mode, "in the document window");
    }
    desktop.host.borrow_mut().focus = None;
    desktop.steps(2);
    for (modifiers, mode) in [(Modifiers::NONE, ScreenMode::FullScreenWithMenuBar), (Modifiers::SHIFT, ScreenMode::Standard)] {
        for pressed in [true, false] {
            desktop.h.input_mut().events.push(Event::Key { key: Key::F, physical_key: None, pressed, repeat: false, modifiers });
            desktop.steps(2);
        }
        assert_eq!(desktop.h.state().ui.view.screen_mode, mode, "in the main window");
    }
}

/// The Mac menu bar, reporting one key equivalent.
struct MenuKey(Vec<MenuEvent>);

impl Backend for MenuKey {
    fn sync(&mut self, _: &MenuBar) {}
    fn drain(&mut self) -> Vec<MenuEvent> {
        std::mem::take(&mut self.0)
    }
    fn attach(&mut self, _: Dispatch) {}
}

/// A menu key equivalent typed while a panel window's text field has the keyboard goes to the field:
/// the window asks for the clipboard text, and the document is not pasted into.
#[test]
fn a_menu_key_typed_in_a_panel_windows_text_field_goes_to_the_field() {
    let mut desktop = Desktop::new(app_with_document());
    let app = desktop.h.state_mut();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 8, "height": 4})).unwrap();
    app.run("edit.copy", json!({})).unwrap();
    let viewport = desktop.float_and_focus("gradients");
    let browser = crate::panels::preset_browser::browser_id(crate::panels::preset_browser::GRADIENTS);
    PresetBrowser::request_rename(&desktop.h.ctx, browser, &crate::panels::preset_browser::PresetKey::Item("Name".into()));
    desktop.steps(3);

    let layers = |desktop: &Desktop| desktop.h.state().session.active().unwrap().doc.layers.len();
    let before = layers(&desktop);
    let paste = Chord::parse("Cmd+V").unwrap();
    desktop.h.state_mut().services.native_menu = Some(craft::menu::NativeMenu::new(Box::new(MenuKey(vec![MenuEvent::Key(paste)]))));
    desktop.steps(1);
    let main = desktop.h.output().viewport_output.get(&ViewportId::ROOT).map(|output| output.commands.clone()).unwrap_or_default();
    assert!(!main.contains(&egui::ViewportCommand::RequestPaste), "the main window asks for no paste: {main:?}");
    desktop.steps(2);
    assert_eq!(layers(&desktop), before, "nothing is pasted into the document");
    assert!(desktop.host.borrow().windows[&viewport].paste_requested, "the field's window asks for the clipboard text");
}

/// PhotoCraft's dialogs are framework layers, so the runtime's modal blocking reaches the panel windows:
/// under a dialog the window takes no click and no key and is hidden, so a click cannot bring it over the dialog,
/// also while the app is in the background; once the dialog is closed the window shows and works again.
#[test]
fn a_dialog_blocks_the_panel_windows() {
    let mut desktop = Desktop::new(app_with_document());
    let viewport = desktop.float_and_focus("layers");
    // Read before the dialog opens: the runtime hides the window's nodes behind a modal.
    let close = desktop.close_button(viewport);
    let id = crate::dialogs::open_command_dialog(desktop.h.state_mut(), "filter.blur.gaussianBlur", "Gaussian Blur").unwrap();
    desktop.steps(2);
    assert!(desktop.h.state().dialog_open());
    // The click arrives in the dialog's first frame.
    desktop.click(viewport, close);
    assert!(is_shown(desktop.h.state(), "layers"), "the × takes no click under the dialog");
    desktop.h.state_mut().ui.tool = crate::state::Tool::Move;
    desktop.key(viewport, Key::B, Modifiers::NONE);
    assert_eq!(desktop.h.state().ui.tool, crate::state::Tool::Move, "nor do the shortcuts get its keys");
    desktop.host.borrow_mut().focus = Some(ViewportId::from_hash_of("another app"));
    desktop.steps(30);
    assert!(desktop.host.borrow().windows[&viewport].hidden, "the panel window stays hidden under the dialog while the app is in the background");
    desktop.host.borrow_mut().focus = Some(viewport);

    crate::dialogs::testing::cancel(desktop.h.state_mut(), id).unwrap();
    desktop.steps(3);
    assert!(!desktop.h.state().dialog_open());
    assert!(!desktop.host.borrow().windows[&viewport].hidden, "the panel window shows again once the dialog is gone");
    desktop.click(viewport, close);
    assert!(!is_shown(desktop.h.state(), "layers"), "the × closes the panel once the dialog is gone");
}

/// A floated toolbar stays in the main window, where its tooltips and tool flyouts have room beside the rail;
/// another panel floats in an OS window of its own.
#[test]
fn a_floated_toolbar_stays_in_the_main_window_while_other_panels_get_os_windows() {
    let mut desktop = Desktop::new(app_with_document());
    for panel in [TOOLBAR, "layers"] {
        desktop.h.state_mut().run("window.panel.window", json!({"panel": panel})).unwrap();
    }
    desktop.steps(3);
    let floating = |panel: &str| matches!(desktop.h.state().ui.docking.layout().place(&panel.to_owned()), Some(PanelPlace::Floating { .. }));
    assert!(floating(TOOLBAR) && floating("layers"), "both panels float");
    assert!(desktop.window(TOOLBAR).is_none(), "the toolbar floats in the main window");
    assert!(desktop.window("layers").is_some(), "the Layers panel floats in its own OS window");
}

/// With Properties in its own OS window and a transform box open, a click in the window's Transform fields keeps
/// Enter from committing the box, and the fields' rect (the window's coordinates) catches no click of the main
/// window that happens to lie over it (#18645).
#[test]
fn enter_stays_in_a_floated_properties_transform_field_only_for_a_click_in_its_window() {
    let mut app = app_with_document();
    app.run("layer.new.layer", json!({"name": "Color"})).unwrap();
    app.run("select.rect", json!({"x": 8, "y": 8, "width": 30, "height": 20})).unwrap();
    app.run("edit.fill", json!({"color": "#cc6644"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let mut desktop = Desktop::new(app);
    let ctx = desktop.h.ctx.clone();
    crate::menus::invoke(desktop.h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    let viewport = desktop.float_and_focus("properties");
    desktop.steps(4);
    assert!(desktop.h.state().ui.transform.is_some(), "Free Transform is open");
    let (rect_viewport, rect, _) = desktop.h.state().properties_transform_rect.expect("the floated panel shows the fields");
    assert_eq!(rect_viewport, viewport, "the rect is the floated window's");
    let holds = |desktop: &Desktop| desktop.h.state().properties_transform_holds_enter;

    // A click of the main window where the fields' rect lies (in the window's coordinates) holds nothing.
    let over = rect.center();
    let button = |pressed| Event::PointerButton { pos: over, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    desktop.host.borrow_mut().focus = None;
    desktop.h.event(Event::PointerMoved(over));
    desktop.h.event(button(true));
    desktop.steps(2);
    assert!(!holds(&desktop), "a main window click over the rect's coordinates is not a click in the fields");
    desktop.h.event(button(false));
    desktop.steps(2);
    desktop.host.borrow_mut().focus = Some(viewport);
    // The click outside the box ended the transform: open it again for the rest.
    if desktop.h.state().ui.transform.is_none() {
        crate::menus::invoke(desktop.h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
        desktop.steps(4);
    }
    assert!(desktop.h.state().properties_transform_rect.is_some(), "the fields show again");

    // A click in the field in the floated window holds Enter, and Enter leaves the box open.
    let button = |pressed| Event::PointerButton { pos: over, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    desktop.send(viewport, vec![Event::PointerMoved(over)]);
    desktop.send(viewport, vec![button(true)]);
    desktop.send(viewport, vec![button(false)]);
    assert!(holds(&desktop), "a click in the floated window's fields holds Enter");
    desktop.key(viewport, Key::Enter, Modifiers::NONE);
    desktop.steps(4);
    assert!(desktop.h.state().ui.transform.is_some(), "Enter in the field leaves the box open");

    // Ctrl/Cmd+A, a digit and Tab typed in the floated window stay there as well (#25387).
    let steps = |desktop: &Desktop| desktop.h.state().session.active().unwrap().history.entries();
    let before = steps(&desktop);
    for (key, modifiers) in [(Key::A, Modifiers::COMMAND), (Key::Num5, Modifiers::NONE), (Key::Tab, Modifiers::NONE)] {
        desktop.key(viewport, key, modifiers);
    }
    desktop.steps(4);
    assert_eq!(steps(&desktop), before, "the keys add no history step");
    assert!(!crate::view_cmds::chrome_hiding(desktop.h.state()), "Tab leaves the panels shown");
    assert!(holds(&desktop), "the panel still holds the keyboard");

    // The keyboard focuses a control of the main window, with no press: Enter is that control's, not the panel's.
    let control = egui::Id::unique("a control of the main window");
    desktop.h.ctx.memory_mut(|m| m.request_focus(control));
    desktop.steps(2);
    assert!(holds(&desktop), "the floated window still has the keyboard");
    desktop.host.borrow_mut().focus = None;
    desktop.h.ctx.memory_mut(|m| m.request_focus(control));
    desktop.steps(1);
    assert!(!holds(&desktop), "focus in the main window ends the hold");

    // The main window takes the keyboard with no press and no focused control, as after Alt+Tab: Enter is the box's.
    desktop.h.ctx.memory_mut(|m| m.surrender_focus(control));
    desktop.host.borrow_mut().focus = Some(viewport);
    desktop.send(viewport, vec![Event::PointerMoved(over), button(true)]);
    desktop.send(viewport, vec![button(false)]);
    assert!(holds(&desktop), "a click in the fields holds Enter again");
    desktop.host.borrow_mut().focus = None;
    desktop.h.event(Event::WindowFocused(true));
    desktop.steps(1);
    assert!(!holds(&desktop), "the main window taking the keyboard ends the hold");

    // A click anywhere in the main window gives Enter back to the box.
    desktop.host.borrow_mut().focus = Some(viewport);
    desktop.send(viewport, vec![Event::PointerMoved(over), button(true)]);
    desktop.send(viewport, vec![button(false)]);
    assert!(holds(&desktop), "a click in the fields holds Enter again");
    desktop.host.borrow_mut().focus = None;
    let away = pos2(700.0, 890.0);
    desktop.h.event(Event::PointerMoved(away));
    desktop.h.event(Event::PointerButton { pos: away, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    desktop.steps(2);
    assert!(!holds(&desktop), "a click in the main window ends the hold");
}

/// A monitor of the desktop, in physical pixels, as winit reports it.
fn monitor(name: &str, position: [i32; 2], size: [u32; 2], scale: f32) -> Monitor {
    Monitor::new(MonitorKey::new(name, size), position, size, scale)
}

/// The 100% monitor the main window (at `ORIGIN`, 1400 × 900) is on.
fn main_monitor() -> Monitor {
    monitor(r"\\.\DISPLAY1", [0, 0], [1920, 1080], 1.0)
}

/// Floats Info into its own OS window on a desktop of `left_on` monitors, leaves that window at `at`
/// (desktop points of a monitor of `scale`), and quits with Remember Workspace Changes on; then
/// starts again with the remembered workspace on a desktop of `connected` monitors. Returns where
/// Info's window opens, and the size it had.
fn reopened_at(left_on: Vec<Monitor>, at: Pos2, scale: f32, connected: Vec<Monitor>) -> (Rect, egui::Vec2) {
    let mut desktop = Desktop::with_monitors(app_with_document(), left_on);
    desktop.h.state_mut().run("window.panel.window", json!({"panel": "info"})).unwrap();
    desktop.steps(3);
    let viewport = desktop.window("info").expect("Info floats in its own OS window");
    // The user drags the window to `at`; the window system reports it there, at its monitor's scale.
    let size = {
        let mut host = desktop.host.borrow_mut();
        let window = host.windows.get_mut(&viewport).expect("Info's window");
        window.rect = Rect::from_min_size(at, window.rect.size());
        window.scale = scale;
        window.rect.size()
    };
    desktop.steps(10);
    let saved = crate::dock::snapshot(desktop.h.state());
    drop(desktop);

    let mut app = app_with_document();
    app.session.prefs.edit(|prefs| {
        prefs.workspace.remember_workspace_changes = true;
        prefs.panel_layout = saved;
    });
    crate::dock::restore(&mut app);
    let mut desktop = Desktop::with_monitors(app, connected);
    desktop.steps(3);
    let viewport = desktop.window("info").expect("Info opens in its own OS window again");
    let reopened = desktop.host.borrow().windows[&viewport].rect;
    (reopened, size)
}

/// #13599: a floating panel left on another monitor reopens there after a restart while that monitor is
/// connected, here on a mixed-DPI desktop with a monitor left of and above the main one.
#[test]
fn a_floating_panel_reopens_on_the_monitor_it_was_left_on() {
    // At 150%: (-2000, -100) points are (-3000, -150) pixels, on the left monitor.
    let left = vec![main_monitor(), monitor(r"\\.\DISPLAY2", [-3840, -300], [3840, 2160], 1.5)];
    let (reopened, size) = reopened_at(left.clone(), pos2(-2000.0, -100.0), 1.5, left);
    assert_eq!(reopened, Rect::from_min_size(pos2(-2000.0, -100.0), size), "on the 150% monitor, where it was left");
}

/// A floating panel left on a monitor that is no longer connected reopens on the main window's monitor,
/// moved onto it, instead of off every screen.
#[test]
fn a_floating_panel_on_a_monitor_that_is_gone_reopens_on_the_main_one() {
    let main = Rect::from_min_size(Pos2::ZERO, vec2(1920.0, 1080.0));
    let right = vec![main_monitor(), monitor(r"\\.\DISPLAY2", [1920, 0], [2560, 1440], 1.0)];
    // Left past the gone monitor's bottom-right corner, below the main monitor's bottom: against the main
    // monitor's right edge and up onto it, wholly on it.
    let (reopened, _) = reopened_at(right, pos2(4300.0, 1300.0), 1.0, vec![main_monitor()]);
    assert_eq!(reopened.max.x, main.max.x, "{reopened:?}");
    assert!(main.contains_rect(reopened), "{reopened:?}");
}

/// The labels the OS window `viewport` showed in its last passes' access tree, after clearing what earlier passes left.
fn window_shows(desktop: &mut Desktop, viewport: ViewportId, text: &str) -> bool {
    desktop.host.borrow_mut().windows.get_mut(&viewport).expect("a native window").nodes.clear();
    desktop.steps(3);
    let host = desktop.host.borrow();
    host.windows[&viewport].nodes.values().any(|node| node.role() == egui::accesskit::Role::Label && node.label() == Some(text))
}

/// The Hand tool's Info hint of a panel in an OS window of its own reads the pointer, buttons and keys of the window with
/// the canvas, not its own: Ctrl and Alt over the image change the line, and a drag that leaves the image keeps the
/// line of its press (#28541).
#[test]
fn the_info_hand_hint_in_its_own_window_follows_the_canvas_windows_keys_and_press() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    const HAND: &str = if cfg!(target_os = "macos") {
        "Drag to scroll the image in any direction.  Option and Command give more options"
    } else {
        "Drag to scroll the image in any direction.  Alt and Ctrl give more options"
    };
    const ZOOM_IN: &str = if cfg!(target_os = "macos") {
        "Click to zoom in, or drag a marquee to zoom to that area.  Option and Command give more options."
    } else {
        "Click to zoom in, or drag a marquee to zoom to that area.  Alt and Ctrl give more options."
    };
    let mut desktop = Desktop::built(
        |ctx| {
            let mut app = PhotocraftApp::with_context(ctx, photocraft_engine::Session::new(), Default::default());
            app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
            crate::tool_memory::select(&mut app, crate::state::Tool::Hand);
            app.sync_views();
            app
        },
        None,
    );
    desktop.h.state_mut().run("window.panel.window", json!({"panel": "info"})).unwrap();
    desktop.steps(3);
    // The window holds the group that the Info panel shares with the Navigator: show its tab.
    desktop.h.state_mut().run("window.panel.activate", json!({"panel": "info"})).unwrap();
    desktop.steps(3);
    let info = desktop.window("info").expect("the Info panel floats in its own OS window");
    let view = &mut desktop.h.state_mut().ui.views[0];
    view.zoom = 1.0;
    view.center = [200.0, 150.0];
    view.clear_pending();
    desktop.steps(4);

    let on = crate::canvas::testing::to_screen(desktop.h.state(), [200.0, 150.0]);
    // The drag scrolls the image with the pointer, so only a pointer that leaves the canvas view leaves the image.
    let off = pos2(crate::canvas::testing::view(desktop.h.state()).expect("the canvas shows a view").rect.left() - 10.0, on.y);
    desktop.h.event(Event::PointerMoved(on));
    assert!(window_shows(&mut desktop, info, HAND), "the plain line over the image");

    let command = Modifiers { command: true, mac_cmd: cfg!(target_os = "macos"), ctrl: cfg!(not(target_os = "macos")), ..Modifiers::default() };
    desktop.h.event(Event::ModifiersChanged(command));
    assert!(window_shows(&mut desktop, info, ZOOM_IN), "Ctrl in the main window shows the zoom-in line");
    desktop.h.event(Event::ModifiersChanged(Modifiers::ALT));
    assert!(window_shows(&mut desktop, info, "Zoom out"), "Alt in the main window shows the zoom-out line");
    desktop.h.event(Event::ModifiersChanged(Modifiers::NONE));
    assert!(window_shows(&mut desktop, info, HAND));

    // A pan that leaves the image keeps the line of its press, whatever the keys do meanwhile.
    desktop.h.event(Event::PointerButton { pos: on, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    desktop.steps(2);
    desktop.h.event(Event::PointerMoved(off));
    desktop.h.event(Event::ModifiersChanged(Modifiers::ALT));
    desktop.steps(3);
    assert!(crate::panels::info::hover_pixel(desktop.h.state()).is_none(), "the pointer is off the image");
    assert!(window_shows(&mut desktop, info, HAND), "the drag keeps the line of its press");
    assert!(!window_shows(&mut desktop, info, "Zoom out"));
}

/// Finds a node in `viewport`'s last access tree by `role` and `label` and returns its centre in window points.
fn window_node_center(desktop: &Desktop, viewport: ViewportId, role: egui::accesskit::Role, label: &str) -> Pos2 {
    let host = desktop.host.borrow();
    let bounds = host.windows[&viewport]
        .nodes
        .values()
        .find(|node| node.role() == role && node.label() == Some(label))
        .unwrap_or_else(|| panic!("no {role:?} {label:?} in floating window"))
        .bounds()
        .unwrap_or_else(|| panic!("{label:?} has bounds"));
    pos2(((bounds.x0 + bounds.x1) / 2.0) as f32, ((bounds.y0 + bounds.y1) / 2.0) as f32)
}

/// Sends a key tap to whichever OS window currently holds `host.focus`.
fn tap_focused(desktop: &mut Desktop, key: Key, modifiers: Modifiers) {
    let modifiers = Modifiers {
        ctrl: modifiers.ctrl || (modifiers.command && cfg!(not(target_os = "macos"))),
        mac_cmd: modifiers.mac_cmd || (modifiers.command && cfg!(target_os = "macos")),
        ..modifiers
    };
    let focus = desktop.host.borrow().focus;
    match focus {
        Some(viewport) => desktop.send(
            viewport,
            vec![
                Event::ModifiersChanged(modifiers),
                Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers },
                Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers },
                Event::ModifiersChanged(Modifiers::NONE),
            ],
        ),
        None => {
            desktop.h.event(Event::ModifiersChanged(modifiers));
            for pressed in [true, false] {
                desktop.h.event(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
            }
            desktop.h.event(Event::ModifiersChanged(Modifiers::NONE));
            desktop.steps(3);
        }
    }
}

/// Types `ch` into whichever OS window currently holds `host.focus`.
fn type_char_focused(desktop: &mut Desktop, key: Key, ch: &str) {
    let events = vec![
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE },
        Event::Text(ch.into()),
        Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE },
    ];
    let focus = desktop.host.borrow().focus;
    match focus {
        Some(viewport) => desktop.send(viewport, events),
        None => {
            for event in events {
                desktop.h.event(event);
            }
            desktop.steps(3);
        }
    }
}

/// #33844: after clicking an alignment button in a Paragraph panel floated in its own OS window during a type edit,
/// typing goes into the text at the caret and Ctrl+Enter commits the edit; a control reached with Tab in the floating
/// panel keeps the keys.
#[test]
fn typing_and_ctrl_enter_reach_text_after_floating_paragraph_panel_click_and_tab_keeps_keys() {
    use crate::state::Tool;
    use egui::accesskit::Role;
    use photocraft_doc::{LayerContent, LayerId, text::TextAlign};

    let mut desktop = Desktop::built(
        move |ctx| {
            let mut app = PhotocraftApp::with_context(ctx, photocraft_engine::Session::new(), crate::Services::default());
            app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
            app.ui.tool = Tool::Type;
            app
        },
        None,
    );
    desktop.steps(4);
    let ctx = desktop.h.ctx.clone();
    crate::menus::invoke(desktop.h.state_mut(), &ctx, "window.panel.paragraph", json!({"show": true})).unwrap();
    desktop.h.state_mut().run("window.panel.window", json!({"panel": "paragraph"})).unwrap();
    desktop.steps(3);
    let viewport = desktop.window("paragraph").expect("Paragraph floats in its own OS window");

    // Start a type edit on the main canvas and select all of "ab".
    desktop.host.borrow_mut().focus = None;
    let canvas = desktop.h.state().last_canvas_rect.center();
    desktop.h.hover_at(canvas);
    desktop.steps(1);
    for pressed in [true, false] {
        desktop.h.event(Event::PointerButton { pos: canvas, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        desktop.steps(2);
    }
    assert!(desktop.h.state().ui.text_edit.is_some(), "canvas click opens type edit (tool={:?}, canvas={canvas:?})", desktop.h.state().ui.tool);
    let layer = LayerId(desktop.h.state().ui.text_edit.as_ref().unwrap().layer);
    desktop.h.event(Event::Text("ab".into()));
    desktop.steps(2);
    tap_focused(&mut desktop, Key::A, Modifiers::COMMAND);
    assert!(desktop.h.state().ui.text_edit.is_some(), "type edit stays open");

    let text_para = |desktop: &Desktop| match &desktop.h.state().session.active().unwrap().doc.layer(layer).unwrap().content {
        LayerContent::Text(t) => t.paragraph_runs().first().map(|r| (r.style.align, r.style.hyphenate, r.style.space_after_pt)).unwrap(),
        other => panic!("{}", other.kind_name()),
    };

    // Click an alignment button in the floating Paragraph window: OS focus moves there for the click, then returns.
    let center_btn = window_node_center(&desktop, viewport, Role::Button, "Center text");
    desktop.host.borrow_mut().focus = Some(viewport);
    desktop.click(viewport, center_btn);
    desktop.steps(2);
    assert_eq!(text_para(&desktop).0, TextAlign::Center, "Center text aligned the paragraph");
    assert_eq!(desktop.host.borrow().focus, None, "OS focus returns to the editor window after clicking the button");

    type_char_focused(&mut desktop, Key::M, "m");
    assert!(desktop.h.state().ui.text_edit.is_some(), "typing keeps the edit open");
    assert_eq!(desktop.h.state().ui.tool, Tool::Type, "letter does not pick a tool");
    assert_eq!(desktop.h.state_mut().run("type.info", json!({})).unwrap()["text"], "m", "letter replaces selection in text");

    tap_focused(&mut desktop, Key::Enter, Modifiers::COMMAND);
    assert!(desktop.h.state().ui.text_edit.is_none(), "Ctrl+Enter commits the edit");

    // Reopen the edit and verify fields & Tab keep keys in the floating panel, while a button click returns them.
    let ctx = desktop.h.ctx.clone();
    crate::type_tool::edit_active(desktop.h.state_mut(), &ctx).unwrap();
    desktop.steps(3);
    assert!(desktop.h.state().ui.text_edit.is_some(), "second type edit is open");

    let space_after = window_node_center(&desktop, viewport, Role::SpinButton, "Add space after paragraph");
    desktop.host.borrow_mut().focus = Some(viewport);
    desktop.click(viewport, space_after);
    desktop.steps(2);
    assert_eq!(desktop.host.borrow().focus, Some(viewport), "clicking a field keeps focus in the floating panel");
    tap_focused(&mut desktop, Key::A, Modifiers::COMMAND);
    desktop.send(viewport, vec![Event::Text("12".into())]);
    desktop.key(viewport, Key::Enter, Modifiers::NONE);
    assert_eq!(text_para(&desktop).2, 12.0, "space after field applied 12 pt on Enter");
    assert_eq!(desktop.host.borrow().focus, Some(viewport), "Paragraph field uses NumberKeys::Plain so Enter keeps focus");

    let hyphenate_before = text_para(&desktop).1;
    // Tab from the last field lands on Hyphenate (a checkbox, not a text field), which must keep focus.
    desktop.key(viewport, Key::Tab, Modifiers::NONE);
    assert_eq!(desktop.host.borrow().focus, Some(viewport), "Tab to a control in the floating panel keeps OS focus there");
    // Space toggles the Hyphenate checkbox in the floating panel instead of typing into the canvas text.
    desktop.key(viewport, Key::Space, Modifiers::NONE);
    assert_ne!(text_para(&desktop).1, hyphenate_before, "Space toggled Hyphenate in the floating panel");
    assert_eq!(desktop.h.state_mut().run("type.info", json!({})).unwrap()["text"], "m", "Space did not type into the text");

    // Clicking a button after Tab/field use returns focus to the editor again.
    desktop.click(viewport, center_btn);
    desktop.steps(2);
    assert_eq!(desktop.host.borrow().focus, None, "OS focus returns to the editor window after clicking the button");
    type_char_focused(&mut desktop, Key::N, "n");
    assert_eq!(desktop.h.state_mut().run("type.info", json!({})).unwrap()["text"], "n", "typing after second click replaces selection");

    // Pressing Tab while the pointer is held in the floating panel does not re-arm click return on release.
    desktop.host.borrow_mut().focus = Some(viewport);
    desktop.send(
        viewport,
        vec![
            Event::PointerMoved(space_after),
            Event::PointerButton { pos: space_after, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE },
        ],
    );
    let hyphenate_before = text_para(&desktop).1;
    desktop.send(
        viewport,
        vec![
            Event::Key { key: Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE },
            Event::Key { key: Key::Tab, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE },
        ],
    );
    desktop.send(viewport, vec![Event::PointerButton { pos: space_after, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
    assert_eq!(desktop.host.borrow().focus, Some(viewport), "releasing pointer after Tab keeps OS focus in floating panel");
    desktop.key(viewport, Key::Space, Modifiers::NONE);
    assert_ne!(text_para(&desktop).1, hyphenate_before, "Space after Tab+release toggled Hyphenate in floating panel");

    // Refocus the main editor window and commit.
    desktop.click(viewport, center_btn);
    desktop.steps(2);
    tap_focused(&mut desktop, Key::Enter, Modifiers::COMMAND);
    assert!(desktop.h.state().ui.text_edit.is_none(), "second Ctrl+Enter commits the edit");
}

#[test]
fn committing_type_edit_by_clicking_background_in_floating_document_window_keeps_os_focus() {
    use crate::state::Tool;

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let mut desktop = Desktop::new(app);
    let floated = desktop.h.state().session.documents()[0].doc.id.0;
    let ctx = desktop.h.ctx.clone();
    crate::menus::invoke(desktop.h.state_mut(), &ctx, "window.arrange.floatInWindow", json!({"document": floated, "position": [600.0, 200.0]})).unwrap();
    desktop.h.state_mut().session.set_active(0);
    desktop.h.state_mut().ui.tool = Tool::Type;
    desktop.h.state_mut().run("type.create", json!({"text": "ONE", "x": 10, "y": 40, "size": 20, "color": "#000000"})).unwrap();
    crate::type_tool::edit_active(desktop.h.state_mut(), &ctx).unwrap();
    desktop.steps(4);
    let [viewport] = desktop.host.borrow().windows.keys().copied().collect::<Vec<_>>()[..] else {
        panic!("expected floated document window");
    };
    assert!(desktop.h.state().ui.text_edit.is_some(), "type edit opened in floating document window");

    desktop.host.borrow_mut().focus = Some(viewport);
    desktop.steps(2);
    let win_rect = desktop.host.borrow().windows[&viewport].rect;
    // Click background outside the text in a single press+release pass to commit.
    let commit_pt = pos2(win_rect.width() * 0.75, win_rect.height() * 0.75);
    desktop.send(viewport, vec![Event::PointerMoved(commit_pt)]);
    desktop.send(
        viewport,
        vec![
            Event::PointerButton { pos: commit_pt, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE },
            Event::PointerButton { pos: commit_pt, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE },
        ],
    );
    assert!(desktop.h.state().ui.text_edit.is_none(), "background click committed type edit");
    assert_eq!(desktop.host.borrow().focus, Some(viewport), "committing in floating document window does not pull OS focus to main window");
}

/// #31323: another program may have changed the libraries, also when the user comes back to the panel's own window.
#[test]
fn libraries_are_read_again_when_their_own_window_comes_to_the_front() {
    use photocraft_engine::preset_store::{LIBRARIES_DIR, MemBackend, PresetBackend, PresetStoreExt, open};
    let files = MemBackend::default();
    let store = open(Box::new(files.clone()));
    // On the harness's context, as the panel asks the app's for the focus.
    let app = move |ctx: egui::Context| {
        let mut session = photocraft_engine::Session::new();
        session.attach_preset_store(store);
        let mut app = PhotocraftApp::with_context(ctx, session, Default::default());
        app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        show_panel(&mut app, "libraries", Some(true)).unwrap();
        app
    };
    let mut desktop = Desktop::built(app, None);
    let panel = desktop.float_and_focus("libraries");
    desktop.h.state_mut().run("window.panel.activate", json!({"panel": "libraries"})).unwrap();
    desktop.steps(4);
    // The user is in the other program, then comes back to this window and not to the main one.
    desktop.host.borrow_mut().focus = Some(ViewportId::from_hash_of("another program"));
    desktop.steps(4);
    files.write(&format!("{LIBRARIES_DIR}/0123456789abcdef.json"), br#"{"format":"photocraft-library","version":1,"name":"Shared"}"#).unwrap();
    desktop.host.borrow_mut().focus = Some(panel);
    desktop.steps(6);
    assert!(desktop.host.borrow().windows[&panel].nodes.values().any(|node| node.label().is_some_and(|label| label.contains("Shared"))));
}
