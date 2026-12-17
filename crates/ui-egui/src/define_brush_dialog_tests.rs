//! #14277: the Brush Name dialog's sampled preview, size and confirmation.

use egui::{Color32, accesskit::Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{ColorMode, Document, Layer, SampleType, Size};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use super::{COMMAND, thumbnail};
use crate::{PhotocraftApp, Services};

fn source(single: bool) -> Box<PhotocraftApp> {
    let mut doc = Document::new("Brush source", Size::new(200, 150), ColorMode::Rgb, SampleType::U8);
    let mut background = Layer::raster("White", doc.pixel_format());
    background.surface_mut().unwrap().fill_rect(doc.bounds(), &[1.0; 4]);
    doc.layers.push(background);
    let mut marks = Layer::raster("Ink", doc.pixel_format());
    let surface = marks.surface_mut().unwrap();
    if single {
        surface.fill_rect(Rect::new(103, 70, 104, 71), &[0.0, 0.0, 0.0, 1.0]);
    } else {
        surface.fill_rect(Rect::new(50, 40, 90, 70), &[0.0, 0.0, 0.0, 1.0]);
        surface.fill_rect(Rect::new(120, 60, 150, 90), &[0.5, 0.5, 0.5, 1.0]);
    }
    doc.layers.push(marks);
    let mut session = photocraft_engine::Session::new();
    session.add_document(doc, None);
    PhotocraftApp::new(session, Services::default())
}

fn dialog(single: bool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = source(single);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, COMMAND, Value::Null).unwrap();
    let mut h = Harness::builder()
        .with_context(ctx)
        .with_size(egui::vec2(900.0, 700.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

#[test]
fn preview_shows_trimmed_dimensions_and_sampled_density() {
    let mut app = source(false);
    let (preview, size) = thumbnail(&app).expect("painted tip preview");
    assert_eq!(size, 100);
    let edge = preview.size[0];
    assert_eq!(edge, preview.size[1], "the tip fits in a square");
    let at = |x: usize, y: usize| preview.pixels[y * edge + x];
    assert_eq!(at(edge / 2, 0), Color32::BLACK, "the rectangular tip is letterboxed above");
    assert_eq!(at(edge / 5, edge / 2 - 5), Color32::WHITE, "black source paint is white");
    assert_eq!(at(edge / 2, edge / 2), Color32::BLACK, "the white gap adds no density");
    let gray = at(4 * edge / 5, edge / 2 + 2);
    assert!(gray.r() > 0 && gray.r() < 255 && gray.r() == gray.g() && gray.g() == gray.b(), "gray paint shows partial density");
    let captured = app.run(COMMAND, json!({"name": "Ink"})).unwrap();
    assert_eq!(captured["width"], size);
    assert_eq!(captured["height"], 50);

    let (pixel, size) = thumbnail(&source(true)).expect("one-pixel tip preview");
    assert_eq!(size, 1);
    assert_eq!(pixel.pixels, [Color32::WHITE]);
}

#[test]
fn dialog_exposes_preview_size_and_vertical_buttons() {
    let h = dialog(false);
    assert!(h.query_by_role_and_label(Role::Dialog, "Brush Name").is_some());
    let preview = h.get_by_role_and_label(Role::Image, "Brush tip preview").rect();
    let size = h.get_by_role_and_label(Role::Label, "100").rect();
    let name = h.get_by_role_and_label(Role::TextInput, "Name:").rect();
    let ok = h.get_by_role_and_label(Role::Button, "OK").rect();
    let cancel = h.get_by_role_and_label(Role::Button, "Cancel").rect();
    assert!((preview.width() - preview.height()).abs() < 1.0, "square thumbnail");
    assert!(size.top() >= preview.bottom() && size.right() <= name.left(), "the size sits under the thumbnail");
    assert!(name.left() >= preview.right(), "the field sits to the right of the thumbnail");
    assert!(ok.left() >= name.right() && cancel.top() >= ok.bottom(), "the buttons stack to the right of the field");
    assert!(dialog(true).query_by_role_and_label(Role::Label, "1").is_some(), "a one-pixel tip reads 1");
}

#[test]
fn enter_accepts_the_name_and_dismissal_discards_it() {
    for action in ["Enter", "Cancel", "Escape", "Close"] {
        let mut h = dialog(false);
        let before = h.state().session.tools.presets.len();
        h.event(egui::Event::Text("Sampled Ink".into()));
        h.run_steps(2);
        assert_eq!(h.get_by_role_and_label(Role::TextInput, "Name:").accesskit_node().value().as_deref(), Some("Sampled Ink"));
        match action {
            "Enter" => h.key_press(egui::Key::Enter),
            "Escape" => h.key_press(egui::Key::Escape),
            button => h.get_by_role_and_label(Role::Button, button).click(),
        }
        h.run_steps(4);
        assert!(h.query_by_role_and_label(Role::Dialog, "Brush Name").is_none(), "{action} closes the dialog");
        let presets = &h.state().session.tools.presets;
        assert_eq!(presets.len(), before + usize::from(action == "Enter"));
        assert_eq!(presets.iter().any(|preset| preset.name == "Sampled Ink"), action == "Enter");
    }
}
