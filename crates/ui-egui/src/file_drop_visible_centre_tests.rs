//! #30959: a file dropped on a zoomed-in canvas lands in the middle of the part on screen. Measured in the reference
//! application with a 200 x 150 image in an 800 x 600 document at 400 %.

use craft::ui::runtime::drag::OsFile;
use serde_json::json;

use super::tests::painted_pdf;
use super::{DropPlace, DropTo};
use crate::PhotocraftApp;
use crate::canvas::testing;

/// An 800 x 600 document whose view is centred on `center` at `zoom`, turned by `rotation`.
fn app_showing(zoom: f32, center: [f32; 2], rotation: f32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.ui.extras.rulers = false;
    testing::shown(&mut app);
    let view = &mut app.ui.views[0];
    (view.zoom, view.center, view.rotation) = (zoom, center, rotation);
    view.clear_pending();
    testing::shown(&mut app);
    app
}

/// Drops a 200 x 150 image on the canvas: the centre of the placed layer.
fn drop_image(app: &mut PhotocraftApp) -> [f64; 2] {
    let image = photocraft_codecs::Image::from_u8(200, 150, photocraft_codecs::ChannelLayout::Rgb, vec![128; 200 * 150 * 3]).unwrap();
    let mut file = OsFile::default();
    file.name = "image.png".into();
    file.bytes = Some(photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap().into());
    let ctx = app.ctx().clone();
    app.open_dropped(&ctx, vec![file], DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);
    placed_centre(app)
}

/// The centre of the layer placed last.
fn placed_centre(app: &PhotocraftApp) -> [f64; 2] {
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert!(matches!(layer.content, photocraft_doc::LayerContent::Smart(_)), "the file was placed");
    let b = photocraft_engine::transform_cmds::transform_bounds(&st.doc, layer);
    [f64::from(b.x0 + b.x1) / 2.0, f64::from(b.y0 + b.y1) / 2.0]
}

fn assert_near(at: [f64; 2], want: [f64; 2], case: &str) {
    assert!(at.iter().zip(want).all(|(a, w)| (a - w).abs() <= 1.0), "{case}: centred on {at:?}, not {want:?}");
}

fn middle_of_part_on_screen(app: &PhotocraftApp) -> [f64; 2] {
    let shown = testing::view(app).unwrap().visible();
    assert!(shown.x1 < 400.0 && shown.y1 < 300.0, "the document's centre is off screen: {shown:?}");
    [(shown.x0.max(0.0) + shown.x1) / 2.0, (shown.y0.max(0.0) + shown.y1) / 2.0]
}

const DOCUMENT_CENTRE: [f64; 2] = [400.0, 300.0];

#[test]
fn a_file_dropped_zoomed_in_lands_in_the_middle_of_the_part_on_screen() {
    let mut app = app_showing(4.0, [185.0, 115.0], 0.0);
    let middle = middle_of_part_on_screen(&app);
    assert_near(drop_image(&mut app), middle, "zoomed in");
}

/// A selected frame takes one image. The pages of a PDF dropped beside it in the browser, which gives the bytes only, don't
/// go into it.
#[test]
fn every_page_of_a_pdf_lands_there_while_a_frame_is_selected() {
    let mut app = app_showing(4.0, [185.0, 115.0], 0.0);
    let middle = middle_of_part_on_screen(&app);
    app.run("layer.new.frame", json!({"x": 700, "y": 500, "width": 50, "height": 50})).unwrap();
    let (ctx, doc) = (app.ctx().clone(), app.session.active().unwrap().doc.id);
    app.drop_places.push_back((doc, DropPlace::Bytes("two.pdf".into(), painted_pdf(&[(80, 60), (60, 80)]))));
    let layers = |app: &PhotocraftApp| app.session.active().unwrap().doc.layers.len();
    let before = layers(&app);
    for (added, page) in [(1, "the first page"), (2, "the second page")] {
        app.place_next_dropped(&ctx);
        assert!(app.ui.transform.is_some(), "{page} opens in Free Transform: {}", app.ui.status);
        assert_eq!(layers(&app), before + added, "{page} is a layer of its own");
        assert_near(placed_centre(&app), middle, page);
        crate::transform_tool::commit(&mut app);
    }
    assert!(app.drop_places.is_empty());
}

#[test]
fn other_drops_keep_their_centre() {
    assert_near(drop_image(&mut app_showing(0.5, [400.0, 300.0], 0.0)), DOCUMENT_CENTRE, "the whole document in view");
    assert_near(drop_image(&mut app_showing(4.0, [185.0, 115.0], 30.0)), DOCUMENT_CENTRE, "a rotated view");
    let mut selected = app_showing(4.0, [185.0, 115.0], 0.0);
    selected.run("select.rect", json!({"x": 700, "y": 500, "width": 50, "height": 50})).unwrap();
    assert_near(drop_image(&mut selected), [725.0, 525.0], "a selection out of view: its own centre (#30958)");
    let mut round = app_showing(4.0, [185.0, 115.0], 0.0);
    round.run("select.rect", json!({"x": 700, "y": 500, "width": 50, "height": 50, "ellipse": true})).unwrap();
    assert_near(drop_image(&mut round), DOCUMENT_CENTRE, "a selection that takes no file");
}
