//! #19637: a layer whose name runs to thousands of characters keeps its Layers panel row: the eye, the thumbnail, the
//! name cut to one line and the selection highlight, like a short name. The row used to be drawn empty from about
//! 5,500 characters on, because the row measured its whole name into its width. The name is cut in the middle, so its
//! start and its end both stay visible, as in the reference application (#19638); a name that fits is shown whole, and
//! the stored name and the inline rename field keep the full name.

use craft::layers::ui::tree::LayerPart;
use egui::accesskit::Role;
use egui::{Color32, Rect, Shape};
use egui_kittest::kittest::{NodeT, Queryable};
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
fn a_row_of_a_very_long_name_shows_eye_thumbnail_middle_cut_name_and_selection_like_a_short_name() {
    let mut h = harness_with("Top");
    // The selection highlight of an active row named with a short name, to compare against.
    let plain_fills = row_fills(&drawn(&h), row(&h, "Top"));
    assert!(!plain_fills.is_empty(), "the active short-name row paints a selection highlight");

    let long = format!("Begin{}Final", "m".repeat(6_000));
    let id = layer_id(h.state(), "Top");
    h.state_mut().run("layer.renameLayer", json!({"layer": id.0, "name": long})).unwrap();
    h.run_steps(4);
    let shapes = drawn(&h);
    let at = row(&h, &long);
    let short = row(&h, SHORT);
    assert!(at.height() > 0.0 && (at.height() - short.height()).abs() < 0.5, "the row is as tall as a short-name row: {at:?}, {short:?}");

    let eye = h.get_by_label(&format!("Visibility {long}")).rect();
    assert!(at.contains_rect(eye), "the eye {eye:?} is on the row {at:?}");
    let thumbnail = thumb(&h, &long, LayerPart::Pixels);
    assert!(at.contains_rect(thumbnail), "the thumbnail {thumbnail:?} is on the row {at:?}");
    assert!(
        shapes.iter().any(|shape| matches!(shape, Shape::Rect(r) if r.fill.a() > 0 && thumbnail.expand(0.5).contains_rect(r.rect) && r.rect.area() > 0.0)),
        "the thumbnail is painted"
    );

    let (shown, bounds) = row_texts(&shapes, at).into_iter().find(|(text, _)| text.starts_with("Begin")).expect("the name is painted on its row");
    assert!(shown.ends_with("Final") && shown.contains('\u{2026}'), "the cut name keeps its end after an ellipsis: {shown:?}");
    assert!(shown.chars().count() < long.chars().count(), "the name is cut to the row");
    assert!(bounds.left() > thumbnail.right() && bounds.height() < at.height(), "the cut name {bounds:?} is one line past the thumbnail");

    assert_eq!(row_fills(&shapes, at), plain_fills, "the active row is highlighted as an active short-name row is");
    assert!(row_fills(&shapes, short).is_empty(), "the other row stays unhighlighted");
    assert!(row_texts(&shapes, short).iter().any(|(text, _)| text == SHORT), "the short name stays whole");

    h.state_mut().layers_rename = Some(id);
    h.run_steps(4);
    let values: Vec<String> = h.query_all_by_role(Role::TextInput).filter_map(|node| node.accesskit_node().value()).collect();
    assert!(values.contains(&long), "the rename field holds the full name, not the shortened one");
}
