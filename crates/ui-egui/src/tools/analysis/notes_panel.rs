//! The Notes panel body.

use craft::behavior::{DocKey, IconId};
use craft::ui::buttons::IconButton;
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, Sizing};
use craft::ui::display::{Elide, Text};
use craft::ui::layout_components::Row;
use craft::ui::runtime::env::Label;
use craft::ui::text::TextField;
use serde_json::json;

use super::{NOTES, note_alerts, show_note_options};
use crate::PhotocraftApp;
use crate::history_keys;

/// The text field's document key, the target of the focus request a note made with a click leaves.
const NOTE_TEXT: DocKey = DocKey::new("photocraft.note-text");

/// The least height of the text field, in control rows, however short the panel is.
const MIN_EDITOR_ROWS: f32 = 2.0;

/// The panel body: the selected note's author and text, previous and next buttons with the position, and delete.
/// Nothing is selected until a note is clicked, so the text field is empty and disabled and the buttons are greyed.
pub(crate) fn body(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let (n, note) = match app.session.active() {
        Some(d) => (d.doc.notes.len(), Some(&d.doc.notes)),
        None => (0, None),
    };
    let shown = super::selected_note(app);
    // The shown note's author and text, owned so the edits below may run commands.
    let current = shown.and_then(|i| note.and_then(|notes| notes.get(i)).map(|note| (i, note.author.clone(), note.text.clone())));
    let (author, text) = current.as_ref().map_or((String::new(), String::new()), |(_, author, text)| (author.clone(), text.clone()));
    // The panel's room, taken before the body scrolls: inside the scroll the height is unbounded.
    let room = ui.available_height();
    let mut moved = None;
    let mut delete = false;
    let mut events = None;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        // One line however long the author is; the whole author stays the text's accessible name and shows in its tooltip.
        let author_row = Text::new(Label::from(author)).elide(Elide::End).sizing(Sizing::FillWidth).show(ui);
        let mut field = TextField::new(Label::from(tl!("Notes")), Bind::given(text)).lines(6).doc_key(NOTE_TEXT).escape_keeps().enabled(current.is_some());
        if current.is_none() {
            let hint = if note.is_some() && n == 0 { tl!("Use the Note tool to add a note") } else { tl!("Click a note to view or edit") };
            field = field.placeholder(Label::from(hint));
        }
        // The navigation row's room is its height as last laid out in this theme, and at least a control's; the editor
        // keeps a usable height whatever the panel's, and the body scrolls when the controls do not fit.
        let footer_id = egui::Id::unique("photocraft.notes-footer-height");
        let footer = ui.ctx().data(|data| data.get_temp::<f32>(footer_id)).unwrap_or(0.0).max(ui.spacing().interact_size.y) + ui.spacing().item_spacing.y;
        let editor = (room - author_row.rect.height() - ui.spacing().item_spacing.y - footer).max(ui.spacing().interact_size.y * MIN_EDITOR_ROWS);
        let size = egui::vec2(ui.available_width(), editor);
        events = Some(ui.allocate_ui(size, |ui| field.sizing(Sizing::Fill).show(ui).events).inner);
        let top = ui.cursor().min.y;
        Row::new().show(ui, |ui, _| {
            let step = |ui: &mut egui::Ui, icon: &'static str, name: &str| {
                IconButton::new(IconId::new(icon)).label(Label::from(name.to_owned())).enabled(n > 1 && shown.is_some()).show(ui).clicked()
            };
            if step(ui, "chevrons_left", tl!("Select previous note")) {
                moved = shown.map(|i| (i + n - 1) % n);
            }
            if step(ui, "chevrons_right", tl!("Select next note")) {
                moved = shown.map(|i| (i + 1) % n);
            }
            Text::new(Label::from(note_counter(shown, n))).show(ui);
            delete = IconButton::new(IconId::new("trash")).label(Label::from(tl!("Delete note"))).enabled(shown.is_some()).show(ui).clicked();
        });
        let measured = ui.min_rect().bottom() - top;
        if measured > 0.0 {
            ui.ctx().data_mut(|data| data.insert_temp(footer_id, measured));
        }
    });
    let events = events.unwrap_or_default();
    if current.is_some() && app.ui.analysis.focus_note_text && crate::panel_docking::focus_panel_body(app, ui, NOTES, NOTE_TEXT) {
        app.ui.analysis.focus_note_text = false;
    }
    if let Some((i, ..)) = current {
        for event in events.iter() {
            let Some(value) = event.landed() else { continue };
            let mut params = json!({"index": i, "text": value});
            if let Some(key) = history_keys::coalesce(&format!("note-{i}"), event) {
                params["coalesce"] = json!(key);
            }
            let _ = app.run("notes.set", params);
        }
    }
    if let Some(i) = moved {
        super::select_note(app, Some(i));
        app.ui.analysis.restored_note = None;
        show_note_options(app, i);
    }
    if delete && let Some(i) = shown {
        note_alerts::ask_delete_note(app, i);
    }
}

/// The counter: "N / M" for note N of M, blank with no note selected.
fn note_counter(shown: Option<usize>, n: usize) -> String {
    shown.map_or_else(String::new, |i| format!("{} / {n}", i + 1))
}
