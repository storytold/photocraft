//! Brush Settings opens wide enough for its captions, fields and tips, and its Spacing field shows at every width the
//! panel can have (#27443).

use craft::behavior::dock::{Action, DockPlacement};
use egui::accesskit::Role;
use egui::{Rect, Shape};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use photocraft_engine::prefs::{UiDensity, UiFontSize};
use serde_json::json;

use super::super::brush_sections::ROW_CAPTIONS;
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

/// The interface sizes the panel is measured at.
const LOOKS: [(UiDensity, UiFontSize); 4] = [
    (UiDensity::Compact, UiFontSize::Small),
    (UiDensity::Compact, UiFontSize::Large),
    (UiDensity::Comfortable, UiFontSize::Small),
    (UiDensity::Comfortable, UiFontSize::Large),
];

/// The app at its default workspace, density and font size with a document.
fn app() -> App {
    app_at(LOOKS[0])
}

/// The app at a density and font size saved before it starts, in a window tall enough for the longest page.
fn app_at((density, size): (UiDensity, UiFontSize)) -> App {
    let ctx = egui::Context::default();
    let mut session = photocraft_engine::Session::new();
    session.edit_prefs(|p| {
        p.interface.ui_font_size = size;
        p.interface.density = density;
    });
    session.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
    crate::theme::set_ui_font_size(&ctx, size);
    PhotocraftApp::setup_context(&ctx, Default::default());
    let app = PhotocraftApp::with_context(ctx.clone(), session, crate::Services::default());
    let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(1440.0, 2200.0)).with_max_steps(64).build_eframe(move |_cc| app);
    h.run_steps(6);
    h
}

/// Opens Brush Settings as F5 does, in the flyout of its icon column, `height` tall.
fn open_flyout(h: &mut App, height: f32) {
    show_panel(h.state_mut(), PANEL, None).unwrap();
    apply(h.state_mut(), vec![Action::resize_flyout_height(PANEL.to_owned(), Some(height))]).unwrap();
    h.run_steps(6);
}

fn show_page(h: &mut App, page: usize) {
    h.state_mut().ui.brush_section = page;
    h.run_steps(4);
}

/// A text painted this frame.
struct Painted {
    /// The whole string, also of a text cut short.
    text: String,
    rect: Rect,
    clip: Rect,
    /// The text is cut short with an ellipsis.
    elided: bool,
}

/// Every text painted this frame.
fn painted(h: &App) -> Vec<Painted> {
    fn collect(shape: &Shape, clip: Rect, out: &mut Vec<Painted>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, clip, out)),
            Shape::PaintChunk(shapes) => shapes.iter().for_each(|shape| collect(&shape.shape, clip.intersect(shape.clip_rect), out)),
            Shape::Text(text) => {
                out.push(Painted { text: text.galley.text().to_owned(), rect: text.visual_bounding_rect(), clip, elided: text.galley.elided });
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    h.output().shapes.iter().for_each(|shape| collect(&shape.shape, shape.clip_rect, &mut out));
    out
}

/// The panel's page, right of the section list: from the list's right edge to the panel's, below the panel's top.
fn page_rect(h: &App) -> Rect {
    let panel = probe::group_rect(h, PANEL).expect("the panel shows");
    let list = h.get_by_label("Lock: Protect Texture").rect();
    let strip = h.get_by_label("Create new brush from these settings").rect();
    Rect::from_x_y_ranges(list.right()..=strip.right() + 1.0, panel.top()..=strip.top())
}

/// Asserts that the page shows every one of its captions and number fields in full.
fn assert_page_shows(h: &App, page: usize, context: &str) {
    let room = page_rect(h);
    let texts = painted(h);
    for caption in PAGES[page] {
        // A glyph's painted rect is rounded out to whole pixels.
        let whole =
            |shown: &Painted| shown.text == *caption && !shown.elided && shown.clip.expand(1.0).contains_rect(shown.rect) && room.contains_rect(shown.rect);
        assert!(texts.iter().any(whole), "{context}, page {page}: {caption} is not shown in full in {room:?}");
    }
    for caption in PAGES[page].iter().filter(|caption| ROW_CAPTIONS.contains(caption)) {
        let name = caption.trim_end_matches(':');
        let fields: Vec<Rect> = h
            .query_all_by_role(Role::SpinButton)
            .filter(|node| node.accesskit_node().label().is_some_and(|label| label.trim_end_matches(':') == name))
            .map(|node| node.rect())
            .collect();
        assert!(fields.iter().any(|field| room.contains_rect(*field)), "{context}, page {page}: the {caption} field is not inside {room:?}: {fields:?}");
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
    for look in LOOKS {
        let mut h = app_at(look);
        open_flyout(&mut h, 2000.0);
        for page in 0..PAGES.len() {
            show_page(&mut h, page);
            assert_page_shows(&h, page, &format!("{look:?}"));
        }
    }
}

/// A page taller than the panel has a scroll bar beside its rows, which still show whole captions.
#[test]
fn a_page_that_scrolls_cuts_no_caption_at_the_opening_width() {
    for look in LOOKS {
        let mut h = app_at(look);
        // The page's sides, read while the panel is tall: a short one scrolls the section list.
        open_flyout(&mut h, 2000.0);
        let sides = page_rect(&h).x_range();
        apply(h.state_mut(), vec![Action::resize_flyout_height(PANEL.to_owned(), Some(260.0))]).unwrap();
        for (page, expected) in PAGES.iter().enumerate() {
            show_page(&mut h, page);
            let captions: Vec<Painted> =
                painted(&h).into_iter().filter(|shown| expected.contains(&shown.text.as_str()) && sides.contains(shown.rect.left())).collect();
            assert!(!captions.is_empty(), "{look:?}, page {page}: no captions");
            for shown in captions {
                assert!(!shown.elided, "{look:?}, page {page}: {} is cut short", shown.text);
            }
        }
    }
}

#[test]
fn at_least_five_tips_fit_in_a_row_at_the_opening_width() {
    let mut h = app();
    open_flyout(&mut h, 2000.0);
    show_page(&mut h, 0);
    let room = page_rect(&h);
    // A tip shows its size number; its accessible name is the preset's name and size (#28353).
    let is_tip = |label: &str| label.contains(", ") && label.ends_with(" px");
    let tips: Vec<(String, Rect)> = h
        .query_all_by(|node| node.label().is_some_and(|label| is_tip(&label)))
        .map(|node| (node.accesskit_node().label().unwrap_or_default(), node.rect()))
        .filter(|(_, rect)| room.contains_rect(*rect))
        .collect();
    let texts = painted(&h);
    for (name, tip) in &tips {
        let size = name.trim_end_matches(" px").rsplit(' ').next().unwrap_or_default();
        let shown: Vec<&str> = texts.iter().filter(|text| tip.contains(text.rect.center())).map(|text| text.text.as_str()).collect();
        assert_eq!(shown, [size], "{name} shows its size number alone");
    }
    let first = tips.iter().map(|(_, rect)| rect.center().y).reduce(f32::min).expect("the tip grid shows");
    let row = tips.iter().filter(|(_, rect)| (rect.center().y - first).abs() < 4.0).count();
    assert!(row >= 5, "{row} tips in the first row: {tips:?}");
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

    // Large text and the Comfortable density raise the least width of Brush Settings over the column's, which the
    // other panels do not take on, with Brush Settings closed and after it has been shown.
    for look in &LOOKS[1..] {
        let mut h = app_at(*look);
        assert_eq!(width(&mut h, "brushes"), before, "{look:?}: the Brushes flyout with Brush Settings closed");
        assert!(width(&mut h, PANEL) > before, "{look:?}: Brush Settings opens wider than its column");
        assert_eq!(width(&mut h, "brushes"), before, "{look:?}: the Brushes flyout with Brush Settings shown");
    }
}
