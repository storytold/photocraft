//! #27079: with the crop frame past the canvas, the default mode shows the layers' pixels there as the applied crop
//! leaves them, on the GPU canvas and on the CPU one; Classic Mode and the other tools show the canvas alone.

use photocraft_doc::{BlendMode, Color, ColorMode, Layer, LayerMask, SampleType, Size};
use serde_json::json;

use super::*;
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
    let mut session = Session::new();
    session.add_document(document(), None);
    let builder = std::panic::catch_unwind(|| {
        egui_kittest::Harness::<Box<PhotocraftApp>>::builder()
            .with_size(egui::vec2(1400.0, 900.0))
            .with_pixels_per_point(1.0)
            .with_max_steps(64)
            .wgpu_setup(crate::gpu_canvas::wgpu_setup())
    });
    let Ok(builder) = builder else {
        eprintln!("skipping: no GPU adapter");
        return None;
    };
    let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        builder.build_eframe(move |cc| {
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
        })
    }));
    let Ok(mut h) = built else {
        eprintln!("skipping: no GPU adapter");
        return None;
    };
    // After the app is built: it starts with its own colours.
    h.state_mut().session.tools.background = NEW_AREA;
    h.run_steps(8);
    Some(h)
}

/// Pulls the frame's bottom right corner out over every patch.
fn grow(h: &mut Harness) {
    let ctx = h.ctx.clone();
    let [x, y] = CANVAS;
    let events = json!([
        {"kind": "move", "x": x, "y": y},
        {"kind": "down", "x": x, "y": y},
        {"kind": "move", "x": x + 30, "y": y + 30},
        {"kind": "move", "x": x + 60, "y": y + 50},
        {"kind": "up", "x": x + 60, "y": y + 50},
    ]);
    let (request, _) = crate::control::ControlRequest::new("ui.pointer", json!({"tool": "crop", "events": events}));
    let _ = crate::control::handle(h.state_mut(), &ctx, &request);
    h.run_steps(8);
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

/// A dragged frame composites some room around itself, so a small move reuses the pixels; at rest the pixels are those
/// of the frame's own canvas.
#[test]
fn a_drag_reuses_its_pixels_until_the_frame_rests() {
    use crate::canvas::{ToolEvent, tool_event};

    let mut session = Session::new();
    session.add_document(document(), None);
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    app.ui.tool = Tool::Crop;
    app.ui.extras.snap = false;
    crate::canvas::testing::frame(&mut app);
    let none = egui::Modifiers::NONE;
    let kept = |app: &PhotocraftApp| {
        let past = app
            .ctx()
            .data(|d| d.get_temp::<PastCanvas>(egui::Id::unique(("crop-past-canvas", CanvasHost::main(0).canvas_id()))))
            .expect("pixels past the canvas");
        (past.area, past.bands[0].texture.id())
    };
    let [x, y] = CANVAS.map(f64::from);
    tool_event(&mut app, ToolEvent::Move { x, y, pressure: 1.0 }, none);
    tool_event(&mut app, ToolEvent::Down { x, y, pressure: 1.0 }, none);
    tool_event(&mut app, ToolEvent::Move { x: x + 20.0, y: y + 10.0, pressure: 1.0 }, none);
    let (first, before) = (crate::crop_ui::frame(&app).unwrap(), kept(&app));
    tool_event(&mut app, ToolEvent::Move { x: x + 23.0, y: y + 12.0, pressure: 1.0 }, none);
    assert_ne!(crate::crop_ui::frame(&app).unwrap(), first, "the frame moved on");
    assert_eq!(kept(&app), before, "the same pixels");
    tool_event(&mut app, ToolEvent::Up { x: x + 23.0, y: y + 12.0 }, none);
    crate::canvas::testing::frame(&mut app);
    let frame = crate::crop_ui::frame(&app).unwrap().rect;
    let area = kept(&app).0;
    assert!(area.x1 == frame.x1.ceil() as i32 && area.y1 == frame.y1.ceil() as i32, "at rest the frame's own canvas: {area:?}, {frame:?}");
}

/// The largest frame a crop takes stays within the texture side and the texel budget, however far the view is zoomed in.
#[test]
fn a_huge_frame_is_reduced_to_the_budget() {
    let canvas = DRect::from_xywh(0, 0, 4000, 3000);
    let huge = DRect::new(-148_000, -148_500, 152_000, 151_500);
    let k = factor(huge, canvas, 1.0, 8192);
    assert!(huge.width().div_ceil(k) <= 8192, "{k}");
    assert!(pixels(&huge) / (u64::from(k) * u64::from(k)) <= MAX_TEXELS, "{k}");
    let small = DRect::new(0, 0, 4400, 3000);
    assert_eq!(factor(small, canvas, 1.0, 8192), 1, "a small ring at 100% keeps every pixel");
    assert!(factor(small, canvas, 0.25, 8192) > 1, "zoomed out it holds no more than the screen shows");
}
