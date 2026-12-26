//! #26874: the left ruler, which stacks the characters of its numbers, writes every number in view at any zoom, unit
//! and interface text size.

use craft::behavior::CanvasView;
use craft::ui::canvas::LABEL_STEP_MIN;
use egui::{Shape, vec2};
use photocraft_engine::prefs::{UiDensity, UiFontSize, Unit};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{rulers, testing};

type AppHarness = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

const ZOOMS: [f32; 8] = [0.1, 0.2, 0.4, 0.8, 1.0, 2.0, 4.0, 8.0];

/// The canvas with its rulers on, over a 300 ppi document `height` pixels tall.
fn harness(height: u32) -> AppHarness {
    harness_with(height, UiDensity::Compact, UiFontSize::Small)
}

fn harness_with(height: u32, density: UiDensity, size: UiFontSize) -> AppHarness {
    let mut session = photocraft_engine::Session::new();
    session.edit_prefs(|p| (p.interface.density, p.interface.ui_font_size) = (density, size));
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    app.run("file.new", json!({"width": 60, "height": height, "resolution": 300})).unwrap();
    app.sync_views();
    app.ui.extras.rulers = true;
    let mut h = egui_kittest::Harness::builder().with_context(app.ctx().clone()).with_size(vec2(500.0, 700.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            egui::CentralPanel::default().show(ui, |ui| testing::document_area(app, ui));
        },
        app,
    );
    crate::theme::set_ui_font_size(&h.ctx, size);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

/// Shows the document's row `y` in the middle of the view at `zoom`.
fn show(h: &mut AppHarness, y: f32, zoom: f32) {
    let v = &mut h.state_mut().ui.views[0];
    (v.zoom, v.center) = (zoom, [30.0, y]);
    v.clear_pending();
    h.run_steps(2);
}

/// Checks the left ruler at every zoom, around the document's middle, near its end and scrolled past it.
fn assert_every_zoom_labelled(h: &mut AppHarness, height: u32, case: &str) {
    for zoom in ZOOMS {
        for y in [height as f32 / 2.0, height as f32 - 250.0 / zoom, height as f32 + 200.0 / zoom] {
            show(h, y, zoom);
            assert_labelled(h, &format!("{height} px at {zoom} around {y}, {case}"));
        }
    }
}

fn collect(shape: &Shape, out: &mut Vec<(egui::Rect, String)>) {
    match shape {
        Shape::Text(text) => out.push((text.visual_bounding_rect(), text.galley.text().to_owned())),
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, out)),
        Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| collect(&clipped.shape, out)),
        _ => {}
    }
}

/// The characters painted down the left ruler, top to bottom, each with the box of its ink.
fn left_characters(h: &AppHarness) -> Vec<(egui::Rect, String)> {
    let canvas = testing::view(h.state()).expect("the canvas showed").rect;
    let mut texts = Vec::new();
    h.output().shapes.iter().for_each(|clipped| collect(&clipped.shape, &mut texts));
    texts.retain(|(rect, _)| rect.right() <= canvas.left() && rect.top() >= canvas.top());
    texts.sort_by(|a, b| a.0.top().total_cmp(&b.0.top()));
    texts
}

/// Checks that no digit is painted over the next one; `EDGES` is what the soft edges of two painted glyphs may share.
fn assert_digits_apart(number: &[&(egui::Rect, String)], case: &str) {
    const EDGES: f32 = 1.0;
    let digits = |pair: &[&(egui::Rect, String)]| pair.iter().all(|(_, text)| text.chars().all(|ch| ch.is_ascii_digit()));
    for pair in number.windows(2).filter(|pair| digits(pair)) {
        let over = pair[0].0.bottom() - pair[1].0.top();
        assert!(over <= EDGES, "{case}: {} covers {over} points of {}", pair[0].1, pair[1].1);
    }
}

/// The view the rulers are given: it still counts their strips, which start at the panel's margin.
fn view_with_strips(h: &AppHarness) -> CanvasView {
    let mut view = testing::view(h.state()).unwrap();
    let strip = view.rect.left() - f32::from(egui::Frame::central_panel(&h.ctx.global_style()).inner_margin.left);
    view.rect.min -= vec2(strip, strip);
    view
}

/// Checks that each labelled tick in view, also past the document's end, has its whole number written below it.
fn assert_labelled(h: &AppHarness, case: &str) {
    let view = testing::view(h.state()).unwrap();
    let units = rulers::texts_in(h.state(), 0, Some(&view_with_strips(h))).unwrap().1.units;
    let step = units.step(view.zoom, LABEL_STEP_MIN).0;
    let apart = (step / units.per_doc) as f32 * view.zoom as f32;
    let (canvas, zero) = (view.rect, h.state().session.active().unwrap().doc.ruler_origin[1]);
    let painted = left_characters(h);
    // The ticks above the zero point are written with their distance from it, as the ones below.
    let above = ((testing::to_screen(h.state(), [0.0, zero]).y - canvas.top()) / apart).max(0.0).ceil() as i64 + 1;
    let ticks = (-above..).map(|index| index as f64 * step).map(|value| (value, testing::to_screen(h.state(), [0.0, zero + value / units.per_doc]).y));
    let in_view = ticks.skip_while(|(_, at)| *at < canvas.top()).take_while(|(_, at)| at + apart <= canvas.bottom());
    let mut checked = 0;
    for (value, at) in in_view {
        let number: Vec<_> = painted.iter().filter(|(rect, _)| (at..at + apart).contains(&rect.top())).collect();
        assert_digits_apart(&number, case);
        let written: String = number.iter().map(|(_, text)| text.as_str()).collect();
        assert_eq!(
            written.replace(',', "."), // the system's region may write a decimal comma
            format!("{:.*}", *units.label_decimals(step).end(), value.abs()),
            "{case}: labelled every {step}, {apart} points apart, painted {painted:?}"
        );
        checked += 1;
    }
    assert!(checked > 0 || apart > canvas.height() / 2.0, "{case}: no labelled tick in view");
}

#[test]
fn the_left_ruler_writes_every_number_in_every_unit() {
    for height in [900, 4000, 12_000] {
        let mut h = harness(height);
        for unit in [Unit::Pixels, Unit::Inches, Unit::Centimeters, Unit::Millimeters, Unit::Points, Unit::Picas, Unit::Percent] {
            h.state_mut().run("prefs.set", json!({"path": "unitsAndRulers.rulers", "value": unit})).unwrap();
            assert_every_zoom_labelled(&mut h, height, &format!("{unit:?}"));
        }
    }
}

#[test]
fn the_left_ruler_writes_every_number_at_every_text_size_and_density() {
    for density in [UiDensity::Compact, UiDensity::Comfortable] {
        for size in [UiFontSize::Tiny, UiFontSize::Small, UiFontSize::Medium, UiFontSize::Large] {
            for height in [900, 4000] {
                let mut h = harness_with(height, density, size);
                assert_every_zoom_labelled(&mut h, height, &format!("{density:?} {size:?}"));
            }
        }
    }
}

/// The numbers count from the zero point, so moving it can add a character to them.
#[test]
fn the_left_ruler_writes_every_number_from_a_moved_zero_point() {
    let mut h = harness(900);
    h.state_mut().run("view.setRulerOrigin", json!({"x": 0, "y": -500})).unwrap();
    assert_every_zoom_labelled(&mut h, 900, "zero point 500 px above");
}

/// The numbers above the zero point are distances too, written without a minus sign.
#[test]
fn the_left_ruler_writes_every_number_above_the_zero_point() {
    let mut h = harness(4000);
    h.state_mut().run("view.setRulerOrigin", json!({"x": 0, "y": 3000})).unwrap();
    assert_every_zoom_labelled(&mut h, 4000, "zero point 3000 px down");
}

/// Numbers that already fit keep the top ruler's step.
#[test]
fn the_left_ruler_steps_as_the_top_one_where_its_numbers_fit() {
    for (height, zoom, step) in
        [(900, 1.0, 50.0), (900, 2.0, 20.0), (900, 4.0, 10.0), (4000, 0.1, 500.0), (4000, 0.5, 100.0), (4000, 1.0, 50.0), (12_000, 1.0, 50.0)]
    {
        let h = harness(height);
        let (top, left) = rulers::texts(h.state(), 0).unwrap();
        assert_eq!(top.units.step(zoom, LABEL_STEP_MIN).0, step, "{height} px at {zoom}");
        assert_eq!(left.units.step(zoom, LABEL_STEP_MIN).0, step, "{height} px at {zoom}");
    }
}
