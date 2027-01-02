//! #16897: an extra window of a document (a second view from New Window, or a floated document) is a full canvas:
//! right-click menus and pickers open in it at the pointer, the Type tool starts and edits text, guides come out of its
//! rulers, and shortcuts, Enter and Esc work while it holds the keyboard. A stand-in for the window system gives each OS
//! window its own input, as eframe does, so nothing here reaches the main window's input.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use craft::behavior::kurbo::Point;
use craft::ui::canvas::ToolHost;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, ViewportId, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerContent;
use serde_json::json;

use super::document_windows::{activate_view, active_key, host_of, views_of};
use crate::PhotocraftApp;
use crate::state::{Tool, ViewKey};

const MAIN: egui::Vec2 = vec2(1200.0, 800.0);

fn window_rect() -> Rect {
    Rect::from_min_size(pos2(1300.0, 80.0), vec2(700.0, 560.0))
}

/// The OS windows the app opened: the input of each one's next pass and the names its last pass showed by role.
#[derive(Default)]
struct Host {
    events: HashMap<ViewportId, Vec<Event>>,
    shown: HashMap<ViewportId, Vec<(Role, String, Rect)>>,
    time: f64,
}

impl Host {
    /// The floating window has the keyboard, as after a click in it.
    fn infos(&self) -> egui::ViewportIdMap<egui::ViewportInfo> {
        let info = |rect: Rect, focused: bool| egui::ViewportInfo {
            inner_rect: Some(rect),
            outer_rect: Some(rect),
            focused: Some(focused),
            native_pixels_per_point: Some(1.0),
            ..Default::default()
        };
        let windows = self.shown.keys().map(|id| (*id, info(window_rect(), true)));
        std::iter::once((ViewportId::ROOT, info(Rect::from_min_size(Pos2::ZERO, MAIN), self.shown.is_empty()))).chain(windows).collect()
    }

    fn render(host: &RefCell<Self>, ctx: &egui::Context, mut viewport: egui::ImmediateViewport<'_>) {
        let id = viewport.ids.this;
        let input = {
            let mut host = host.borrow_mut();
            host.shown.entry(id).or_default();
            egui::RawInput {
                viewport_id: id,
                viewports: host.infos(),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, window_rect().size())),
                events: host.events.remove(&id).unwrap_or_default(),
                focused: true,
                time: Some(host.time),
                ..Default::default()
            }
        };
        let mut full = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
        full.textures_delta.clear();
        if let Some(update) = full.platform_output.accesskit_update.take() {
            let nodes = update.nodes.iter().map(|(_, n)| {
                let rect = n.bounds().map_or(Rect::NOTHING, |b| Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32)));
                (n.role(), n.label().unwrap_or_default().to_owned(), rect)
            });
            host.borrow_mut().shown.insert(id, nodes.collect());
        }
    }
}

/// The app with an extra window of its document, which holds the keyboard.
struct Desktop {
    h: Harness<'static, Box<PhotocraftApp>>,
    host: Rc<RefCell<Host>>,
    key: ViewKey,
}

impl Desktop {
    /// A 200 x 150 document with a filled layer. With `second`, the window shows a second view of it (New Window) and
    /// the main window keeps the first; else the document's only view floats.
    fn new(second: bool, tool: Tool) -> Self {
        let host = Rc::new(RefCell::new(Host::default()));
        let shared = host.clone();
        egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| Host::render(&shared, ctx, viewport));
        let mut h = Harness::builder().with_size(MAIN).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            super::testing::not_a_mac(&cc.egui_ctx);
            cc.egui_ctx.set_embed_viewports(false);
            let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
            app.background_jobs = false;
            app.ui.panels.context_task_bar = false;
            app.run("file.new", json!({"width": 200, "height": 150, "name": "Extra", "background": "transparent"})).unwrap();
            app.run("select.rect", json!({"x": 40, "y": 30, "width": 100, "height": 80})).unwrap();
            app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
            app.run("select.deselect", json!({})).unwrap();
            app
        });
        h.run_steps(2);
        let ctx = h.ctx.clone();
        if second {
            crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.newWindowForDocument", json!({})).unwrap();
            h.run_steps(2);
        }
        let app = h.state_mut();
        let key = *views_of(app, app.session.documents()[0].doc.id).last().unwrap();
        app.ui.document_windows.float(&key, window_rect()).expect("the view floats");
        app.ui.tool = tool;
        let mut desktop = Self { h, host, key };
        desktop.steps(3);
        assert_eq!(desktop.host.borrow().shown.len(), 1, "one OS window");
        activate_view(desktop.h.state_mut(), key);
        desktop.steps(3);
        assert_eq!(active_key(desktop.app()), Some(key));
        assert!(host_of(desktop.app(), key).is_some_and(|host| host.window.is_some()), "the view is in the extra window");
        desktop
    }

    fn app(&self) -> &PhotocraftApp {
        self.h.state()
    }

    fn window(&self) -> ViewportId {
        *self.host.borrow().shown.keys().next().unwrap()
    }

    fn steps(&mut self, n: usize) {
        for _ in 0..n {
            let infos = {
                let mut host = self.host.borrow_mut();
                host.time += 1.0 / 60.0;
                host.infos()
            };
            let input = self.h.input_mut();
            input.focused = infos[&ViewportId::ROOT].focused == Some(true);
            input.viewports = infos;
            self.h.step();
        }
    }

    fn send(&mut self, events: Vec<Event>) {
        let id = self.window();
        self.host.borrow_mut().events.entry(id).or_default().extend(events);
        self.steps(2);
    }

    /// Document point (x, y) in the window's own points.
    fn at(&self, x: f64, y: f64) -> Pos2 {
        let host = host_of(self.app(), self.key).unwrap();
        ToolHost::shown_space(&self.h.ctx, host.canvas_id()).expect("the window draws its canvas").view.to_screen(Point::new(x, y))
    }

    fn button(&mut self, pos: Pos2, button: PointerButton, pressed: bool) {
        self.send(vec![Event::PointerMoved(pos), Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE }]);
    }

    fn click(&mut self, pos: Pos2, button: PointerButton) {
        self.button(pos, button, true);
        self.button(pos, button, false);
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.button(from, PointerButton::Primary, true);
        self.send(vec![Event::PointerMoved(from + (to - from) * 0.5)]);
        self.button(to, PointerButton::Primary, false);
    }

    fn press(&mut self, key: Key, modifiers: Modifiers) {
        self.press_physical(key, None, modifiers);
    }

    fn press_physical(&mut self, key: Key, physical_key: Option<Key>, modifiers: Modifiers) {
        let event = |pressed| Event::Key { key, physical_key, pressed, repeat: false, modifiers };
        self.send(vec![Event::ModifiersChanged(modifiers), event(true)]);
        self.send(vec![event(false), Event::ModifiersChanged(Modifiers::NONE)]);
    }

    /// Where the window shows its first `role` named `name`.
    fn shows(&self, role: Role, name: &str) -> Option<Rect> {
        self.host.borrow().shown[&self.window()].iter().find(|(r, label, _)| *r == role && label.contains(name)).map(|(.., rect)| *rect)
    }

    fn dump(&self) -> Vec<(Role, String, Rect)> {
        self.host.borrow().shown[&self.window()].iter().filter(|(_, l, _)| !l.is_empty()).cloned().collect()
    }

    /// How many nodes the main window shows.
    fn main_nodes(&self) -> usize {
        self.h.query_all_by(|_| true).count()
    }

    fn texts(&self) -> Vec<String> {
        let doc = &self.app().session.documents()[0].doc;
        doc.layers.iter().filter_map(|l| if let LayerContent::Text(t) = &l.content { Some(t.text.clone()) } else { None }).collect()
    }
}

/// Runs `check` in a window with a second view of the document, and in one with the document's only view.
fn in_each_window(tool: Tool, check: impl Fn(&mut Desktop)) {
    for second in [true, false] {
        eprintln!("second view: {second}");
        check(&mut Desktop::new(second, tool));
    }
}

/// #28253: a document window reads Esc too, with a focus of its own. The main window's View dropdown still keeps the first.
#[test]
fn the_first_escape_only_leaves_the_comparisons_dropdown_beside_another_window() {
    use super::compare_split::{COMMAND, on};
    let mut d = Desktop::new(true, Tool::Brush);
    let ctx = d.h.ctx.clone();
    crate::menus::invoke(d.h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    d.steps(4);
    d.h.get_by_role_and_label(Role::ComboBox, "View").focus();
    d.steps(4);
    let focused = |d: &Desktop| d.h.get_by_role_and_label(Role::ComboBox, "View").is_focused();
    assert!(focused(&d));
    d.h.key_press(Key::Escape);
    d.steps(4);
    assert!(on(d.app()) && !focused(&d), "the first Escape takes the focus away");
    d.h.key_press(Key::Escape);
    d.steps(4);
    assert!(!on(d.app()), "the second ends the comparison");
}

/// The other tests run the main window's pass with every step, so they would not notice a command that waits for one.
#[test]
fn a_key_down_or_up_in_another_window_asks_for_a_main_window_frame() {
    let ctx = egui::Context::default();
    ctx.add_plugin(crate::shortcuts::WakeMainWindow);
    let pass = |viewport_id: ViewportId, events: Vec<Event>| {
        let viewports = [ViewportId::ROOT, viewport_id].into_iter().map(|id| (id, egui::ViewportInfo::default())).collect();
        let mut full = ctx.run_ui(egui::RawInput { viewport_id, viewports, events, ..Default::default() }, |_| {});
        full.textures_delta.clear();
    };
    let window = ViewportId::from_hash_of("window");
    let asks = |event: Event| {
        for _ in 0..4 {
            pass(ViewportId::ROOT, Vec::new());
        }
        pass(window, vec![event]);
        ctx.has_requested_repaint_for(&ViewportId::ROOT)
    };
    assert!(!asks(Event::PointerMoved(pos2(5.0, 5.0))), "a pointer move alone does not");
    for pressed in [true, false] {
        let key = Event::Key { key: Key::B, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        assert!(asks(key), "pressed: {pressed}");
    }
}

#[test]
fn a_right_click_opens_the_tool_menu_at_the_pointer() {
    // A window with a second view of the document, and one with the document's only view.
    for second in [true, false] {
        let mut d = Desktop::new(second, Tool::RectMarquee);
        let at = d.at(90.0, 70.0);
        d.click(at, PointerButton::Secondary);
        let menu = d.app().ui.canvas_tool_menu.clone().expect("the menu is open");
        assert_eq!(menu.pos, [at.x, at.y]);
        let shown = d.shows(Role::Menu, "Canvas menu").unwrap_or_else(|| panic!("second view: {second}: the window shows it: {:?}", d.dump()));
        assert!(shown.expand(8.0).contains(at), "at the pointer: {shown:?} {at:?}");
        d.press(Key::Escape, Modifiers::NONE);
        assert!(d.app().ui.canvas_tool_menu.is_none(), "Esc closes it");
    }
}

#[test]
fn a_right_click_with_the_brush_opens_the_brush_preset_picker() {
    let mut d = Desktop::new(false, Tool::Brush);
    let before = d.dump().len();
    let at = d.at(90.0, 70.0);
    d.send(vec![Event::PointerMoved(at)]);
    let main = d.main_nodes();
    d.click(at, PointerButton::Secondary);
    assert!(d.app().ui.brush_picker.is_some(), "the picker is open");
    assert!(d.dump().len() > before + 3, "the window shows it: {:?}", d.dump());
    assert_eq!(d.main_nodes(), main, "the main window does not show it too");
    d.press(Key::Escape, Modifiers::NONE);
    assert!(d.app().ui.brush_picker.is_none(), "Esc closes it");
}

/// The window has the keyboard while the main window's view is the front one, as after the app opened the window itself.
#[test]
fn a_right_click_in_a_window_that_is_not_the_front_view_opens_the_picker_there() {
    let mut d = Desktop::new(true, Tool::Brush);
    let first = views_of(d.app(), d.key.doc)[0];
    activate_view(d.h.state_mut(), first);
    d.steps(3);
    assert_eq!(active_key(d.app()), Some(first), "the main window's view is the front one");
    let at = d.at(90.0, 70.0);
    d.send(vec![Event::PointerMoved(at)]);
    let (main, before) = (d.main_nodes(), d.dump().len());
    d.click(at, PointerButton::Secondary);
    assert!(d.app().ui.brush_picker.is_some(), "the picker is open");
    assert!(d.dump().len() > before + 3, "the clicked window shows it: {:?}", d.dump());
    assert_eq!(d.main_nodes(), main, "the main window does not");
}

/// Esc in a window cancels the save of the document it shows, not the save of another one.
#[test]
fn esc_cancels_only_the_job_of_the_windows_document() {
    for own in [true, false] {
        let mut d = Desktop::new(false, Tool::Move);
        let app = d.h.state_mut();
        app.background_jobs = true;
        app.services.save_file = Some(std::sync::Arc::new(|_, _, _, ctl| {
            loop {
                ctl.check()?;
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }));
        if !own {
            app.run("file.new", json!({"width": 20, "height": 20, "name": "Other", "background": "white"})).unwrap();
        }
        app.save_as(Some("/tmp/photocraft-test/window.psd".into())).unwrap();
        activate_view(app, d.key);
        d.steps(3);
        let job = d.app().session.jobs().first().expect("the save runs").id;
        d.press(Key::Escape, Modifiers::NONE);
        assert_eq!(d.app().ui.status.starts_with("Canceled"), own, "own: {own}, {}", d.app().ui.status);
        crate::jobs_ui::cancel(d.h.state_mut(), job);
    }
}

#[test]
fn an_idle_esc_straightens_the_windows_rotated_view_before_it_deselects() {
    let mut d = Desktop::new(false, Tool::Eyedropper);
    d.h.state_mut().run("select.all", json!({})).unwrap();
    let key = d.key;
    super::document_windows::view_mut(d.h.state_mut(), key).unwrap().rotation = 0.5;
    d.steps(2);
    let rotation = |d: &Desktop| super::document_windows::view_of(d.app(), key).unwrap().rotation;
    assert_ne!(rotation(&d), 0.0, "the window keeps the angle");
    d.press(Key::Escape, Modifiers::NONE);
    assert_eq!(rotation(&d), 0.0, "Esc straightens the view");
    assert!(d.app().session.documents()[0].doc.selection.is_some(), "the first Esc leaves the selection");
    d.press(Key::Escape, Modifiers::NONE);
    assert!(d.app().session.documents()[0].doc.selection.is_none(), "the next one deselects");
}

/// A window can hold the keyboard while another view is the front one, as when a command opened it.
#[test]
fn an_idle_esc_straightens_the_view_its_window_shows_not_the_front_view() {
    let mut d = Desktop::new(true, Tool::Move);
    let (first, second) = (views_of(d.app(), d.key.doc)[0], d.key);
    activate_view(d.h.state_mut(), first);
    for key in [first, second] {
        super::document_windows::view_mut(d.h.state_mut(), key).unwrap().rotation = 0.5;
    }
    d.steps(3);
    assert_eq!(active_key(d.app()), Some(first), "the main window's view is the front one");
    d.press(Key::Escape, Modifiers::NONE);
    let rotation = |key| super::document_windows::view_of(d.app(), key).unwrap().rotation;
    assert_eq!(rotation(second), 0.0, "the window with the keyboard is straight");
    assert_ne!(rotation(first), 0.0, "the front view keeps its angle");
}

#[test]
fn a_right_click_on_a_guide_and_on_free_transform_opens_their_menus() {
    let mut d = Desktop::new(true, Tool::Move);
    d.h.state_mut().run("view.newGuide", json!({"orientation": "vertical", "position": 20})).unwrap();
    d.steps(2);
    let at = d.at(20.0, 10.0);
    d.click(at, PointerButton::Secondary);
    assert!(d.app().ui.canvas_tool_menu.as_ref().is_some_and(|m| m.kind == super::canvas_tool_menu::MenuKind::Guide), "guide menu");
    assert!(d.shows(Role::Menu, "Canvas menu").is_some(), "{:?}", d.dump());
    d.press(Key::Escape, Modifiers::NONE);

    d.press(Key::T, Modifiers::COMMAND);
    assert!(d.app().ui.transform.is_some(), "the Free Transform shortcut runs");
    let at = d.at(90.0, 70.0);
    d.click(at, PointerButton::Secondary);
    assert!(d.shows(Role::MenuItem, "Skew").is_some() || d.dump().iter().any(|(_, l, _)| l.contains("Skew")), "{:?}", d.dump());
}

#[test]
fn the_type_tool_types_and_a_double_click_with_move_edits() {
    let mut d = Desktop::new(true, Tool::Type);
    let at = d.at(20.0, 60.0);
    d.click(at, PointerButton::Primary);
    assert!(d.app().ui.text_edit.is_some(), "a click starts a text layer");
    d.send(vec![Event::Text("Hi".into())]);
    assert_eq!(d.texts(), ["Hi"]);
    // The numeric keypad's Enter commits, as in the main window (#15084).
    d.press_physical(Key::Enter, Some(Key::NumpadEnter), Modifiers::NONE);
    assert!(d.app().ui.text_edit.is_none(), "the keypad Enter commits");
    assert_eq!(d.texts(), ["Hi"]);

    let (a, b) = (d.at(20.0, 90.0), d.at(150.0, 140.0));
    d.drag(a, b);
    assert!(d.app().ui.text_edit.is_some(), "a drag starts a text box");
    d.send(vec![Event::Text("Box".into())]);
    d.press(Key::Escape, Modifiers::NONE);
    assert!(d.app().ui.text_edit.is_none(), "Esc ends the edit");
    assert!(d.texts().iter().any(|t| t == "Box"), "{:?}", d.texts());
    d.h.state_mut().ui.tool = Tool::Move;
    d.steps(20);
    let at = d.at(24.0, 57.0);
    for pressed in [true, false, true, false] {
        d.send(vec![Event::PointerMoved(at), Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
    }
    d.steps(2);
    assert!(d.app().ui.text_edit.is_some(), "a double-click on type edits it");
    d.send(vec![Event::Text("!".into())]);
    assert!(d.texts().iter().any(|t| t.contains('!')), "{:?}", d.texts());
}

#[test]
fn a_guide_drags_out_of_the_rulers() {
    let mut d = Desktop::new(false, Tool::RectMarquee);
    d.h.state_mut().ui.extras.rulers = true;
    d.steps(3);
    let ruler = d.shows(Role::Group, "Vertical ruler").expect("the window shows its rulers");
    let to = d.at(60.0, 70.0);
    d.drag(ruler.center(), to);
    let guides = &d.app().session.documents()[0].doc.guides;
    assert_eq!((guides.vertical.len(), guides.horizontal.len()), (1, 0));
    assert!((guides.vertical[0] - 60.0).abs() < 2.0, "{:?}", guides.vertical);
}

#[test]
fn enter_and_esc_end_a_transform_a_crop_and_a_selection() {
    let mut d = Desktop::new(false, Tool::Move);
    let bounds = |d: &Desktop| d.app().session.documents()[0].revision;
    let start = bounds(&d);
    for (key, moves) in [(Key::Escape, false), (Key::Enter, true)] {
        d.press(Key::T, Modifiers::COMMAND);
        assert!(d.app().ui.transform.is_some(), "Free Transform opens");
        let (a, b) = (d.at(70.0, 60.0), d.at(90.0, 75.0));
        d.drag(a, b);
        d.press(key, Modifiers::NONE);
        assert!(d.app().ui.transform.is_none(), "{key:?} ends it");
        assert_eq!(bounds(&d) != start, moves, "{key:?}: {start:?} {:?}", bounds(&d));
    }

    // The idle Esc of the Move tool, the marquees and the Lasso keeps the selection (#28387, #33060, #34073).
    d.h.state_mut().ui.tool = Tool::Eyedropper;
    d.steps(2);
    d.press(Key::A, Modifiers::COMMAND);
    assert!(d.app().session.documents()[0].doc.selection.is_some(), "Select All");
    d.press(Key::Escape, Modifiers::NONE);
    assert!(d.app().session.documents()[0].doc.selection.is_none(), "an idle Esc deselects");

    d.press(Key::C, Modifiers::NONE);
    assert_eq!(d.app().ui.tool, Tool::Crop);
    for (key, crops) in [(Key::Escape, false), (Key::Enter, true)] {
        let (a, b) = (d.at(30.0, 30.0), d.at(120.0, 100.0));
        d.drag(a, b);
        assert!(crate::crop_ui::pending(d.app()), "a drag draws a crop");
        d.press(key, Modifiers::NONE);
        assert!(!crate::crop_ui::pending(d.app()), "{key:?} ends the crop");
        assert_eq!(d.app().session.documents()[0].doc.size.width < 200, crops, "{key:?}");
    }
}

#[test]
fn enter_opens_the_gradient_picker_in_the_window() {
    let mut d = Desktop::new(true, Tool::Gradient);
    let at = d.at(90.0, 70.0);
    d.send(vec![Event::PointerMoved(at)]);
    let (main, before) = (d.main_nodes(), d.dump().len());
    d.press(Key::Enter, Modifiers::NONE);
    assert_eq!(crate::gradient_ui::enter_picker::opened_at(d.app()), Some(at));
    assert!(d.dump().len() > before + 3, "the window shows it: {:?}", d.dump());
    assert_eq!(d.main_nodes(), main, "the main window does not show it");
}

/// #27162: the picker's first button has the focus, but the second Enter closes the picker, and holding it does not open it again.
#[test]
fn a_second_enter_closes_the_gradient_picker_in_the_window() {
    in_each_window(Tool::Gradient, |d| {
        let at = d.at(90.0, 70.0);
        d.send(vec![Event::PointerMoved(at)]);
        let opened = |d: &Desktop| crate::gradient_ui::enter_picker::opened_at(d.app()).is_some();
        d.press(Key::Enter, Modifiers::NONE);
        d.steps(3);
        assert!(opened(d), "the first Enter opens it");
        let key = |pressed, repeat| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat, modifiers: Modifiers::NONE };
        d.send(vec![key(true, false)]);
        assert!(!opened(d), "the second one closes it");
        for _ in 0..3 {
            d.send(vec![key(true, true)]);
            d.steps(2);
        }
        assert!(!opened(d), "it stays closed while the key is held");
        d.send(vec![key(false, false)]);
        d.press(Key::Enter, Modifiers::NONE);
        assert!(opened(d), "a new press opens it");
    });
}

/// eframe gives the app's own input hook the main window's input only, so Disable Touch Drawing follows this one's apart.
#[test]
fn disable_touch_drawing_holds_in_a_document_window() {
    const PEN: u64 = 7;
    const FINGER: u64 = 20;
    in_each_window(Tool::Brush, |d| {
        d.h.state_mut().services.pen_touches = Some(Box::new(|| vec![egui::TouchId(PEN)]));
        d.h.state_mut().run("prefs.set", json!({"path": "tools.disableTouchDrawing", "value": true})).unwrap();
        let (from, to) = (d.at(20.0, 20.0), d.at(120.0, 90.0));
        let revision = |d: &Desktop| d.app().session.documents()[0].revision;
        let contact = |d: &mut Desktop, id: u64| {
            let touch = |phase, pos| Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(id), phase, pos, force: Some(0.5) };
            let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            d.send(vec![touch(egui::TouchPhase::Start, from), Event::PointerMoved(from), button(from, true)]);
            for t in [0.3, 0.6, 1.0] {
                let pos = from + (to - from) * t;
                d.send(vec![touch(egui::TouchPhase::Move, pos), Event::PointerMoved(pos)]);
            }
            d.send(vec![touch(egui::TouchPhase::End, to), button(to, false), Event::PointerGone]);
            d.steps(3);
        };
        let before = revision(d);
        contact(d, FINGER);
        assert_eq!(revision(d), before, "a finger does not paint");
        contact(d, PEN);
        let drawn = revision(d);
        assert_ne!(drawn, before, "the pen does");
        contact(d, FINGER);
        assert_eq!(revision(d), drawn, "nor does a finger after it");
        d.drag(from, to);
        assert_ne!(revision(d), drawn, "the mouse does");
    });
}

/// Enter in the window that shows the compared document ends the comparison (#28252), and the main window's View
/// dropdown keeps its first Esc while that window's own passes run.
#[test]
fn enter_in_the_window_ends_the_comparison_and_the_main_windows_dropdown_keeps_its_esc() {
    use crate::canvas::compare_split::{COMMAND, on};
    in_each_window(Tool::Brush, |d| {
        let ctx = d.h.ctx.clone();
        crate::menus::invoke(d.h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
        d.steps(4);
        d.h.get_by_role_and_label(Role::ComboBox, "View").focus();
        d.steps(4);
        assert!(d.h.get_by_role_and_label(Role::ComboBox, "View").is_focused());
        d.h.key_press(Key::Escape);
        d.steps(4);
        assert!(on(d.app()), "the first Esc only leaves the dropdown");
        assert!(!d.h.get_by_role_and_label(Role::ComboBox, "View").is_focused());

        d.press(Key::Enter, Modifiers::NONE);
        assert!(!on(d.app()));
        assert_eq!(d.app().ui.tool, Tool::Brush);
    });
}

/// #27170: a press elsewhere in the main window that ends a field's edit says nothing about the next press in the
/// floating window: that click on the pasteboard is a stroke and adds its state.
#[test]
fn a_pasteboard_click_after_an_edit_ended_in_the_main_window_is_a_stroke() {
    let mut d = Desktop::new(false, Tool::ArtHistoryBrush);
    let main_click = |d: &mut Desktop, pos: Pos2| {
        d.h.event(Event::PointerMoved(pos));
        d.steps(1);
        for pressed in [true, false] {
            d.h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            d.steps(1);
        }
        d.steps(3);
    };
    let field = d.h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Opacity"));
    let field = field.expect("the options bar's Opacity").rect().center();
    main_click(&mut d, field);
    assert!(d.h.ctx.text_edit_focused(), "the field is edited");
    // The main window shows no document, so no paint tool takes this press.
    main_click(&mut d, (MAIN / 2.0).to_pos2());
    assert!(!d.h.ctx.text_edit_focused(), "the press ended the edit");
    let steps = |d: &Desktop| d.app().session.documents()[0].history.past_len();
    let before = steps(&d);
    let pasteboard = d.at(-30.0, 24.0);
    d.click(pasteboard, PointerButton::Primary);
    assert_eq!(steps(&d), before + 1);
}

/// #28494: an Alt tap inside one frame of the extra window forgets the Block Eraser's last point there too, while Alt
/// held through both clicks, which the main window's input never sees, keeps the line.
#[test]
fn an_alt_tap_in_the_window_separates_block_eraser_marks_and_a_held_alt_does_not() {
    const ALT_SHIFT: Modifiers = Modifiers { alt: true, ..Modifiers::SHIFT };
    let click = |d: &mut Desktop, at: Pos2, modifiers: Modifiers| {
        d.send(vec![Event::ModifiersChanged(modifiers), Event::PointerMoved(at)]);
        for pressed in [true, false] {
            d.send(vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers }]);
        }
        d.steps(2);
    };
    // A held Alt restores from the history source, which is empty here: both kinds of mark clear the red.
    for (case, first, tap, second, line) in [
        ("nothing between", Modifiers::NONE, false, Modifiers::SHIFT, true),
        ("Alt tapped between", Modifiers::NONE, true, Modifiers::SHIFT, false),
        ("Alt held", Modifiers::ALT, false, ALT_SHIFT, true),
    ] {
        in_each_window(Tool::Eraser, |d| {
            let app = d.h.state_mut();
            app.run("select.all", json!({})).unwrap();
            app.run("edit.clear", json!({})).unwrap();
            app.run("select.deselect", json!({})).unwrap();
            let snapshot = app.run("history.newSnapshot", json!({"name": "Empty"})).unwrap()["snapshot"].clone();
            app.run("history.setSource", json!({"snapshot": snapshot})).unwrap();
            app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
            app.ui.tool_options.eraser_mode = "block".into();
            crate::paint_mouse::sync_tool_brush(app);
            d.steps(2);
            let (from, to) = (d.at(40.5, 70.5), d.at(160.5, 70.5));
            click(d, from, first);
            if tap {
                d.send(vec![Event::ModifiersChanged(Modifiers::ALT), Event::ModifiersChanged(Modifiers::NONE)]);
            }
            click(d, to, second);
            let st = d.app().session.active().unwrap();
            let alpha = |x: i32| st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, 70)[3];
            assert!(alpha(40) < 0.5 && alpha(160) < 0.5, "{case}: both clicks mark");
            assert_eq!(alpha(100) < 0.5, line, "{case}: a line between the marks");
        });
    }
}
