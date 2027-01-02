//! Type tool: click to add point text, drag to add paragraph text, edit inline with a caret.
//!
//! Every edit is an engine `type.*` command carrying the session's `coalesce` key, so a whole
//! typing session is one "Edit Type Layer" history step and automation sees exactly what the user does.
//! Offsets in [`TextEdit`] are character indices (the engine's unit); the layout works in bytes.

use std::sync::{Arc, PoisonError};

use photocraft_doc::{Document, LayerContent, LayerId, TextLayer};
use photocraft_geom::{Affine, Point};
use photocraft_text::TextLayout;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::{MaskSelectionMode, TextEdit};

pub(crate) mod character_menu_ui;
pub(crate) mod chosen_preset;
mod controls;
mod defaults;
mod dynamic_text;
pub(crate) mod edit_marks;
pub mod edit_steps;
mod editing;
mod fonts;
mod glyph_alternates;
mod host;
pub(crate) mod hyphenation_dialog;
pub(crate) mod insertion_style;
pub(crate) mod justification_dialog;
mod keyboard_return;
pub(crate) mod language_options;
mod layout;
pub(crate) mod missing_font_alert;
mod options_bar;
pub(crate) use defaults::{apply_defaults, follow_anti_alias, remember_opentype_result};
pub(crate) use options_bar::{new_type_size, remember_size_choice};
mod panel;
pub(crate) mod paragraph_menu_ui;
mod pointer;
mod spell_underline;
pub mod task_bar;
mod values;
mod vertical_cursor;

pub(crate) use controls::{canvas_controls, mask_tint_of};
#[cfg(test)]
pub(crate) use craft::text::ui::editor::CharToggle;
#[cfg(test)]
use defaults::apply;
pub(crate) use defaults::{apply_to_target, formatting_params, formatting_targets, target, target_text};
#[cfg(test)]
use defaults::{default_style_params, default_styles, shown_scale};
pub(crate) use defaults::{follow_foreground, forget_new_type_color, new_type_color, set_new_type_color};
pub use defaults::{foreground_changed, open_color_picker};
pub(crate) use editing::commit_before_locking;
pub(crate) use editing::remember_history_step;
pub(crate) use editing::special_mode_mask_layer;
pub(crate) use editing::{
    WindowKeypadEnter, active_edit, clear_editor_keyboard, commit_before_reading, commit_before_selecting, commit_removes_layer, drop_ctrl_shift_deletes,
    edit_is_elsewhere, end_empty_mask_before, end_find_match, end_undone_mask, focus_editor, keypad_enter_commits, mask_editing, name_edit_history,
    note_editor_keyboard, note_mask_layer, note_text_edit_open, open_mask, paste_from_menu, run_keeping_caret_style, step_bare_caret_size, tell_edited_layer,
    typing_mask_rows,
};
pub use editing::{cancel, commit, commit_with, edit_active, edit_at, end_if_left};
#[cfg(test)]
pub(crate) use editing::{record_text_edit_open, text_edit_open};
#[cfg(test)]
pub(crate) use editing::{step_char_metric, toggle_char_style, toggle_hyphenate};
pub(crate) use fonts::families_key;
#[cfg(test)]
use fonts::preview_text;
pub(crate) use fonts::{FontSourceState, families_unless_scanning, finish_font_state, font_state, selected_style, styles_unless_scanning};
pub use fonts::{families, style_label, styles, warm_fonts};
pub(crate) use glyph_alternates::{selection_in_one_line, show_for_selection};
pub(crate) use host::LayerHost;
pub(crate) use keyboard_return::return_keyboard;
pub use layout::layout;
pub(crate) use layout::{hit_layer, offset_at, shows_own_layout};
pub use options_bar::options_bar;
pub(crate) use options_bar::styles_at;
#[cfg(test)]
pub(crate) use panel::toggle_opentype;
pub use panel::{character_panel, type_properties};
#[cfg(test)]
pub(crate) use pointer::{PathClick, PathSource, path_target};
pub(crate) use pointer::{TypeSnapshot, TypeState, box_shape, create_layer, create_params, drain, tool};
pub(crate) use spell_underline::{ignore_all, ignored_words, marked_words};
pub use task_bar::show as show_task_bar;
pub(crate) use task_bar::type_unit;
pub(crate) use values::box_size_key;
pub(crate) use values::doc_unit;

pub const PLACEHOLDER: &str = "Lorem Ipsum";
/// The placeholder of a new paragraph box made by dragging with the Type tools, measured in Photoshop (#12046). Point
/// text keeps [`PLACEHOLDER`].
pub const PARAGRAPH_PLACEHOLDER: &str = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Quis ipsum suspendisse ultrices gravida. Risus commodo viverra maecenas accumsan lacus vel facilisis.";

fn text_layer(doc: &Document, id: LayerId) -> Option<&TextLayer> {
    match &doc.layer(id)?.content {
        LayerContent::Text(t) => Some(t),
        _ => None,
    }
}

fn byte_of(text: &str, ci: usize) -> usize {
    photocraft_text::byte_index(text, ci)
}

/// A new session key. It also remembers which History row is current now, before any command of the session, so an
/// emptied text can be taken back to exactly that state (`editing::emptied_steps`).
fn session_key(app: &mut PhotocraftApp) -> String {
    let key = format!("type-{}", app.ui.alloc_id());
    let origin = app.session.active().and_then(|st| st.history.row_id(st.history.past_len()));
    app.type_edit_origin = origin.map(|row| (key.clone(), row));
    key
}

fn active_doc_id(app: &PhotocraftApp) -> Option<u64> {
    app.session.active().map(|st| st.doc.id.0)
}

fn current_text(app: &PhotocraftApp, id: LayerId) -> Option<String> {
    Some(text_layer(&app.session.active()?.doc, id)?.text.clone())
}

/// The selected characters, clamped after undo/redo may have shortened the text.
pub(crate) fn selected_range(app: &PhotocraftApp) -> Option<[usize; 2]> {
    let ed = app.ui.text_edit.as_ref()?;
    let n = text_layer(&app.session.active()?.doc, LayerId(ed.layer))?.text.chars().count();
    let (a, b) = (ed.caret.min(ed.anchor).min(n), ed.caret.max(ed.anchor).min(n));
    (a < b).then_some([a, b])
}

/// Copy, Cut or Clear from a menu while editing type. Use the same styled clipboard and history step as the editor.
pub(crate) fn edit_selection(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str) -> Result<(), String> {
    use craft::text::ui::editor::{EditKind, TextEditorHost, TextSelection};
    let layer = LayerId(active_edit(app).ok_or_else(|| tl!("No active type edit").to_string())?.layer);
    let [start, end] = selected_range(app).ok_or_else(|| tl!("No characters are selected").to_string())?;
    let mut host = LayerHost::new(app, layer);
    if matches!(id, "edit.copy" | "edit.cut") {
        let _ = host.copy_html(TextSelection::new(start, end));
        let clip = host.app().ui.styled_text_clipboard.as_ref().ok_or_else(|| tl!("Could not copy the selected text").to_string())?;
        ctx.copy_text(clip.text.clone());
        host.finish_copy(ctx);
    }
    if matches!(id, "edit.cut" | "edit.clear") && host.replace(start..end, "", EditKind::Deleted).is_none() {
        return Err(app.ui.status.clone());
    }
    Ok(())
}

/// The byte range of characters `a..b` of `text`.
fn byte_range(text: &str, a: usize, b: usize) -> (usize, usize) {
    let at = |c: usize| text.char_indices().nth(c).map_or(text.len(), |(i, _)| i);
    (at(a.min(b)), at(a.max(b)))
}

#[cfg(test)]
mod alt_drag_all_type_tools_tests;

#[cfg(test)]
mod anti_alias_follows_layer_tests;

#[cfg(test)]
mod baseline_shift_overlay_tests;

#[cfg(test)]
mod vertical_align_buttons_tests;

#[cfg(test)]
mod vertical_cursor_tests;

#[cfg(test)]
mod canvas_tests;
#[cfg(test)]
mod ctrl_period_cancel_tests;
#[cfg(test)]
mod saved_path_tests;

#[cfg(test)]
mod character_family_style_tests;

#[cfg(test)]
mod edit_bold_italic_real_style_tests;
#[cfg(test)]
mod font_commit_tests;
#[cfg(test)]
mod font_field_escape_tests;
#[cfg(test)]
mod font_picker_first_style_tests;
#[cfg(test)]
mod font_picker_recent_tests;
#[cfg(test)]
mod font_picker_stack_tests;
#[cfg(test)]
mod font_picker_tests;
#[cfg(test)]
mod font_similar_view_tests;
#[cfg(test)]
mod hyphenate_checkbox_tests;
#[cfg(test)]
mod panels_toggle_tests;
#[cfg(test)]
mod paragraph_mixed_alignment_tests;
#[cfg(test)]
mod paragraph_panel_caret_scope_tests;
#[cfg(test)]
mod paragraph_panel_commit_key_tests;
#[cfg(test)]
mod paragraph_panel_field_tooltip_tests;
#[cfg(test)]
mod paragraph_panel_list_buttons_tests;
#[cfg(test)]
mod paragraph_panel_negative_space_tests;

#[cfg(test)]
mod hit_nearest_layer_tests;

#[cfg(test)]
mod layout_cache_tests;

#[cfg(test)]
mod tab_key_tests;

#[cfg(test)]
mod keyboard_return_tests;
#[cfg(test)]
mod keypad_enter_commit_tests;

#[cfg(all(test, not(target_os = "macos")))]
mod ctrl_shift_delete_keys_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod mask_replace_selection_tests;

#[cfg(test)]
mod mask_start_modifiers_tests;

#[cfg(test)]
mod commit_tests;
#[cfg(test)]
mod locked_layer_alert_tests;

#[cfg(test)]
mod ime_tests;
#[cfg(test)]
mod mask_empty_leak_tests;
#[cfg(test)]
mod mask_escape_tests;
#[cfg(test)]
mod mask_history_rows_tests;

#[cfg(test)]
mod unchanged_edit_history_tests;

#[cfg(test)]
mod vertical_mask_alt_drag_tests;

#[cfg(test)]
mod shift_click_while_editing_tests;

#[cfg(test)]
mod special_modes_overlay_tests;

#[cfg(test)]
mod mixed_colour_swatch_tests;

/// Enter Type mode with the byte range returned by the engine selected. A search is a view
/// operation, so opening the selection does not re-render an imported type layer or add history.
pub(crate) fn select_find_match(app: &mut PhotocraftApp, id: LayerId, range: std::ops::Range<usize>) -> Option<(String, usize, usize)> {
    let st = app.session.active()?;
    let document = st.doc.id;
    let text = text_layer(&st.doc, id)?;
    text.text.get(range.clone())?;
    if app.ui.text_edit.as_ref().is_some_and(|edit| {
        // An edit of another document (the same file opened twice repeats layer ids) does not block this one. A Type
        // Mask edit on any layer stays open: committing it would write a selection and a history state.
        edit.document.is_none_or(|doc| doc == document.0)
            && (edit.mask || edit.layer == id.0 && edit.created && photocraft_engine::type_cmds::commits_as_selection(st.doc.mode, text))
    }) {
        return None;
    }
    commit(app);
    let st = app.session.active().filter(|st| st.doc.id == document)?;
    let text = text_layer(&st.doc, id)?;
    let selected = text.text.get(range.clone())?;
    let anchor = text.text.get(..range.start)?.chars().count();
    let caret = anchor + selected.chars().count();
    let vertical = text.orientation == photocraft_doc::text::Orientation::Vertical;
    let previous_tool = app.ui.tool;
    let session = session_key(app);
    app.ui.text_edit =
        Some(TextEdit { layer: id.0, document: Some(document.0), caret, anchor, session: session.clone(), created: false, mask: false, mask_start_mode: None });
    app.ui.text_edit_return_tool = (!previous_tool.is_type()).then_some(previous_tool);
    app.ui.type_insertion_style = None;
    app.ui.tool = if vertical { crate::state::Tool::VerticalType } else { crate::state::Tool::Type };
    app.ui.mask_target = false;
    app.ui.vector_mask_target = false;
    Some((session, anchor, caret))
}

#[cfg(test)]
mod mask_active_layer_tests;

#[cfg(test)]
mod mask_nested_query_tests;

#[cfg(test)]
mod mask_overlay_colour_tests;

#[cfg(test)]
mod traditional_points_tests;

#[cfg(test)]
mod caret_style_after_backspace_tests;
