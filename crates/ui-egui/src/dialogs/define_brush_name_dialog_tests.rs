//! #14278: Edit > Define Brush Preset opens with the document's name in a focused Name field, its whole text
//! selected, so typing replaces it and Enter alone keeps it.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::{ColorMode, Document, Layer, PixelFormat, SampleType, Size};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{PhotocraftApp, Services};

/// A document named `name` with black pixels inside a selection, ready for Define Brush Preset.
fn source(name: &str) -> Box<PhotocraftApp> {
    let mut doc = Document::new(name, Size::new(16, 12), ColorMode::Rgb, SampleType::U8);
    let mut pixels = Layer::raster("Tip", doc.pixel_format());
    pixels.surface_mut().unwrap().fill_rect(Rect::new(3, 3, 8, 6), &[0.0, 0.0, 0.0, 1.0]);
    doc.layers.push(pixels);
    let mut selection = Surface::new(PixelFormat::GRAY8);
    selection.fill_rect(Rect::new(2, 2, 10, 8), &[1.0]);
    doc.selection = Some(selection);
    let mut session = photocraft_engine::Session::new();
    session.add_document(doc, None);
    PhotocraftApp::new(session, Services::default())
}

fn dialog(name: &str) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = source(name);
    super::filter_dialog::open(&mut app, "edit.defineBrushPreset").unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 700.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn presets(h: &Harness<'static, Box<PhotocraftApp>>) -> Vec<String> {
    h.state().session.tools.presets.iter().map(|b| b.name.clone()).collect()
}

#[test]
fn the_name_field_opens_focused_with_the_documents_name() {
    for name in ["BrushSrc", "Distinct"] {
        let h = dialog(name);
        let field = h.get_by_role_and_label(Role::TextInput, "Name:");
        assert!(field.is_focused(), "{name}: the Name field has the focus");
        assert_eq!(field.value().as_deref(), Some(name), "{name}: it holds the document's name");
    }
}

#[test]
fn typing_replaces_the_whole_name() {
    let mut h = dialog("BrushSrc");
    h.event(egui::Event::Text("Mine".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(presets(&h).iter().any(|n| n == "Mine"), "the typed text replaced the selected name: {:?}", presets(&h));
}

#[test]
fn enter_keeps_the_documents_name() {
    let mut h = dialog("BrushSrc");
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(presets(&h).iter().any(|n| n == "BrushSrc"), "{:?}", presets(&h));
}
