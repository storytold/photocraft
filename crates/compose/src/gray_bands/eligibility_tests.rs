//! #21405: native Gray eligibility covers patterns, custom artboards, foreign solids, mixed caches,
//! and requires prepared metadata for visible gradients, effects, and stroked shapes.
use super::*;
use photocraft_doc::{Artboard, ArtboardBackground, Color, Effect, Fill, FxCommon, Path, SampleType, ShapeLayer, ShapeStroke, Size, Subpath};

fn document(mode: ColorMode) -> Document {
    Document::new("native eligibility", Size::new(8, 8), mode, SampleType::U8)
}

#[test]
fn custom_artboards_and_foreign_solids_are_supported_natively() {
    for mode in [ColorMode::Cmyk, ColorMode::Lab] {
        for color in [Color::rgb(1.0, 0.0, 0.0), Color::rgb(0.5, 0.5, 0.5)] {
            let mut doc = document(mode);
            let mut board = Layer::group("Custom board", Vec::new());
            let LayerContent::Group(group) = &mut board.content else { panic!("group") };
            let mut artboard = Artboard::new(doc.bounds());
            artboard.background = ArtboardBackground::Custom(color);
            group.artboard = Some(artboard);
            doc.layers.push(board);
            doc.layers.push(Layer::new("Foreign solid", LayerContent::Fill(Fill::Solid(Color::rgb(0.7, 0.2, 0.1)))));
            assert!(supports(&doc));
        }
    }
}

#[test]
fn effects_and_stroked_shapes_require_matching_prepared_entries() {
    for mode in [ColorMode::Cmyk, ColorMode::Lab] {
        let mut doc = document(mode);
        let mut styled = Layer::raster("Styled", doc.pixel_format());
        styled.effects.enabled = true;
        styled
            .effects
            .items
            .push(Effect::ColorOverlay { common: FxCommon::new(photocraft_color::blend::BlendMode::Normal, 0.5), color: Color::rgb(0.2, 0.3, 0.4) });
        let styled_id = styled.id;
        let styled_fx = styled.effects.clone();
        doc.layers.push(styled);

        let shape = ShapeLayer {
            path: Path::new(vec![Subpath::polygon(&[(0.0, 0.0), (8.0, 0.0), (8.0, 8.0), (0.0, 8.0)])]),
            fill: Some(Fill::Solid(Color::BLACK)),
            stroke: Some(ShapeStroke::default()),
            ..ShapeLayer::default()
        };
        let shape_layer = Layer::new("Stroked", LayerContent::Shape(shape));
        let shape_id = shape_layer.id;
        doc.layers.push(shape_layer);

        assert!(!supports(&doc));
        assert!(supports_gradient_sources(&doc));
        let fx_only = [PreparedEffects::new(styled_id, styled_fx.clone())];
        let shape_only = [PreparedShape::new(shape_id, Some(Fill::Solid(Color::BLACK)), Some(ShapeStroke::default()))];
        assert!(!supports_styles(&doc, &PreparedStyles { effects: &fx_only, ..PreparedStyles::default() }));
        assert!(!supports_styles(&doc, &PreparedStyles { shapes: &shape_only, ..PreparedStyles::default() }));
        assert!(supports_styles(&doc, &PreparedStyles { effects: &fx_only, shapes: &shape_only, ..PreparedStyles::default() }));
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
