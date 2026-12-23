//! Type › Save Default Type Styles leaves new text alone: a Type tool click makes the same text, and the Character and
//! Paragraph panels show the same values for new text, before and after a Save.

use egui::Modifiers;
use photocraft_doc::LayerId;
use photocraft_doc::text::{CharStyle, ParagraphStyle};
use serde_json::json;

use super::super::mask_replace_selection_tests::{click, new_app};
use super::super::{default_styles, text_layer};
use crate::PhotocraftApp;
use crate::state::Tool;

/// What the panels show for new text, and the styles a click with the Type tool gives it. Starts from a pixel layer,
/// so no active type layer lends its style (#17913).
fn new_text(app: &mut PhotocraftApp) -> [(CharStyle, ParagraphStyle); 2] {
    app.run("layer.new.layer", json!({})).unwrap();
    app.ui.tool = Tool::Type;
    let shown = default_styles(app);
    click(app, 60.0, 320.0, Modifiers::NONE);
    let id = LayerId(app.ui.text_edit.as_ref().expect("an open type session").layer);
    let t = text_layer(&app.session.active().unwrap().doc, id).unwrap();
    [shown, (t.char_runs()[0].style.clone(), t.paragraph_runs()[0].style.clone())]
}

#[test]
fn a_save_changes_neither_typed_text_nor_the_panels() {
    // The panels name the font without its face until the font scan is done.
    let _ = photocraft_text::shared();
    let before = new_text(&mut new_app());
    let mut app = new_app();
    app.run("type.create", json!({"text": "Src", "x": 50, "y": 100, "tracking": 300, "fauxBold": true, "firstLineIndent": 30, "language": "de-DE"})).unwrap();
    app.run("type.saveDefaultTypeStyles", json!({})).unwrap();
    assert_eq!(new_text(&mut app), before);
}
