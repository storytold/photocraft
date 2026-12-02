use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Document, Layer, LayerContent};
use photocraft_geom::Size;
use photocraft_raster::Surface;

fn document() -> Document {
    let mut doc = Document::new("Multichannel", Size::new(3, 2), ColorMode::Multichannel, SampleType::U8);
    let mut background = Layer::raster("Background", doc.pixel_format());
    background.locks.transparency = true;
    background.locks.position = true;
    doc.layers.push(background);
    doc
}

fn warns_about_layers(doc: &Document) -> bool {
    let (psd, warnings) = super::document_to_psd(doc, false, None, None).unwrap();
    assert!(psd.layers().is_empty());
    warnings.iter().any(|warning| warning.contains("layers were not written"))
}

#[test]
fn an_empty_background_row_needs_no_layer_loss_warning() {
    assert!(!warns_about_layers(&document()));
}

#[test]
fn backgrounds_with_stored_or_default_pixels_still_warn() {
    let mut painted = document();
    let bounds = painted.bounds();
    painted.layers[0].surface_mut().unwrap().fill_rect(bounds, &[1.0; 4]);
    assert!(warns_about_layers(&painted));
    let mut default_pixels = document();
    let format = default_pixels.pixel_format();
    default_pixels.layers[0].content = LayerContent::Raster(Surface::with_default(format, &[1.0; 4]));
    assert!(warns_about_layers(&default_pixels));
}

#[test]
fn other_layer_records_still_warn() {
    let mut extra = document();
    let format = extra.pixel_format();
    extra.layers.push(Layer::raster("Other", format));
    assert!(warns_about_layers(&extra));
    let mut normal = document();
    normal.layers[0].locks.position = false;
    assert!(warns_about_layers(&normal));
}
