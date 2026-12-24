//! #19637: a layer whose name runs to thousands of characters keeps its Layers panel row: the eye, the thumbnail, the
//! name cut to one line and the selection highlight, like a short name. The row used to be drawn empty from about
//! 5,500 characters on, because the row measured its whole name into its width.

use craft::layers::ui::tree::LayerPart;
use egui::{Color32, Rect, Shape};
use egui_kittest::kittest::Queryable;
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, harness, layer_id, row, thumb};

const SHORT: &str = "Short";

/// 400 x 300 with Background, a layer named [`SHORT`] and, above it and active, a layer named `top`.
fn harness_with(top: &str) -> H {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("layer.new.layer", json!({"name": SHORT})).unwrap();
    s.execute("layer.new.layer", json!({"name": top})).unwrap();
    harness(s)
}

/// Every shape drawn last pass, nested ones too.
fn drawn(h: &H) -> Vec<Shape> {
    fn collect(shape: &Shape, out: &mut Vec<Shape>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, out)),
            Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| collect(&clipped.shape, out)),
            shape => out.push(shape.clone()),
        }
    }
    let mut out = Vec::new();
    for clipped in &h.output().shapes {
        collect(&clipped.shape, &mut out);
    }
    out
}

/// The fills of the filled rectangles that lie inside the row `at` and span it: its selection highlight, if any.
fn row_fills(shapes: &[Shape], at: Rect) -> Vec<Color32> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(rect) if rect.fill.a() > 0 && at.expand(0.5).contains_rect(rect.rect) && rect.rect.width() >= at.width() - 1.0 => Some(rect.fill),
            _ => None,
        })
        .collect()
}

/// The texts painted inside the row `at`, with their bounds.
fn row_texts(shapes: &[Shape], at: Rect) -> Vec<(String, Rect)> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Text(text) if at.expand(0.5).contains_rect(shape.visual_bounding_rect()) => {
                Some((text.galley.text().to_owned(), shape.visual_bounding_rect()))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn rows_of_very_long_names_show_eye_thumbnail_cut_name_and_selection_like_a_short_name() {
    // The selection highlight of an active row named with a short name, to compare against.
    let plain = harness_with("Top");
    let plain_fills = row_fills(&drawn(&plain), row(&plain, "Top"));
    assert!(!plain_fills.is_empty(), "the active short-name row paints a selection highlight");

    for len in [6_000, 20_000, 100_000] {
        let long = "x".repeat(len);
        let h = harness_with(&long);
        let shapes = drawn(&h);
        let at = row(&h, &long);
        let short = row(&h, SHORT);
        assert!(at.height() > 0.0 && (at.height() - short.height()).abs() < 0.5, "{len}: the row is as tall as a short-name row: {at:?}, {short:?}");

        let eye = h.get_by_label(&format!("Visibility {long}")).rect();
        assert!(at.contains_rect(eye), "{len}: the eye {eye:?} is on the row {at:?}");
        let thumbnail = thumb(&h, &long, LayerPart::Pixels);
        assert!(at.contains_rect(thumbnail), "{len}: the thumbnail {thumbnail:?} is on the row {at:?}");
        assert!(
            shapes.iter().any(|shape| matches!(shape, Shape::Rect(r) if r.fill.a() > 0 && thumbnail.expand(0.5).contains_rect(r.rect) && r.rect.area() > 0.0)),
            "{len}: the thumbnail is painted"
        );

        let name = row_texts(&shapes, at).into_iter().find(|(text, _)| text.starts_with('x'));
        let (name, bounds) = name.unwrap_or_else(|| panic!("{len}: the name is painted on its row {at:?}"));
        let shown = name.chars().filter(|c| *c == 'x').count();
        assert!(shown > 0 && shown < len, "{len}: the name is cut to the row, {shown} characters shown");
        assert!(bounds.left() > thumbnail.right() && bounds.height() < at.height(), "{len}: the cut name {bounds:?} is one line past the thumbnail");

        assert_eq!(row_fills(&shapes, at), plain_fills, "{len}: the active row is highlighted as an active short-name row is");
        assert!(row_fills(&shapes, short).is_empty(), "{len}: the other row stays unhighlighted");
        assert!(row_texts(&shapes, short).iter().any(|(text, _)| text == SHORT), "{len}: the short name stays whole");
        assert_eq!(
            h.state().session.active().unwrap().doc.layer(layer_id(h.state(), &long)).unwrap().name.chars().count(),
            len,
            "{len}: the stored name is whole"
        );
    }
}
