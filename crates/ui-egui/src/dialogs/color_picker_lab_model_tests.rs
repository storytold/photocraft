//! #19720: in a Lab document the Color Picker keeps Lab values as Lab, not rounded through 8-bit RGB.

use craft::theme::{ColorModel as _, LabModel, ModelValues};
use photocraft_doc::{ColorMode, Document, Layer, SampleType};
use photocraft_geom::{Rect, Size};
use serde_json::json;

use super::*;
use crate::canvas::testing::{clear_of_dialogs, click, frame};

/// The Lab values `app`'s foreground picker `id` shows, when it shows them as Lab.
fn lab_shown(app: &PhotocraftApp, id: DialogId) -> Option<[f32; 3]> {
    let model = testing::current(app, id).expect("the picker shows a colour").model?;
    (model.model == "lab").then(|| [model.values[0], model.values[1], model.values[2]])
}

/// An 8-bit Lab document with an opaque patch of ff8000 as Lab stores it (`stored`, 0..1 per channel).
fn orange_lab_document(app: &mut PhotocraftApp) -> [f32; 3] {
    let mut doc = Document::new("Lab", Size::new(80, 60), ColorMode::Lab, SampleType::U8);
    let mut layer = Layer::raster("Orange", doc.pixel_format());
    let surface = layer.surface_mut().expect("the raster layer");
    surface.fill_rect(Rect::new(0, 0, 40, 40), &photocraft_raster::from_rgba(&surface.format(), [1.0, 128.0 / 255.0, 0.0, 1.0]));
    let mut stored = [0.0; 4];
    surface.read_pixel(20, 20, &mut stored);
    doc.layers.push(layer);
    app.session.add_document(doc, None);
    [stored[0], stored[1], stored[2]]
}

#[test]
fn a_canvas_click_in_a_lab_document_keeps_the_pixels_stored_lab() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let stored = orange_lab_document(&mut app);
    let lab = [stored[0] * 100.0, stored[1] * 255.0 - 128.0, stored[2] * 255.0 - 128.0];
    let id = open(&mut app, "foreground");
    frame(&mut app);
    clear_of_dialogs(&mut app, [20.0, 20.0]);
    click(&mut app, [20.0, 20.0], egui::Modifiers::NONE);
    let shown = lab_shown(&app, id).expect("the sample is kept as Lab");
    assert!(shown.iter().zip(lab).all(|(a, b)| (a - b).abs() < 1e-3), "{shown:?} is the stored {lab:?}");
    let color = testing::current(&app, id).unwrap().color;
    assert_eq!(rgb_hex(color), rgb_hex(LabModel.to_srgb(&ModelValues::new("lab", &lab).values)), "the colour is the Lab value's, not an RGB sample's");

    // OK keeps it: the reopened picker shows the same L, a and b.
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    let id = open(&mut app, "foreground");
    assert_eq!(lab_shown(&app, id), Some(shown));
}

#[test]
fn a_hex_colour_in_a_lab_document_keeps_no_lab_values() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    orange_lab_document(&mut app);
    app.run("tools.setColors", json!({"foreground": "#000000", "foregroundLab": [0, 20, -20]})).unwrap();
    let id = open(&mut app, "foreground");
    assert_eq!(lab_shown(&app, id), Some([0.0, 20.0, -20.0]), "automation sets the Lab the picker reopens on");
    testing::set_color(&mut app, id, "#000000");
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    let id = open(&mut app, "foreground");
    assert_ne!(lab_shown(&app, id), Some([0.0, 20.0, -20.0]), "a hex edit drops the Lab it replaced");
}

/// Opens the foreground picker over `app`'s document, types `text` with no click first and leaves the field with Tab, then
/// OK. Returns the hex and the Lab values the reopened picker shows.
fn typed_on_open(app: Box<PhotocraftApp>, text: &str) -> (String, Option<[f32; 3]>) {
    let mut h = super::tests::harness(app);
    let id = open(h.state_mut(), "foreground");
    h.run_steps(4);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    let id = open(h.state_mut(), "foreground");
    (rgb_hex(testing::current(h.state(), id).unwrap().color), lab_shown(h.state(), id))
}

/// #19716: a picker over an RGB document opens with `#` focused.
#[test]
fn typing_goes_to_the_hex_field_in_an_rgb_document() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    assert_eq!(typed_on_open(app, "336699"), ("#336699".to_owned(), None));
}

/// A picker over a Lab document opens with `L:` focused (#19716), and `L: 50` on ff8000 keeps a 45 and b 75 as the fields
/// show them, as the reference application does (c65100, H 25), not the unrounded a and b of ff8000.
#[test]
fn typing_goes_to_lightness_in_a_lab_document_and_keeps_the_shown_a_and_b() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    orange_lab_document(&mut app);
    app.run("tools.setColors", json!({"foreground": "#ff8000"})).unwrap();
    assert_eq!(typed_on_open(app, "50"), ("#c65100".to_owned(), Some([50.0, 45.0, 75.0])));
}
