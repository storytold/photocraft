//! Character Styles and Paragraph Styles panels: the framework's `TextStylesPanel` over the
//! engine's `type.{character,paragraph}Style.*` commands.

use craft::behavior::Selection;
use craft::text::ui::style_panel::{TextStyleAction, TextStyleKind, TextStyleRow, TextStylesPanel};
use craft::ui::contract::Bind;
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::CommandRef;
use photocraft_doc::{DocId, LayerContent, LayerId};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::delete_character_styles_prompt;

/// The panel menu's rows.
pub(crate) fn panel_rows(_app: &PhotocraftApp) -> Vec<PanelRow> {
    TextStylesPanel::panel_rows()
}

/// The panel's commands come back to it as actions, scoped to the focused panel.
// PLAN: the lead's ruling maps `TextStyleCommand` here into the panel's action handling, but the command carries no
// panel kind and the panel's `Facts` (picked row, selection) are private, so the panel's own scope delivers it.
pub(crate) fn run_fired(_app: &mut PhotocraftApp, _ctx: &egui::Context, _command: &CommandRef) -> bool {
    false
}

/// The type a styles list took its selected row from (#27585).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StyleSource {
    doc: DocId,
    /// The selected type layers, or the one being edited, and the style they use (`None`: several styles); `None` while no type is active.
    in_use: Option<(Vec<LayerId>, Option<u64>)>,
}

/// Moves a list's selected row to the style in use when another type layer, document or style becomes active. A layer
/// that is not type leaves the row where it was, and the row of a deleted style gives way to the base style (id 0).
fn follow_style_in_use(source: &mut Option<StyleSource>, picked: &mut Selection<u64>, now: StyleSource, ids: &[u64], follow: bool) {
    if source.as_ref().is_none_or(|last| last.doc != now.doc) {
        *picked = Selection::default();
    }
    if !picked.items.is_empty() {
        picked.items.retain(|id| ids.contains(id));
        if picked.items.is_empty() {
            *picked = Selection::single(0);
        } else if picked.lead.is_none_or(|lead| !picked.contains(&lead)) {
            picked.lead = picked.items.last().copied();
            picked.anchor = picked.lead;
        }
    }
    if follow
        && source.as_ref() != Some(&now)
        && let Some((_, style)) = &now.in_use
    {
        *picked = style.map_or_else(Selection::default, Selection::single);
    }
    *source = Some(now);
}

/// The styles panel of one kind, with the Style Options editor of the open style under it.
pub fn panel(app: &mut PhotocraftApp, ui: &mut egui::Ui, paragraph: bool) {
    let prefix = if paragraph { "type.paragraphStyle" } else { "type.characterStyle" };
    let kind_index = usize::from(paragraph);
    // Another document's style with the same id is another style, and so is an editor restored from saved UI state,
    // which has no recorded document.
    let active_doc = app.session.active().map(|st| st.doc.id);
    if app.ui.type_panels.options_doc != active_doc && (app.ui.type_panels.options.is_some() || app.ui.type_panels.options_doc.is_some()) {
        app.ui.type_panels.options = None;
        app.ui.type_panels.options_doc = None;
    }
    let tgt = super::target(app);
    let list = if app.session.active().is_some() { app.session.execute(&format!("{prefix}.list"), tgt.clone()).ok() } else { None };
    let styles: Vec<Value> = list.as_ref().and_then(|l| l["styles"].as_array().cloned()).unwrap_or_default();
    let cur = list.as_ref().map(|l| l["current"].clone()).unwrap_or(Value::Null);
    let (cur_id, overridden) = if paragraph {
        (cur["paragraph"].as_u64(), cur["paragraphOverride"].as_bool().unwrap_or(false))
    } else {
        (cur["character"].as_u64(), cur["characterOverride"].as_bool().unwrap_or(false))
    };
    let has_target = !cur.is_null();
    // With several type layers selected the row stays the one clicked last, beside the style in use.
    let mut one_layer = true;
    if let Some(st) = app.session.active().filter(|_| list.is_some()) {
        let is_type = |id: &&LayerId| st.doc.layer(**id).is_some_and(|l| matches!(l.content, LayerContent::Text(_)));
        one_layer = app.ui.text_edit.is_some() || st.selected_layers().iter().filter(is_type).count() < 2;
        // Only the type layers decide the style: a layer that is not type joining or leaving the selection changes nothing.
        let layers =
            || app.ui.text_edit.as_ref().map_or_else(|| st.selected_layers().iter().filter(is_type).copied().collect(), |edit| vec![LayerId(edit.layer)]);
        let now = StyleSource { doc: st.doc.id, in_use: has_target.then(|| (layers(), cur_id)) };
        let ids: Vec<u64> = styles.iter().filter_map(|s| s["id"].as_u64()).collect();
        let view = &mut app.ui.type_panels;
        follow_style_in_use(&mut view.style_source[kind_index], &mut view.style_selection[kind_index], now, &ids, one_layer);
    }
    let text_selected = !tgt.get("range").and_then(Value::as_array).is_some_and(|r| r[0] == r[1]);
    let rows: Vec<TextStyleRow> = styles.iter().map(|s| TextStyleRow::new(s["id"].as_u64().unwrap_or(0), s["name"].as_str().unwrap_or(""))).collect();
    let kind = if paragraph { TextStyleKind::Paragraph } else { TextStyleKind::Character };
    let label = if paragraph { tl!("Paragraph Styles") } else { tl!("Character Styles") };

    let mut selection = app.ui.type_panels.style_selection[kind_index].clone();
    let output = TextStylesPanel::new(label, kind, &rows, Bind::bound(&mut selection))
        .current(cur_id, overridden)
        .target(has_target)
        .one_highlight(one_layer)
        .text_selected(text_selected)
        .empty(tl!("No document"))
        .show(ui);
    let highlighted: Vec<u64> = rows.iter().map(|r| r.id).filter(|id| selection.contains(id)).collect();
    app.ui.type_panels.style_selection[kind_index] = selection;

    if let Some(message) = &output.status {
        app.ui.status = message.text.as_str().to_owned();
        app.ui.status_error = matches!(message.tone, craft::theme::variant::Tone::Bad);
        // Clicked at a bare caret, where nothing is applied: the row goes back to the style in use. With several type
        // layers selected the row stays where it was clicked.
        if one_layer {
            app.ui.type_panels.style_source[kind_index] = None;
        }
    }
    match output.action {
        Some(TextStyleAction::Apply { id, clear_overrides, .. }) => {
            let mut p = tgt.clone();
            p["id"] = json!(id);
            p["clearOverrides"] = json!(clear_overrides);
            if super::run(app, &format!("{prefix}.apply"), p).is_none() {
                // Not applied: the row goes back to the style in use (with several type layers the clicked row stays).
                if one_layer {
                    app.ui.type_panels.style_source[kind_index] = None;
                }
            } else if !paragraph && id != 0 {
                // A named style clicked in a text edit is part of Edit Type Layer, also as its first step (#27592).
                crate::type_tool::name_edit_history(app);
            }
        }
        Some(TextStyleAction::ClearOverride) => {
            super::run(app, &format!("{prefix}.clearOverride"), tgt.clone());
        }
        Some(TextStyleAction::Redefine(id)) => {
            let mut p = tgt.clone();
            p["id"] = json!(id);
            super::run(app, &format!("{prefix}.redefine"), p);
        }
        Some(TextStyleAction::New { from_selection, .. }) => {
            let mut p = tgt.clone();
            p["fromSelection"] = json!(from_selection);
            if let Some(r) = super::run(app, &format!("{prefix}.new"), p)
                && let Some(nid) = r["id"].as_u64()
            {
                super::open_options(app, paragraph, nid as u32);
            }
        }
        Some(TextStyleAction::Duplicate(id)) => {
            super::run(app, &format!("{prefix}.duplicate"), json!({ "id": id }));
        }
        // Deleting a character style asks first (#27579).
        Some(TextStyleAction::Delete(id)) if !paragraph => delete_character_styles_prompt::request(app, &[id]),
        Some(TextStyleAction::DeleteHighlighted) if !paragraph => delete_character_styles_prompt::request(app, &highlighted),
        Some(TextStyleAction::Delete(id)) => {
            super::run(app, &format!("{prefix}.delete"), json!({ "id": id }));
            app.ui.type_panels.options = None;
        }
        Some(TextStyleAction::Options(id)) => super::open_options(app, paragraph, id as u32),
        Some(TextStyleAction::DuplicateHighlighted) => {
            // "No character style" (id 0) is never duplicated; the base paragraph style is.
            for id in highlighted.iter().filter(|id| **id != 0 || paragraph) {
                super::run(app, &format!("{prefix}.duplicate"), json!({ "id": id }));
            }
        }
        Some(TextStyleAction::DeleteHighlighted) => {
            for id in highlighted.iter().filter(|id| **id != 0) {
                super::run(app, &format!("{prefix}.delete"), json!({ "id": id }));
            }
            app.ui.type_panels.options = None;
        }
        // PLAN: SelectUnused needs an engine query of the unused styles (`{prefix}.unused` returning their ids,
        // for `style_selection`); `type_styles_cmds.rs` has none yet.
        _ => {}
    }

    if let Some((para, id)) = app.ui.type_panels.options
        && para == paragraph
    {
        if let Some(s) = styles.iter().find(|s| s["id"].as_u64() == Some(u64::from(id))) {
            super::style_options::show(app, ui, paragraph, s);
        } else {
            app.ui.type_panels.options = None;
        }
    }
}

#[cfg(test)]
#[path = "character_styles_edit_history_tests.rs"]
mod character_styles_edit_history_tests;
