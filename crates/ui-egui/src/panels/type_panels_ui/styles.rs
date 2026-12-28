//! Character Styles and Paragraph Styles panels: the framework's `TextStylesPanel` over the
//! engine's `type.{character,paragraph}Style.*` commands.

use std::sync::Arc;

use craft::behavior::Selection;
use craft::text::ui::style_panel::{RedefineUnchanged, TextStyleAction, TextStyleCommand, TextStyleKind, TextStyleRow, TextStylesPanel};
use craft::ui::contract::Bind;
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use photocraft_doc::text::{CharStyle, ParagraphStyle};
use photocraft_engine::type_styles_cmds::{LOAD_CHARACTER_STYLES, LOAD_PARAGRAPH_STYLES};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::app::framework::{SourceStates, derived_states};
use crate::dialogs::delete_character_styles_prompt;

/// The Type menu's commands that both styles panels' menus list as well.
const DEFAULT_TYPE_STYLES: [&str; 2] = ["type.loadDefaultTypeStyles", "type.saveDefaultTypeStyles"];
/// The engine commands among the Character Styles panel menu's rows.
const ENGINE_ROWS: [&str; 3] = [LOAD_CHARACTER_STYLES, DEFAULT_TYPE_STYLES[0], DEFAULT_TYPE_STYLES[1]];

/// The Character Styles panel menu's rows, in the reference application's groups (#27590).
pub(crate) fn character_panel_rows(_app: &PhotocraftApp) -> Vec<PanelRow> {
    let command = |command: TextStyleCommand| PanelRow::Command(command.into());
    let mut rows = vec![
        PanelRow::Labelled(tl!("New Character Style").to_string().into(), TextStyleCommand::New.into()),
        command(TextStyleCommand::Options),
        PanelRow::Separator,
        command(TextStyleCommand::Duplicate),
        command(TextStyleCommand::Delete),
        command(TextStyleCommand::Rename),
        command(TextStyleCommand::Redefine),
        PanelRow::Labelled(tl!("Load Character Styles…").to_string().into(), CommandRef::new(LOAD_CHARACTER_STYLES)),
        PanelRow::Separator,
        command(TextStyleCommand::ClearOverride),
        PanelRow::Separator,
    ];
    rows.extend(DEFAULT_TYPE_STYLES.map(|id| PanelRow::Command(CommandRef::new(id))));
    rows
}

/// The states of the [`ENGINE_ROWS`]: as the command is, and off while several styles are selected. The panel publishes
/// the other rows' own.
pub(crate) fn character_source_states(app: &PhotocraftApp, name: &'static str) -> Arc<SourceStates> {
    let several = app.ui.type_panels.style_selection[0].items.len() > 1;
    let enabled = ENGINE_ROWS.map(|id| !several && crate::menus::is_enabled(app, id));
    derived_states(app, name, &enabled, || {
        ENGINE_ROWS.into_iter().zip(enabled).map(|(id, on)| (CommandRef::new(id), CommandState::new().enabled(on))).collect()
    })
}

/// The Paragraph Styles panel menu's rows, in the reference application's groups (#31500). Rename Style (#31499) goes
/// before Duplicate Style.
pub(crate) fn paragraph_panel_rows(_app: &PhotocraftApp) -> Vec<PanelRow> {
    let command = |command: TextStyleCommand| PanelRow::Command(command.into());
    let [load, save] = DEFAULT_TYPE_STYLES.map(paragraph_row);
    vec![
        PanelRow::Labelled(tl!("New Paragraph Style").to_string().into(), TextStyleCommand::New.into()),
        command(TextStyleCommand::Options),
        PanelRow::Separator,
        command(TextStyleCommand::Duplicate),
        command(TextStyleCommand::Delete),
        command(TextStyleCommand::Redefine),
        PanelRow::Labelled(tl!("Load Paragraph Styles…").to_string().into(), CommandRef::new(LOAD_PARAGRAPH_STYLES)),
        PanelRow::Separator,
        command(TextStyleCommand::ClearOverride),
        PanelRow::Separator,
        PanelRow::Labelled(tl!("Load Default Type Styles").to_string().into(), load),
        PanelRow::Labelled(tl!("Save Default Type Styles").to_string().into(), save),
    ]
}

/// The Type menu's command `id` as a row of the Paragraph Styles panel menu. A command has one state in all menus, and
/// [`character_source_states`] greys these while several character styles are selected, so this row is a command of its
/// own: its parameter only tells the two apart, and [`paragraph_run_fired`] runs the Type menu's command without it.
fn paragraph_row(id: &str) -> CommandRef {
    CommandRef::with_params(id, json!({ "panel": "paragraphStyles" }))
}

/// The states of the [`paragraph_row`]s, enabled when the Type menu's entries are, and of Load Paragraph Styles…, off
/// while several paragraph styles are selected too.
pub(crate) fn paragraph_source_states(app: &PhotocraftApp, name: &'static str) -> Arc<SourceStates> {
    let defaults = DEFAULT_TYPE_STYLES.map(|id| crate::menus::is_enabled(app, id));
    let load = app.ui.type_panels.style_selection[1].items.len() <= 1 && crate::menus::is_enabled(app, LOAD_PARAGRAPH_STYLES);
    derived_states(app, name, &(defaults, load), || {
        let rows = DEFAULT_TYPE_STYLES.map(paragraph_row).into_iter().zip(defaults);
        rows.chain([(CommandRef::new(LOAD_PARAGRAPH_STYLES), load)]).map(|(command, on)| (command, CommandState::new().enabled(on))).collect()
    })
}

/// Runs a [`paragraph_row`] as the Type menu's entry; the panel's other commands come back to it as [`run_fired`] says.
pub(crate) fn paragraph_run_fired(app: &mut PhotocraftApp, ctx: &egui::Context, command: &CommandRef) -> bool {
    let Some(id) = DEFAULT_TYPE_STYLES.into_iter().find(|id| *command == paragraph_row(id)) else { return false };
    crate::shortcut_dispatch::dispatch(app, ctx, id);
    true
}

/// The panel's commands come back to it as actions, scoped to the focused panel.
// PLAN: the lead's ruling maps `TextStyleCommand` here into the panel's action handling, but the command carries no
// panel kind and the panel's `Facts` (picked row, selection) are private, so the panel's own scope delivers it.
pub(crate) fn run_fired(_app: &mut PhotocraftApp, _ctx: &egui::Context, _command: &CommandRef) -> bool {
    false
}

/// Deletes the paragraph style `id`. During a text edit it is part of the edit's state, so Cancel takes it back with
/// the rest (#31560).
fn delete_paragraph_style(app: &mut PhotocraftApp, id: u64) {
    let mut p = json!({ "id": id });
    if let Some(ed) = crate::type_tool::active_edit(app) {
        p["coalesce"] = json!(ed.session);
    }
    if super::run(app, "type.paragraphStyle.delete", p).is_some() {
        crate::type_tool::name_edit_history(app);
    }
}

/// Whether the runs, each a length and a value, that reach into `start..end` all have the same value.
fn alike<T: PartialEq>(runs: impl IntoIterator<Item = (usize, T)>, start: usize, end: usize) -> bool {
    let (mut at, mut last) = (0, None::<T>);
    runs.into_iter().all(|(len, value)| {
        let from = at;
        at += len;
        if at <= start || from >= end {
            return true;
        }
        let same = last.as_ref().is_none_or(|last| *last == value);
        last = Some(value);
        same
    })
}

/// Whether New puts its style on the text selected in a running text edit: characters that all have the same
/// formatting, whatever character style they are in. What New does with mixed formatting was not measured (#27573,
/// #31488).
///
/// - A character style holds the difference to the defaults of one paragraph style: on a paragraph in another style it
///   could change how the text looks, so the paragraphs have to be in the same one.
/// - A paragraph style is measured with all of the text selected only. All paragraphs take it, so all of them have to be
///   alike, an empty last one too.
///
/// A selection that holds no character once cut to the text (history steps can shorten the text under an edit) names no
/// text, so nothing takes the style.
///
/// An edit that stays in a background document is not one: the command applies in the active document, where its layer
/// id is missing or names another layer.
fn new_style_applies(app: &PhotocraftApp, paragraph: bool) -> bool {
    let Some(active) = app.session.active().map(|st| st.doc.id.0) else { return false };
    if app.ui.text_edit.as_ref().is_some_and(|ed| ed.document.is_some_and(|document| document != active)) {
        return false;
    }
    let Some((_, Some([start, end]))) = crate::type_tool::target(app) else { return false };
    let Some(text) = crate::type_tool::target_text(app) else { return false };
    let byte = |at: usize| text.text.char_indices().nth(at).map_or(text.text.len(), |(byte, _)| byte);
    let (start, end) = (byte(start), byte(end));
    // History steps can shorten the text under a running edit: a selection past its end names no text.
    if start >= end {
        return false;
    }
    // The style itself is no part of the look: a new character style replaces it, a new paragraph style leaves it on.
    let one_look = alike(text.char_runs().into_iter().map(|run| (run.len, CharStyle { style_sheet: None, ..run.style })), start, end);
    let paragraphs = text.paragraph_runs().into_iter();
    one_look
        && if paragraph {
            let mut looks = paragraphs.map(|run| ParagraphStyle { style_sheet: None, ..run.style });
            let first = looks.next();
            (start, end) == (0, text.text.len()) && looks.all(|look| Some(&look) == first.as_ref())
        } else {
            alike(paragraphs.map(|run| (run.len, run.style.style_sheet)), start, end)
        }
}

/// The styles panel of one kind. A character style's options open in a dialog, a paragraph style's under the list.
pub fn panel(app: &mut PhotocraftApp, ui: &mut egui::Ui, paragraph: bool) {
    let prefix = if paragraph { "type.paragraphStyle" } else { "type.characterStyle" };
    let kind_index = usize::from(paragraph);
    let tgt = super::target(app);
    let list = if app.session.active().is_some() { app.session.execute(&format!("{prefix}.list"), tgt.clone()).ok() } else { None };
    let styles: Vec<Value> = list.as_ref().and_then(|l| l["styles"].as_array().cloned()).unwrap_or_default();
    let cur = list.as_ref().map(|l| l["current"].clone()).unwrap_or(Value::Null);
    let text_selected = !tgt.get("range").and_then(Value::as_array).is_some_and(|r| r[0] == r[1]);
    let character_override = cur["characterOverride"].as_bool().unwrap_or(false);
    let (cur_id, overridden) = if paragraph {
        // Local character attributes override a paragraph style too (#31484). Not at a bare caret, where Clear Override
        // has no characters to clear.
        (cur["paragraph"].as_u64(), cur["paragraphOverride"].as_bool().unwrap_or(false) || (text_selected && character_override))
    } else {
        (cur["character"].as_u64(), character_override)
    };
    let has_target = !cur.is_null();
    let rows: Vec<TextStyleRow> = styles.iter().map(|s| TextStyleRow::new(s["id"].as_u64().unwrap_or(0), s["name"].as_str().unwrap_or(""))).collect();
    // With a type layer active, Shift+click applies a character style as a click does and Alt+click does nothing (#27583).
    // A type layer selected along with another kind of active layer, and a text edit, keep the modifiers' other meaning.
    let type_active =
        app.session.active().and_then(|st| st.doc.layer(st.active_layer()?)).is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Text(_)));
    let layer_clicks = !paragraph && type_active && app.ui.text_edit.is_none();
    let kind = if paragraph { TextStyleKind::Paragraph } else { TextStyleKind::Character };
    let label = if paragraph { tl!("Paragraph Styles") } else { tl!("Character Styles") };

    // Without overrides a character style is redefined from the panel menu alone, and not during a text edit (#27586).
    let redefine_unchanged = match (paragraph, app.ui.text_edit.is_some()) {
        (true, _) => RedefineUnchanged::Everywhere,
        (false, false) => RedefineUnchanged::PanelMenu,
        (false, true) => RedefineUnchanged::Nowhere,
    };

    let mut selection = app.ui.type_panels.style_selection[kind_index].clone();
    // Two documents share style ids, so a selection and the list's keyboard row count only in the
    // document they were made in (#27582, #31492).
    let document = app.session.active_tracked().map(|st| st.source());
    // Each window counts its own frames, and the panel can move to another window: the root's count is common to all.
    let frame = ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT);
    if app.ui.type_panels.style_selection_document[kind_index] != document {
        app.ui.type_panels.style_selection_document[kind_index] = document;
        if !paragraph {
            app.ui.type_panels.character_styles_switched = frame;
        }
        selection = Default::default();
    }
    // A frame can run the panel again and drop what its first pass did, so the whole frame counts as the switch.
    let same_document = app.ui.type_panels.character_styles_switched != frame;
    // Deleted styles no longer count as selected (#27582).
    if list.is_some() && !selection.items.is_empty() {
        selection.items.retain(|id| rows.iter().any(|row| row.id == *id));
        if selection.lead.is_none_or(|lead| !selection.items.contains(&lead)) {
            selection.lead = selection.items.last().copied();
            selection.anchor = selection.lead;
        }
    }
    let list_panel = TextStylesPanel::new(label, kind, &rows, Bind::bound(&mut selection))
        .layer_clicks(layer_clicks)
        .alt_click_tip(paragraph)
        .current(cur_id, overridden)
        .redefine_unchanged(redefine_unchanged)
        .target(has_target)
        .text_selected(text_selected)
        // Type that uses several styles has no current one, and the row clicked before is not its style.
        .renamable(!paragraph && same_document && (!has_target || cur_id.is_some()))
        .four_button_footer(!paragraph)
        .pick_several(true)
        .empty(tl!("No document"));
    // The runtime's events also hold a key it gave to the list, which egui's input does not.
    let delete_key = craft::ui::runtime::keys::pass_events(ui.ctx())
        .iter()
        .any(|(_, event)| matches!(event, egui::Event::Key { key: egui::Key::Delete | egui::Key::Backspace, pressed: true, .. }));
    let output = ui.push_id(document, |ui| list_panel.show(ui)).inner;
    let highlighted: Vec<u64> = rows.iter().map(|r| r.id).filter(|id| selection.contains(id)).collect();
    app.ui.type_panels.style_selection[kind_index] = selection;

    if let Some(message) = &output.status {
        app.ui.status = message.text.as_str().to_owned();
        app.ui.status_error = matches!(message.tone, craft::theme::variant::Tone::Bad);
    }
    if let Some(renamed) = &output.renamed {
        super::run(app, &format!("{prefix}.rename"), json!({ "id": renamed.id, "name": renamed.name }));
    }
    // After a delete the list's keyboard row moves to a neighbour that nobody selected: the next Delete key leaves it alone
    // (#31492), unless the text uses it. A Delete from a row's menu acts on that row, selected or not.
    let deletable = |id: u64| !delete_key || highlighted.contains(&id) || (highlighted.is_empty() && cur_id == Some(id));
    match output.action.filter(|action| !matches!(action, TextStyleAction::Delete(id) if !deletable(*id))) {
        Some(TextStyleAction::Apply { id, clear_overrides, .. }) => {
            let mut p = tgt.clone();
            p["id"] = json!(id);
            p["clearOverrides"] = json!(clear_overrides);
            // A named style clicked in a text edit is part of Edit Type Layer, also as its first step (#27592, #31558).
            if super::run(app, &format!("{prefix}.apply"), p).is_some() && id != 0 {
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
            // The reference application starts a style empty while no text is edited (#27572, #31487).
            let from_selection = from_selection && app.ui.text_edit.is_some();
            let mut p = tgt.clone();
            p["fromSelection"] = json!(from_selection);
            // The text the style is made from takes it, as in the reference application (#27573, #31488). A style
            // not made from the selection (no target in the active document) is not put on any text.
            let applied = from_selection && new_style_applies(app, paragraph);
            if applied {
                p["apply"] = json!(true);
                // All of the text is selected. A range would leave out an empty last paragraph.
                if paragraph && let Some(p) = p.as_object_mut() {
                    p.remove("range");
                }
            }
            if let Some(r) = super::run(app, &format!("{prefix}.new"), p)
                && let Some(nid) = r["id"].as_u64()
            {
                if paragraph {
                    app.ui.type_panels.options = Some((paragraph, nid as u32));
                }
                // Applied, it is part of the edit's one state, also as its first step.
                // It is also the picked row, so Delete, Duplicate and Style Options act on it, not on the row
                // clicked before.
                if applied {
                    app.ui.type_panels.style_selection[kind_index] = Selection::single(nid);
                    crate::type_tool::name_edit_history(app);
                }
            }
        }
        Some(TextStyleAction::Duplicate(id)) => {
            super::run(app, &format!("{prefix}.duplicate"), json!({ "id": id }));
        }
        // Deleting a character style asks first (#27579).
        Some(TextStyleAction::Delete(id)) if !paragraph => delete_character_styles_prompt::request(app, &[id]),
        Some(TextStyleAction::DeleteHighlighted) if !paragraph => delete_character_styles_prompt::request(app, &highlighted),
        Some(TextStyleAction::Delete(id)) => {
            delete_paragraph_style(app, id);
            app.ui.type_panels.options = None;
        }
        Some(TextStyleAction::Options(id)) if !paragraph => {
            if let Err(error) = u32::try_from(id).map_err(|e| e.to_string()).and_then(|id| super::options_dialog::open(app, id)) {
                super::options_dialog::show_error(app, error);
            }
        }
        Some(TextStyleAction::Options(id)) => app.ui.type_panels.options = Some((paragraph, id as u32)),
        Some(TextStyleAction::DuplicateHighlighted) => {
            // "No character style" (id 0) is never duplicated; the base paragraph style is.
            for id in highlighted.iter().filter(|id| **id != 0 || paragraph) {
                super::run(app, &format!("{prefix}.duplicate"), json!({ "id": id }));
            }
        }
        Some(TextStyleAction::DeleteHighlighted) => {
            for id in highlighted.iter().filter(|id| **id != 0) {
                delete_paragraph_style(app, *id);
            }
            app.ui.type_panels.options = None;
        }
        // Neither panel menu lists Select All Unused.
        _ => {}
    }

    if let Some((para, id)) = app.ui.type_panels.options
        && paragraph
        && para
    {
        if let Some(s) = styles.iter().find(|s| s["id"].as_u64() == Some(u64::from(id))) {
            super::style_options::show(app, ui, s);
        } else {
            app.ui.type_panels.options = None;
        }
    }
}

#[cfg(test)]
#[path = "character_styles_edit_history_tests.rs"]
mod character_styles_edit_history_tests;

#[cfg(test)]
#[path = "paragraph_styles_edit_history_tests.rs"]
mod paragraph_styles_edit_history_tests;
