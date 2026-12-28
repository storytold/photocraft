//! #16892: Float in Window and Float All in Windows size each window to its document, cascade Float All about 11
//! points right and 24 down, and Float in Window leaves the tab strip on its last tab. #28370: Cascade gives the same
//! places and keeps the windows' sizes.
//!
//! The six documents of the measured start state, W1..W6 tabbed in one strip with W1 active. A stand-in for the window
//! system opens each document window where and as large as the app asks and runs its pass on the harness's context, as
//! eframe does, so the window's own canvas lays out the document.

use std::cell::RefCell;
use std::rc::Rc;

use craft::behavior::kurbo::{Point, Rect as DocRect, Size};
use craft::ui::canvas::ToolHost;
use egui::accesskit::Role;
use egui::{Pos2, Rect, Vec2, ViewportId, ViewportIdMap, ViewportInfo, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::document_display::CanvasHost;

/// The main window, large enough for the biggest document's window inside its document area.
const MAIN: Vec2 = vec2(1600.0, 1000.0);

/// W1..W6 as the reference application's run measured them.
const SIZES: [(u32, u32); 6] = [(400, 300), (300, 400), (500, 250), (200, 200), (640, 480), (256, 512)];

type App = Box<PhotocraftApp>;
type H = Harness<'static, App>;

/// The document windows the stand-in system opened: each viewport and the rect it stands at.
#[derive(Default)]
struct Host {
    windows: Vec<(ViewportId, Rect)>,
}

impl Host {
    fn infos(&self) -> ViewportIdMap<ViewportInfo> {
        let info = |rect: Rect| ViewportInfo {
            inner_rect: Some(rect),
            outer_rect: Some(rect),
            focused: Some(false),
            native_pixels_per_point: Some(1.0),
            ..Default::default()
        };
        let mut viewports: ViewportIdMap<ViewportInfo> = [(ViewportId::ROOT, info(Rect::from_min_size(Pos2::ZERO, MAIN)))].into_iter().collect();
        for (viewport, rect) in &self.windows {
            viewports.insert(*viewport, info(*rect));
        }
        viewports
    }

    fn render(host: &RefCell<Self>, ctx: &egui::Context, mut viewport: egui::ImmediateViewport<'_>) {
        let id = viewport.ids.this;
        let rect = {
            let mut host = host.borrow_mut();
            match host.windows.iter().find(|(seen, _)| *seen == id) {
                Some((_, rect)) => *rect,
                None => {
                    let size = viewport.builder.inner_size.expect("a document window opens at a size");
                    let rect = Rect::from_min_size(viewport.builder.position.unwrap_or(Pos2::ZERO), size);
                    host.windows.push((id, rect));
                    rect
                }
            }
        };
        let viewports = host.borrow().infos();
        let input = egui::RawInput { viewport_id: id, viewports, screen_rect: Some(Rect::from_min_size(Pos2::ZERO, rect.size())), ..Default::default() };
        let mut full = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
        full.textures_delta.clear();
    }
}

/// The whole app with W1..W6 tabbed in one strip, W1 active, at 100 %.
fn desktop() -> (H, Rc<RefCell<Host>>) {
    let host = Rc::new(RefCell::new(Host::default()));
    let shared = host.clone();
    egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| Host::render(&shared, ctx, viewport));
    let mut h = Harness::builder().with_size(MAIN).with_step_dt(1.0 / 60.0).with_max_steps(128).build_eframe(|cc| {
        use craft::window::policy::{CaptionFamily, Captions, Decision, Desktop, DesktopKind, Frame};
        let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout: craft::window::Layout::default() });
        let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
        let decision = Decision { frame, overridden: None, desktop };
        PhotocraftApp::setup_window(&cc.egui_ctx, crate::theme::AppTheme::pro(), decision, None);
        cc.egui_ctx.set_embed_viewports(false);
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        for (i, (width, height)) in SIZES.iter().enumerate() {
            app.run("file.new", json!({"width": width, "height": height, "name": format!("W{}", i + 1)})).expect("open a test document");
        }
        app.sync_views();
        assert!(app.session.set_active(0), "W1 is open and becomes the active one");
        app
    });
    steps(&mut h, &host, 6);
    (h, host)
}

/// Runs `n` frames with the main window's input listing every document window the system knows.
fn steps(h: &mut H, host: &RefCell<Host>, n: usize) {
    for _ in 0..n {
        h.input_mut().viewports = host.borrow().infos();
        h.step();
    }
}

/// Runs one Window › Arrange command through the menu's command path and lets the frames settle.
fn arrange(h: &mut H, host: &RefCell<Host>, command: &str) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, &format!("window.arrange.{command}"), json!({})).expect("the arrangement runs");
    steps(h, host, 6);
}

/// The index of document `name`.
fn index(h: &H, name: &str) -> usize {
    h.state().session.documents().iter().position(|st| st.doc.name == name).expect("the document is open")
}

/// The floating window showing document `name`: its app id and its rect.
fn window_of(h: &H, name: &str) -> (u64, Rect) {
    let id = h.state().session.documents()[index(h, name)].doc.id;
    h.state()
        .ui
        .document_windows
        .floating
        .iter()
        .find(|(group, _)| group.documents == [crate::state::ViewKey::first(id)])
        .map(|(group, rect)| (group.id, *rect))
        .expect("the document has a floating window of its own")
}

/// Float in Window on W1 (400 x 300 at 100 %): the window's canvas shows the whole document at 100 %, and the window
/// is the document with its chrome round it, not a much bigger area.
#[test]
fn float_in_window_sizes_the_window_to_show_the_whole_document() {
    let (mut h, host) = desktop();
    arrange(&mut h, &host, "floatInWindow");
    let w1 = index(&h, "W1");
    let (window, rect) = window_of(&h, "W1");
    let space =
        ToolHost::shown_space(&h.ctx, CanvasHost { idx: w1, window: Some(window), view: 0 }.canvas_id()).expect("the window's canvas drew the document");
    let view = space.view;
    assert!((h.state().ui.views[w1].zoom - 1.0).abs() < 1e-3, "W1 stays at 100 %: {}", h.state().ui.views[w1].zoom);
    let image = Rect::from_points(&view.quad(DocRect::from_origin_size(Point::ZERO, Size::new(400.0, 300.0))));
    let bar = craft::ui::style::StyleCx::with_root(&h.ctx, |cx| cx.tokens.size.icon.md);
    // The scroll bars cover the view's right and bottom edges.
    let free = Rect::from_min_max(view.rect.min, view.rect.max - Vec2::splat(bar));
    assert!(free.expand(0.5).contains_rect(image), "the whole document shows in the window's canvas: image {image:?}, free view {free:?}");
    assert!(
        rect.width() < image.width() * 1.5 && rect.height() < image.height() * 1.5,
        "the window {rect:?} is the document {image:?} with its chrome round it, not much bigger"
    );
}

/// Float All in Windows: each window is sized to its document (W5 640 x 480 gets a larger one than W4 200 x 200), none
/// is larger than the document area, and each stands about 11 points right of and 24 below the one before it.
#[test]
fn float_all_sizes_each_window_to_its_document_and_cascades_by_the_measured_step() {
    let (mut h, host) = desktop();
    let area = h.state().document_arrange_area.expect("the document area is laid out");
    arrange(&mut h, &host, "floatAllInWindows");
    let (_, w4) = window_of(&h, "W4");
    let (_, w5) = window_of(&h, "W5");
    assert!(w5.width() > w4.width() && w5.height() > w4.height(), "W5's window {w5:?} is larger than W4's {w4:?}");
    let rects: Vec<Rect> = h.state().ui.document_windows.floating.iter().map(|(_, rect)| *rect).collect();
    assert_eq!(rects.len(), SIZES.len(), "every document has a window");
    for rect in &rects {
        assert!(rect.width() <= area.width() + 0.5 && rect.height() <= area.height() + 0.5, "the window {rect:?} fits the document area {area:?}");
    }
    for pair in rects.windows(2) {
        let step = pair[1].min - pair[0].min;
        assert!((step.x - 11.0).abs() < 1.0 && (step.y - 24.0).abs() < 1.0, "the next window stands about 11 right and 24 down: {step:?}");
    }
}

/// Float in Window from W1..W6 tabbed with W1 active: the strip shows its last tab, W6, and W1 stays active, also in
/// the frames that follow.
#[test]
fn float_in_window_leaves_the_strip_on_its_last_tab_and_keeps_the_document_active() {
    let (mut h, host) = desktop();
    arrange(&mut h, &host, "floatInWindow");
    steps(&mut h, &host, 4);
    assert_eq!(h.state().session.active_index(), Some(index(&h, "W1")), "W1 stays active in its window");
    let selected: Vec<String> = h
        .query_all_by_role(Role::Tab)
        .filter(|tab| tab.accesskit_node().is_selected() == Some(true))
        .filter_map(|tab| tab.accesskit_node().label().map(|label| label.to_string()))
        .filter(|label| label.starts_with('W'))
        .collect();
    assert_eq!(selected.len(), 1, "one document tab is selected in the strip: {selected:?}");
    assert!(selected[0].starts_with("W6"), "the strip shows its last tab, W6: {selected:?}");
}

/// Every floating window's rect, in the cascade's order.
fn rects(h: &H) -> Vec<Rect> {
    h.state().ui.document_windows.floating.iter().map(|(_, rect)| *rect).collect()
}

/// `after` has the windows of `before`, each at the same place and size to within half a point.
fn assert_same(before: &[Rect], after: &[Rect], why: &str) {
    assert_eq!(before.len(), after.len(), "{why}: the same windows");
    for (a, b) in before.iter().zip(after) {
        assert!((a.min - b.min).length() < 0.5 && (a.size() - b.size()).length() < 0.5, "{why}: {a:?} became {b:?}");
    }
}

/// Cascade is Float All in Windows' cascade (#28370): right after it nothing moves or changes size, and after Tile,
/// run once or twice, the windows go back to it. Rulers on, which take room of their own in each window.
#[test]
fn cascade_gives_float_all_s_places_and_sizes() {
    let (mut h, host) = desktop();
    h.state_mut().ui.extras.rulers = true;
    steps(&mut h, &host, 2);
    arrange(&mut h, &host, "floatAllInWindows");
    let floated = rects(&h);
    assert_eq!(floated.len(), SIZES.len(), "every document has a window");
    arrange(&mut h, &host, "cascade");
    assert_same(&floated, &rects(&h), "Cascade after Float All");
    arrange(&mut h, &host, "tile");
    arrange(&mut h, &host, "tile");
    let tiled = rects(&h)[0].size();
    assert!((tiled - floated[0].size()).length() > 1.0, "Tile gave the windows other sizes: {tiled:?}");
    arrange(&mut h, &host, "cascade");
    assert_same(&floated, &rects(&h), "Cascade after Tile");

    // The user gives a window the size it had tiled: the next Cascade keeps it.
    let window = &mut h.state_mut().ui.document_windows.floating[0].1;
    *window = Rect::from_min_size(window.min, tiled);
    arrange(&mut h, &host, "cascade");
    assert!((rects(&h)[0].size() - tiled).length() < 0.5, "the window keeps the user's size: {:?}", rects(&h)[0]);
}

/// Cascade moves a single floating window back to the document area's top left and keeps its size (#28370), also a
/// size it was given after Tile.
#[test]
fn cascade_only_moves_a_single_floating_window() {
    let (mut h, host) = desktop();
    arrange(&mut h, &host, "floatInWindow");
    let placed = rects(&h);
    h.state_mut().ui.document_windows.floating[0].1 = placed[0].translate(vec2(90.0, 70.0));
    arrange(&mut h, &host, "cascade");
    assert_same(&placed, &rects(&h), "Cascade with one floating window");

    arrange(&mut h, &host, "floatAllInWindows");
    arrange(&mut h, &host, "tile");
    let resized = rects(&h)[0].size() + vec2(60.0, 40.0);
    let window = &mut h.state_mut().ui.document_windows.floating[0].1;
    *window = Rect::from_min_size(window.min, resized);
    arrange(&mut h, &host, "cascade");
    assert!((rects(&h)[0].size() - resized).length() < 0.5, "a window resized after Tile keeps that size: {:?}", rects(&h)[0]);
}

/// A floating window of several tabs keeps its size, tab row included, and only takes its place in the cascade.
#[test]
fn cascade_keeps_the_size_of_a_window_with_several_tabs() {
    let (mut h, host) = desktop();
    arrange(&mut h, &host, "floatInWindow");
    // A new document opens as a tab of the active floating window.
    h.state_mut().run("file.new", json!({"width": 320, "height": 240, "name": "W7"})).expect("open a second document in the window");
    steps(&mut h, &host, 6);
    assert_eq!(h.state().ui.document_windows.floating[0].0.documents.len(), 2, "the window holds two tabs");
    let size = rects(&h)[0].size();
    arrange(&mut h, &host, "cascade");
    let after = rects(&h)[0].size();
    assert!((after - size).length() < 0.5, "the window keeps its size: {size:?} became {after:?}");
}
