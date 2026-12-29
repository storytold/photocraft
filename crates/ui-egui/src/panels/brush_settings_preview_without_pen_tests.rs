//! #27465: until a pen is there, the Brush Settings strip draws a size set to Pen Pressure as a mouse paints it, at
//! an even width. With a pen, and for every other setting that follows the pen, it draws the simulated pen's stroke.

use std::sync::Arc;

use egui::ColorImage;
use photocraft_engine::BrushSettings;
use photocraft_engine::paint::{Control, ResponseCurve};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{ToolEvent, control, tool_event};
use crate::panels::region_versions::show_panel;
use crate::state::Tool;
use crate::stylus::PenSample;
use crate::theme::AppTheme;

/// The Brush with a hard tip at full strength, changed by `edit`.
fn app(edit: impl FnOnce(&mut BrushSettings)) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.ui.tool = Tool::Brush;
    let mut brush = BrushSettings { size: 16.0, hardness: 1.0, ..Default::default() };
    edit(&mut brush);
    *app.session.tools.brush = brush;
    PhotocraftApp::setup_context(&app.ctx().clone(), AppTheme::pro_medium());
    app
}

fn sized_by_pressure(brush: &mut BrushSettings) {
    brush.shape_dynamics.enabled = true;
    brush.shape_dynamics.size.control = Control::PenPressure;
}

/// Shows the docked panel, which replays while nothing it shows changed, for a few frames: the picture the strip uploaded meanwhile, `None` when it kept the one it had.
fn redrawn(app: &mut PhotocraftApp) -> Option<Arc<ColorImage>> {
    let ctx = app.ctx().clone();
    let mut picture = None;
    for _ in 0..4 {
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 820.0))), focused: true, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| show_panel(app, ui, "brushSettings"));
        let uploads = out.textures_delta.set.iter().flat_map(|(id, deltas)| deltas.iter().map(move |delta| (id, delta)));
        for (id, delta) in uploads {
            // The strip is the panel's one long picture; the font atlas is texture 0.
            let [w, h] = delta.image.size();
            if *id != egui::TextureId::default() && delta.pos.is_none() && w > 4 * h {
                let egui::ImageData::Color(image) = &delta.image;
                picture = Some(image.clone());
            }
        }
        out.textures_delta.clear();
    }
    picture
}

/// How much the stroke covers around `at` (0 = the strip's left edge, 1 = its right).
fn cover(image: &ColorImage, at: f64) -> f64 {
    let [w, _] = image.size;
    let middle = (at * w as f64) as usize;
    let columns = middle - 6..middle + 6;
    image.pixels.iter().enumerate().filter(|(i, _)| columns.contains(&(i % w))).map(|(_, p)| f64::from(p.a())).sum()
}

/// The stroke near its start and near its end, each against its middle.
fn ends(image: &ColorImage) -> [f64; 2] {
    [0.08, 0.92].map(|at| cover(image, at) / cover(image, 0.5))
}

fn pen_arrives(app: &PhotocraftApp) {
    app.stylus.feed.set(Some(PenSample { pressure: 0.4, ..Default::default() }));
    app.stylus.feed.set(None);
}

fn even(ends: [f64; 2]) -> bool {
    ends.iter().all(|end| (0.8..1.25).contains(end))
}

fn tapered(ends: [f64; 2]) -> bool {
    ends.iter().all(|end| *end < 0.6)
}

#[test]
fn a_size_set_to_pen_pressure_is_even_until_a_pen_arrives() {
    let from_section: fn(&mut BrushSettings) = sized_by_pressure;
    // The options bar's Pressure for Size shows the same Pen Pressure control, over any saved one.
    let from_bar: fn(&mut BrushSettings) = |brush| {
        brush.shape_dynamics.enabled = true;
        brush.shape_dynamics.size.control = Control::Fade;
        brush.pressure_size = true;
    };
    for edit in [from_section, from_bar] {
        let mut app = app(edit);
        let mouse = redrawn(&mut app).expect("the strip draws");
        assert!(even(ends(&mouse)), "{:?}", ends(&mouse));
        assert!(redrawn(&mut app).is_none(), "nothing changed, so the picture is kept");

        pen_arrives(&app);
        let pen = redrawn(&mut app).expect("a pen redraws the strip");
        assert!(tapered(ends(&pen)), "{:?}", ends(&pen));
        assert!(redrawn(&mut app).is_none(), "the pen is still there after it left the tablet");
    }
}

/// Full pressure is the end of the control's response curve, which may stop short of the whole size.
#[test]
fn the_even_width_is_the_width_at_full_pressure() {
    let mut app = app(|brush| {
        sized_by_pressure(brush);
        brush.shape_dynamics.size.curve = ResponseCurve::new(&[[0.0, 0.0], [1.0, 0.5]]);
    });
    let mouse = redrawn(&mut app).expect("the strip draws");
    assert!(even(ends(&mouse)), "{:?}", ends(&mouse));
    pen_arrives(&app);
    let pen = redrawn(&mut app).expect("a pen redraws the strip");
    // The simulated pen presses fully in the middle of the stroke.
    let ratio = cover(&mouse, 0.5) / cover(&pen, 0.5);
    assert!((0.9..1.1).contains(&ratio), "{ratio}");
}

#[test]
fn a_fade_still_fades_and_a_pen_does_not_change_it() {
    let mut app = app(|brush| {
        brush.shape_dynamics.enabled = true;
        brush.shape_dynamics.size.control = Control::Fade;
        brush.shape_dynamics.size.fade_steps = 60;
    });
    let picture = redrawn(&mut app).expect("the strip draws");
    let [start, end] = [0.08, 0.92].map(|at| cover(&picture, at));
    assert!(start > 0.0 && end < start * 0.5, "{start} {end}");
    pen_arrives(&app);
    assert!(redrawn(&mut app).is_none());
}

/// What was not measured without a pen keeps the simulated one: other settings that follow pressure, and Brush Pose.
#[test]
fn other_pressure_settings_and_brush_pose_keep_the_simulated_pen() {
    let mut transfer = app(|brush| {
        brush.transfer.enabled = true;
        brush.transfer.opacity.control = Control::PenPressure;
    });
    let picture = redrawn(&mut transfer).expect("the strip draws");
    assert!(tapered(ends(&picture)), "the ends are fainter: {:?}", ends(&picture));
    pen_arrives(&transfer);
    assert!(redrawn(&mut transfer).is_none());

    let mut pose = app(|brush| {
        sized_by_pressure(brush);
        brush.pose.enabled = true;
    });
    let picture = redrawn(&mut pose).expect("the strip draws");
    assert!(tapered(ends(&picture)), "{:?}", ends(&picture));
    pen_arrives(&pose);
    assert!(redrawn(&mut pose).is_none());
}

#[test]
fn a_mouse_stroke_is_no_pen_and_a_simulated_pen_is_one() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 200, "height": 150, "background": "white"})).unwrap();
    app.ui.tool = Tool::Brush;
    let none = egui::Modifiers::NONE;
    tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 20.0, pressure: 1.0 }, none);
    tool_event(&mut app, ToolEvent::Move { x: 90.0, y: 20.0, pressure: 1.0 }, none);
    tool_event(&mut app, ToolEvent::Up { x: 90.0, y: 20.0 }, none);
    assert!(app.last_stroke_end.is_some(), "the mouse painted");
    assert!(!app.stylus.pen_seen());

    let events = json!([
        {"kind": "down", "x": 20, "y": 60, "pressure": 0.3},
        {"kind": "move", "x": 90, "y": 60, "pressure": 0.6},
        {"kind": "up", "x": 90, "y": 60}
    ]);
    let reply = control(&mut app, "ui.pointer", json!({"events": events}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(app.stylus.pen_seen());
}
