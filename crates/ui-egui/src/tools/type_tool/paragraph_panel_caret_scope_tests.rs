//! #31457: a Paragraph panel control used with a bare caret in the text changes the caret's paragraph only; a selection
//! changes the paragraphs it touches, and a layer that is not being edited changes as a whole.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::LayerId;
use photocraft_doc::text::TextAlign;
use serde_json::json;

use super::vertical_align_buttons_tests::new_app;
use crate::app::framework::BuildApp;
use crate::state::Tool;

/// The alignment of the paragraphs "One", "Two" and "Three" after a click on Right align in the panel, with
/// `edit` as the caret and anchor of an open edit.
fn right_aligned(edit: Option<(usize, usize)>) -> [bool; 3] {
    let mut app = new_app(Tool::Type);
    let made = app.run("type.create", json!({"text": "One\nTwo\nThree", "x": 300, "y": 80})).unwrap();
    let id = LayerId(made["layer"].as_u64().unwrap());
    app.ui.text_edit = edit.map(|(caret, anchor)| crate::state::TextEdit {
        layer: id.0,
        document: None,
        caret,
        anchor,
        session: "paragraph-caret".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
    });
    let mut h = Harness::builder().with_size(egui::vec2(440.0, 600.0)).build_app(|ui, app| super::character_panel(app, ui, true), app);
    h.run_steps(4);
    h.get_by_label("Right align text").click();
    h.run_steps(3);
    let t = super::text_layer(&h.state().session.active().unwrap().doc, id).expect("a type layer");
    // The run each paragraph starts in: equal neighbours share one.
    [0, 4, 8].map(|start| {
        let mut end = 0;
        let runs = t.paragraph_runs();
        let run = runs.iter().find(|r| {
            end += r.len;
            start < end
        });
        run.is_some_and(|r| r.style.align == TextAlign::Right)
    })
}

#[test]
fn a_bare_caret_aligns_only_its_own_paragraph() {
    // At the start of the second paragraph.
    assert_eq!(right_aligned(Some((4, 4))), [false, true, false]);
    assert_eq!(right_aligned(Some((5, 1))), [true, true, false], "a selection over two paragraphs");
    assert_eq!(right_aligned(None), [true, true, true], "the layer is selected, not edited");
}
