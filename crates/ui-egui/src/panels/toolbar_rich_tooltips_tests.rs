//! #17389: with Rich Tooltips on (the default), resting on a toolbar tool shows a card with the tool's name in sentence
//! case, its key as a badge and one line about what it does, in place of the plain "Brush Tool (B)". Rich Tooltips off,
//! or quiet mode on (#17390), brings the plain label back; with Tooltips off as well nothing shows. Tooltips off alone
//! keeps the card (#17390).

use egui::{Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::PhotocraftApp;
use crate::app::framework::BuildApp as _;

pub(super) type H = Harness<'static, Box<PhotocraftApp>>;

const PLAIN: &str = "Brush Tool (B)";
const NAME: &str = "Brush tool";
pub(super) const ABOUT: &str = "Paints strokes in the foreground color with the current brush.";

fn leaf_shapes<'a>(shape: &'a egui::Shape, out: &mut Vec<&'a egui::Shape>) {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| leaf_shapes(shape, out)),
        egui::Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| leaf_shapes(&clipped.shape, out)),
        shape => out.push(shape),
    }
}

/// The texts drawn this frame, each with its place.
pub(super) fn texts(h: &H) -> Vec<(Pos2, String)> {
    let mut shapes = Vec::new();
    for clipped in &h.output().shapes {
        leaf_shapes(&clipped.shape, &mut shapes);
    }
    let text = |shape: &egui::Shape| match shape {
        egui::Shape::Text(text) => Some((text.pos, text.galley.text().to_owned())),
        _ => None,
    };
    shapes.into_iter().filter_map(text).collect()
}

/// The background fill and border stroke of the tooltip card enclosing all `lines` drawn outside `button`.
fn tooltip_surface(h: &H, button: egui::Rect, lines: &[&str]) -> Option<(egui::Color32, egui::Stroke)> {
    let mut shapes = Vec::new();
    for clipped in &h.output().shapes {
        leaf_shapes(&clipped.shape, &mut shapes);
    }
    let mut text_bounds = egui::Rect::NOTHING;
    for line in lines {
        let found = shapes.iter().find_map(|shape| match shape {
            egui::Shape::Text(text) if !button.contains_rect(text.visual_bounding_rect()) && text.galley.text() == *line => Some(text.visual_bounding_rect()),
            _ => None,
        })?;
        text_bounds = text_bounds.union(found);
    }
    let fill = shapes.iter().find_map(|shape| match shape {
        egui::Shape::Rect(rect)
            if rect.rect.contains_rect(text_bounds)
                && rect.rect.width() > text_bounds.width()
                && rect.rect.height() > text_bounds.height()
                && rect.fill.a() > 0
                && rect.stroke == egui::Stroke::NONE =>
        {
            Some(rect.fill)
        }
        _ => None,
    })?;
    let stroke = shapes.iter().find_map(|shape| match shape {
        egui::Shape::Rect(rect)
            if rect.rect.contains_rect(text_bounds)
                && rect.rect.width() > text_bounds.width()
                && rect.rect.height() > text_bounds.height()
                && rect.fill == egui::Color32::TRANSPARENT
                && rect.stroke.width > 0.0
                && rect.stroke.color.a() > 0 =>
        {
            Some(rect.stroke)
        }
        _ => None,
    })?;
    Some((fill, stroke))
}

/// The toolbar of an app with one document and `prefs` set.
pub(super) fn toolbar(prefs: serde_json::Value) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    // A slot whose flyout is open under the pointer shows no tooltip (#28430).
    app.run("prefs.set", json!({"path": "tools.showToolGroupsOnHoverInToolbar", "value": false})).unwrap();
    if prefs.as_object().is_some_and(|values| !values.is_empty()) {
        app.run("prefs.set", json!({"values": prefs})).unwrap();
    }
    let mut h = Harness::builder().with_size(vec2(400.0, 1800.0)).with_step_dt(1.0 / 60.0).build_app(|ui, app| crate::panels::toolbar(app, ui), app);
    h.run_steps(4);
    h
}

/// The texts drawn outside the Brush button after the pointer rested on it.
fn hover_brush(h: &mut H) -> Vec<String> {
    // The Brush slot's own button, not Selection Brush's.
    let brush = h
        .query_all_by_label_contains("Brush Tool")
        .find(|node| node.accesskit_node().label().is_some_and(|label| label.starts_with("Brush Tool")))
        .expect("the Brush slot is visible")
        .rect();
    h.hover_at(Pos2::new(380.0, 1780.0));
    h.run_steps(45);
    h.hover_at(brush.center());
    // 1.5 s: longer than a card waits (#28434).
    h.run_steps(90);
    texts(h).into_iter().filter(|(at, _)| !brush.contains(*at)).map(|(_, text)| text).collect()
}

#[test]
fn rich_tooltips_show_the_card_in_place_of_the_plain_label() {
    let mut h = toolbar(json!({}));
    let texts = hover_brush(&mut h);
    assert!(texts.iter().any(|t| t == NAME), "the card names the tool in sentence case: {texts:?}");
    assert!(texts.iter().any(|t| t == ABOUT), "the card says what the tool does: {texts:?}");
    assert!(texts.iter().any(|t| t == "B"), "the card shows the tool's key as a badge: {texts:?}");
    assert!(!texts.iter().any(|t| t == PLAIN), "the plain label gives way to the card: {texts:?}");
}

#[test]
fn rich_tooltips_off_shows_the_plain_label() {
    let mut h = toolbar(json!({"notifications.richTooltips": false}));
    let texts = hover_brush(&mut h);
    assert!(texts.iter().any(|t| t == PLAIN), "the plain label shows: {texts:?}");
    assert!(!texts.iter().any(|t| t == NAME || t == ABOUT), "no card: {texts:?}");
}

#[test]
fn quiet_mode_shows_the_plain_label() {
    let mut h = toolbar(json!({"notifications.quietMode": true}));
    let texts = hover_brush(&mut h);
    assert!(texts.iter().any(|t| t == PLAIN), "quiet mode turns the card off and the plain label shows: {texts:?}");
    assert!(!texts.iter().any(|t| t == NAME || t == ABOUT), "no card: {texts:?}");
}

#[test]
fn tooltips_off_keeps_the_card_while_rich_tooltips_is_on() {
    let mut h = toolbar(json!({"notifications.showTooltips": false}));
    let texts = hover_brush(&mut h);
    assert!(texts.iter().any(|t| t == NAME) && texts.iter().any(|t| t == ABOUT), "the card still shows: {texts:?}");
    assert!(!texts.iter().any(|t| t == PLAIN), "the plain label stays off: {texts:?}");
}

#[test]
fn tool_cards_draw_the_same_popup_surface_and_border_as_plain_tooltips() {
    let mut h = toolbar(json!({}));
    let away = Pos2::new(380.0, 1780.0);
    let edit_toolbar = h
        .query_all_by_label_contains("Edit Toolbar")
        .find(|node| node.accesskit_node().label().is_some_and(|label| label.starts_with("Edit Toolbar")))
        .expect("Edit Toolbar button is visible")
        .rect();
    h.hover_at(away);
    h.run_steps(45);
    h.hover_at(edit_toolbar.center());
    h.run_steps(60);
    let (plain_fill, plain_stroke) = tooltip_surface(&h, edit_toolbar, &["Edit Toolbar…"]).expect("plain tooltip has background and border");

    let brush = h
        .query_all_by_label_contains("Brush Tool")
        .find(|node| node.accesskit_node().label().is_some_and(|label| label.starts_with("Brush Tool")))
        .expect("the Brush slot is visible")
        .rect();
    h.hover_at(away);
    h.run_steps(45);
    h.hover_at(brush.center());
    h.run_steps(90);
    let (card_fill, card_stroke) = tooltip_surface(&h, brush, &[NAME, ABOUT]).expect("tool card tooltip must have popup background and border");
    assert_eq!((card_fill, card_stroke), (plain_fill, plain_stroke));
}
