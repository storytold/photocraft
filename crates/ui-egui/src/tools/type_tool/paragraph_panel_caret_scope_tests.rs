//! #31457: a Paragraph panel control used with a bare caret in the text changes the caret's paragraph only; a selection
//! changes the paragraphs it touches, and a layer that is not being edited changes as a whole.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::LayerId;
use photocraft_doc::text::{ParagraphStyle, TextAlign};
use serde_json::json;

use super::vertical_align_buttons_tests::new_app;
use crate::PhotocraftApp;
use crate::app::framework::BuildApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The Paragraph panel over a layer with the paragraphs "One", "Two" and "Three", with `edit` as the caret and anchor of
/// an open edit.
fn panel(edit: Option<(usize, usize)>) -> (H, LayerId) {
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
        vertical_mask: false,
    });
    let mut h = Harness::builder().with_size(egui::vec2(440.0, 600.0)).build_app(|ui, app| super::character_panel(app, ui, true), app);
    h.run_steps(4);
    (h, id)
}

/// `read` of each of the three paragraphs.
fn paragraphs<T>(h: &H, id: LayerId, read: impl Fn(&ParagraphStyle) -> T) -> [T; 3] {
    let t = super::text_layer(&h.state().session.active().unwrap().doc, id).expect("a type layer");
    let runs = t.paragraph_runs();
    // The run each paragraph starts in: equal neighbours share one.
    [0, 4, 8].map(|start| {
        let mut end = 0;
        let run = runs.iter().find(|r| {
            end += r.len;
            start < end
        });
        read(&run.expect("a paragraph run").style)
    })
}

fn right_aligned(edit: Option<(usize, usize)>) -> [bool; 3] {
    let (mut h, id) = panel(edit);
    h.get_by_label("Right align text").click();
    h.run_steps(3);
    paragraphs(&h, id, |style| style.align == TextAlign::Right)
}

#[test]
fn a_bare_caret_aligns_only_its_own_paragraph() {
    // At the start of the second paragraph.
    assert_eq!(right_aligned(Some((4, 4))), [false, true, false]);
    assert_eq!(right_aligned(Some((5, 1))), [true, true, false], "a selection over two paragraphs");
    assert_eq!(right_aligned(None), [true, true, true], "the layer is selected, not edited");
}

/// Which paragraphs got space before them after a number is typed with the caret in "Two" and `then` happens before
/// the field commits it.
fn spaced(then: impl FnOnce(&mut PhotocraftApp)) -> [bool; 3] {
    let (mut h, id) = panel(Some((5, 5)));
    h.get_by_role_and_label(egui::accesskit::Role::SpinButton, "Add space before paragraph").click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("12".into()));
    h.run_steps(2);
    then(h.state_mut());
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    paragraphs(&h, id, |style| style.space_before_pt > 0.0)
}

#[test]
fn a_typed_value_stays_in_the_paragraph_it_was_typed_for() {
    let moved = spaced(|app| {
        let edit = app.ui.text_edit.as_mut().unwrap();
        (edit.caret, edit.anchor) = (9, 9);
    });
    assert_eq!(moved, [false, true, false], "the caret moved to the third paragraph");
    assert_eq!(spaced(|app| app.ui.text_edit = None), [false, true, false], "the edit ended");
}
