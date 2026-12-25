//! View › Extras while a type edit is open (#28589): the command hides the text's selection highlight and the line
//! under point and path text, so the letters can be judged as they will look, and shows them again. View › Extras
//! itself stays as it is. The caret, the box of paragraph text and the outline of area text stay.
//!
//! Formatting keeps the marks hidden. Another selection shows the highlight again, a text change both marks, and the
//! next edit session starts with both.

use serde_json::{Value, json};

use super::{PhotocraftApp, active_edit};

/// What is hidden of the edit session `session`, kept in `TypeState::hidden_marks`. The line is hidden as long as this
/// is there for the open session.
#[derive(Clone, Debug)]
pub(crate) struct HiddenMarks {
    session: String,
    /// The selection whose highlight is hidden, in characters, start before end. `None`: the selection changed since.
    selection: Option<[usize; 2]>,
}

fn hidden(app: &PhotocraftApp) -> Option<&HiddenMarks> {
    let session = &app.ui.text_edit.as_ref()?.session;
    app.canvas_tools.type_tool.hidden_marks.as_ref().filter(|marks| marks.session == *session)
}

/// Whether the line under the edited text is hidden.
pub(super) fn line_hidden(app: &PhotocraftApp) -> bool {
    hidden(app).is_some()
}

/// Whether the highlight of the selection `start..end` of the edited text is hidden.
pub(super) fn highlight_hidden(app: &PhotocraftApp, start: usize, end: usize) -> bool {
    hidden(app).is_some_and(|marks| marks.selection == Some([start, end]))
}

/// The selection moved: its highlight shows again, the line stays hidden.
pub(super) fn selection_changed(app: &mut PhotocraftApp) {
    if let Some(marks) = app.canvas_tools.type_tool.hidden_marks.as_mut() {
        marks.selection = None;
    }
}

/// The text changed: both marks show again. The line is drawn before the editor takes its input, so it needs one more
/// frame.
pub(super) fn text_changed(app: &mut PhotocraftApp) {
    if app.canvas_tools.type_tool.hidden_marks.take().is_some() {
        app.ctx().request_repaint();
    }
}

/// `view.extras` without parameters while the type edit is open: hides the marks, or shows them when the highlight (at
/// a bare caret the line) is hidden already. Replies whether they show. `None` leaves the command to View › Extras.
pub(crate) fn intercept(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if id != "view.extras" || params.as_object().is_some_and(|object| !object.is_empty()) {
        return None;
    }
    let edit = active_edit(app)?;
    let (start, end) = (edit.anchor.min(edit.caret), edit.anchor.max(edit.caret));
    let session = edit.session.clone();
    let show = if start == end { line_hidden(app) } else { highlight_hidden(app, start, end) };
    app.canvas_tools.type_tool.hidden_marks = (!show).then_some(HiddenMarks { session, selection: Some([start, end]) });
    Some(Ok(json!({"typeEditMarks": show})))
}

#[cfg(test)]
#[path = "edit_hide_highlight_tests.rs"]
mod edit_hide_highlight_tests;
