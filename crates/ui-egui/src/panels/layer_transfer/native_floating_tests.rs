use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft::behavior::kurbo::Point;
use craft::ui::canvas::ToolHost;
use craft::window::system::FakeSystem;
use egui::{Context, Event, Modifiers, PointerButton, Pos2, Rect, ViewportId, ViewportIdMap, ViewportInfo, pos2, vec2};
use egui_kittest::Harness;
use photocraft_doc::LayerId;
use serde_json::json;

use crate::canvas::document_display::CanvasHost;
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

#[derive(Default)]
struct Desktop {
    windows: ViewportIdMap<(Rect, bool)>,
    events: ViewportIdMap<Vec<Event>>,
}

impl Desktop {
    fn infos(&self) -> ViewportIdMap<ViewportInfo> {
        let facts = |rect, active| ViewportInfo {
            inner_rect: Some(rect),
            outer_rect: Some(rect),
            focused: Some(active),
            native_pixels_per_point: Some(1.0),
            ..Default::default()
        };
        std::iter::once((ViewportId::ROOT, facts(Rect::from_min_size(pos2(0.0, 550.0), vec2(1100.0, 450.0)), false)))
            .chain(self.windows.iter().map(|(&id, &(rect, active))| (id, facts(rect, active))))
            .collect()
    }

    fn render(shared: &RefCell<Self>, ctx: &Context, mut window: egui::ImmediateViewport<'_>) {
        let id = window.ids.this;
        let active = window
            .builder
            .title
            .as_deref()
            .map(|title| title.starts_with("Source"))
            .or_else(|| shared.borrow().windows.get(&id).map(|(_, active)| *active))
            .unwrap_or_default();
        let size = vec2(490.0, 430.0);
        let rect = Rect::from_min_size(pos2(if active { 20.0 } else { 560.0 }, 40.0), size);
        let (mut events, viewports) = {
            let mut desktop = shared.borrow_mut();
            desktop.windows.insert(id, (rect, active));
            (desktop.events.remove(&id).unwrap_or_default(), desktop.infos())
        };
        let modifiers = events
            .iter()
            .find_map(|event| match event {
                Event::PointerButton { modifiers, .. } => Some(*modifiers),
                _ => None,
            })
            .unwrap_or_default();
        events.insert(0, Event::ModifiersChanged(modifiers));
        let input = egui::RawInput {
            viewport_id: id,
            viewports,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events,
            focused: active,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| (window.viewport_ui_cb)(ui));
        output.textures_delta.clear();
    }
}

fn drag_between_native_windows(drop_in_destination: bool, release_modifiers: Modifiers, background: bool, auto_select: bool) {
    let desktop = Rc::new(RefCell::new(Desktop::default()));
    let render = Rc::clone(&desktop);
    Context::set_immediate_viewport_renderer(move |ctx, window| Desktop::render(&render, ctx, window));
    let context = Context::default();
    let system = Arc::new(FakeSystem::new());
    let spec = craft::ui::runtime::InstallSpec::new(craft::host::target::ShellInfo::default(), system.clone());
    craft::ui::runtime::install(&context, spec).unwrap();
    PhotocraftApp::setup_context(&context, Default::default());
    context.set_embed_viewports(false);
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"name": "Source", "width": 480, "height": 340})).unwrap();
    let paint = if background {
        session.active().unwrap().doc.background().expect("an opaque document has a locked Background").id
    } else {
        let paint = LayerId(session.execute("layer.new.layer", json!({"name": "paint"})).unwrap()["layer"].as_u64().unwrap());
        session.execute("select.rect", json!({"x": 100, "y": 80, "width": 60, "height": 50})).unwrap();
        session.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        session.execute("select.deselect", json!({})).unwrap();
        paint
    };
    session.execute("file.new", json!({"name": "Destination", "width": 600, "height": 400})).unwrap();
    session.set_active(0);
    let mut app = PhotocraftApp::with_context(context.clone(), session, Services::default());
    app.background_jobs = false;
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = auto_select;
    app.ui.extras.snap = false;
    let mut h = Harness::builder().with_context(context.clone()).with_size(vec2(1100.0, 450.0)).with_max_steps(64).build_eframe(move |_| app);
    h.run_steps(4);
    crate::menus::invoke(h.state_mut(), &context, "window.arrange.floatAllInWindows", json!({})).unwrap();
    for _ in 0..6 {
        h.input_mut().viewports = desktop.borrow().infos();
        h.step();
    }
    let (source, dest) = {
        let desktop = desktop.borrow();
        assert_eq!(desktop.windows.len(), 2);
        let viewport = |active| desktop.windows.iter().find_map(|(&id, &(_, source))| (active == source).then_some(id)).unwrap();
        (viewport(true), viewport(false))
    };
    let origin = |id| desktop.borrow().windows[&id].0.min;
    let view = |doc| {
        let host = CanvasHost::primary(h.state(), doc);
        ToolHost::shown_space(&context, host.canvas_id()).expect("the native window exposes its canvas").view
    };
    let grab = view(0).to_screen(Point::new(120.0, 96.0));
    let drop = if background { Point::new(220.0, 120.0) } else { Point::new(260.0, 140.0) };
    let destination = view(1).to_screen(drop);
    assert!(view(1).rect.contains(destination));
    let drop_in_source_points = destination + (origin(dest) - origin(source));
    let button = |pos, pressed, modifiers| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };
    let before = h.state().session.documents()[0].history.entries().len();
    let mut event = |local: Pos2, event| {
        let global = origin(source) + local.to_vec2();
        system.set_pointer(Some([global.x, global.y]));
        h.input_mut().viewports = desktop.borrow().infos();
        desktop.borrow_mut().events.insert(source, vec![event]);
        h.step();
    };
    event(grab, Event::PointerMoved(grab));
    event(grab, button(grab, true, Modifiers::NONE));
    let start_drag = grab + vec2(18.0, 0.0);
    event(start_drag, Event::PointerMoved(start_drag));
    event(drop_in_source_points, Event::PointerMoved(drop_in_source_points));
    let release = if drop_in_destination { drop_in_source_points } else { start_drag };
    event(release, button(release, false, release_modifiers));
    h.run_steps(2);

    let docs = h.state().session.documents();
    let bounds = |layer| photocraft_engine::layer_multi_cmds::layer_bounds(layer).unwrap();
    let source = bounds(docs[0].doc.layer(paint).unwrap());
    let original = if background { docs[0].doc.bounds() } else { photocraft_geom::Rect::new(100, 80, 160, 130) };
    if !drop_in_destination {
        assert_eq!(docs[1].doc.layers.len(), 1, "crossing another window does not copy on its own");
        if background {
            assert_eq!(docs[0].history.entries().len(), before, "a locked Background never moves in its document");
            assert_eq!(source, original);
            if auto_select {
                assert!(!h.state().dialog_open(), "Auto-Select keeps the regular layer marquee");
                assert!(docs[0].selected_layers().is_empty(), "the marquee skips the locked Background");
            } else {
                assert!(h.state().dialog_open(), "a refused move still explains the lock");
                assert_eq!(docs[0].selected_layers(), [paint]);
            }
        } else {
            assert_eq!(docs[0].history.entries().len(), before + 1, "the release back in the source commits a Move");
            assert_ne!(source, original, "the layer moves inside the source window");
        }
        return;
    }
    assert_eq!(docs[1].doc.layers.len(), 2, "a native cross-window release copies one layer (Auto-Select: {auto_select})");
    assert_eq!(docs[0].history.entries().len(), before, "the source has no Move history step");
    assert_eq!(source, original);
    let (doc, copied) = (&docs[1].doc, docs[1].active_layer.unwrap());
    let expected = if background {
        assert!(docs[0].doc.is_background(paint));
        assert_eq!(docs[0].selected_layers(), [paint], "a cross-window copy preserves source layer selection");
        assert!(!doc.is_background(copied));
        assert!(!doc.layer(copied).unwrap().locks.position, "the Background copy becomes an ordinary layer");
        original.translate(100, 24)
    } else if release_modifiers.shift {
        photocraft_geom::Rect::new(270, 175, 330, 225)
    } else {
        photocraft_geom::Rect::new(240, 124, 300, 174)
    };
    assert_eq!(bounds(doc.layer(copied).unwrap()), expected, "the destination uses its own canvas coordinates");
}

#[test]
fn move_copies_between_separate_native_document_windows() {
    drag_between_native_windows(true, Modifiers::NONE, false, false);
}

#[test]
fn shift_drop_centres_the_copy_in_a_different_sized_native_window() {
    drag_between_native_windows(true, Modifiers::SHIFT, false, false);
}

#[test]
fn returning_to_the_source_native_window_keeps_the_ordinary_move() {
    drag_between_native_windows(false, Modifiers::NONE, false, false);
}

#[test]
fn an_opened_images_locked_background_can_be_copied_between_native_windows() {
    drag_between_native_windows(true, Modifiers::NONE, true, false);
    drag_between_native_windows(true, Modifiers::NONE, true, true);
}

#[test]
fn returning_to_the_source_does_not_move_its_locked_background() {
    drag_between_native_windows(false, Modifiers::NONE, true, false);
}

#[test]
fn returning_to_the_source_keeps_the_background_marquee_with_auto_select() {
    drag_between_native_windows(false, Modifiers::NONE, true, true);
}
