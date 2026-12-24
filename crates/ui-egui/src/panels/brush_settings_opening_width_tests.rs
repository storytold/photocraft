//! Brush Settings opens wide enough for its captions, fields and tips, and its Spacing field shows at every width the
//! panel can have (#27443).

use craft::behavior::dock::{Action, DockPlacement};
use egui::accesskit::Role;
use egui::{Rect, Shape};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::json;

use super::{PhotocraftApp, apply, probe, show_panel};

const PANEL: &str = "brushSettings";

/// The captions each page shows, by the page's place in the section list.
const PAGES: [&[&str]; 8] = [
    &["Size", "Flip X", "Flip Y", "Angle:", "Roundness:", "Hardness", "Spacing"],
    &[
        "Size Jitter",
        "Minimum Diameter",
        "Tilt Scale",
        "Angle Jitter",
        "Roundness Jitter",
        "Minimum Roundness",
        "Flip X Jitter",
        "Flip Y Jitter",
        "Brush Projection",
    ],
    &["Scatter", "Both Axes", "Count", "Count Jitter"],
    &["Pattern", "Invert", "Scale", "Brightness", "Contrast", "Texture Each Tip", "Mode:", "Depth", "Minimum Depth", "Depth Jitter"],
    &["Mode:", "Flip", "Size", "Spacing", "Scatter", "Both Axes", "Count"],
    &["Apply Per Tip", "Foreground/Background Jitter", "Hue Jitter", "Saturation Jitter", "Brightness Jitter", "Purity"],
    &["Opacity Jitter", "Minimum", "Flow Jitter", "Wetness Jitter", "Mix Jitter", "Wet", "Load", "Mix", "Flow", "Sample All Layers"],
    &["Tilt X", "Override Tilt X", "Tilt Y", "Override Tilt Y", "Rotation", "Override Rotation", "Pressure", "Override Pressure"],
];

type App = Harness<'static, Box<PhotocraftApp>>;

/// The app at its default workspace with a document, in a window tall enough for the longest page.
fn app() -> App {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
    let app = PhotocraftApp::new(s, crate::Services::default());
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(1440.0, 1600.0)).with_max_steps(64).build_eframe(move |_cc| app);
    h.run_steps(6);
    h
}

/// Opens Brush Settings as F5 does, in the flyout of its icon column, as tall as the window allows.
fn open_flyout(h: &mut App) {
    show_panel(h.state_mut(), PANEL, None).unwrap();
    apply(h.state_mut(), vec![Action::resize_flyout_height(PANEL.to_owned(), Some(1500.0))]).unwrap();
    h.run_steps(6);
}

fn show_page(h: &mut App, page: usize) {
    h.state_mut().ui.brush_section = page;
    h.run_steps(4);
}

/// Every text painted this frame: its string, its rect and the rect it is clipped to.
fn painted(h: &App) -> Vec<(String, Rect, Rect)> {
    fn collect(shape: &Shape, clip: Rect, out: &mut Vec<(String, Rect, Rect)>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, clip, out)),
            Shape::PaintChunk(shapes) => shapes.iter().for_each(|shape| collect(&shape.shape, clip.intersect(shape.clip_rect), out)),
            Shape::Text(text) => out.push((text.galley.text().to_owned(), text.visual_bounding_rect(), clip)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    h.output().shapes.iter().for_each(|shape| collect(&shape.shape, shape.clip_rect, &mut out));
    out
}

/// The panel's page, right of the section list: from the list's right edge to the panel's.
fn page_rect(h: &App) -> Rect {
    let list = h.get_by_label("Lock: Protect Texture").rect();
    let strip = h.get_by_label("Create new brush from these settings").rect();
    Rect::from_x_y_ranges(list.right()..=strip.right() + 1.0, 0.0..=strip.top())
}

/// Asserts that the page shows every one of its captions and number fields in full.
fn assert_page_shows(h: &App, page: usize, context: &str) {
    let room = page_rect(h);
    let texts = painted(h);
    for caption in PAGES[page] {
        // A glyph's painted rect is rounded out to whole pixels.
        let whole = |(text, rect, clip): &(String, Rect, Rect)| text == caption && clip.expand(1.0).contains_rect(*rect) && room.contains_rect(*rect);
        assert!(texts.iter().any(whole), "{context}, page {page}: {caption} is not shown in full in {room:?}");
    }
    let fields: Vec<Rect> =
        h.query_all_by_role(Role::SpinButton).map(|node| node.rect()).filter(|rect| (room.left()..room.right()).contains(&rect.left())).collect();
    assert!(!fields.is_empty(), "{context}, page {page}: no number fields");
    for field in fields {
        assert!(room.x_range().contains(field.left()) && room.x_range().contains(field.right()), "{context}, page {page}: {field:?} leaves {room:?}");
    }
}

/// Asserts that the Spacing field of Brush Tip Shape is whole inside the page.
fn assert_spacing_shows(h: &App, context: &str) {
    let room = page_rect(h);
    let field = h.get_by_role_and_label(Role::SpinButton, "Spacing").rect();
    assert!(field.width() > 0.0 && field.left() >= room.left() && field.right() <= room.right(), "{context}: Spacing {field:?} leaves {room:?}");
}

#[test]
fn every_page_shows_its_captions_and_fields_at_the_opening_width() {
    let mut h = app();
    open_flyout(&mut h);
    for page in 0..PAGES.len() {
        show_page(&mut h, page);
        assert_page_shows(&h, page, "default font size");
    }
    let ctx = h.ctx.clone();
    h.state_mut().run("prefs.set", json!({"path": "interface.uiFontSize", "value": "large"})).unwrap();
    crate::theme::set_ui_font_size(&ctx, photocraft_engine::prefs::UiFontSize::Large);
    for page in 0..PAGES.len() {
        show_page(&mut h, page);
        assert_page_shows(&h, page, "large font size");
    }
}

#[test]
fn at_least_three_tips_fit_in_a_row_at_the_opening_width() {
    let mut h = app();
    open_flyout(&mut h);
    show_page(&mut h, 0);
    let room = page_rect(&h);
    let tips: Vec<Rect> =
        painted(&h).into_iter().filter(|(text, rect, _)| text.ends_with(" px") && room.contains_rect(*rect)).map(|(_, rect, _)| rect).collect();
    let first = tips.iter().map(|rect| rect.center().y).reduce(f32::min).expect("the tip grid shows");
    let row = tips.iter().filter(|rect| (rect.center().y - first).abs() < 4.0).count();
    assert!(row >= 3, "{row} tips in the first row: {tips:?}");
}

#[test]
fn the_spacing_field_shows_at_the_least_width() {
    let mut h = app();
    show_panel(h.state_mut(), PANEL, Some(true)).unwrap();
    apply(h.state_mut(), vec![Action::resize_flyout_width(PANEL.to_owned(), Some(1.0))]).unwrap();
    h.run_steps(6);
    show_page(&mut h, 0);
    assert_spacing_shows(&h, "the narrowest flyout");

    apply(h.state_mut(), vec![Action::move_beside(PANEL.to_owned(), "layers".to_owned(), DockPlacement::tab(None))]).unwrap();
    show_panel(h.state_mut(), PANEL, Some(true)).unwrap();
    apply(h.state_mut(), vec![Action::resize_column(PANEL.to_owned(), 1.0)]).unwrap();
    h.run_steps(6);
    assert_spacing_shows(&h, "the narrowest dock column");

    let ctx = h.ctx.clone();
    let float = json!({"panel": PANEL, "x": 120.0, "y": 80.0, "width": 60.0, "height": 1200.0});
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.float", float).unwrap();
    h.run_steps(6);
    assert_spacing_shows(&h, "the narrowest floating window");
}

/// Only Brush Settings asks for more width: the Brushes panel beside it keeps opening as wide as its column.
#[test]
fn the_brushes_flyout_keeps_its_column_width() {
    let width = |h: &mut App, panel: &str| {
        show_panel(h.state_mut(), panel, Some(true)).unwrap();
        h.run_steps(6);
        probe::group_rect(h, panel).expect("the flyout shows").width()
    };
    let mut h = app();
    let before = width(&mut h, "brushes");
    let settings = width(&mut h, PANEL);
    assert!(settings > before, "Brush Settings {settings} opens wider than Brushes {before}");
    assert_eq!(width(&mut h, "brushes"), before);
}
