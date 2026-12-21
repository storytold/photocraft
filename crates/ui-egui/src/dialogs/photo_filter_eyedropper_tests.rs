//! While Image › Adjustments › Photo Filter is open, the Eyedropper is current and a click on the image picks the
//! previewed colour as the Foreground colour (#25862).

use egui::Modifiers;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::dialogs::canvas_input::shown_tool;
use crate::state::Tool;
use craft::ui::dialog::DialogId;

const COMMAND: &str = "image.adjustments.photoFilter";

/// 40 × 20, one pixel layer of (200, 50, 50); Foreground black, the Brush selected.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 40, "height": 20})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#c83232"})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#000000"})).unwrap();
    crate::tool_memory::select(&mut app, Tool::Brush);
    app
}

/// Opens Photo Filter with a custom green at 25 % and Preserve Luminosity off.
fn open(app: &mut PhotocraftApp) -> DialogId {
    let params = json!({"color": "#00ff00", "density": 25, "preserveLuminosity": false});
    crate::dialogs::adjust_dialog::open_with_params(app, COMMAND, &params).expect("Photo Filter opens")
}

fn foreground(app: &PhotocraftApp) -> [f32; 3] {
    let [r, g, b, _] = app.session.tools.foreground;
    [r, g, b]
}

fn pixel(app: &PhotocraftApp, x: i32, y: i32) -> [f32; 3] {
    let st = app.session.active().unwrap();
    let [r, g, b, _] = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y);
    [r, g, b]
}

fn near(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1.5 / 255.0)
}

fn dialog_color(app: &PhotocraftApp) -> Value {
    crate::dialogs::adjust_dialog::open_params(app).expect("the dialog is open")["color"].clone()
}

fn click(app: &mut PhotocraftApp, at: [f64; 2], mods: Modifiers) {
    testing::clear_of_dialogs(app, at);
    testing::click(app, at, mods);
}

/// The Eyedropper shows as current; a click picks the previewed (filtered) colour, not the stored one, as the
/// Foreground colour. The dialog stays open with its own colour, and nothing is added to the history.
#[test]
fn a_click_picks_the_previewed_colour_as_the_foreground() {
    let mut app = app();
    let before = pixel(&app, 5, 5);
    let id = open(&mut app);
    assert_eq!(shown_tool(&app), Tool::Eyedropper, "the Eyedropper shows as current while Photo Filter is open");
    let revision = app.session.active().unwrap().revision;
    let color = dialog_color(&app);

    click(&mut app, [5.5, 5.5], Modifiers::NONE);
    let picked = foreground(&app);
    assert!(!near(picked, [0.0; 3]), "the click picks a colour: {picked:?}");
    assert!(!near(picked, before), "the pick is the previewed colour, not the stored one: {picked:?} vs {before:?}");
    // The reference's measured pick for this pixel and filter.
    let measured = [183.0, 63.0, 40.0].map(|v: f32| v / 255.0);
    assert!(picked.iter().zip(measured).all(|(a, b)| (a - b).abs() <= 1.0 / 255.0 + 1e-4), "the measured colour: {picked:?}");
    assert_eq!(app.framework.dialogs.stack().top(), Some(id), "the dialog stays open");
    assert_eq!(dialog_color(&app), color, "the filter's own colour is unchanged");
    assert_eq!(app.session.active().unwrap().revision, revision, "the click edits nothing");

    // OK applies the same filter: the picked colour is what the image now holds.
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    let applied = pixel(&app, 5, 5);
    assert!(near(picked, applied), "the pick matches the filtered pixel: {picked:?} vs {applied:?}");
    assert_eq!(shown_tool(&app), Tool::Brush, "after OK the Brush shows again");
}

/// Cancel shows the previously selected tool again.
#[test]
fn cancel_shows_the_previous_tool_again() {
    let mut app = app();
    let id = open(&mut app);
    click(&mut app, [30.5, 10.5], Modifiers::NONE);
    assert!(!near(foreground(&app), [0.0; 3]), "the click picks a colour");
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    assert_eq!(shown_tool(&app), Tool::Brush, "after Cancel the Brush shows again");
}

/// Levels keeps today's behaviour: nothing is armed without one of its own eyedroppers, and the selected tool shows.
#[test]
fn levels_arms_no_pick_of_its_own() {
    let mut app = app();
    let id = crate::dialogs::adjust_dialog::open(&mut app, "image.adjustments.levels").unwrap();
    assert_eq!(crate::dialogs::canvas_input::armed(&app), None, "Levels arms nothing without its eyedroppers");
    assert_eq!(shown_tool(&app), Tool::Brush);
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
}

/// The (200, 50, 50) pixel of the layer under a click at (5, 5), as the preview shows it.
fn measured() -> [f32; 3] {
    [183.0, 63.0, 40.0].map(|v: f32| v / 255.0)
}

fn is_measured(picked: [f32; 3]) -> bool {
    picked.iter().zip(measured()).all(|(a, b)| (a - b).abs() <= 1.0 / 255.0 + 1e-4)
}

/// CodeRabbit: where the layer path can't preview (here a Blend If layer), the canvas shows the filter run on a copy
/// of the document, and the click picks that colour rather than the stored one.
#[test]
fn a_click_picks_the_cpu_preview_where_the_layer_path_cannot_preview() {
    let mut app = app();
    {
        let st = app.session.active_mut().unwrap();
        let id = st.active_layer.unwrap();
        let doc = std::sync::Arc::make_mut(st.doc_mut());
        let mut ranges = [photocraft_doc::BlendRange::FULL; 2];
        ranges[0].black = [10, 10];
        doc.layer_mut(id).unwrap().blend_if.ranges =
            vec![ranges, [photocraft_doc::BlendRange::FULL; 2], [photocraft_doc::BlendRange::FULL; 2], [photocraft_doc::BlendRange::FULL; 2]];
    }
    open(&mut app);
    let ctx = app.ctx().clone();
    crate::canvas::ensure_filter_preview(&mut app, 0, &ctx);
    assert!(crate::adjust_preview::display_doc(&mut app, 0).is_none(), "Blend If keeps the temporary layer from previewing");
    assert!(app.filter_preview.as_ref().is_some_and(|p| p.result.is_some()), "the canvas shows the CPU preview");
    click(&mut app, [5.5, 5.5], Modifiers::NONE);
    let picked = foreground(&app);
    assert!(is_measured(picked), "the CPU preview's colour, not the stored (200, 50, 50): {picked:?}");
}

/// CodeRabbit: with Current Layer sampled, an unclipped pixel layer's previewed adjustment is part of the layer.
#[test]
fn a_current_layer_pick_includes_the_previewed_adjustment() {
    let mut app = app();
    app.ui.tool_options.eyedropper.source = craft::color_ui::ui::SampleSource::Current;
    open(&mut app);
    click(&mut app, [5.5, 5.5], Modifiers::NONE);
    let picked = foreground(&app);
    assert!(is_measured(picked), "Current Layer picks the previewed colour: {picked:?}");
}

/// CodeRabbit: with Current & Below sampled, the previewed adjustment above the layer is kept, as with Current Layer;
/// No Adjustments still leaves it out.
#[test]
fn a_current_and_below_pick_includes_the_previewed_adjustment() {
    let mut app = app();
    let stored = pixel(&app, 5, 5);
    app.ui.tool_options.eyedropper.source = craft::color_ui::ui::SampleSource::CurrentAndBelow;
    open(&mut app);
    click(&mut app, [5.5, 5.5], Modifiers::NONE);
    let picked = foreground(&app);
    assert!(is_measured(picked), "Current & Below picks the previewed colour: {picked:?}");
    app.ui.tool_options.eyedropper.source = craft::color_ui::ui::SampleSource::CurrentAndBelowNoAdjustments;
    click(&mut app, [5.5, 5.5], Modifiers::NONE);
    let kept = foreground(&app);
    assert!(near(kept, stored), "No Adjustments keeps the stored colour {stored:?}, not {kept:?}");
}

/// CodeRabbit: where the filter is baked into a CPU preview (here a Blend If layer), No Adjustments reads the stored
/// document, as it does on the layer path; the sources that include the filter still read the preview.
#[test]
fn a_no_adjustments_pick_ignores_the_cpu_preview() {
    let mut app = app();
    {
        let st = app.session.active_mut().unwrap();
        let id = st.active_layer.unwrap();
        let doc = std::sync::Arc::make_mut(st.doc_mut());
        let mut ranges = [photocraft_doc::BlendRange::FULL; 2];
        ranges[0].black = [10, 10];
        doc.layer_mut(id).unwrap().blend_if.ranges =
            vec![ranges, [photocraft_doc::BlendRange::FULL; 2], [photocraft_doc::BlendRange::FULL; 2], [photocraft_doc::BlendRange::FULL; 2]];
    }
    let stored = pixel(&app, 5, 5);
    open(&mut app);
    let ctx = app.ctx().clone();
    crate::canvas::ensure_filter_preview(&mut app, 0, &ctx);
    assert!(app.filter_preview.as_ref().is_some_and(|p| p.result.is_some()), "the canvas shows the CPU preview");
    for source in [craft::color_ui::ui::SampleSource::CurrentAndBelowNoAdjustments, craft::color_ui::ui::SampleSource::AllNoAdjustments] {
        app.ui.tool_options.eyedropper.source = source;
        click(&mut app, [5.5, 5.5], Modifiers::NONE);
        let kept = foreground(&app);
        assert!(near(kept, stored), "No Adjustments reads the stored colour {stored:?}, not {kept:?}");
    }
    app.ui.tool_options.eyedropper.source = craft::color_ui::ui::SampleSource::CurrentAndBelow;
    click(&mut app, [5.5, 5.5], Modifiers::NONE);
    assert!(is_measured(foreground(&app)), "Current & Below still picks the CPU preview");
}

/// CodeRabbit: a sample's box in a reduced CPU preview is mapped per axis (the preview is ceil(W / k) by ceil(H / k)),
/// so a click at the bottom of an odd-width document stays inside the preview, and the box keeps its footprint.
#[test]
fn a_sample_box_maps_into_a_reduced_preview_per_axis() {
    use photocraft_doc::Size;
    use photocraft_geom::Rect;
    let (document, preview) = (Size::new(3001, 2000), Size::new(1501, 1000));
    // The bottom row of the document: the pixel at y = 1999 is row 999 of the preview, not row 1000.
    let bottom = super::preview_rect(Rect::new(10, 1999, 11, 2000), document, preview);
    assert_eq!((bottom.y0, bottom.y1), (999, 1000), "{bottom:?}");
    // An Average box keeps every pixel it touches, and a one-pixel Point Sample stays one pixel wide at least.
    let average = super::preview_rect(Rect::new(9, 9, 12, 12), document, preview);
    // x: 9..12 is 4.5..6.002 of the 1501 wide preview (a sliver into pixel 6); y: 9..12 is exactly 4.5..6 of 1000.
    assert_eq!((average.x0, average.y0, average.x1, average.y1), (4, 4, 7, 6));
    let point = super::preview_rect(Rect::new(3000, 0, 3001, 1), document, preview);
    assert_eq!((point.x0, point.x1), (1500, 1501), "{point:?}");
    // A preview at the document's own size maps every box to itself.
    let same = super::preview_rect(Rect::new(3, 4, 6, 8), document, document);
    assert_eq!((same.x0, same.y0, same.x1, same.y1), (3, 4, 6, 8));
}

/// CodeRabbit: a Point Sample press maps to the one pixel under it in a reduced preview, not to a box of two columns.
#[test]
fn a_point_sample_maps_to_one_preview_pixel_per_axis() {
    use photocraft_doc::Size;
    let (document, preview) = (Size::new(3001, 2000), Size::new(1501, 1000));
    let [x, y] = super::preview_point([1.5, 0.5], document, preview);
    assert_eq!((x.floor() as i32, y.floor() as i32), (0, 0), "the press lands on preview column 0: {x} {y}");
    let [x, y] = super::preview_point([3000.5, 1999.5], document, preview);
    assert_eq!((x.floor() as i32, y.floor() as i32), (1500, 999), "the last pixel stays inside the preview: {x} {y}");
}
