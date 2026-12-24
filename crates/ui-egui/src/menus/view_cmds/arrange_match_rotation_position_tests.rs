//! #28288: Window › Arrange › Match Rotation turns every other view about its image's centre, which keeps its place on
//! the screen; an image centre outside its view comes to the middle. Each view is measured against its own canvas. The
//! entry runs through the menu, and positions are read from the canvas the app draws.

use craft::behavior::CanvasView;
use craft::behavior::kurbo::{Point, Rect as DocRect, Size};
use craft::ui::canvas::ToolHost;
use egui::{Vec2, vec2};
use egui_kittest::Harness;
use serde_json::json;

use crate::canvas::document_display::active_view;
use crate::canvas::document_windows::{activate_view, host_of, view_mut, view_of, views_of};
use crate::state::{View, ViewKey};
use crate::{PhotocraftApp, Services};

type H = Harness<'static, Box<PhotocraftApp>>;

const MATCH_ROTATION: &str = "window.arrange.matchRotation";
const IMAGE: Size = Size::new(2000.0, 1500.0);

/// `documents` tabs of 2000 x 1500, the first one active.
fn harness(documents: usize) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    for _ in 0..documents {
        app.run("file.new", json!({"width": 2000, "height": 1500, "background": "transparent"})).unwrap();
    }
    app.session.prefs.edit(|prefs| {
        prefs.general.animated_zoom = false;
        prefs.tools.overscroll = true;
    });
    app.session.set_active(0);
    app.ui.extras.rulers = true;
    app.sync_views();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(vec2(1920.0, 1080.0)).with_context(ctx).with_pixels_per_point(1.0).build_eframe(move |_| app);
    h.run_steps(8);
    h
}

fn menu(h: &mut H, command: &str, params: serde_json::Value) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, command, params).unwrap();
}

fn key(h: &H, document: usize) -> ViewKey {
    ViewKey::first(h.state().session.documents()[document].doc.id)
}

fn set(h: &mut H, key: ViewKey, center: [f32; 2], zoom: f32, rotation: f32) {
    let view = view_mut(h.state_mut(), key).expect("the view is kept");
    (view.center, view.zoom, view.rotation) = (center, zoom, rotation);
    view.clear_pending();
}

fn view(h: &H, key: ViewKey) -> View {
    view_of(h.state(), key).expect("the view is kept")
}

/// Where the middle of the image is from the middle of the canvas that draws it.
fn image_offset(shown: CanvasView) -> Vec2 {
    let corners = shown.quad(DocRect::from_origin_size(Point::ZERO, IMAGE));
    corners.iter().fold(Vec2::ZERO, |sum, corner| sum + corner.to_vec2()) / 4.0 - shown.rect.center().to_vec2()
}

/// Picks the view's tab and reads the canvas it is drawn in.
fn pick(h: &mut H, key: ViewKey) -> CanvasView {
    activate_view(h.state_mut(), key);
    h.run_steps(4);
    active_view(h.state()).expect("the active view is drawn")
}

fn near(actual: Vec2, expected: Vec2, what: &str) {
    assert!((actual - expected).length() <= 1.0, "{what}: expected {expected:?}, got {actual:?}");
}

/// Mirrors both documents' views, or turns them back, with View › Flip Horizontal; the first one ends up active.
fn mirror(h: &mut H, flip: bool) {
    for document in [1, 0] {
        let key = key(h, document);
        pick(h, key);
        menu(h, "view.flipHorizontal", json!({"on": flip}));
        h.run_steps(2);
        assert_eq!(pick(h, key).flip_x, flip, "the canvas draws the flip");
    }
}

/// Sets the first document's angle to `to`, the second view up, and matches; the second tab's image offset before and after.
fn matched(h: &mut H, center: [f32; 2], zoom: f32, from: f32, to: f32) -> (Vec2, Vec2) {
    let (source, target) = (key(h, 0), key(h, 1));
    set(h, target, center, zoom, from);
    let before = image_offset(pick(h, target));
    pick(h, source);
    set(h, source, [900.0, 700.0], 1.0, to);
    h.run_steps(2);
    let active = view(h, source);
    let steps: Vec<_> = h.state().session.documents().iter().map(|d| (d.revision, d.history.past_len())).collect();

    menu(h, MATCH_ROTATION, json!({}));

    assert_eq!(view(h, source), active, "the active view does not move");
    assert!(h.state().session.documents().iter().map(|d| (d.revision, d.history.past_len())).eq(steps), "no history step");
    assert_eq!((view(h, target).rotation, view(h, target).zoom), (to, zoom), "the angle is copied, the zoom stays");
    (before, image_offset(pick(h, target)))
}

#[test]
fn the_image_centre_keeps_its_place_on_the_screen() {
    let mut h = harness(2);
    for flip in [false, true] {
        mirror(&mut h, flip);
        for (center, zoom, from, to) in
            [([750.0, 600.0], 2.0, 0.0, 40.0), ([900.0, 900.0], 1.0, 0.0, 180.0), ([920.0, 870.0], 0.5, 10.0, -60.0), ([1100.0, 700.0], 1.5, -100.25, 22.75)]
        {
            let (before, after) = matched(&mut h, center, zoom, from, to);
            assert!(before.length() > 50.0, "the view starts off the image's centre: {before:?}");
            near(after, before, &format!("flip {flip}, {zoom} from {from} to {to}"));
        }
    }
    // Half a turn, by hand: 100 left and 150 below the image's centre becomes 100 right and 150 above it.
    mirror(&mut h, false);
    matched(&mut h, [900.0, 900.0], 1.0, 0.0, 180.0);
    let center = view(&h, key(&h, 1)).center;
    near(center.into(), vec2(1100.0, 600.0), "half a turn");
}

#[test]
fn an_image_centre_outside_the_view_comes_to_the_middle() {
    let mut h = harness(2);
    let half = active_view(h.state()).unwrap().rect.size() / 2.0;
    for (x, y, from, to, kept) in [
        (half.x - 10.0, 0.0, 0.0, 30.0, true),
        (half.x + 10.0, 0.0, 0.0, 30.0, false),
        (0.0, half.y - 10.0, 0.0, 30.0, true),
        (0.0, -half.y - 10.0, 0.0, 30.0, false),
        (half.x + 10.0, 0.0, 0.0, 0.0, false),
        (half.x - 10.0, 0.0, 0.0, 0.0, true),
    ] {
        // At 200 % a document pixel is two points.
        let (before, after) = matched(&mut h, [1000.0 + x / 2.0, 750.0 + y / 2.0], 2.0, from, to);
        near(before, vec2(-x, -y), "the start");
        near(after, if kept { before } else { Vec2::ZERO }, &format!("({x}, {y}) from {from} to {to}"));
    }
}

/// A place in the main canvas that is out of sight in a narrower pane or window: the view's own canvas decides.
#[test]
fn panes_and_floating_windows_use_their_own_canvas() {
    for layout in ["window.arrange.twoUpVertical", "window.arrange.floatInWindow"] {
        let mut h = harness(2);
        let main = active_view(h.state()).unwrap().rect;
        let (source, target) = (key(&h, 0), key(&h, 1));
        let floats = layout.ends_with("floatInWindow");
        menu(&mut h, layout, if floats { json!({"document": target.doc.0}) } else { json!({}) });
        if floats {
            let rect = &mut h.state_mut().ui.document_windows.floating[0].1;
            *rect = egui::Rect::from_min_size(rect.min, vec2(700.0, 500.0));
        }
        h.run_steps(8);
        activate_view(h.state_mut(), source);
        h.run_steps(4);
        let body = |h: &H| ToolHost::shown_space(&h.ctx, host_of(h.state(), target).expect("shown").canvas_id()).expect("drawn").view;
        let half = body(&h).rect.width() / 2.0;
        assert!(half + 10.0 < main.width() / 2.0, "{layout}: narrower than the main canvas");
        for (x, kept) in [(half - 10.0, true), (half + 10.0, false)] {
            set(&mut h, source, [1000.0, 750.0], 1.0, 30.0);
            set(&mut h, target, [1000.0 + x, 750.0], 1.0, 0.0);
            h.run_steps(4);
            let before = image_offset(body(&h));
            near(before, vec2(-x, 0.0), "the start");
            menu(&mut h, MATCH_ROTATION, json!({}));
            h.run_steps(4);
            near(image_offset(body(&h)), if kept { before } else { Vec2::ZERO }, &format!("{layout} at {x}"));
        }
    }
}

/// The other view of the active document (New Window) in a hidden tab takes the tabbed canvas it would show in.
#[test]
fn a_documents_other_view_in_a_hidden_tab_turns_about_its_image_centre() {
    let mut h = harness(1);
    menu(&mut h, "window.arrange.newWindowForDocument", json!({}));
    h.run_steps(4);
    let first = key(&h, 0);
    let second = views_of(h.state(), first.doc).into_iter().find(|k| *k != first).expect("a second view");
    let half = active_view(h.state()).unwrap().rect.width() / 2.0;
    for (x, kept) in [(half - 10.0, true), (half + 10.0, false)] {
        activate_view(h.state_mut(), second);
        set(&mut h, second, [1000.0, 750.0], 1.0, 30.0);
        set(&mut h, first, [1000.0 + x, 750.0], 1.0, 0.0);
        h.run_steps(4);
        assert_eq!(host_of(h.state(), first), None, "the first view's tab is hidden");
        menu(&mut h, MATCH_ROTATION, json!({}));
        let shown = pick(&mut h, first);
        near(image_offset(shown), if kept { vec2(-x, 0.0) } else { Vec2::ZERO }, &format!("at {x}"));
    }
}

/// A tab that never drew has no position yet: Match Rotation leaves it centred on its image.
#[test]
fn a_tab_that_never_drew_ends_centred_on_its_image() {
    let mut h = harness(2);
    let (source, target) = (key(&h, 0), key(&h, 1));
    set(&mut h, source, [900.0, 700.0], 1.0, 30.0);
    assert!(!view(&h, target).pending.is_empty(), "the tab waits for its first fit");
    menu(&mut h, MATCH_ROTATION, json!({}));
    let shown = pick(&mut h, target);
    near(image_offset(shown), Vec2::ZERO, "the fresh tab");
}
