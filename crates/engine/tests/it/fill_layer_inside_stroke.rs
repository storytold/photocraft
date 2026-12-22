//! #16209: an Inside stroke on a fill layer that covers the canvas frames the image along the
//! canvas border, as it does on a pixel layer and on the same fill layer reopened from a PSD.

use photocraft_color::{Color, ColorMode, PixelFormat, SampleType};
use photocraft_doc::effects::{Contour, Shadow};
use photocraft_doc::{Document, Effect, Fill, FxCommon, FxPaint, Layer, LayerContent, LayerMask, Rect, Size, StrokeFx, StrokePosition};
use photocraft_engine::Session;
use serde_json::{Value, json};

const STROKE: [f32; 3] = [0xf2 as f32 / 255.0, 0xef as f32 / 255.0, 0xe6 as f32 / 255.0];

/// A session with a 120 x 90 px document holding a fill layer made by `fill` (with `params`), in a
/// group when `grouped`, and a 6 px off-white Inside stroke on the fill layer (or the group).
fn stroked_session(depth: u32, fill: &str, params: Value, grouped: bool) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 120, "height": 90, "depth": depth, "background": "white"})).unwrap();
    s.execute(fill, params).unwrap();
    if grouped {
        s.execute("layer.groupLayers", json!({"name": "Group"})).unwrap();
    }
    s.execute("layer.layerStyle.stroke", json!({"size": 6, "position": "inside", "color": "#f2efe6", "opacity": 100})).unwrap();
    s
}

/// A 120 x 90 px document with a fill layer made by `fill` (with `params`) and a 6 px off-white
/// Inside stroke on it, rendered.
fn stroked(depth: u32, fill: &str, params: Value) -> (Vec<[f32; 4]>, usize) {
    stroked_in(depth, fill, params, false)
}

/// As [`stroked`], with the fill layer in a group and the stroke on the group when `grouped`.
fn stroked_in(depth: u32, fill: &str, params: Value, grouped: bool) -> (Vec<[f32; 4]>, usize) {
    let s = stroked_session(depth, fill, params, grouped);
    let d = s.active().unwrap();
    (photocraft_compose::render(&d.doc, d.doc.bounds()).into_px(), 120)
}

fn near(p: [f32; 4], rgb: [f32; 3]) -> bool {
    p[..3].iter().zip(rgb).all(|(a, b)| (a - b).abs() < 3.0 / 255.0)
}

fn is_stroke(p: [f32; 4]) -> bool {
    near(p, STROKE)
}

fn check_frame(px: &[[f32; 4]], w: usize, what: &str) {
    let at = |x: usize, y: usize| px[y * w + x];
    // Along all four borders, and in the corners.
    for (x, y) in [(2, 45), (117, 45), (60, 2), (60, 87), (0, 0), (119, 89)] {
        assert!(is_stroke(at(x, y)), "{what}: ({x}, {y}) is {:?}, not the stroke", at(x, y));
    }
    // Further in, the fill shows.
    for (x, y) in [(10, 45), (60, 45), (60, 80)] {
        assert!(!is_stroke(at(x, y)), "{what}: ({x}, {y}) is stroked");
    }
}

#[test]
fn an_inside_stroke_frames_a_solid_color_fill_layer() {
    for depth in [8, 16, 32] {
        let (px, w) = stroked(depth, "layer.newFillLayer.solidColor", json!({"color": "#203040"}));
        check_frame(&px, w, &format!("solid colour, {depth} bit"));
    }
}

#[test]
fn an_inside_stroke_frames_a_gradient_fill_layer() {
    let (px, w) = stroked(8, "layer.newFillLayer.gradient", json!({"from": "#203040", "to": "#402010"}));
    check_frame(&px, w, "gradient");
}

#[test]
fn an_inside_stroke_frames_a_group_holding_a_fill_layer() {
    let (px, w) = stroked_in(8, "layer.newFillLayer.solidColor", json!({"color": "#203040"}), true);
    check_frame(&px, w, "grouped solid colour");
}

/// A transparent 120 x 90 px document with a group holding `fill` and a red raster layer, reaching
/// 80 px past the canvas, clipped to it; a 6 px blue stroke on the group, rendered.
fn stroked_clip_group(fill: Layer, position: StrokePosition) -> Vec<[f32; 4]> {
    let mut doc = Document::new("t", Size::new(120, 90), ColorMode::Rgb, SampleType::U8);
    let mut clip = Layer::raster("clip", PixelFormat::RGBA8);
    clip.surface_mut().unwrap().fill_rect(Rect::new(-80, -80, 200, 170), &[1.0, 0.0, 0.0, 1.0]);
    clip.clipped = true;
    let mut group = Layer::group("group", vec![fill, clip]);
    let paint = FxPaint::Color(Color::rgb(0.0, 0.0, 1.0));
    group.effects.items.push(Effect::Stroke(StrokeFx {
        common: FxCommon::new(photocraft_color::BlendMode::Normal, 1.0),
        size: 6.0,
        position,
        paint,
        overprint: false,
        fill: Default::default(),
    }));
    doc.layers.push(group);
    photocraft_compose::render(&doc, doc.bounds()).into_px()
}

fn solid_fill() -> Layer {
    Layer::new("fill", LayerContent::Fill(Fill::Solid(Color::rgb(0.0, 1.0, 0.0))))
}

fn is_colour(p: [f32; 4], c: [f32; 3]) -> bool {
    near(p, c)
}

#[test]
fn an_inside_stroke_frames_a_group_whose_fill_layer_has_a_larger_layer_clipped_to_it() {
    let px = stroked_clip_group(solid_fill(), StrokePosition::Inside);
    for (x, y) in [(2, 45), (117, 45), (60, 2), (60, 87)] {
        assert!(is_colour(px[y * 120 + x], [0.0, 0.0, 1.0]), "({x}, {y}) is {:?}, not the stroke", px[y * 120 + x]);
    }
}

#[test]
fn a_masked_or_hidden_clip_base_fill_layer_keeps_an_outside_stroke_off_the_canvas_border() {
    // The fill layer shows through a mask in the middle only, or not at all.
    let mut masked = solid_fill();
    let mut mask = LayerMask::reveal_all();
    mask.surface = photocraft_raster::Surface::with_default(PixelFormat::GRAY8, &[0.0]);
    mask.surface.fill_rect(Rect::new(40, 30, 80, 60), &[1.0]);
    masked.mask = Some(mask);
    let mut hidden = solid_fill();
    hidden.visible = false;
    for (what, fill) in [("masked", masked), ("hidden", hidden)] {
        let px = stroked_clip_group(fill, StrokePosition::Outside);
        for (x, y) in [(2, 45), (117, 45), (60, 2), (60, 87)] {
            assert!(px[y * 120 + x][3] < 1.0 / 255.0, "{what}: ({x}, {y}) is {:?}, not transparent", px[y * 120 + x]);
        }
    }
}

/// The shape ends at the canvas, the fill doesn't: rendered past the canvas, the fill there keeps
/// its colour and the stroke stays inside the canvas border, on a fill layer and on a group
/// holding one.
#[test]
fn an_inside_stroke_stays_inside_the_canvas_of_a_fill_layer() {
    for (depth, grouped) in [(8, false), (32, false), (8, true)] {
        let what = format!("{depth} bit{}", if grouped { ", grouped" } else { "" });
        let s = stroked_session(depth, "layer.newFillLayer.solidColor", json!({"color": "#203040"}), grouped);
        let d = s.active().unwrap();
        let out = photocraft_compose::render(&d.doc, d.doc.bounds().inflate(20));
        // Inside the canvas border, the frame.
        for (x, y) in [(2, 45), (117, 45), (60, 2), (60, 87)] {
            assert!(is_stroke(out.get(x, y)), "{what}: ({x}, {y}) is {:?}, not the stroke", out.get(x, y));
        }
        // Past the canvas, near the border and further out, the fill as it shows inside the frame.
        let inner = out.get(60, 45);
        let fill = [inner[0], inner[1], inner[2]];
        assert!(!is_stroke(inner), "{what}: the middle is stroked");
        for (x, y) in [(-3, 45), (-15, 45), (122, 45), (60, -3), (60, 93), (-3, -3), (130, 100)] {
            let p = out.get(x, y);
            assert!(!is_stroke(p) && near(p, fill) && p[3] > 0.99, "{what}: ({x}, {y}) past the canvas is {p:?}, not the fill {fill:?}");
        }
    }
}

/// A hard, full-opacity drop shadow `distance` px away at `angle`, in `color`.
fn hard_shadow(angle: f32, distance: f32, color: Color) -> Effect {
    Effect::DropShadow(Shadow {
        common: FxCommon::new(photocraft_color::BlendMode::Normal, 1.0),
        color,
        angle,
        use_global_light: false,
        distance,
        spread: 0.0,
        size: 0.0,
        contour: Contour::Linear,
        anti_alias: false,
        noise: 0.0,
        knocks_out: false,
    })
}

/// A fill layer's own effects past the canvas still shape its group's effects: only the fill's
/// pixels end at the canvas there.
#[test]
fn a_fill_layers_shadow_past_the_canvas_still_casts_its_groups_shadow() {
    let mut doc = Document::new("t", Size::new(120, 90), ColorMode::Rgb, SampleType::U8);
    // The fill shows in a 10 px wide strip at the left canvas border; its red shadow lies 10 px
    // to the left of it, past the canvas.
    let mut fill = solid_fill();
    let mut mask = LayerMask::reveal_all();
    mask.surface = photocraft_raster::Surface::with_default(PixelFormat::GRAY8, &[0.0]);
    mask.surface.fill_rect(Rect::new(0, 20, 10, 70), &[1.0]);
    fill.mask = Some(mask);
    fill.effects.items.push(hard_shadow(0.0, 10.0, Color::rgb(1.0, 0.0, 0.0)));
    // The group's blue shadow lies 20 px to the right of the group's shape.
    let mut group = Layer::group("group", vec![fill]);
    group.effects.items.push(hard_shadow(180.0, 20.0, Color::rgb(0.0, 0.0, 1.0)));
    doc.layers.push(group);
    let out = photocraft_compose::render(&doc, doc.bounds().inflate(20));
    let blue = [0.0, 0.0, 1.0];
    assert!(is_colour(out.get(-5, 45), [1.0, 0.0, 0.0]), "(-5, 45) is {:?}, not the fill's shadow", out.get(-5, 45));
    // From the fill's own pixels.
    assert!(is_colour(out.get(25, 45), blue), "(25, 45) is {:?}, not the group's shadow", out.get(25, 45));
    // From the fill's shadow, past the canvas.
    assert!(is_colour(out.get(15, 45), blue), "(15, 45) is {:?}, not the group's shadow", out.get(15, 45));
    assert!(out.get(15, 10)[3] < 1.0 / 255.0, "(15, 10) is {:?}, not transparent", out.get(15, 10));
}
