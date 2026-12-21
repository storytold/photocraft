//! #25355: a 16-bit Lab document gets the same Lab Color Picker as an 8-bit one.

use craft::color_ui::ui::{ColorPickerDialog, PickedColor};
use craft::theme::{ColorModel as _, LabModel, ModelValues};
use photocraft_doc::{ColorMode, Document, Layer, SampleType};
use photocraft_geom::{Rect, Size};

use super::*;
use crate::canvas::testing::{clear_of_dialogs, click, frame};

/// The Lab values the picker `id` shows, when it shows them as Lab.
fn lab_shown(app: &PhotocraftApp, id: DialogId) -> Option<[f32; 3]> {
    let model = testing::current(app, id)?.model?;
    (model.model == "lab").then(|| [model.values[0], model.values[1], model.values[2]])
}

/// A 16-bit Lab document with an opaque ff8000 patch.
fn orange_lab16_document(app: &mut PhotocraftApp) {
    let mut doc = Document::new("Lab16", Size::new(80, 60), ColorMode::Lab, SampleType::U16);
    let mut layer = Layer::raster("Orange", doc.pixel_format());
    if let Some(surface) = layer.surface_mut() {
        surface.fill_rect(Rect::new(0, 0, 40, 40), &photocraft_raster::from_rgba(&surface.format(), [1.0, 128.0 / 255.0, 0.0, 1.0]));
    }
    doc.layers.push(layer);
    app.session.add_document(doc, None);
}

#[test]
fn a_lab_16_bit_document_uses_the_lab_picker() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    orange_lab16_document(&mut app);
    assert!(lab_document(&app));
}

#[test]
fn typed_lab_values_in_a_16_bit_document_reopen_as_typed() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    orange_lab16_document(&mut app);
    let id = open(&mut app, "foreground");
    let values = ModelValues::new("lab", &[50.0, 100.0, -100.0]);
    let picked = PickedColor::in_model(LabModel.to_srgb(&values.values), values);
    if let Some(picker) = app.framework.dialogs.get_mut_by_id::<ColorPickerDialog>(id) {
        picker.set_color(picked);
    }
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    let id = open(&mut app, "foreground");
    assert_eq!(lab_shown(&app, id), Some([50.0, 100.0, -100.0]));
}

#[test]
fn a_canvas_click_in_a_16_bit_lab_document_shows_the_pixels_lab() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    orange_lab16_document(&mut app);
    let id = open(&mut app, "foreground");
    frame(&mut app);
    clear_of_dialogs(&mut app, [20.0, 20.0]);
    click(&mut app, [20.0, 20.0], egui::Modifiers::NONE);
    let shown = lab_shown(&app, id).expect("the sample is kept as Lab");
    assert!((shown[0] - 67.8).abs() < 1.0 && (shown[1] - 45.0).abs() < 2.0 && (shown[2] - 75.0).abs() < 2.0, "{shown:?}");
}
