//! #27044: the Pencil's cursor is a small cross on the pointer, and the canvas outlines the pixels a click fills. Driven
//! through real egui input on the real canvas; the marks are read from the shapes the frame painted.

use craft::behavior::{Cursor, PaintedCursor};
use craft::ui::runtime::windows::WindowHost;
use egui::epaint::Shape;
use egui::{Modifiers, Pos2, Rect};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover, screen};
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The canvas centred on document point (100, 150) at `zoom`, with `tool` and a `size` tip.
fn canvas(tool: Tool, zoom: f32, size: f32) -> H {
    let mut h = harness(tool);
    h.state_mut().session.tools.brush.size = size;
    zoom_to(&mut h, zoom);
    h
}

/// Centres the canvas on document point (100, 150) at `zoom`.
fn zoom_to(h: &mut H, zoom: f32) {
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = zoom;
    v.center = [100.0, 150.0];
    v.clear_pending();
    h.run_steps(2);
}

fn cursor(h: &H) -> PaintedCursor {
    match h.state().canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone()) {
        Some(Cursor::Painted(painted)) => painted,
        other => panic!("a painted cursor, not {other:?}"),
    }
}

fn is_cross(cursor: &PaintedCursor) -> bool {
    matches!(cursor, PaintedCursor::Outline { rings, centre: true, .. } if rings.is_empty())
}

fn flatten(shape: &Shape, out: &mut Vec<Shape>) {
    match shape {
        Shape::Vec(v) => v.iter().for_each(|s| flatten(s, out)),
        Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| flatten(&clipped.shape, out)),
        s => out.push(s.clone()),
    }
}

/// The closed stroked lines and boxes painted this frame round `at`, no wider than `widest` points.
fn outlines(h: &H, at: Pos2, widest: f32) -> Vec<Vec<Pos2>> {
    let mut all = Vec::new();
    h.output().shapes.iter().for_each(|clipped| flatten(&clipped.shape, &mut all));
    all.into_iter()
        .filter_map(|shape| match shape {
            Shape::Rect(r) if r.stroke.width > 0.0 && r.fill.a() == 0 => {
                Some(vec![r.rect.left_top(), r.rect.right_top(), r.rect.right_bottom(), r.rect.left_bottom()])
            }
            Shape::Path(p) if p.closed && p.stroke.width > 0.0 && p.fill.a() == 0 => Some(p.points),
            _ => None,
        })
        .filter(|points| {
            let bounds = Rect::from_points(points);
            bounds.contains(at) && bounds.width() <= widest
        })
        .collect()
}

/// The image the window shows as its pointer is a small cross: ink on the hotspot and along the four arms from it, none
/// between them.
fn assert_pointer_image_is_a_cross(h: &H) {
    let image = h.output().platform_output.cursor_image.as_ref().expect("the window's pointer image");
    let ([width, height], [x, y]) = (image.size.map(i32::from), image.hotspot.map(i32::from));
    let ink = |dx: i32, dy: i32| {
        let (x, y) = (x + dx, y + dy);
        let inside = (0..width).contains(&x) && (0..height).contains(&y);
        inside && image.rgba.get(((y * width + x) * 4 + 3) as usize).is_some_and(|alpha| *alpha > 0)
    };
    assert!(ink(0, 0), "the hotspot is marked");
    assert!([(2, 0), (-2, 0), (0, 2), (0, -2)].iter().all(|(dx, dy)| ink(*dx, *dy)), "all four arms are drawn");
    assert!([(3, 3), (-3, 3), (3, -3), (-3, -3)].iter().all(|(dx, dy)| !ink(*dx, *dy)), "nothing between the arms");
}

/// Whether `p` lies inside the closed line `ring`.
fn inside(ring: &[Pos2], p: Pos2) -> bool {
    let crosses = |i: usize| {
        let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
        (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x
    };
    (0..ring.len()).filter(|i| crosses(*i)).count() % 2 == 1
}

/// At 1200 % a move inside one document pixel keeps the outline on its pixels, and the pointer stays a cross: the
/// overlay host draws it on the pointer itself, so it is the part that says where in the pixel the pointer is.
#[test]
fn the_cross_follows_the_pointer_inside_one_pixel_and_the_outline_stays() {
    let (zoom, size) = (12.0, 5.0);
    let mut h = canvas(Tool::Pencil, zoom, size);
    let mut seen = Vec::new();
    for (x, y) in [(100.1, 150.1), (100.8, 150.7)] {
        hover(&mut h, x, y, Modifiers::NONE);
        assert!(is_cross(&cursor(&h)), "at ({x}, {y}): {:?}", cursor(&h));
        assert_pointer_image_is_a_cross(&h);
        let at = screen(&h, x, y);
        let rings = outlines(&h, at, size * zoom + 4.0);
        assert!(!rings.is_empty(), "at ({x}, {y}): the filled pixels are outlined");
        seen.push(rings);
    }
    assert_eq!(seen[0], seen[1], "a click fills the same pixels from both points");
}

/// The outline holds exactly the pixels a click paints, from the smallest disc up, for a squashed, turned tip and for a
/// square one.
#[test]
fn the_outline_follows_the_edges_of_the_pixels_a_click_fills() {
    let mut h = canvas(Tool::Pencil, 12.0, 4.0);
    for (size, roundness, zoom, square) in [(4.0, 1.0, 12.0, false), (13.0, 0.4, 8.0, false), (17.0, 1.0, 3.3, false), (9.0, 1.0, 12.0, true)] {
        zoom_to(&mut h, zoom);
        h.state_mut().session.tools.brush.size = size;
        h.state_mut().session.tools.brush.square = square;
        h.state_mut().session.tools.brush.roundness = roundness;
        h.state_mut().session.tools.brush.angle = if roundness < 1.0 { 30.0 } else { 0.0 };
        h.state_mut().run("layer.new.layer", json!({})).unwrap();
        hover(&mut h, 99.0, 150.0, Modifiers::NONE);
        hover(&mut h, 100.3, 150.6, Modifiers::NONE);
        let at = screen(&h, 100.3, 150.6);
        let rings = outlines(&h, at, size * zoom + 4.0);
        assert!(!rings.is_empty(), "{size} px at {zoom}x is outlined");
        let reach = size as i32;
        let centres: Vec<(i32, i32, Pos2)> = (100 - reach..=100 + reach)
            .flat_map(|x| (150 - reach..=150 + reach).map(move |y| (x, y)))
            .map(|(x, y)| (x, y, screen(&h, x as f32 + 0.5, y as f32 + 0.5)))
            .collect();
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
        h.run_steps(1);
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        h.run_steps(2);
        let st = h.state().session.active().unwrap();
        let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
        let mut painted = 0;
        for (x, y, centre) in centres {
            let filled = surface.rgba(x, y)[3] > 0.0;
            painted += usize::from(filled);
            for ring in &rings {
                assert_eq!(inside(ring, centre), filled, "{size} px, roundness {roundness}, {zoom}x: pixel ({x}, {y})");
            }
        }
        assert!(painted > 0, "the click painted");
    }
}

/// Below 100 % the pixels are not traced, and a square tip's box still starts where its click's pixels do, which is well
/// off a square centred on the pointer.
#[test]
fn a_square_tips_box_starts_where_the_click_fills_below_100_percent() {
    let (zoom, size) = (0.5, 96.0);
    let mut h = canvas(Tool::Pencil, zoom, size);
    h.state_mut().session.tools.brush.square = true;
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    hover(&mut h, 99.0, 150.0, Modifiers::NONE);
    hover(&mut h, 100.3, 150.6, Modifiers::NONE);
    let at = screen(&h, 100.3, 150.6);
    let boxes = outlines(&h, at, size * zoom + 4.0);
    assert!(!boxes.is_empty(), "the cell is outlined");
    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    let st = h.state().session.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    let painted: Vec<(i32, i32)> = (0..200).flat_map(|x| (0..250).map(move |y| (x, y))).filter(|(x, y)| surface.rgba(*x, *y)[3] > 0.0).collect();
    let left = painted.iter().map(|p| p.0).min().expect("the click painted");
    let top = painted.iter().map(|p| p.1).min().expect("the click painted");
    let corner = screen(&h, left as f32, top as f32);
    for outline in &boxes {
        let off = Rect::from_points(outline).min - corner;
        assert!(off.x.abs() < 2.0 && off.y.abs() < 2.0, "the box starts {off:?} from the painted corner");
    }
}

/// A stylus eraser that borrows an odd tip erases the pixels its cursor outlines, though the Eraser's own size is even and
/// would snap the click to another grid point.
#[test]
fn a_borrowed_stylus_tip_erases_the_pixels_it_outlines() {
    let (zoom, own, borrowed) = (12.0, 10.0, 9.0);
    let (x, y) = (100.7, 150.7);
    let mut h = canvas(Tool::Eraser, zoom, own);
    for square in [false, true] {
        let app = h.state_mut();
        app.session.tools.brush.size = own;
        app.ui.tool_options.eraser_mode = "pencil".into();
        app.session.tools.brush.square = square;
        app.run("prefs.set", json!({"path": "tools.eraseWithBrushTipOnStylusEraser", "value": true})).unwrap();
        let tip = photocraft_engine::BrushSettings { size: borrowed, hardness: 1.0, ..Default::default() };
        app.ui.tool_brushes.retain(|(tool, _)| *tool != Tool::Brush);
        app.ui.tool_brushes.push((Tool::Brush, tip));
        app.ui.brush_tool = Tool::Eraser;
        app.stylus.tool_before_eraser = Some(Tool::Brush);
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("edit.fill", json!({"color": "#ab5432"})).unwrap();
        hover(&mut h, 99.0, 150.0, Modifiers::NONE);
        hover(&mut h, x, y, Modifiers::NONE);
        let at = screen(&h, x, y);
        let rings = outlines(&h, at, borrowed * zoom + 4.0);
        assert!(is_cross(&cursor(&h)) && !rings.is_empty(), "square {square}: the borrowed tip is outlined");
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(2);
        }
        let st = h.state().session.active().unwrap();
        let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
        let mut erased = 0;
        for (px, py) in (90..=110).flat_map(|px| (140..=160).map(move |py| (px, py))) {
            let gone = surface.rgba(px, py)[3] < 1.0;
            erased += usize::from(gone);
            let centre = screen(&h, px as f32 + 0.5, py as f32 + 0.5);
            for ring in &rings {
                assert_eq!(inside(ring, centre), gone, "square {square}, click at ({x}, {y}): pixel ({px}, {py})");
            }
        }
        assert!(erased > 0, "the click erased");
    }
}

/// A stylus eraser that erases to history paints with the Eraser's own tip, not the borrowed one, so its click snaps with
/// the Eraser's own size: the restored pixels are those of that tip's own dab, for an odd borrowed size over an even own
/// one and the other way round.
#[test]
fn a_borrowed_stylus_tip_that_erases_to_history_snaps_with_the_erasers_own_size() {
    let zoom = 12.0;
    let mut h = canvas(Tool::Eraser, zoom, 10.0);
    for (own, borrowed, x, y) in [(10.0, 9.0, 100.3, 150.3), (9.0, 10.0, 100.7, 150.7)] {
        let app = h.state_mut();
        app.session.tools.brush.size = own;
        app.ui.tool_options.eraser_mode = "pencil".into();
        app.ui.tool_options.erase_to_history = true;
        app.session.tools.brush.hardness = 1.0;
        app.run("prefs.set", json!({"path": "tools.eraseWithBrushTipOnStylusEraser", "value": true})).unwrap();
        let tip = photocraft_engine::BrushSettings { size: borrowed, hardness: 1.0, ..Default::default() };
        app.ui.tool_brushes.retain(|(tool, _)| *tool != Tool::Brush);
        app.ui.tool_brushes.push((Tool::Brush, tip));
        app.ui.brush_tool = Tool::Eraser;
        app.stylus.tool_before_eraser = Some(Tool::Brush);
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("edit.fill", json!({"color": "#ab5432"})).unwrap();
        let snapshot = app.run("history.newSnapshot", json!({"name": "Filled"})).unwrap()["snapshot"].clone();
        app.run("history.setSource", json!({"snapshot": snapshot})).unwrap();
        let mask = |h: &H| {
            let st = h.state().session.active().unwrap();
            let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
            (90..=110).flat_map(|px| (140..=160).map(move |py| (px, py))).filter(|(px, py)| surface.rgba(*px, *py)[3] > 0.0).collect::<Vec<_>>()
        };
        // The pixels the Eraser's own tip paints at the click, from one dab of the Pencil with that size.
        h.state_mut().run("edit.clear", json!({})).unwrap();
        h.state_mut().run("paint.pencil", json!({"points": [[x, y]], "size": own})).unwrap();
        let expected = mask(&h);
        assert!(!expected.is_empty(), "own {own}, borrowed {borrowed}: the reference dab painted");
        h.state_mut().run("edit.clear", json!({})).unwrap();
        hover(&mut h, 99.0, 150.0, Modifiers::NONE);
        hover(&mut h, x, y, Modifiers::NONE);
        let at = screen(&h, x, y);
        // The cursor outlines the Eraser's own tip, not the borrowed one.
        let rings = outlines(&h, at, own.max(borrowed) * zoom + 4.0);
        assert!(!rings.is_empty(), "own {own}, borrowed {borrowed}: the tip is outlined");
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(2);
        }
        let restored = mask(&h);
        assert_eq!(restored, expected, "own {own}, borrowed {borrowed}, click at ({x}, {y})");
        for (px, py) in (90..=110).flat_map(|px| (140..=160).map(move |py| (px, py))) {
            let centre = screen(&h, px as f32 + 0.5, py as f32 + 0.5);
            for ring in &rings {
                assert_eq!(inside(ring, centre), restored.contains(&(px, py)), "own {own}, borrowed {borrowed}, click at ({x}, {y}): outline at ({px}, {py})");
            }
        }
    }
}

/// The outline is stepped from exactly 100 % on; just below, where a pointer or pinch zoom can stop, it is the smooth
/// disc.
#[test]
fn the_outline_is_smooth_just_below_100_percent() {
    let size = 13.0;
    let mut h = canvas(Tool::Pencil, 1.0, size);
    for (zoom, stepped) in [(1.0, true), (0.9995, false)] {
        zoom_to(&mut h, zoom);
        hover(&mut h, 99.0, 150.0, Modifiers::NONE);
        hover(&mut h, 100.3, 150.6, Modifiers::NONE);
        assert!(is_cross(&cursor(&h)), "{zoom}x keeps the cross");
        let at = screen(&h, 100.3, 150.6);
        assert_eq!(!outlines(&h, at, size + 4.0).is_empty(), stepped, "{zoom}x");
    }
}

/// The Eraser's Pencil mode outlines a soft tip's own rim, and the hard rim while it erases to history, as the two
/// strokes paint it: a 17 px tip's rim depends on the hardness.
#[test]
fn erase_to_history_outlines_the_hard_rim() {
    let (zoom, size) = (8.0, 17.0);
    let mut h = canvas(Tool::Eraser, zoom, size);
    h.state_mut().ui.tool_options.eraser_mode = "pencil".into();
    let mut outlined = |hardness: f32, to_history: bool| {
        h.state_mut().session.tools.brush.hardness = hardness;
        h.state_mut().ui.tool_options.erase_to_history = to_history;
        hover(&mut h, 99.0, 150.0, Modifiers::NONE);
        hover(&mut h, 100.3, 150.6, Modifiers::NONE);
        let at = screen(&h, 100.3, 150.6);
        outlines(&h, at, size * zoom + 4.0)
    };
    let (soft, hard) = (outlined(0.0, false), outlined(1.0, false));
    assert!(!soft.is_empty() && soft != hard, "the rim follows the tip's hardness");
    assert_eq!(outlined(0.0, true), hard, "erasing to history takes the hard rim");
}

/// Show Crosshair in Brush Tip keeps the Pencil's outline and still swaps the Block's square for the crosshair; Precise,
/// Standard and Caps Lock show their own pointer with no outline.
#[test]
fn the_crosshair_setting_keeps_the_outline_and_the_other_cursors_stay() {
    let (zoom, size) = (12.0, 5.0);
    let mut h = canvas(Tool::Pencil, zoom, size);
    let at_rest = |h: &mut H| {
        hover(h, 99.0, 150.0, Modifiers::NONE);
        hover(h, 100.3, 150.6, Modifiers::NONE);
        let at = screen(h, 100.3, 150.6);
        (cursor(h), outlines(h, at, size * zoom + 4.0).len())
    };
    h.state_mut().run("prefs.set", json!({"path": "cursors.showCrosshairInBrushTip", "value": true})).unwrap();
    let (pointer, outlined) = at_rest(&mut h);
    assert!(is_cross(&pointer) && outlined > 0, "with the crosshair on: {pointer:?}, {outlined} outlines");

    h.state_mut().ui.tool = Tool::Eraser;
    h.state_mut().ui.tool_options.eraser_mode = "block".into();
    assert_eq!(at_rest(&mut h).0, PaintedCursor::Crosshair, "the Block with the crosshair on");
    h.state_mut().run("prefs.set", json!({"path": "cursors.showCrosshairInBrushTip", "value": false})).unwrap();
    assert_eq!(at_rest(&mut h).0, PaintedCursor::Hidden, "the Block with it off");

    h.state_mut().ui.tool = Tool::Pencil;
    WindowHost::of(&h.ctx).set_caps_lock(Some(true));
    assert_eq!(at_rest(&mut h), (PaintedCursor::PreciseCrosshair, 0), "Caps Lock");
    WindowHost::of(&h.ctx).set_caps_lock(Some(false));
    h.state_mut().run("prefs.set", json!({"path": "cursors.painting", "value": "precise"})).unwrap();
    assert_eq!(at_rest(&mut h), (PaintedCursor::PreciseCrosshair, 0), "Precise");
    h.state_mut().run("prefs.set", json!({"path": "cursors.painting", "value": "standard"})).unwrap();
    let (pointer, outlined) = at_rest(&mut h);
    assert!(matches!(pointer, PaintedCursor::Tool { .. }) && outlined == 0, "Standard: {pointer:?}");
}

/// A tall, narrow picture tip that is wider at its top, so a turn or a flip shows.
fn tall_tip() -> photocraft_paint::brush::TipShape {
    photocraft_paint::brush::TipShape::Sampled(photocraft_paint::GrayTile::from_fn(24, 96, |x, y| if x < 8 || y < 32 { 1.0 } else { 0.0 }))
}

/// Where the pixels are not traced, below 100 % and for a huge tip, the outline is still the tip's shape and not a
/// disc: tall and narrow for a tall, narrow picture tip, in the Pencil and in the Eraser's Pencil mode (#27095).
#[test]
fn a_tall_picture_tip_is_outlined_tall_where_a_round_one_is_a_disc() {
    for (tool, zoom, size) in [(Tool::Pencil, 0.5, 96.0), (Tool::Eraser, 0.5, 96.0), (Tool::Pencil, 1.0, 600.0)] {
        let mut h = canvas(tool, zoom, size);
        h.state_mut().ui.tool_options.eraser_mode = "pencil".into();
        let mut outlined = |tip: photocraft_paint::brush::TipShape| {
            h.state_mut().session.tools.brush.tip = tip.into();
            hover(&mut h, 99.0, 150.0, Modifiers::NONE);
            hover(&mut h, 100.3, 150.6, Modifiers::NONE);
            assert!(is_cross(&cursor(&h)), "{tool:?} at {zoom}x keeps the cross");
            let at = screen(&h, 100.3, 150.6);
            outlines(&h, at, size * zoom + 4.0)
        };
        assert!(outlined(photocraft_paint::brush::TipShape::Round).is_empty(), "{tool:?} at {zoom}x: a plain round tip stays a circle");
        let tall = outlined(tall_tip());
        assert!(!tall.is_empty(), "{tool:?} at {zoom}x, {size} px: the picture tip is outlined");
        for ring in &tall {
            let bounds = Rect::from_points(ring);
            assert!(bounds.height() > 3.0 * bounds.width(), "{tool:?} at {zoom}x, {size} px: {bounds:?}");
        }
    }
}

/// Below 100 % the outline of a picture tip and of a flattened round one, turned and flipped, holds what a click paints:
/// only pixels at its very edge may fall on the other side.
#[test]
fn a_shaped_tips_outline_below_100_percent_lies_where_the_click_paints() {
    let round = photocraft_paint::brush::TipShape::Round;
    // As the tall tip, 3 by 12 texels, so each is 20 pixels here.
    let coarse = || photocraft_paint::brush::TipShape::Sampled(photocraft_paint::GrayTile::from_fn(3, 12, |x, y| if x < 1 || y < 4 { 1.0 } else { 0.0 }));
    for (tip, size, edge, roundness, angle, flip_x, flip_y) in [
        (tall_tip(), 96.0, 1, 1.0, 0.0, false, false),
        (tall_tip(), 96.0, 1, 1.0, 0.0, true, false),
        (tall_tip(), 96.0, 1, 1.0, 30.0, false, true),
        (tall_tip(), 96.0, 1, 0.6, 30.0, true, false),
        // Large enough that a ring a few per cent inside the filled edge is pixels off.
        (round, 240.0, 1, 0.4, 30.0, false, false),
        // Texels this large show an outline half a texel off; the traced contour is a quarter of one coarse.
        (coarse(), 240.0, 6, 1.0, 0.0, false, false),
        (coarse(), 240.0, 6, 0.8, 30.0, true, false),
        (coarse(), 240.0, 6, 1.0, 30.0, false, true),
    ] {
        let zoom = 0.5;
        let what = format!("roundness {roundness}, angle {angle}, flips {flip_x} {flip_y}");
        let mut h = canvas(Tool::Pencil, zoom, size);
        let brush = &mut h.state_mut().session.tools.brush;
        (brush.tip, brush.roundness, brush.angle, brush.flip_x, brush.flip_y) = (tip.into(), roundness, angle, flip_x, flip_y);
        h.state_mut().run("layer.new.layer", json!({})).unwrap();
        hover(&mut h, 99.0, 150.0, Modifiers::NONE);
        hover(&mut h, 100.3, 150.6, Modifiers::NONE);
        let at = screen(&h, 100.3, 150.6);
        let rings = outlines(&h, at, 1.5 * size * zoom);
        assert!(!rings.is_empty(), "{what}: the tip is outlined");
        let centres: Vec<(i32, i32, Pos2)> =
            (20..180).flat_map(|x| (20..280).map(move |y| (x, y))).map(|(x, y)| (x, y, screen(&h, x as f32 + 0.5, y as f32 + 0.5))).collect();
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(2);
        }
        let st = h.state().session.active().unwrap();
        let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
        let filled = |x: i32, y: i32| surface.rgba(x, y)[3] > 0.0;
        assert!(centres.iter().any(|(x, y, _)| filled(*x, *y)), "{what}: the click painted");
        for (x, y, centre) in centres {
            // A pixel is not at the edge when all within `edge` of it are like it.
            let around = (-edge..=edge).flat_map(|dx| (-edge..=edge).map(move |dy| (x + dx, y + dy)));
            let is = filled(x, y);
            if around.into_iter().all(|(x, y)| filled(x, y) == is) {
                for ring in &rings {
                    assert_eq!(inside(ring, centre), is, "{what}: pixel ({x}, {y})");
                }
            }
        }
    }
}
