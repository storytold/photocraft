//! #28260: the Eyedropper's sampling ring is cut at the edge of the image area, as the reference application cuts it:
//! it stays centred on the pointer and no part of it is drawn over the document window's scroll bars or the corner
//! between them. Full Screen Mode shows no scroll bars, so the ring reaches the canvas's edge there. The drags go
//! through the canvas tool host, as the mouse does, and the ring is read from the frame's paint.

use craft::ui::runtime::env::Env;
use craft::ui::shell::ScreenMode;
use egui::{Color32, Modifiers, Pos2, Rect, Vec2, vec2};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{self, shown};
use crate::state::Tool;

const NONE: Modifiers = Modifiers::NONE;
const ALT: Modifiers = Modifiers { alt: true, ctrl: false, shift: false, mac_cmd: false, command: false };
/// The ring's outer band.
const GREY: Color32 = Color32::from_gray(127);

/// A 4000 × 3000 document at 100 %, larger than the window, with the Eyedropper held at the middle of the view.
fn held(mode: ScreenMode, mods: Modifiers) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 4000, "height": 3000})).unwrap();
    app.run("view.actualPixels", json!({})).unwrap();
    app.ui.view.screen_mode = mode;
    app.ui.tool = Tool::Eyedropper;
    app.sync_views();
    shown(&mut app);
    let middle = canvas(&app).center();
    let at = doc_at(&app, middle);
    testing::press(&mut app, at, mods);
    app
}

/// The canvas's view on screen, the scroll bars included.
fn canvas(app: &PhotocraftApp) -> Rect {
    testing::view(app).expect("the canvas shows the document").rect
}

/// The canvas without the scroll bars along its right and bottom edges.
fn image_area(app: &PhotocraftApp) -> Rect {
    let bar = Env::of_root(&testing::ctx(app)).tokens.tokens().size.icon.md;
    let canvas = canvas(app);
    Rect::from_min_max(canvas.min, canvas.max - Vec2::splat(bar))
}

fn doc_at(app: &PhotocraftApp, pos: Pos2) -> [f64; 2] {
    let p = testing::view(app).expect("the canvas shows the document").to_doc(pos);
    [p.x, p.y]
}

/// The ring's grey band in the next frame.
struct Ring {
    /// Its bounds as painted, before clipping.
    whole: Rect,
    /// The part of them the clip lets through; `None` with nothing left.
    seen: Option<Rect>,
}

/// Drags the held button to the window point `pos` and reads the ring there.
fn ring_at(app: &mut PhotocraftApp, pos: Pos2, mods: Modifiers) -> Ring {
    let at = doc_at(app, pos);
    testing::move_to(app, at, mods);
    ring(app)
}

fn ring(app: &mut PhotocraftApp) -> Ring {
    fn collect(shape: &egui::Shape, clip: Rect, out: &mut Vec<(Rect, Rect)>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, clip, out)),
            egui::Shape::PaintChunk(chunk) => chunk.iter().for_each(|c| collect(&c.shape, clip.intersect(c.clip_rect), out)),
            egui::Shape::Path(p) if p.fill == GREY => out.push((shape.visual_bounding_rect(), clip)),
            egui::Shape::Mesh(m) if m.vertices.iter().any(|v| v.color == GREY) => out.push((m.calc_bounds(), clip)),
            _ => {}
        }
    }
    app.canvas_tools.frames.as_mut().expect("the frames ran").record_paint();
    testing::frame(app);
    let mut paint = app.canvas_tools.frames.as_mut().and_then(|f| f.take_paint()).expect("the frame was recorded");
    paint.textures_delta.clear();
    let mut parts = Vec::new();
    for clipped in &paint.shapes {
        collect(&clipped.shape, clipped.clip_rect, &mut parts);
    }
    // Ring sized: the whole band or one half of it.
    parts.retain(|(bounds, _)| (150.0..260.0).contains(&bounds.width()));
    let whole = parts.iter().map(|(bounds, _)| *bounds).reduce(Rect::union).expect("the held button paints the ring");
    let seen = parts.iter().map(|(bounds, clip)| bounds.intersect(*clip)).filter(|r| r.is_positive()).reduce(Rect::union);
    Ring { whole, seen }
}

#[test]
fn no_part_of_the_ring_is_drawn_over_the_scroll_bars_or_their_corner() {
    for mods in [NONE, ALT] {
        let mut app = held(ScreenMode::Standard, mods);
        let area = image_area(&app);
        let middle = area.center();
        for (at, what) in [
            (Pos2::new(area.right() - 9.0, middle.y), "inside, near the vertical bar"),
            (Pos2::new(middle.x, area.bottom() - 9.0), "inside, near the horizontal bar"),
            (area.max - Vec2::splat(9.0), "inside, near the corner"),
            (Pos2::new(area.right() + 8.0, middle.y), "over the vertical bar"),
            (Pos2::new(area.right() + 46.0, middle.y), "past the vertical bar"),
            (Pos2::new(middle.x, area.bottom() + 46.0), "past the horizontal bar"),
            (area.max + Vec2::splat(20.0), "past the corner"),
        ] {
            let ring = ring_at(&mut app, at, mods);
            assert!((ring.whole.center() - at).length() < 3.0, "{what}: centred on the pointer {at:?}: {:?}", ring.whole);
            let seen = ring.seen.unwrap_or_else(|| panic!("{what}: a part of the ring shows"));
            assert!(area.expand(0.01).contains_rect(seen), "{what}: {seen:?} stays inside the image area {area:?}");
        }
        let gone = ring_at(&mut app, Pos2::new(area.right() + 130.0, middle.y), mods);
        assert!(gone.seen.is_none(), "further past the edge than the ring is wide nothing shows: {:?}", gone.seen);
        let back = ring_at(&mut app, middle, mods);
        assert_eq!(back.seen, Some(back.whole), "back in the view the whole ring shows");
    }
}

#[test]
fn without_scroll_bars_the_ring_reaches_the_canvas_edge() {
    let mut app = held(ScreenMode::FullScreen, NONE);
    let canvas = canvas(&app);
    let ring = ring_at(&mut app, canvas.max - vec2(9.0, 9.0), NONE);
    let seen = ring.seen.expect("the ring shows");
    assert!((seen.max - canvas.max).length() < 0.5, "{seen:?} reaches the corner of {canvas:?}");
}
