//! With Preferences in an OS window of its own, the questions its buttons and rows open show and answer in that window:
//! the main window lies under it (#30994). The stand-in for the window system runs the window's frames on the app's
//! context with their own input, as eframe does.
use std::cell::RefCell;
use std::rc::Rc;

use egui::accesskit::{Node, Role};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, ViewportId, ViewportInfo, pos2, vec2};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;

const WARNINGS: (&str, &str) = ("Reset All Warning Dialogs", "Show previously dismissed warning dialogs again?");
const ON_QUIT: (&str, &str) = ("Reset Preferences On Quit", "Reset preferences when you next quit PhotoCraft?");

/// The Preferences window as the window system has it.
#[derive(Default)]
struct Window {
    id: Option<ViewportId>,
    events: Vec<Event>,
    nodes: Vec<Node>,
}

const PLACE: Rect = Rect { min: pos2(150.0, 80.0), max: pos2(1250.0, 860.0) };

fn info(rect: Rect, focused: bool) -> ViewportInfo {
    ViewportInfo { inner_rect: Some(rect), outer_rect: Some(rect), focused: Some(focused), native_pixels_per_point: Some(1.0), ..Default::default() }
}

fn infos(window: Option<ViewportId>) -> egui::ViewportIdMap<ViewportInfo> {
    let main = info(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0)), window.is_none());
    std::iter::once((ViewportId::ROOT, main)).chain(window.map(|id| (id, info(PLACE, true)))).collect()
}

struct Desktop {
    h: Harness<'static, Box<PhotocraftApp>>,
    window: Rc<RefCell<Window>>,
}

impl Desktop {
    fn new(page: &'static str) -> Self {
        let window = Rc::new(RefCell::new(Window::default()));
        let shared = Rc::clone(&window);
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            let id = viewport.ids.this;
            let events = {
                let mut window = shared.borrow_mut();
                window.id = Some(id);
                std::mem::take(&mut window.events)
            };
            let input = RawInput {
                viewport_id: id,
                viewports: infos(Some(id)),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, PLACE.size())),
                events,
                ..Default::default()
            };
            let mut full = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
            full.textures_delta.clear();
            if let Some(update) = full.platform_output.accesskit_update.take() {
                shared.borrow_mut().nodes = update.nodes.into_iter().map(|(_, node)| node).collect();
            }
        });
        let h = Harness::builder().with_size(vec2(1400.0, 900.0)).build_eframe(move |cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            cc.egui_ctx.set_embed_viewports(false);
            let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
            super::open_preferences(&mut app, page);
            app
        });
        let mut desktop = Self { h, window };
        desktop.steps(6);
        assert!(desktop.window.borrow().id.is_some(), "Preferences opens a window of its own");
        desktop
    }

    fn steps(&mut self, n: usize) {
        for _ in 0..n {
            let window = self.window.borrow().id;
            let input = self.h.input_mut();
            input.viewports = infos(window);
            input.focused = window.is_none();
            self.h.step();
        }
    }

    fn send(&mut self, events: Vec<Event>) {
        self.window.borrow_mut().events.extend(events);
        self.steps(3);
    }

    /// The centre of the `role` labelled `label` in the Preferences window: the one nearest to `text`, if given.
    fn centre(&self, role: Role, label: &str, text: Option<&str>) -> Pos2 {
        let window = self.window.borrow();
        let centre = |node: &Node| node.bounds().map(|at| pos2(((at.x0 + at.x1) / 2.0) as f32, ((at.y0 + at.y1) / 2.0) as f32));
        let near = text.and_then(|text| window.nodes.iter().find(|node| node.label() == Some(text) || node.value() == Some(text)).and_then(centre));
        let places = window.nodes.iter().filter(|node| node.role() == role && node.label() == Some(label)).filter_map(centre);
        let distance = |at: &Pos2| near.map_or(0.0, |near| at.distance(near));
        places.min_by(|a, b| distance(a).total_cmp(&distance(b))).unwrap_or_else(|| panic!("Preferences shows {label}"))
    }

    fn click(&mut self, role: Role, label: &str) {
        let at = self.centre(role, label, None);
        self.click_at(at);
    }

    /// Clicks the button `label` of the question `question`: the window has an OK and a Cancel of its own.
    fn click_answer(&mut self, question: &str, label: &str) {
        let at = self.centre(Role::Button, label, Some(question));
        self.click_at(at);
    }

    fn click_at(&mut self, at: Pos2) {
        let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        self.send(vec![Event::PointerMoved(at)]);
        self.send(vec![button(true)]);
        self.send(vec![button(false)]);
    }

    fn key(&mut self, key: Key) {
        for pressed in [true, false] {
            self.send(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }]);
        }
    }

    /// Whether the Preferences window shows `text`, all of it inside the window.
    fn shows(&self, text: &str) -> bool {
        let size = PLACE.size();
        self.window.borrow().nodes.iter().any(|node| {
            (node.label() == Some(text) || node.value() == Some(text))
                && node.bounds().is_some_and(|at| at.x0 >= 0.0 && at.y0 >= 0.0 && at.x1 <= f64::from(size.x) && at.y1 <= f64::from(size.y))
        })
    }
}

#[test]
fn the_reset_questions_and_the_no_copy_warning_show_and_answer_in_the_preferences_window() {
    type Answer = fn(&mut Desktop, &str, &str);
    let click: Answer = |desktop, question, how| desktop.click_answer(question, how);
    // Each question once with a button and once with a key, each answer once. The second question has a document under
    // the window.
    let rounds: [((&str, &str), &str, Answer); 4] = [
        (WARNINGS, "OK", click),
        (WARNINGS, "Escape", |desktop, _, _| desktop.key(Key::Escape)),
        (ON_QUIT, "Cancel", click),
        (ON_QUIT, "Enter", |desktop, _, _| desktop.key(Key::Enter)),
    ];
    let mut desktop = Desktop::new("general");
    for ((button, question), how, answer) in rounds {
        if question == ON_QUIT.1 && desktop.h.state().session.active().is_none() {
            desktop.h.state_mut().run("file.new", json!({"width": 64, "height": 48})).expect("a document");
            desktop.steps(3);
        }
        desktop.click(Role::Button, button);
        assert!(desktop.shows(question), "{button}: the question shows in the Preferences window");
        answer(&mut desktop, question, how);
        assert!(!desktop.shows(question), "{button}: {how} answers the question");
        assert!(super::window_open(desktop.h.state()), "{button}: {how} leaves Preferences open");
    }
    super::open_preferences(desktop.h.state_mut(), "fileHandling");
    desktop.steps(3);
    desktop.click(Role::CheckBox, "Do not append \"copy\" to filename when saving a copy");
    assert!(desktop.shows("Don't show again"));
    desktop.key(Key::Escape);
    assert!(!desktop.shows("Don't show again"));
    assert!(super::window_open(desktop.h.state()));
    // The window still takes input after the last answer: Escape now closes it.
    desktop.key(Key::Escape);
    assert!(!super::window_open(desktop.h.state()));
}
