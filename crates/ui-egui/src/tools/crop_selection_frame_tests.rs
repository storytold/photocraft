//! #27222: the Crop tool on a document with a selection frames exactly that selection, whatever ratio or size is
//! stored, and Escape steps back from the edited frame to the selection's and from there to the whole canvas.

use craft::behavior::geometry::CropBox;
use craft::behavior::kurbo::Rect;
use craft::draw::ui::crop::{CropLength, CropRatio, CropSettings};
use craft::ui::runtime::env::UnitKind;
use egui::{Key, Modifiers};
use photocraft_doc::{Color, ColorMode, Document, SampleType, Size};
use serde_json::json;

use crate::canvas::document_display::{CanvasHost, ants_shown};
use crate::canvas::testing::{frame, key, move_to, press, release};
use crate::state::Tool;
use crate::{PhotocraftApp, crop_ui};

const NONE: Modifiers = Modifiers::NONE;
const SELECTION: Rect = Rect::new(100.0, 100.0, 400.0, 300.0);
const CANVAS: Rect = Rect::new(0.0, 0.0, 800.0, 500.0);

fn square(crop: &mut CropSettings) {
    crop.ratio = CropRatio::sides(1.0, 1.0);
}

fn four_by_five(crop: &mut CropSettings) {
    crop.ratio = CropRatio::Size;
    crop.size.width = Some(CropLength::new(4.0, UnitKind::Inches));
    crop.size.height = Some(CropLength::new(5.0, UnitKind::Inches));
    crop.size.resolution = "300".into();
}

/// An 800 × 500 document at 72 ppi with `store`'s options stored, then the Crop tool picked; `selected` selects
/// 300 × 200 first.
fn app(selected: bool, store: fn(&mut CropSettings)) -> Box<PhotocraftApp> {
    let doc = Document::with_background("crop", Size::new(800, 500), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let mut session = photocraft_engine::Session::new();
    session.add_document(doc, None);
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    app.sync_views();
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    store(&mut app.ui.tool_options.crop);
    if selected {
        app.run("select.rect", json!({"x": 100, "y": 100, "width": 300, "height": 200})).unwrap();
    }
    app.ui.tool = Tool::Crop;
    frame(&mut app);
    frame(&mut app);
    app
}

fn shown(app: &PhotocraftApp) -> Rect {
    crop_ui::frame(app).expect("a frame").rect
}

/// The preset list shows Selection.
fn shows_selection(app: &PhotocraftApp) -> bool {
    app.canvas_tools.crop.tool.shows_selection_entry(&app.ui.tool_options.crop)
}

/// The document's size, its resolution and its history steps.
fn state(app: &PhotocraftApp) -> (Size, f32, usize) {
    let st = app.session.active().unwrap();
    (st.doc.size, st.doc.resolution_dpi, st.history.entries().len())
}

fn selected(app: &PhotocraftApp) -> bool {
    app.session.active().unwrap().doc.selection.is_some()
}

/// The selection's marching ants show on the canvas.
fn ants(app: &PhotocraftApp) -> bool {
    ants_shown(app, CanvasHost::primary(app, app.session.active_index().unwrap())).is_some()
}

/// Drags the frame's right edge out by `by` px.
fn drag_right_edge(app: &mut PhotocraftApp, by: f64) {
    let rect = shown(app);
    let from = [rect.x1, rect.center().y];
    press(app, from, NONE);
    move_to(app, [from[0] + by / 2.0, from[1]], NONE);
    move_to(app, [from[0] + by, from[1]], NONE);
    release(app, [from[0] + by, from[1]], NONE);
    frame(app);
}

#[test]
fn enter_crops_to_the_selection_whatever_ratio_or_size_is_stored() {
    for store in [square as fn(&mut CropSettings), four_by_five] {
        let mut app = app(true, store);
        assert_eq!(shown(&app), SELECTION);
        assert!(shows_selection(&app));
        key(&mut app, Key::Enter, NONE);
        let (size, resolution, _) = state(&app);
        assert_eq!((size, resolution), (Size::new(300, 200), 72.0), "not fitted and not resampled");
    }
}

#[test]
fn the_image_menus_crop_is_not_resampled_either() {
    let mut app = app(true, four_by_five);
    assert!(crop_ui::apply(&mut app));
    let (size, resolution, _) = state(&app);
    assert_eq!((size, resolution), (Size::new(300, 200), 72.0));
}

#[test]
fn the_first_edit_of_the_selections_frame_is_free_and_clears_the_stored_value() {
    for store in [square as fn(&mut CropSettings), four_by_five] {
        let mut app = app(true, store);
        drag_right_edge(&mut app, 30.0);
        let edited = shown(&app);
        assert!(edited.width() > SELECTION.width() + 1.0 && (edited.height() - SELECTION.height()).abs() < 1e-6, "{edited:?}");
        let crop = &app.ui.tool_options.crop;
        assert!(!matches!(crop.ratio, CropRatio::Sides { .. }) && crop.size.width.is_none() && crop.size.height.is_none(), "{crop:?}");
    }
}

#[test]
fn escape_on_the_untouched_frame_keeps_the_selection_and_frames_the_canvas() {
    // A stored ratio, which the selection's frame ignored, shapes the canvas's frame again.
    let fitted = Rect::new(150.0, 0.0, 650.0, 500.0);
    for (store, canvas) in [((|_| {}) as fn(&mut CropSettings), CANVAS), (square, fitted)] {
        let mut app = app(true, store);
        let before = state(&app);
        assert!(!ants(&app), "the frame's own outline stands for the selection");
        key(&mut app, Key::Escape, NONE);
        frame(&mut app);
        assert!(selected(&app) && ants(&app), "the selection stays, and shows again");
        assert_eq!(shown(&app), canvas);
        assert!(!shows_selection(&app) && !crop_ui::pending(&app));
        key(&mut app, Key::Enter, NONE);
        assert_eq!(state(&app), before, "no history step, and Enter no longer crops to the selection");
    }
}

#[test]
fn escape_after_an_edit_goes_back_to_the_selections_frame() {
    let mut app = app(true, square);
    let before = state(&app);
    drag_right_edge(&mut app, 30.0);
    assert!(crop_ui::pending(&app) && !ants(&app));
    key(&mut app, Key::Escape, NONE);
    frame(&mut app);
    assert_eq!(crop_ui::frame(&app), Some(CropBox::upright(SELECTION)));
    assert!(shows_selection(&app) && selected(&app));
    assert_eq!(state(&app), before);
}

#[test]
fn only_the_canvas_with_the_frame_hides_the_ants() {
    let mut app = app(true, |_| {});
    let idx = app.session.active_index().unwrap();
    assert!(!ants(&app));
    let window = CanvasHost { window: Some(7), ..CanvasHost::main(idx) };
    assert!(ants_shown(&app, window).is_some(), "another window of the document shows no frame");
    let view = CanvasHost { view: 1, ..CanvasHost::main(idx) };
    assert!(ants_shown(&app, view).is_some(), "nor does its other view beside the frame's");
    // The first look at another document comes before the tool has dropped this one's frame.
    let doc = Document::with_background("other", Size::new(800, 500), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    app.session.add_document(doc, None);
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 50, "height": 50})).unwrap();
    assert!(ants(&app), "the frame is the first document's");
}

#[test]
fn without_a_selection_the_stored_ratio_shapes_the_frame() {
    let app = app(false, square);
    let rect = shown(&app);
    assert!((rect.width() - rect.height()).abs() < 1e-6, "{rect:?}");
    assert!(matches!(app.ui.tool_options.crop.ratio, CropRatio::Sides { .. }));
}
