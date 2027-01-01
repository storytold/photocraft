//! #27079: with the crop frame past the canvas, the default mode shows the layers' pixels there as the applied crop
//! leaves them, on the GPU canvas and on the CPU one; Classic Mode and the other tools show the canvas alone.

use photocraft_doc::{BlendMode, Color, ColorMode, LayerMask, SampleType, Size};
use serde_json::json;

use super::*;
use crate::canvas::ToolEvent;
use crate::state::Tool;

type Harness = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

const CANVAS: [i32; 2] = [120, 80];
/// The colour a crop extends the Background with here.
const NEW_AREA: [f32; 4] = [0.8, 0.4, 0.2, 1.0];

/// Points past the canvas's right edge, each on a patch of its own layer.
const RED: [i32; 2] = [131, 11];
const HALF_GREEN: [i32; 2] = [151, 11];
const MULTIPLIED: [i32; 2] = [131, 31];
const MASKED: [i32; 2] = [151, 31];
const HIDDEN: [i32; 2] = [131, 53];
const EMPTY: [i32; 2] = [151, 53];
/// Red as well, past the bottom edge.
const BELOW: [i32; 2] = [30, 100];

fn patch(doc: &Document, name: &str, at: [i32; 2], color: [f32; 4]) -> Layer {
    let mut layer = Layer::raster(name, doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(DRect::new(at[0] - 7, at[1] - 7, at[0] + 7, at[1] + 7), &color);
    layer
}

/// A white Background of the canvas's size under layers whose pixels all lie past the canvas.
fn document() -> Document {
    let mut doc = Document::with_background("crop", Size::new(CANVAS[0] as u32, CANVAS[1] as u32), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let red = [1.0, 0.0, 0.0, 1.0];
    let mut layers = vec![patch(&doc, "Red", RED, red), patch(&doc, "Below", BELOW, red)];
    let mut half = patch(&doc, "Half", HALF_GREEN, [0.0, 1.0, 0.0, 1.0]);
    half.opacity = 0.5;
    let mut multiplied = patch(&doc, "Multiplied", MULTIPLIED, [0.5, 1.0, 0.5, 1.0]);
    multiplied.blend = BlendMode::Multiply;
    let mut masked = patch(&doc, "Masked", MASKED, red);
    let mut mask = LayerMask::reveal_all();
    mask.surface.fill_rect(DRect::new(MASKED[0] - 10, MASKED[1] - 10, MASKED[0] + 10, MASKED[1] + 10), &[0.0]);
    masked.mask = Some(mask);
    let mut hidden = patch(&doc, "Hidden", HIDDEN, red);
    hidden.visible = false;
    layers.extend([half, multiplied, masked, hidden]);
    doc.layers.extend(layers);
    doc
}

/// The app on `document()` with the Crop tool picked, drawn offscreen by the GPU canvas or the CPU one; `None` without
/// a graphics adapter.
fn harness(gpu: bool, delete: bool) -> Option<Harness> {
    harness_on(document(), gpu, delete)
}

fn harness_on(doc: Document, gpu: bool, delete: bool) -> Option<Harness> {
    let mut session = Session::new();
    session.add_document(doc, None);
    // Only a missing adapter skips: a panic while the app is built fails the test.
    match std::panic::catch_unwind(|| egui_kittest::wgpu::create_render_state(crate::gpu_canvas::wgpu_setup(), Default::default())) {
        Ok(_) => {}
        Err(error) if std::env::var_os("PHOTOCRAFT_REQUIRE_GPU_TESTS").is_some() => std::panic::resume_unwind(error),
        Err(_) => {
            eprintln!("skipping: no GPU adapter");
            return None;
        }
    }
    let mut h = egui_kittest::Harness::<Box<PhotocraftApp>>::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .with_pixels_per_point(1.0)
        .with_max_steps(64)
        .wgpu_setup(crate::gpu_canvas::wgpu_setup())
        .build_eframe(move |cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, crate::Services::default());
            if let Some(rs) = cc.wgpu_render_state.as_ref().filter(|_| gpu) {
                app.set_wgpu(rs.clone());
            }
            app.ui.tool = Tool::Crop;
            app.ui.extras.snap = false;
            app.ui.tool_options.crop.delete_pixels = delete;
            app.sync_views();
            app
        });
    // After the app is built: it starts with its own colours.
    h.state_mut().session.tools.background = NEW_AREA;
    h.run_steps(8);
    Some(h)
}

/// Drags the frame's corner at the document point `from` to `to`.
fn pull(h: &mut Harness, from: [i32; 2], to: [i32; 2]) {
    let ctx = h.ctx.clone();
    let event = |kind: &str, [x, y]: [i32; 2]| json!({"kind": kind, "x": x, "y": y});
    let half = [(from[0] + to[0]) / 2, (from[1] + to[1]) / 2];
    let events = [event("move", from), event("down", from), event("move", half), event("move", to), event("up", to)];
    let (request, _) = crate::control::ControlRequest::new("ui.pointer", json!({"tool": "crop", "events": events}));
    let _ = crate::control::handle(h.state_mut(), &ctx, &request);
    h.run_steps(8);
}

/// Pulls the frame's bottom right corner out over every patch.
fn grow(h: &mut Harness) {
    let [x, y] = CANVAS;
    pull(h, CANVAS, [x + 60, y + 50]);
    let frame = crate::crop_ui::frame(h.state()).expect("a crop frame").rect;
    assert!(frame.x1 > 165.0 && frame.y1 > 110.0, "the frame reaches over the patches: {frame:?}");
}

/// The colours on screen at the document points `at`.
fn on_screen<const N: usize>(h: &mut Harness, at: [[i32; 2]; N]) -> [[u8; 3]; N] {
    let image = h.render().expect("render");
    at.map(|[x, y]| {
        let pos = crate::canvas::testing::to_screen(h.state(), [f64::from(x) + 0.5, f64::from(y) + 0.5]);
        let [r, g, b, _] = image.get_pixel(pos.x as u32, pos.y as u32).0;
        [r, g, b]
    })
}

fn near(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 3)
}

/// Applies the crop and gives the document's colours at the points `at` of the old canvas.
fn after_the_crop<const N: usize>(h: &mut Harness, at: [[i32; 2]; N]) -> [[f32; 4]; N] {
    let frame = crate::crop_ui::frame(h.state()).unwrap().rect;
    let (x0, y0) = (frame.x0.round() as i32, frame.y0.round() as i32);
    assert!(crate::crop_ui::apply(h.state_mut()), "the crop applies");
    let doc = Arc::clone(&h.state().session.active().unwrap().doc);
    at.map(|[x, y]| photocraft_compose::render(&doc, DRect::from_xywh(x - x0, y - y0, 1, 1)).px[0])
}

fn bytes(px: [f32; 4]) -> [u8; 3] {
    [px[0], px[1], px[2]].map(|v| (v * 255.0).round() as u8)
}

/// The canvas draws the way the test asks for: a GPU canvas that fell back to the CPU proves nothing.
fn drawn_by(h: &Harness, gpu: bool) -> bool {
    if h.state().perf.gpu != gpu {
        assert!(gpu, "no GPU canvas was set");
        eprintln!("skipping: the canvas fell back to the CPU here");
        return false;
    }
    true
}

#[test]
fn the_grown_frame_shows_what_the_crop_leaves_there_on_both_canvases() {
    let _gpu = photocraft_testkit::gpu_lock();
    let points = [RED, HALF_GREEN, MULTIPLIED, MASKED, HIDDEN, EMPTY, BELOW];
    for gpu in [true, false] {
        let Some(mut h) = harness(gpu, true) else { return };
        grow(&mut h);
        if !drawn_by(&h, gpu) {
            continue;
        }
        let shown = on_screen(&mut h, points);
        let left = after_the_crop(&mut h, points).map(bytes);
        for ((at, shown), left) in points.iter().zip(shown).zip(left) {
            assert!(near(shown, left), "gpu {gpu}, {at:?}: the preview shows {shown:?}, the crop leaves {left:?}");
        }
        let fill = bytes(NEW_AREA);
        assert!(near(shown[0], [255, 0, 0]) && near(shown[6], [255, 0, 0]), "gpu {gpu}: the layers' pixels: {shown:?}");
        assert!([3, 4, 5].iter().all(|&i| near(shown[i], fill)), "gpu {gpu}: the fill where no layer shows: {shown:?}");
        assert!(!near(shown[1], fill) && !near(shown[2], fill), "gpu {gpu}: opacity and blend mode over the fill: {shown:?}");
    }
}

/// Without Delete Cropped Pixels the crop leaves the new area transparent: the layers show over the checkerboard.
#[test]
fn a_frame_that_adds_no_fill_shows_the_layers_over_transparency() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut h) = harness(false, false) else { return };
    grow(&mut h);
    let [red, hidden, empty] = on_screen(&mut h, [RED, HIDDEN, EMPTY]);
    assert!(near(red, [255, 0, 0]), "{red:?}");
    for clear in [hidden, empty] {
        assert!(clear[0] == clear[1] && clear[1] == clear[2], "the checkerboard's grey or white: {clear:?}");
    }
    let [red, hidden, empty] = after_the_crop(&mut h, [RED, HIDDEN, EMPTY]);
    assert!(red[3] == 1.0 && hidden[3] == 0.0 && empty[3] == 0.0, "as the crop leaves them");
}

/// #35248: with the frame inside the canvas, the layers past it show round the frame, under the shield, with Delete
/// Cropped Pixels on as well; hidden and masked ones do not widen the area, and an edit of the frame composites nothing.
#[test]
fn the_layers_past_the_canvas_show_shaded_around_the_frame() {
    let _gpu = photocraft_testkit::gpu_lock();
    // Right of every pixel the document shows: the masked and the hidden layer reach here, unseen.
    const FAR: [i32; 2] = [171, 11];
    for (gpu, delete) in [(true, true), (false, false)] {
        let mut doc = document();
        for layer in &mut doc.layers {
            if layer.name == "Masked" || layer.name == "Hidden" {
                layer.surface_mut().unwrap().fill_rect(DRect::new(165, 0, 180, 80), &[1.0, 0.0, 0.0, 1.0]);
            }
            if let Some(mask) = layer.mask.as_mut() {
                mask.surface.fill_rect(DRect::new(100, 0, 200, 100), &[0.0]);
            }
        }
        let Some(mut h) = harness_on(doc, gpu, delete) else { return };
        // It floats over the shaded area.
        h.state_mut().ui.panels.context_task_bar = false;
        let idle = on_screen(&mut h, [RED])[0];
        assert!(idle[0].abs_diff(idle[1]) < 40, "nothing before the crop starts: {idle:?}");
        h.state_mut().ui.tool_options.crop.shield.auto_center_preview = false;
        let inside = CANVAS.map(|side| side - 20);
        pull(&mut h, CANVAS, inside);
        let frame = crate::crop_ui::frame(h.state()).expect("a crop frame").rect;
        assert!(frame.x1 < f64::from(CANVAS[0]) && frame.y1 < f64::from(CANVAS[1]), "the frame is inside the canvas: {frame:?}");
        if !drawn_by(&h, gpu) {
            continue;
        }
        let [red, below, gap, far] = on_screen(&mut h, [RED, BELOW, EMPTY, FAR]);
        for shaded in [red, below] {
            assert!(shaded[0] > shaded[1] + 40 && shaded[0] < 200, "delete {delete}: shaded red: {shaded:?}");
        }
        let filled = gap[0] > gap[2] + 20;
        assert_eq!(filled, delete, "between the layers the crop's fill, else the checkerboard: {gap:?}");
        assert!(far.iter().all(|v| v.abs_diff(far[0]) < 12), "delete {delete}: the pasteboard past the shown pixels: {far:?}");
        let around = |h: &Harness| h.ctx.data(|d| d.get_temp::<AllSurroundings>(surroundings_id())).unwrap()[&CanvasHost::main(0)].clone();
        let before = around(&h);
        assert!(before.extent.x1 < FAR[0], "{:?}", before.extent);
        pull(&mut h, inside, [150, 100]);
        assert_ne!(crate::crop_ui::frame(h.state()).unwrap().rect, frame, "the frame moved");
        assert_eq!(around(&h).bands[0].texture.id(), before.bands[0].texture.id(), "the pictures stay");
    }
}

/// Effects widen the preview, including on a group. An opaque, unmasked fill contributes the paint clipped to it.
/// A fill bounded by its mask contributes its own paint as well.
#[test]
fn the_shown_extent_ends_with_what_the_layers_show() {
    let canvas = DRect::from_xywh(0, 0, CANVAS[0] as u32, CANVAS[1] as u32);
    let extent = |layers: Vec<Layer>| {
        let mut doc = Document::new("extent", Size::new(canvas.width(), canvas.height()), ColorMode::Rgb, SampleType::U8);
        doc.layers = layers.into();
        shown_extent(&doc, layers_reach(&doc, canvas), canvas, look(1))
    };
    // 14 px square, its right edge at 138.
    let red = || patch(&document(), "Red", RED, [1.0, 0.0, 0.0, 1.0]);
    let endless = || Layer::new("Fill", LayerContent::Fill(Fill::Solid(Color::WHITE)));
    let plain = extent(vec![red()]);
    assert_eq!(plain.x1, 138);
    assert_eq!(extent(vec![endless(), red()]), plain, "an endless fill below");
    let mut clipped = red();
    clipped.clipped = true;
    assert_eq!(extent(vec![endless(), clipped]), plain, "clipped to an endless fill");
    let mut ended = endless();
    let mut mask = LayerMask::hide_all();
    mask.surface.fill_rect(DRect::new(100, 0, 150, 20), &[1.0]);
    ended.mask = Some(mask);
    assert_eq!(extent(vec![ended.clone()]).x1, 150, "a fill its mask ends");
    let mut group = Layer::group("Group", vec![ended]);
    group.effects.items.push(stroke(4.0));
    assert_eq!(extent(vec![group]).x1, 154, "the stroke of a group around it");
}

/// The area `layers` make the preview on the canvas of `CANVAS`'s size.
fn extent_of(layers: Vec<Layer>) -> DRect {
    let canvas = DRect::from_xywh(0, 0, CANVAS[0] as u32, CANVAS[1] as u32);
    let mut doc = Document::new("extent", Size::new(canvas.width(), canvas.height()), ColorMode::Rgb, SampleType::U8);
    doc.layers = layers.into();
    shown_extent(&doc, layers_reach(&doc, canvas), canvas, look(1))
}

fn polygon(points: &[(f64, f64)], inverted: bool) -> photocraft_doc::vector::Path {
    let mut path = photocraft_doc::vector::Path::new(vec![photocraft_doc::vector::Subpath::polygon(points)]);
    path.inverted = inverted;
    path
}

/// A raster patch (14 px square at `RED`'s place, moved to end at `end` on the right) that its mask hides entirely.
fn masked_patch(end: i32) -> Layer {
    let mut layer = patch(&document(), "Hidden by its mask", [end - 7, 11], [1.0, 0.0, 0.0, 1.0]);
    let mut mask = LayerMask::reveal_all();
    mask.surface.fill_rect(DRect::new(100, 0, 300, 100), &[0.0]);
    layer.mask = Some(mask);
    layer
}

/// A fill below 100 % density, or inside out, goes on past its path, and the crop draws it all over the new canvas: it
/// ends the area at its path, so masked-out pixels beyond the canvas do not widen it.
#[test]
fn a_soft_or_inverted_shape_ends_the_area_at_its_path() {
    let canvas = DRect::from_xywh(0, 0, CANVAS[0] as u32, CANVAS[1] as u32);
    for (density, inverted) in [(0.5, false), (1.0, true)] {
        let mut shape = photocraft_doc::ShapeLayer {
            path: polygon(&[(10.0, 10.0), (60.0, 10.0), (60.0, 50.0), (10.0, 50.0)], inverted),
            fill: Some(Fill::Solid(Color::WHITE)),
            ..Default::default()
        };
        shape.density = density;
        let shape = Layer::new("Shape", LayerContent::Shape(shape));
        assert_eq!(extent_of(vec![shape, masked_patch(180)]), canvas, "density {density}, inverted {inverted}");
    }
}

#[test]
fn a_soft_or_inverted_clipping_base_keeps_its_coverage() {
    let canvas = DRect::from_xywh(0, 0, CANVAS[0] as u32, CANVAS[1] as u32);
    let mut clipped = patch(&document(), "Clipped", RED, [1.0, 0.0, 0.0, 1.0]);
    let patch_extent = extent_of(vec![clipped.clone()]);
    clipped.clipped = true;
    for (density, inverted) in [(0.5, false), (1.0, true)] {
        let shape = photocraft_doc::ShapeLayer {
            path: polygon(&[(10.0, 10.0), (60.0, 10.0), (60.0, 50.0), (10.0, 50.0)], inverted),
            fill: Some(Fill::Solid(Color::WHITE)),
            density,
            ..Default::default()
        };
        for grouped in [true, false] {
            let mut base = Layer::new("Shape", LayerContent::Shape(shape.clone()));
            base.advanced.blend_clipped = grouped;
            let mut hidden = clipped.clone();
            hidden.visible = false;
            assert_eq!(extent_of(vec![base.clone(), hidden, clipped.clone(), masked_patch(180)]), patch_extent);

            let mut masked = base.clone();
            let mut mask = LayerMask::reveal_all();
            mask.surface.fill_rect(DRect::new(120, 0, 200, 80), &[0.0]);
            masked.mask = Some(mask);
            let group = Layer::group("Group", vec![masked, clipped.clone()]);
            assert_eq!(extent_of(vec![group]), canvas);

            let transparent = photocraft_doc::ShapeLayer { fill: Some(Fill::Solid(Color::TRANSPARENT)), ..shape.clone() };
            base.content = LayerContent::Shape(transparent);
            assert_eq!(extent_of(vec![base, clipped.clone()]), canvas);
        }
    }
}

/// Blend If tests the colour of the base a layer is clipped to: where it hides the clipped layer, the layer does not
/// widen the area, the base being white here.
#[test]
fn blend_if_hides_what_is_clipped_to_an_endless_base() {
    use photocraft_doc::{BlendIf, BlendRange};
    let canvas = DRect::from_xywh(0, 0, CANVAS[0] as u32, CANVAS[1] as u32);
    let mut clipped = patch(&document(), "Clipped", RED, [1.0, 0.0, 0.0, 1.0]);
    let patch_extent = extent_of(vec![clipped.clone()]);
    clipped.clipped = true;
    let ranges = |this: BlendRange, underlying: BlendRange| {
        let mut blend_if = BlendIf::default();
        blend_if.set(0, [this, underlying]);
        blend_if
    };
    let up_to = |white: u8| BlendRange { black: [0, 0], white: [white, white] };
    let shape = photocraft_doc::ShapeLayer {
        path: polygon(&[(10.0, 10.0), (60.0, 10.0), (60.0, 50.0), (10.0, 50.0)], true),
        fill: Some(Fill::Solid(Color::WHITE)),
        ..Default::default()
    };
    let bases = [Layer::new("Shape", LayerContent::Shape(shape)), Layer::new("Fill", LayerContent::Fill(Fill::Solid(Color::WHITE)))];
    for base in bases {
        for grouped in [true, false] {
            let mut base = base.clone();
            base.advanced.blend_clipped = grouped;
            let with = |base: Layer, clipped: Layer| extent_of(vec![base, clipped]);
            assert_eq!(with(base.clone(), clipped.clone()), patch_extent, "no Blend If, grouped {grouped}");

            // The base's own colour above its white cutoff hides the group it clips; one by one, only the base.
            let mut hides = base.clone();
            hides.blend_if = ranges(up_to(200), BlendRange::FULL);
            assert_eq!(with(hides.clone(), clipped.clone()), if grouped { canvas } else { patch_extent }, "This Layer, grouped {grouped}");
            hides.blend_if = ranges(up_to(255), BlendRange::FULL);
            assert_eq!(with(hides, clipped.clone()), patch_extent, "a cutoff that hides nothing, grouped {grouped}");

            // The colour beneath the clipped layer is the base's.
            let mut under = clipped.clone();
            under.blend_if = ranges(BlendRange::FULL, up_to(128));
            assert_eq!(with(base.clone(), under), canvas, "Underlying Layer, grouped {grouped}");
        }
    }
}

#[test]
fn endless_fill_clipping_uses_the_bases_opacity() {
    let canvas = DRect::from_xywh(0, 0, CANVAS[0] as u32, CANVAS[1] as u32);
    let mut clipped = patch(&document(), "Clipped", RED, [1.0, 0.0, 0.0, 1.0]);
    let patch_extent = extent_of(vec![clipped.clone()]);
    clipped.clipped = true;
    for grouped in [true, false] {
        let at_zero_fill = if grouped { canvas } else { patch_extent };
        for (opacity, fill_opacity, expected) in [(0.0, 1.0, canvas), (1.0, 0.0, at_zero_fill), (0.5, 0.5, patch_extent)] {
            let mut base = Layer::new("Fill", LayerContent::Fill(Fill::Solid(Color::WHITE)));
            base.advanced.blend_clipped = grouped;
            base.opacity = opacity;
            base.fill_opacity = fill_opacity;
            assert_eq!(extent_of(vec![base, clipped.clone()]), expected, "grouped {grouped}, opacity {opacity}, fill {fill_opacity}");
        }
    }
    let transparent = Layer::new("Transparent fill", LayerContent::Fill(Fill::Solid(Color::TRANSPARENT)));
    assert_eq!(extent_of(vec![transparent, clipped]), canvas);
}

/// Layers clipped to a fill layer without an end show where the fill layer's masks let them.
#[test]
fn what_is_clipped_to_an_endless_fill_keeps_the_fills_mask() {
    let endless = || Layer::new("Fill", LayerContent::Fill(Fill::Solid(Color::WHITE)));
    let mut base = endless();
    let mut mask = LayerMask::reveal_all();
    mask.surface.fill_rect(DRect::new(130, 0, 200, 100), &[0.0]);
    base.mask = Some(mask);
    let clipped = |end: i32| {
        let mut layer = patch(&document(), "Clipped", [end - 7, 11], [1.0, 0.0, 0.0, 1.0]);
        layer.clipped = true;
        layer
    };
    let canvas = DRect::from_xywh(0, 0, CANVAS[0] as u32, CANVAS[1] as u32);
    assert_eq!(extent_of(vec![base.clone(), clipped(180)]), canvas, "all of it masked out");
    // Pixels 124 to 138 of the patch: those left of the mask's black show.
    assert_eq!(extent_of(vec![base, clipped(138)]).x1, 130, "the part the fill's mask shows");
}

/// A sharp corner's stroke reaches far past the path it follows.
#[test]
fn a_sharp_strokes_tip_widens_the_area() {
    let stroke = photocraft_doc::vector::ShapeStroke { width: 4.0, ..Default::default() };
    let shape = photocraft_doc::ShapeLayer { path: polygon(&[(10.0, 38.0), (112.0, 40.0), (10.0, 42.0)], false), stroke: Some(stroke), ..Default::default() };
    let extent = extent_of(vec![Layer::new("Spike", LayerContent::Shape(shape))]);
    assert!(extent.x1 > CANVAS[0], "the tip past the canvas: {extent:?}");
}

/// Each axis is held to the largest side a crop makes on its own, and the room goes to the sides that overhang.
#[test]
fn the_area_is_held_to_the_crop_limit_by_axis() {
    let side = MAX_DIMENSION as i32;
    assert_eq!(fit_axis((0, 100), (0, 4000)), (0, 4000), "within the limit nothing changes");
    let (before, after) = fit_axis((0, 100), (-50, 2 * side));
    assert_eq!((before, after - before), (-50, side), "a small overhang is kept, the rest goes to the side that overhangs");
    let (before, after) = fit_axis((0, 100), (-10 * side, 10 * side));
    assert!(after - before <= side && before < 0 && after > 100, "both sides share the room: {before}..{after}");
    assert_eq!(fit_axis((0, side), (-5, side + 5)), (0, side), "a canvas at the limit has no room");
    // A canvas as long as the limit allows still shows what lies below it.
    let mut doc = Document::new("long", Size::new(MAX_DIMENSION, 100), ColorMode::Rgb, SampleType::U8);
    let mut layer = Layer::raster("Below", doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(DRect::new(10, 100, 60, 200), &[1.0, 0.0, 0.0, 1.0]);
    doc.layers.push(layer);
    let canvas = doc.bounds();
    assert_eq!(layers_reach(&doc, canvas), DRect::new(0, 0, side, 200));
}

#[test]
fn classic_mode_and_other_tools_show_nothing_past_the_canvas() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut h) = harness(false, true) else { return };
    grow(&mut h);
    assert!(near(on_screen(&mut h, [RED])[0], [255, 0, 0]), "the default mode shows it");
    h.state_mut().ui.tool_options.crop.shield.classic_mode = true;
    h.run_steps(4);
    let classic = on_screen(&mut h, [RED])[0];
    assert!(classic[0].abs_diff(classic[1]) < 40, "Classic Mode shows the pasteboard: {classic:?}");
    h.state_mut().ui.tool_options.crop.shield.classic_mode = false;
    crate::crop_ui::discard(h.state_mut());
    h.state_mut().ui.tool = Tool::Hand;
    h.run_steps(4);
    let hand = on_screen(&mut h, [RED])[0];
    assert!(hand[0].abs_diff(hand[1]) < 40, "the Hand tool shows the pasteboard: {hand:?}");
}

/// The app on `doc` with the Crop tool and its bottom right corner held 20 x 10 px past the canvas.
fn dragged(doc: Document) -> Box<PhotocraftApp> {
    let mut session = Session::new();
    session.add_document(doc, None);
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    app.ui.tool = Tool::Crop;
    app.ui.extras.snap = false;
    crate::canvas::testing::frame(&mut app);
    let [x, y] = CANVAS.map(f64::from);
    pointer(&mut app, ToolEvent::Move { x, y, pressure: 1.0 });
    pointer(&mut app, ToolEvent::Down { x, y, pressure: 1.0 });
    drag_to(&mut app, 20.0, 10.0);
    app
}

fn pointer(app: &mut PhotocraftApp, event: ToolEvent) {
    crate::canvas::tool_event(app, event, egui::Modifiers::NONE);
}

/// Moves the held corner to `dx`, `dy` past the canvas's in the view as it is now. The view keeps the frame centred, so a
/// frame `w` wide becomes `2 * (CANVAS[0] + dx) - w` wide.
fn drag_to(app: &mut PhotocraftApp, dx: f64, dy: f64) {
    let [x, y] = CANVAS.map(f64::from);
    pointer(app, ToolEvent::Move { x: x + dx, y: y + dy, pressure: 1.0 });
}

fn all_kept(app: &PhotocraftApp) -> Kept {
    app.ctx().data(|d| d.get_temp::<Kept>(kept_id())).unwrap_or_default()
}

fn past(app: &PhotocraftApp) -> PastCanvas {
    all_kept(app).remove(&CanvasHost::main(0)).expect("the canvas's entry")
}

/// The area the kept pictures were composited on, and the first one's texture.
fn kept(app: &PhotocraftApp) -> (DRect, egui::TextureId) {
    let past = past(app);
    (past.area, past.bands[0].texture.id())
}

/// Whether the pictures were composited on the frame's own canvas, with no room around it.
fn on_the_frame(app: &PhotocraftApp) -> bool {
    let [x, y, w, h] = crate::crop_ui::kept_pixels(crate::crop_ui::frame(app).unwrap().rect).map(|v| v as i32);
    kept(app).0 == DRect::new(x, y, x + w, y + h)
}

/// Marks the kept pictures as composited slowly or in time.
fn set_slow(app: &PhotocraftApp, slow: bool) {
    app.ctx().data_mut(|d| d.get_temp_mut_or_default::<Kept>(kept_id()).get_mut(&CanvasHost::main(0)).expect("the canvas's entry").slow = slow);
}

/// A dragged frame composites some room around itself, so a small move reuses the pixels; at rest the pixels are those
/// of the frame's own canvas.
#[test]
fn a_drag_reuses_its_pixels_until_the_frame_rests() {
    let mut app = dragged(document());
    let (first, before) = (crate::crop_ui::frame(&app).unwrap(), kept(&app));
    assert!(!on_the_frame(&app), "room around the dragged frame");
    drag_to(&mut app, 23.0, 12.0);
    assert_ne!(crate::crop_ui::frame(&app).unwrap(), first, "the frame moved on");
    assert_eq!(kept(&app), before, "the same pixels");
    let [x, y] = CANVAS.map(f64::from);
    pointer(&mut app, ToolEvent::Up { x: x + 23.0, y: y + 12.0 });
    crate::canvas::testing::frame(&mut app);
    assert!(on_the_frame(&app), "at rest the frame's own canvas: {:?}", kept(&app).0);
}

/// Paint laid out from the canvas changes with every frame: the drag shows it as the crop to that frame would. A fill
/// layer's effects count, as its bounds are the canvas's.
#[test]
fn a_drag_lays_out_canvas_paint_for_the_frame_itself() {
    let fill = Fill::gradient(vec![(0.0, Color::WHITE), (1.0, Color::BLACK)], 0.0, 1.0, photocraft_doc::GradientStyle::Linear, false);
    let gradient = Layer::new("Gradient", LayerContent::Fill(fill));
    let mut styled = Layer::new("Styled", LayerContent::Fill(Fill::Solid(Color::WHITE)));
    styled.effects.enabled = true;
    styled.effects.items.push(stroke(4.0));
    for layer in [gradient, styled] {
        let mut doc = document();
        let name = layer.name.clone();
        doc.layers.push(layer);
        let mut app = dragged(doc);
        assert!(on_the_frame(&app), "{name}: {:?}", kept(&app).0);
        // A first composite on a busy machine may be slow, which keeps the pictures: this test is about the area.
        set_slow(&app, false);
        drag_to(&mut app, 23.0, 12.0);
        assert!(on_the_frame(&app), "{name}: {:?}", kept(&app).0);
    }
}

/// A drag whose composite was slow keeps its last pictures while the frame moves, and composites the frame's own area
/// once the button is up.
#[test]
fn a_slow_drag_keeps_its_pictures_until_the_frame_rests() {
    let mut styled = Layer::new("Styled", LayerContent::Fill(Fill::Solid(Color::WHITE)));
    styled.effects.enabled = true;
    styled.effects.items.push(stroke(4.0));
    let mut doc = document();
    doc.layers.push(styled);
    let mut app = dragged(doc);
    assert!(on_the_frame(&app), "paint that follows the canvas has no room around it");
    let (area, texture) = kept(&app);
    // The machine took its time over that composite.
    set_slow(&app, true);
    for (dx, dy) in [(23.0, 12.0), (60.0, 40.0)] {
        drag_to(&mut app, dx, dy);
        assert!(!on_the_frame(&app), "the frame moved on");
        assert_eq!(kept(&app), (area, texture), "the last pictures while the frame moves");
    }
    let [x, y] = CANVAS.map(f64::from);
    pointer(&mut app, ToolEvent::Up { x: x + 60.0, y: y + 40.0 });
    crate::canvas::testing::frame(&mut app);
    assert!(on_the_frame(&app), "the frame's own area at rest: {:?}", kept(&app).0);
    assert_ne!(kept(&app).1, texture);
}

/// Pixels read while the scratch file failed are composited again once it reads.
#[test]
fn recovered_scratch_reads_composite_the_pixels_again() {
    let mut app = dragged(document());
    let before = kept(&app).1;
    crate::scratch_reads::tests::simulate_read_error_transition();
    drag_to(&mut app, 21.0, 10.0);
    assert_ne!(kept(&app).1, before);
}

/// A frame between pixels previews those its crop keeps, not every pixel it touches.
#[test]
fn a_frame_between_pixels_previews_what_the_crop_keeps() {
    let mut app = dragged(document());
    let [x, y] = CANVAS.map(f64::from);
    pointer(&mut app, ToolEvent::Up { x: x + 41.7, y: y + 26.2 });
    crate::canvas::testing::frame(&mut app);
    let frame = crate::crop_ui::frame(&app).unwrap().rect;
    assert!(frame.x1.fract() > 0.1 && frame.x1.fract() < 0.5, "between pixels: {frame:?}");
    let area = kept(&app).0;
    assert!(crate::crop_ui::apply(&mut app), "the crop applies");
    let size = app.session.active().unwrap().doc.size;
    assert_eq!((area.width(), area.height()), (size.width, size.height));
}

/// The pictures go with the frame's document, and with the tool.
#[test]
fn the_kept_pictures_go_once_nothing_draws_them() {
    let mut app = dragged(document());
    assert!(!all_kept(&app).is_empty());
    app.session.close(0);
    app.sync_views();
    assert!(all_kept(&app).is_empty(), "the document closed");
    let mut app = dragged(document());
    app.ui.tool = Tool::Hand;
    crate::canvas::testing::frame(&mut app);
    assert!(all_kept(&app).is_empty(), "another tool");
}

/// A closed view of a document that stays open takes its pictures with it; the views left keep theirs.
#[test]
fn a_closed_views_pictures_go_while_its_document_stays() {
    let mut app = dragged(document());
    let closed = CanvasHost { view: 7, ..CanvasHost::main(0) };
    let copy = past(&app);
    app.ctx().data_mut(|d| d.get_temp_mut_or_default::<Kept>(kept_id()).insert(closed, copy));
    let before = kept(&app);
    crate::canvas::testing::frame(&mut app);
    assert!(!all_kept(&app).contains_key(&closed));
    assert_eq!(kept(&app), before);
}

/// A view of the document that a hidden tab holds draws nothing, so it keeps no pictures; the front view keeps its own.
#[test]
fn a_hidden_views_pictures_go_while_its_document_stays() {
    let mut app = dragged(document());
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "window.arrange.newWindowForDocument", json!({})).unwrap();
    crate::canvas::testing::frame(&mut app);
    let doc = app.session.documents()[0].doc.id;
    let views = document_windows::views_of(&app, doc);
    assert_eq!(views.len(), 2, "two views of the document");
    let shown: Vec<CanvasHost> = views.iter().filter_map(|key| document_windows::host_of(&app, *key)).collect();
    assert_eq!(shown.len(), 1, "one of them is in a hidden tab");
    let kept: Vec<CanvasHost> = all_kept(&app).into_keys().collect();
    assert_eq!(kept, shown, "only the canvas that draws keeps pictures");
}

/// Full Screen Mode with every document floating draws the active one on the main canvas: its pictures stay between
/// repaints instead of being composited again each time.
#[test]
fn full_screen_mode_keeps_the_pictures_of_a_floating_document() {
    let mut app = dragged(document());
    let doc = app.session.documents()[0].doc.id;
    let rect = egui::Rect::from_min_size(egui::pos2(80.0, 80.0), egui::vec2(600.0, 400.0));
    assert!(app.ui.document_windows.float(&crate::state::ViewKey::first(doc), rect).is_some(), "the document floats");
    app.ui.view.screen_mode = craft::ui::shell::ScreenMode::FullScreen;
    crate::canvas::testing::frame(&mut app);
    assert!(document_windows::full_screen_shows_active(&app), "the main canvas shows the floating document");
    assert!(!all_kept(&app).is_empty(), "the canvas drew its pictures");
    let before = all_kept(&app).values().flat_map(|past| past.bands.iter().map(|band| band.texture.id())).collect::<Vec<_>>();
    crate::canvas::testing::frame(&mut app);
    let after = all_kept(&app).values().flat_map(|past| past.bands.iter().map(|band| band.texture.id())).collect::<Vec<_>>();
    assert_eq!(after, before, "the same pictures after another frame");
}

/// A drag further past the largest canvas does not run the refused crop again.
#[test]
fn a_refused_frame_is_not_tried_again_while_it_grows() {
    let mut app = dragged(document());
    drag_to(&mut app, 310_000.0, 10.0);
    let refused = past(&app);
    assert!(refused.bands.is_empty(), "the crop refuses {:?}", refused.area);
    drag_to(&mut app, 640_000.0, 20.0);
    assert!(crate::crop_ui::frame(&app).unwrap().rect.x1 > f64::from(refused.area.x1), "the frame grew");
    assert_eq!(past(&app).area, refused.area, "the first refusal is kept");
    drag_to(&mut app, 330_060.0, 30.0);
    assert!(!past(&app).bands.is_empty(), "a frame the crop takes shows again");
}

fn look(factor: u32) -> Look {
    Look { key: 0, fill: None, delete: false, factor, sampled: false, draft: false }
}

/// The crop copies the tiles around the ring, not the picture inside the canvas; an effect still gets its whole layer.
/// The canvas is large enough to hold a tile (the one at 256, 256) that touches no band of the ring.
#[test]
fn the_scratch_copy_leaves_out_the_picture_inside_the_canvas() {
    let canvas = DRect::from_xywh(0, 0, 800, 600);
    let area = DRect::from_xywh(0, 0, 840, 600);
    let mut doc = Document::new("big", Size::new(800, 600), ColorMode::Rgb, SampleType::U8);
    let mut layer = Layer::raster("Paint", doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(DRect::from_xywh(0, 0, 820, 600), &[1.0, 0.0, 0.0, 1.0]);
    doc.layers.push(layer);
    let alpha = |doc: &Document, x: i32| photocraft_compose::render(doc, DRect::from_xywh(x, 300, 1, 1)).px[0][3];
    let plain = Scratch::new(&doc, area, canvas, look(1)).unwrap().doc;
    assert_eq!([300, 810, 830].map(|x| alpha(&plain, x)), [0.0, 1.0, 0.0], "only the tiles around the ring");
    doc.layers[0].effects.items.push(stroke(4.0));
    let styled = Scratch::new(&doc, area, canvas, look(1)).unwrap().doc;
    assert_eq!(alpha(&styled, 300), 1.0, "the effect reads the whole layer");
}

/// A crop that fills the new area works on the tiles around the ring as well: the tiles inside the canvas stay absent.
#[test]
fn a_filling_crop_leaves_the_tiles_inside_the_canvas_absent() {
    let canvas = DRect::from_xywh(0, 0, 800, 600);
    let area = DRect::from_xywh(0, 0, 840, 600);
    let mut doc = Document::with_background("big", Size::new(800, 600), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let mut layer = Layer::raster("Paint", doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(DRect::from_xywh(0, 0, 820, 600), &[1.0, 0.0, 0.0, 1.0]);
    doc.layers.push(layer);
    let look = Look { fill: Some(NEW_AREA), delete: true, ..look(1) };
    let scratch = Scratch::new(&doc, area, canvas, look).unwrap().doc;
    let stored = |layer: &Layer, at: DRect| layer.surface().unwrap().tiles().any(|(tile, _)| tile.rect().contains_rect(&at));
    // The Background is the one layer the crop paints into: it fills what it holds no pixels of, solid and shared.
    let paint = scratch.layers.iter().find(|layer| layer.name == "Paint").expect("the large layer");
    assert!(!stored(paint, DRect::from_xywh(300, 300, 1, 1)), "nothing stored inside the canvas");
    assert!(stored(paint, DRect::from_xywh(810, 300, 1, 1)), "the ring's own tiles");
}

/// A plate preview is all there is to see past the canvas too, so the composite under it is not converted for the display.
#[test]
fn a_plate_preview_past_the_canvas_reads_no_composite() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 40, "height": 30, "mode": "cmyk", "background": "transparent"})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#808080", "colorCmyk": [0.0, 0.0, 0.0, 0.5]})).unwrap();
    app.run("view.proofSetup.workingBlackPlate", json!({})).unwrap();
    let doc = app.session.active().unwrap().doc.clone();
    let (canvas, area) = (DRect::from_xywh(0, 0, 20, 30), DRect::from_xywh(0, 0, 40, 30));
    for (factor, size) in [(1, [20, 30]), (2, [10, 15])] {
        let scratch = Scratch::new(&doc, area, canvas, look(factor)).unwrap();
        let overlay = Overlay::of(&app, 0, &scratch.doc, None).expect("the plate preview");
        let no_composite = |_: &photocraft_compose::Buffer| panic!("the composite was read");
        let images = scratch.images(&ring(area, canvas), look(factor), no_composite, Some(&overlay));
        assert_eq!(images.len(), 1);
        let image = &images[0].2;
        assert_eq!(image.size, size);
        assert!(image.pixels.iter().all(|px| px.r().abs_diff(128) <= 1 && px.a() == 255), "{:?}", image.pixels[0]);
    }
}

/// Zoomed out, the resting picture averages the pixels under each texel, as the canvas beside it does.
#[test]
fn the_resting_picture_averages_what_a_texel_covers() {
    let canvas = DRect::from_xywh(0, 0, 100, 100);
    let area = DRect::from_xywh(0, 0, 200, 100);
    let mut doc = Document::new("lines", Size::new(100, 100), ColorMode::Rgb, SampleType::U8);
    let mut layer = Layer::raster("Lines", doc.pixel_format());
    for x in (100..200).step_by(2) {
        layer.surface_mut().unwrap().fill_rect(DRect::from_xywh(x, 0, 1, 100), &[1.0, 0.0, 0.0, 1.0]);
    }
    doc.layers.push(layer);
    let alpha = |draft: bool| {
        let look = Look { draft, ..look(2) };
        let images = Scratch::new(&doc, area, canvas, look).unwrap().images(&ring(area, canvas), look, |buf| display_image(None, buf), None);
        let image = &images[0].2;
        image[(image.width() / 2, image.height() / 2)].a()
    };
    assert!((64..192).contains(&alpha(false)), "half covered: {}", alpha(false));
    assert!(!(64..192).contains(&alpha(true)), "a drag takes single pixels: {}", alpha(true));
}

/// While the frame is dragged a feather shrinks with the picture, so the edge does not jump when the frame rests.
#[test]
fn a_drag_keeps_a_feathers_size() {
    let canvas = DRect::from_xywh(0, 0, 100, 100);
    let area = DRect::from_xywh(0, 0, 800, 100);
    let mut doc = Document::new("feather", Size::new(100, 100), ColorMode::Rgb, SampleType::U8);
    let mut layer = Layer::raster("Masked", doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(DRect::from_xywh(0, -400, 800, 900), &[1.0, 0.0, 0.0, 1.0]);
    let mut mask = LayerMask::reveal_all();
    mask.surface.fill_rect(DRect::from_xywh(-400, -400, 800, 900), &[0.0]);
    mask.feather = 16.0;
    layer.mask = Some(mask);
    doc.layers.push(layer);
    // 32 px past the mask's edge.
    let alpha = |draft: bool| {
        let look = Look { draft, ..look(4) };
        let images = Scratch::new(&doc, area, canvas, look).unwrap().images(&ring(area, canvas), look, |buf| display_image(None, buf), None);
        let (_, origin, image) = &images[0];
        image[((432 - origin[0]) as usize / 4, 12)].a()
    };
    let (dragged, resting) = (alpha(true), alpha(false));
    assert!(dragged.abs_diff(resting) < 20, "{dragged} while dragged, {resting} at rest");
}

/// With Delete Cropped Pixels the copy is cut at the frame, as the commit cuts it.
#[test]
fn a_deleting_crop_cuts_the_layers_at_the_frame() {
    let canvas = DRect::from_xywh(0, 0, 400, 300);
    let area = DRect::from_xywh(-50, -50, 500, 400);
    let mut doc = Document::new("small", Size::new(400, 300), ColorMode::Rgb, SampleType::U8);
    let mut layer = Layer::raster("Paint", doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(DRect::from_xywh(-600, -600, 1500, 1500), &[1.0, 0.0, 0.0, 1.0]);
    doc.layers.push(layer);
    let surface = |delete: bool| Scratch::new(&doc, area, canvas, Look { delete, ..look(1) }).unwrap().doc.layers[0].surface().unwrap().clone();
    let (kept, cut) = (surface(false), surface(true));
    let frame = DRect::from_xywh(0, 0, 500, 400);
    assert!(!frame.contains_rect(&kept.content_bounds()) && cut.content_bounds() == frame, "{:?}", cut.content_bounds());
}

fn stroke(size: f32) -> Effect {
    Effect::Stroke(photocraft_doc::effects::StrokeFx {
        common: photocraft_doc::effects::FxCommon::new(BlendMode::Normal, 1.0),
        size,
        position: photocraft_doc::effects::StrokePosition::Outside,
        paint: FxPaint::Color(Color::BLACK),
        overprint: false,
        fill: Default::default(),
    })
}

/// A ring too large to composite at full size is reduced before the crop, and its effects shrink with it.
#[test]
fn effects_keep_their_size_in_a_ring_past_the_budget() {
    let canvas = DRect::from_xywh(0, 0, 400, 400);
    let area = DRect::from_xywh(0, 0, 9600, 9600);
    assert!(ring(area, canvas).iter().map(pixels).sum::<u64>() > MAX_COMPOSITED);
    let mut doc = Document::new("large", Size::new(400, 400), ColorMode::Rgb, SampleType::U8);
    let mut layer = Layer::raster("Styled", doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(DRect::from_xywh(1600, 1600, 640, 640), &[1.0, 0.0, 0.0, 1.0]);
    layer.effects.items.push(stroke(64.0));
    doc.layers.push(layer);
    let scratch = Scratch::new(&doc, area, canvas, look(16)).unwrap();
    assert!(scratch.doc.size.width < 1000, "reduced before the crop: {:?}", scratch.doc.size);
    let alpha = |x: i32| photocraft_compose::render(&scratch.doc, DRect::from_xywh(x / 16, 120, 1, 1)).px[0][3];
    assert!(alpha(1900) > 0.9 && alpha(1568) > 0.9, "the layer and its stroke");
    assert!(alpha(1440) < 0.1, "nothing past the 64 px stroke");
}

/// A plain document is cut to the ring before it is reduced, so pixels far outside the frame cost nothing; a frame past
/// the crop's limit is refused at any reduction.
#[test]
fn a_ring_past_the_budget_leaves_out_everything_else() {
    let canvas = DRect::from_xywh(0, 0, 4000, 4000);
    let mut doc = Document::new("large", Size::new(4000, 4000), ColorMode::Rgb, SampleType::U8);
    let mut layer = Layer::raster("Paint", doc.pixel_format());
    for part in [DRect::from_xywh(0, 1920, 9600, 160), DRect::from_xywh(-50_000, -50_000, 64, 64), DRect::from_xywh(50_000, 50_000, 64, 64)] {
        layer.surface_mut().unwrap().fill_rect(part, &[1.0, 0.0, 0.0, 1.0]);
    }
    doc.layers.push(layer);
    let area = DRect::from_xywh(0, 0, 9600, 9600);
    assert!(ring(area, canvas).iter().map(pixels).sum::<u64>() > MAX_COMPOSITED);
    let scratch = Scratch::new(&doc, area, canvas, look(16)).unwrap();
    let alpha = |x: i32| photocraft_compose::render(&scratch.doc, DRect::from_xywh(x / 16, 125, 1, 1)).px[0][3];
    assert_eq!([2000, 6000].map(alpha), [0.0, 1.0], "the ring's pixels, not the canvas's");
    let kept = scratch.doc.layers[0].surface().unwrap().content_bounds();
    assert!(scratch.doc.bounds().contains_rect(&kept), "nothing far outside the frame: {kept:?}");
    let refused = DRect::from_xywh(0, 0, 300_001, 9600);
    assert!(Scratch::new(&doc, refused, canvas, look(128)).is_none());
}

/// The largest frame a crop takes stays within the texture side and the texel budget, however far the view is zoomed in.
#[test]
fn a_huge_frame_is_reduced_to_the_budget() {
    let canvas = DRect::from_xywh(0, 0, 4000, 3000);
    let huge = DRect::new(-148_000, -148_500, 152_000, 151_500);
    let k = factor(huge, canvas, 1.0, 8192);
    assert!(huge.width().div_ceil(k) <= 8192, "{k}");
    assert!(pixels(&huge) / (u64::from(k) * u64::from(k)) <= MAX_TEXELS, "{k}");
    // An area that starts inside a texel needs one more.
    let (region, canvas) = (DRect::new(-64, 0, 262_079, 100), DRect::from_xywh(0, 0, 400, 100));
    let k = factor(region, canvas, 1.0, 2048);
    assert!(cells(roomy(region, canvas), k as i32).width() <= 2048, "{k}");
    let canvas = DRect::from_xywh(0, 0, 4000, 3000);
    let small = DRect::new(0, 0, 4400, 3000);
    assert_eq!(factor(small, canvas, 1.0, 8192), 1, "a small ring at 100% keeps every pixel");
    assert!(factor(small, canvas, 0.25, 8192) > 1, "zoomed out it holds no more than the screen shows");
}
