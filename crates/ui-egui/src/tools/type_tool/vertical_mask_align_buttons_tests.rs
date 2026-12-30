//! #12088, #34015: while a type mask is typed, the options bar's orientation button turns the text and turns it back,
//! and the alignment buttons follow the text (the target beats the tool for mask text).

use egui_kittest::kittest::Queryable;
use photocraft_doc::LayerId;

use super::super::vertical_align_buttons_tests::{HORIZONTAL, VERTICAL, bar, new_app, shown};
use crate::PhotocraftApp;
use crate::canvas::testing::{ToolEvent, tool_event};
use crate::state::Tool;

/// A type mask tool typing a new mask; returns its hidden working layer.
fn typing_a_mask(app: &mut PhotocraftApp) -> LayerId {
    tool_event(app, ToolEvent::Down { x: 400.0, y: 100.0, pressure: 1.0 }, egui::Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: 400.0, y: 100.0 }, egui::Modifiers::NONE);
    let ed = app.ui.text_edit.as_ref().filter(|ed| ed.mask).expect("typing a mask");
    LayerId(ed.layer)
}

#[test]
fn toggling_the_mask_text_twice_turns_it_and_turns_it_back() {
    for (tool, own, turned) in [(Tool::VerticalTypeMask, VERTICAL, HORIZONTAL), (Tool::HorizontalTypeMask, HORIZONTAL, VERTICAL)] {
        let mut app = new_app(tool);
        typing_a_mask(&mut app);
        let mut h = bar(app);
        assert_eq!(shown(&h), own, "{tool:?}: before the toggle");
        for (click, buttons) in [("first", turned), ("second", own)] {
            h.get_by_label("Toggle text orientation").click();
            h.run_steps(2);
            assert!(h.state().ui.text_edit.is_some(), "{tool:?}: still editing");
            assert_eq!(shown(&h), buttons, "{tool:?}: after the {click} click");
        }
    }
}
