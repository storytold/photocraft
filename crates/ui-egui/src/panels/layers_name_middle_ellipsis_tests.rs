//! #19638: a layer name too wide for its Layers panel row is shortened in the middle, so its start and its end both
//! stay visible, as in the reference application; a name that fits is shown whole, and the stored name and the inline
//! rename field keep the full name.

use egui::accesskit::Role;
use egui::{Rect, Shape};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, harness, layer_id, row};

const SHORT: &str = "Short";

/// A name far wider than a row: a start, a long middle and an end that differ from each other.
fn long_name() -> String {
    format!("Begin{}Final", "m".repeat(400))
}

/// 400 x 300 with Background, a layer named [`SHORT`] and, above it and active, a layer named `top`.
fn harness_with(top: &str) -> H {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("layer.new.layer", json!({"name": SHORT})).unwrap();
    s.execute("layer.new.layer", json!({"name": top})).unwrap();
    harness(s)
}

/// The texts painted last pass inside `at`, with their bounds, nested shapes too.
fn texts_in(h: &H, at: Rect) -> Vec<(String, Rect)> {
    fn collect(shape: &Shape, at: Rect, out: &mut Vec<(String, Rect)>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, at, out)),
            Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| collect(&clipped.shape, at, out)),
            Shape::Text(text) if at.expand(0.5).contains_rect(shape.visual_bounding_rect()) => {
                out.push((text.galley.text().to_owned(), shape.visual_bounding_rect()));
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for clipped in &h.output().shapes {
        collect(&clipped.shape, at, &mut out);
    }
    out
}

#[test]
fn a_name_wider_than_its_row_keeps_its_start_and_its_end_with_an_ellipsis_between() {
    let name = long_name();
    let h = harness_with(&name);
    let at = row(&h, &name);
    let (shown, bounds) = texts_in(&h, at).into_iter().find(|(text, _)| text.starts_with("Begin")).expect("the name is painted on its row");
    assert!(shown.ends_with("Final"), "the shortened name keeps its end: {shown:?}");
    assert!(shown.contains('\u{2026}'), "an ellipsis stands between the start and the end: {shown:?}");
    assert!(shown.chars().count() < name.chars().count(), "the name is shortened: {shown:?}");
    assert!(at.contains_rect(bounds) && bounds.height() < at.height(), "the shortened name {bounds:?} is one line on its row {at:?}");

    // A name that fits is shown whole, without an ellipsis.
    let short = texts_in(&h, row(&h, SHORT));
    assert!(short.iter().any(|(text, _)| text == SHORT), "the short name is whole: {short:?}");
    assert!(short.iter().all(|(text, _)| !text.contains('\u{2026}')), "the short name has no ellipsis: {short:?}");

    // The stored name is the full name.
    assert_eq!(h.state().session.active().unwrap().doc.layer(layer_id(h.state(), &name)).unwrap().name, name, "the stored name is whole");
}

#[test]
fn the_inline_rename_field_holds_the_full_name() {
    let name = long_name();
    let mut h = harness_with(&name);
    let id = layer_id(h.state(), &name);
    h.state_mut().layers_rename = Some(id);
    h.run_steps(4);
    let values: Vec<String> = h.query_all_by_role(Role::TextInput).filter_map(|node| node.accesskit_node().value().map(|v| v.to_string())).collect();
    assert!(values.iter().any(|value| *value == name), "the rename field holds the full name, not the shortened one: {values:?}");
}
