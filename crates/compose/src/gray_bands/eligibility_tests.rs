//! Unsupported foreign colour metadata must stay on the existing RGB capture route.
use super::*;
use photocraft_doc::{Artboard, ArtboardBackground, Color, SampleType, Size};

fn document(mode: ColorMode) -> Document {
    Document::new("native eligibility", Size::new(8, 8), mode, SampleType::U8)
}

#[test]
fn custom_artboard_backgrounds_use_the_legacy_capture_route() {
    for mode in [ColorMode::Cmyk, ColorMode::Lab] {
        for color in [Color::rgb(1.0, 0.0, 0.0), Color::rgb(0.5, 0.5, 0.5)] {
            let mut doc = document(mode);
            let mut board = Layer::group("Custom board", Vec::new());
            let LayerContent::Group(group) = &mut board.content else { panic!("group") };
            let mut artboard = Artboard::new(doc.bounds());
            artboard.background = ArtboardBackground::Custom(color);
            group.artboard = Some(artboard);
            doc.layers.push(board);
            assert!(!supports(&doc), "custom sRGB backgrounds require conversion, including neutral colours");
        }
    }
}

#[test]
fn foreign_solid_colours_use_the_legacy_capture_route() {
    for mode in [ColorMode::Cmyk, ColorMode::Lab] {
        let mut doc = document(mode);
        doc.layers.push(Layer::new("Foreign solid", LayerContent::Fill(Fill::Solid(Color::rgb(0.7, 0.2, 0.1)))));
        assert!(!supports(&doc), "a document's mode is not evidence of its solid colour descriptor's mode");
    }
}

#[test]
fn neutral_artboards_native_solids_and_hidden_foreign_sources_remain_supported() {
    for mode in [ColorMode::Cmyk, ColorMode::Lab] {
        for background in [ArtboardBackground::White, ArtboardBackground::Black, ArtboardBackground::Transparent] {
            let mut doc = document(mode);
            let native = Layer::new("Native solid", LayerContent::Fill(Fill::Solid(Color::rgb(0.7, 0.2, 0.1).in_mode(mode))));
            let mut hidden = Layer::new("Hidden foreign solid", LayerContent::Fill(Fill::Solid(Color::rgb(1.0, 0.0, 0.0))));
            hidden.visible = false;
            let mut board = Layer::group("Neutral board", vec![native, hidden]);
            let LayerContent::Group(group) = &mut board.content else { panic!("group") };
            let mut artboard = Artboard::new(doc.bounds());
            artboard.background = background;
            group.artboard = Some(artboard);
            doc.layers.push(board);
            assert!(supports(&doc));
        }
    }
}
