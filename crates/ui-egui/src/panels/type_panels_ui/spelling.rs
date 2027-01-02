//! Edit › Check Spelling: the framework's `CheckSpellingDialog` hosted on the dialog host, and the pump that runs
//! its actions against the engine.

use craft::behavior::IconId;
use craft::text::ui::spelling::{CheckSpellingDialog, SpellingAction, SpellingItem};
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_doc::{DocId, LayerId};
use std::ops::Range;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::run;
use crate::PhotocraftApp;

/// The `dialog` that Check Spelling's results and a playback paused at its step name.
pub const SPELLING: &str = "checkSpelling";

/// What the Check Spelling session keeps beside the hosted dialog (which holds the list, the position, the ignored
/// words and the Change To text).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpellDialog {
    /// Check All Layers as the dialog last had it.
    pub all_layers: bool,
    /// Single-layer checks remain bound to their opening layer across relists and toggles.
    #[serde(skip)]
    pub layer: Option<LayerId>,
    /// The layers selected when the dialog opened: with Check All Layers off, their type layers are checked (#14184).
    #[serde(skip)]
    pub selected: Vec<LayerId>,
    /// The live Type edit when the dialog opened, if it was opened from one.
    #[serde(skip)]
    type_edit: Option<(DocId, String)>,
    /// The token of the action playback that opened the dialog at a Check Spelling step: Done
    /// continues it ([`crate::actions::resume`]).
    #[serde(skip)]
    pub resume: Option<u64>,
    /// Ordinary corrections share one run key, bound to the document they opened on.
    /// Live Type and paused Actions keep their independent history ownership.
    #[serde(skip)]
    history: Option<(DocId, String)>,
    /// Where the run is: the layers it passes and the prompt it waits on.
    #[serde(skip)]
    run: SpellRun,
    /// Opened while editing type: the characters of the edited layer that are checked (#14186).
    #[serde(skip)]
    edit_scope: Option<EditScope>,
    /// The document the run opened on and its layer selection then (active, selected, anchor), which Done puts back
    /// after the highlight moved through the checked layers (#14188).
    #[serde(skip)]
    opened_on: Option<OpenedOn>,
    /// The word drawn as a text selection on the canvas (#14188).
    #[serde(skip)]
    shown: Option<Highlight>,
    /// The layer the highlight last made the active one, to tell the selection the run made from one the user made.
    #[serde(skip)]
    highlighted: Option<LayerId>,
}

/// The document a run opened on and its layer selection then.
#[derive(Clone, Debug, PartialEq)]
struct OpenedOn {
    document: DocId,
    active: Option<LayerId>,
    selected: Vec<LayerId>,
    anchor: Option<LayerId>,
}

/// The characters of the edited type layer a check opened while editing covers (#14186): from the caret to the end of
/// the text without a selection, else the selection. Corrections inside the range change its length, so its end is
/// kept as the number of characters after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct EditScope {
    layer: LayerId,
    start: usize,
    after: usize,
}

impl EditScope {
    /// The range in the layer's text of `len` characters now.
    fn range(self, len: usize) -> Range<usize> {
        let end = len.saturating_sub(self.after);
        self.start.min(end)..end
    }
}

/// The word the canvas shows selected (#14188), and the document revision it was drawn at: a correction redraws it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Highlight {
    layer: LayerId,
    range: Range<usize>,
    revision: u64,
    /// The type-edit session the highlight opened; `None` when it is the selection of the user's own edit.
    session: Option<String>,
}

/// Why the run passes a type layer without checking it (#14175).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pass {
    Hidden,
    Locked,
}

/// A type layer in scope that is passed, and how many listed misspellings come before the run reaches it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Passed {
    layer: LayerId,
    why: Pass,
    at: usize,
}

/// The question the run waits on, as the tag of its prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpellAsk {
    /// Skip, Cancel or Skip All for a hidden or locked type layer the run reached (#14175).
    Skip { layer: LayerId, why: Pass },
    /// "Spell check complete." at the end of the scope; its OK ends the run as Done does (#14178).
    Complete,
}

/// The state of one run of Check Spelling beside the dialog's own list.
#[derive(Clone, Debug, Default, PartialEq)]
struct SpellRun {
    /// The passed layers of the last list.
    skipped: Vec<Passed>,
    /// The passed layers already answered (or passed by Skip All).
    answered: Vec<LayerId>,
    /// The kinds Skip All passes without asking for the rest of the run.
    skip_all: Vec<Pass>,
    /// Ignore All words with the layer they were ignored in: only that layer skips them (#14176).
    ignored: Vec<(LayerId, String)>,
    /// How many of the dialog's Ignore All words are in `ignored`.
    seen_ignored: usize,
    /// The prompt the run waits on.
    asking: Option<SpellAsk>,
    /// The first list, until the dialog opens after the prompts that come before it.
    pending: Option<Vec<SpellingItem>>,
}

/// The `edit.checkSpelling` scope params: Check All Layers starts at the opening layer, or top to bottom (null)
/// without one (#14174); with it off, the selection the dialog opened with, in the same order (#14184). `None` for a
/// check without all layers and without an opening layer: an absent opening layer must not adopt the newly active one.
/// Opened while editing type, only the edited layer's characters in `edit` (#14186), whatever Check All Layers was.
fn scope(app: &PhotocraftApp, all_layers: bool, layer: Option<LayerId>, selected: &[LayerId], edit: Option<EditScope>) -> Option<Value> {
    if let Some(edit) = edit {
        let range = edit.range(text_of(app, edit.layer.0).chars().count());
        return Some(json!({ "layer": edit.layer.0, "range": [range.start, range.end] }));
    }
    if all_layers {
        return Some(json!({ "from": layer.map(|l| l.0) }));
    }
    let layer = layer?;
    let mut layers: Vec<u64> = selected.iter().map(|l| l.0).collect();
    if !layers.contains(&layer.0) {
        layers.push(layer.0);
    }
    Some(json!({ "from": layer.0, "layers": layers }))
}

/// The engine's misspellings, as the raw JSON items of `edit.checkSpelling`, over [`scope`]'s layers, and the
/// hidden and locked type layers it passes. Each Ignore All word is skipped in its own layer only (#14176).
fn list(
    app: &mut PhotocraftApp,
    all_layers: bool,
    layer: Option<LayerId>,
    selected: &[LayerId],
    edit: Option<EditScope>,
    ignore: &[(LayerId, String)],
) -> (Vec<Value>, Vec<Passed>) {
    let ignore: Vec<Value> = ignore.iter().map(|(layer, word)| json!({ "word": word, "layer": layer.0 })).collect();
    let mut p = json!({ "action": "list", "allLayers": all_layers, "ignore": ignore, "suggestions": 8 });
    let Some(Value::Object(scope)) = scope(app, all_layers, layer, selected, edit) else { return (Vec::new(), Vec::new()) };
    if let Some(params) = p.as_object_mut() {
        params.extend(scope);
    }
    let Some(result) = run(app, "edit.checkSpelling", p) else { return (Vec::new(), Vec::new()) };
    let passed = result["skipped"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let why = match entry["reason"].as_str()? {
                "hidden" => Pass::Hidden,
                "locked" => Pass::Locked,
                _ => return None,
            };
            Some(Passed { layer: LayerId(entry["layer"].as_u64()?), why, at: entry["at"].as_u64()? as usize })
        })
        .collect();
    (result["misspellings"].as_array().cloned().unwrap_or_default(), passed)
}

/// The text of a text layer of the active document (empty for any other layer).
fn text_of(app: &PhotocraftApp, id: u64) -> String {
    let Some(layer) = app.session.active().and_then(|st| st.doc.layer(LayerId(id))) else { return String::new() };
    match &layer.content {
        photocraft_doc::LayerContent::Text(text) => text.text.clone(),
        _ => String::new(),
    }
}

/// The byte range of `text` that the engine's character range covers.
fn byte_range(text: &str, chars: Range<usize>) -> Range<usize> {
    let at = |i: usize| text.char_indices().nth(i).map_or(text.len(), |(b, _)| b);
    at(chars.start)..at(chars.end)
}

/// The engine's character range for a byte range of `text`.
fn char_range(text: &str, bytes: Range<usize>) -> Range<usize> {
    let at = |b: usize| text.char_indices().take_while(|(i, _)| *i < b).count();
    at(bytes.start)..at(bytes.end)
}

/// The dialog's items for the engine's JSON items. The engine counts characters; the items hold byte ranges.
fn to_items(app: &PhotocraftApp, raw: &[Value]) -> Vec<SpellingItem> {
    raw.iter()
        .map(|i| {
            let layer = i["layer"].as_u64().unwrap_or(0);
            let start = i["start"].as_u64().unwrap_or(0) as usize;
            let end = i["end"].as_u64().unwrap_or(0) as usize;
            let suggestions = i["suggestions"].as_array().into_iter().flatten().filter_map(|s| s.as_str().map(str::to_owned)).collect();
            let range = byte_range(&text_of(app, layer), start..end);
            let item = SpellingItem::new(layer, range, i["word"].as_str().unwrap_or(""), suggestions);
            if let Some(language) = i["languageName"].as_str() {
                let name = crate::i18n::t(language);
                item.language_label(crate::i18n::fmt(tl!("Language: {name}"), &[("name", name)]))
            } else {
                item
            }
        })
        .collect()
}

/// Lists the misspellings again with the hosted dialog's Check All Layers and ignored words, and keeps the session's
/// `all_layers` at what the dialog has. Single-layer checks stay on the opening layer.
fn relist(app: &mut PhotocraftApp) -> Vec<SpellingItem> {
    let Some(dialog) = app.framework.dialogs.get::<CheckSpellingDialog>() else { return Vec::new() };
    let checked = dialog.all_layers_checked();
    let Some(spell) = app.ui.type_panels.spell.as_mut() else { return Vec::new() };
    spell.all_layers = checked;
    let (layer, selected, edit, ignored) = (spell.layer, spell.selected.clone(), spell.edit_scope, spell.run.ignored.clone());
    // Keep the hosted checkbox for Done's recording even when the document changed.
    // A successful list clears the status of the preceding correction. Keep a stale run's
    // refusal visible, and never replace its list with another document's words.
    if let Err(error) = ordinary_run_guard(app) {
        report(app, Err(error));
        return Vec::new();
    }
    let (raw, passed) = list(app, checked, layer, &selected, edit, &ignored);
    if let Some(spell) = app.ui.type_panels.spell.as_mut() {
        spell.run.skipped = passed;
    }
    to_items(app, &raw)
}

/// Ignore All just pressed: the word the dialog added is skipped in the layer of the item it was pressed on, not in
/// every layer (#14176). The dialog still shows that item until the relist.
fn note_ignore_all(app: &mut PhotocraftApp) {
    let Some(dialog) = app.framework.dialogs.get::<CheckSpellingDialog>() else { return };
    let Some(spell) = app.ui.type_panels.spell.as_mut() else { return };
    let words = dialog.ignored();
    if let Some(item) = dialog.current() {
        let layer = LayerId(item.object);
        spell.run.ignored.extend(words.iter().skip(spell.run.seen_ignored).map(|word| (layer, word.clone())));
    }
    spell.run.seen_ignored = words.len();
}

/// The dialog's position: the index of the item it shows, or the length of its list once the walk passed the end.
fn position(dialog: &CheckSpellingDialog) -> usize {
    let items = dialog.items();
    dialog.current().and_then(|current| items.iter().position(|item| item == current)).unwrap_or(items.len())
}

/// Moves the run on to what comes next: the prompt of a hidden or locked layer the run has reached (unless Skip All
/// passes its kind), the dialog once the prompts before its first word are answered, or "Spell check complete." at the
/// end of the scope. Nothing while a prompt is open or after the dialog closed.
fn advance(app: &mut PhotocraftApp) {
    loop {
        let Some(spell) = app.ui.type_panels.spell.as_ref() else { return };
        // A run whose document is no longer active has not reached its end: it reports that refusal instead.
        if spell.run.asking.is_some() || ordinary_run_guard(app).is_err() {
            return;
        }
        let dialog = app.framework.dialogs.get::<CheckSpellingDialog>();
        let (at, end) = match (dialog, &spell.run.pending) {
            (_, Some(pending)) => (0, pending.is_empty()),
            (Some(dialog), None) => {
                let at = position(dialog);
                (at, at >= dialog.items().len())
            }
            // The dialog closed: the result pump ends the run.
            (None, None) => return,
        };
        let reached = spell.run.skipped.iter().find(|passed| passed.at <= at && !spell.run.answered.contains(&passed.layer)).copied();
        if let Some(passed) = reached {
            if spell.run.skip_all.contains(&passed.why) {
                if let Some(spell) = app.ui.type_panels.spell.as_mut() {
                    spell.run.answered.push(passed.layer);
                }
                continue;
            }
            ask(app, SpellAsk::Skip { layer: passed.layer, why: passed.why });
            return;
        }
        if end {
            ask(app, SpellAsk::Complete);
            return;
        }
        if let Some(items) = app.ui.type_panels.spell.as_mut().and_then(|spell| spell.run.pending.take()) {
            open_dialog(app, items);
        }
        return;
    }
}

/// Opens the prompt for `question`; the run waits on it. When another prompt is open, a later pass asks again.
fn ask(app: &mut PhotocraftApp, question: SpellAsk) {
    let prompt = match question {
        SpellAsk::Skip { layer, why } => {
            let name = app.session.active().and_then(|st| st.doc.layer(layer)).map(|l| l.name.clone()).unwrap_or_default();
            let template = match why {
                Pass::Hidden => tl!("The type layer “{name}” is hidden, so its spelling cannot be checked. Skip this hidden layer and go on checking?"),
                Pass::Locked => tl!("The type layer “{name}” is locked, so its spelling cannot be checked. Skip this locked layer and go on checking?"),
            };
            // "Don't show again" starts unticked; what a ticked box does is not measured, so it changes nothing yet.
            StandardPrompt::custom(crate::i18n::fmt(template, &[("name", &name)]))
                .title(tl!("PhotoCraft"))
                .icon(IconId::new("warning"))
                .button(PromptChoice::Proceed, tl!("Skip"))
                .button(PromptChoice::Cancel, tl!("Cancel"))
                .button(PromptChoice::Alternate, tl!("Skip All"))
                .dont_show_again()
                .tag(question)
        }
        SpellAsk::Complete => StandardPrompt::custom(tl!("Spell check complete."))
            .title(tl!("PhotoCraft"))
            .icon(IconId::new("info"))
            .button(PromptChoice::Proceed, tl!("OK"))
            .tag(question),
    };
    if crate::dialogs::alerts::open_prompt(app, prompt).is_ok()
        && let Some(spell) = app.ui.type_panels.spell.as_mut()
    {
        spell.run.asking = Some(question);
    }
}

/// Opens the hosted dialog over `items`. A check of the text being edited greys Check All Layers and shows it unticked,
/// keeping the remembered state (#14186).
fn open_dialog(app: &mut PhotocraftApp, items: Vec<SpellingItem>) {
    let spell = app.ui.type_panels.spell.as_ref();
    let all_layers = spell.is_some_and(|spell| spell.all_layers);
    let dialog = CheckSpellingDialog::new(items).all_layers(all_layers);
    let dialog = dialog.all_layers_locked(spell.is_some_and(|spell| spell.edit_scope.is_some()));
    app.framework.dialogs.open(dialog);
    follow(app);
}

/// Draws the word the dialog shows as a text selection in its layer (#14188), as the reference application does: the
/// layer is in type-edit state with the word selected, and a word in another layer moves the edit there. Showing a
/// word only views it: no history state. A check of the text being edited selects the word in that edit (#14186).
/// Nothing while the run's document is not the active one.
fn follow(app: &mut PhotocraftApp) {
    let Some(spell) = app.ui.type_panels.spell.as_ref() else { return };
    let Some(opened) = &spell.opened_on else { return };
    let Some(st) = app.session.active().filter(|st| st.doc.id == opened.document) else { return };
    let revision = st.revision;
    let current = app.framework.dialogs.get::<CheckSpellingDialog>().and_then(|dialog| dialog.current()).map(|item| (LayerId(item.object), item.range.clone()));
    let unchanged = match (&spell.shown, &current) {
        (Some(shown), Some((layer, range))) => shown.layer == *layer && shown.range == *range && shown.revision == revision,
        (None, None) => true,
        _ => false,
    };
    if unchanged {
        return;
    }
    let in_edit = spell.edit_scope.is_some();
    let edit_session = spell.type_edit.as_ref().map(|(_, session)| session.clone());
    if !in_edit {
        end_highlight(app);
    }
    let Some((layer, range)) = current else {
        // The end of the run: the edited text keeps its last word selected, as measured; a highlight goes.
        if let Some(spell) = app.ui.type_panels.spell.as_mut() {
            spell.shown = None;
        }
        return;
    };
    let session = if in_edit {
        let chars = char_range(&text_of(app, layer.0), range.clone());
        let Some(ed) = app.ui.text_edit.as_mut().filter(|ed| Some(&ed.session) == edit_session.as_ref() && ed.layer == layer.0) else { return };
        (ed.anchor, ed.caret) = (chars.start, chars.end);
        app.ui.type_insertion_style = None;
        None
    } else {
        if app.session.active().is_some_and(|st| st.active_layer != Some(layer)) && app.session.select_layer(layer).is_err() {
            return;
        }
        let Some((session, ..)) = crate::type_tool::select_find_match(app, layer, range.clone()) else { return };
        Some(session)
    };
    // Selecting the layer moves the revision on: the highlight is drawn at the one after it.
    let revision = app.session.active().map_or(revision, |st| st.revision);
    if let Some(spell) = app.ui.type_panels.spell.as_mut() {
        if session.is_some() {
            spell.highlighted = Some(layer);
        }
        spell.shown = Some(Highlight { layer, range, revision, session });
    }
}

/// Ends the type-edit session the highlight opened, if it is still the open one; it records nothing.
fn end_highlight(app: &mut PhotocraftApp) {
    let Some(spell) = app.ui.type_panels.spell.as_mut() else { return };
    let Some(session) = spell.shown.take().and_then(|shown| shown.session) else { return };
    if app.ui.text_edit.as_ref().is_some_and(|ed| ed.session == session) {
        crate::type_tool::end_find_match(app);
    }
}

/// Done: the highlight goes and the layer selection the run opened with comes back (#14188), unless the user chose
/// other layers meanwhile. An edit the check was opened from stays open (#14186).
fn end_follow(app: &mut PhotocraftApp) {
    end_highlight(app);
    let Some(spell) = app.ui.type_panels.spell.as_mut() else { return };
    let (Some(opened), Some(highlighted)) = (spell.opened_on.take(), spell.highlighted.take()) else { return };
    let ours = app
        .session
        .active()
        .is_some_and(|st| st.doc.id == opened.document && st.active_layer == Some(highlighted) && st.selected_layers.as_slice() == [highlighted]);
    if ours
        && app.session.active().is_some_and(|st| (st.active_layer, &st.selected_layers, st.layer_anchor) != (opened.active, &opened.selected, opened.anchor))
    {
        let _ = app.session.restore_layer_selection(opened.active, &opened.selected, opened.anchor);
    }
}

/// Closes the run's prompt, if one is open, without an answer.
fn close_prompt(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if crate::dialogs::alerts::prompt_tagged::<SpellAsk>(app).is_some() {
        app.framework.dialogs.cancel::<StandardPrompt>(ctx);
        let _ = app.framework.dialogs.take::<StandardPrompt>();
    }
}

/// The `PROMPTS` entry: Skip passes the layer and goes on, Skip All also passes every later layer of its kind, Cancel
/// ends the run at once with the changes made (no "Spell check complete."), and the end's OK ends it as Done does.
/// `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(question) = answer.take_tag::<SpellAsk>() else { return false };
    let Some(spell) = app.ui.type_panels.spell.as_mut().filter(|spell| spell.run.asking == Some(question)) else { return true };
    spell.run.asking = None;
    match (question, answer.choice) {
        (SpellAsk::Skip { layer, why }, PromptChoice::Proceed | PromptChoice::Alternate) => {
            spell.run.answered.push(layer);
            if answer.choice == PromptChoice::Alternate {
                spell.run.skip_all.push(why);
            }
            advance(app);
        }
        _ => close_spelling(app, ctx),
    }
    true
}

/// Opens Edit › Check Spelling (returns the misspellings). Opening it again while an action waits
/// at a Check Spelling step keeps that action's token, so Done still continues it.
pub fn open_spelling(app: &mut PhotocraftApp, all_layers: bool) -> Result<Value, String> {
    // A run opened again first takes its highlight away and puts the layers back, so it starts where the user was.
    end_follow(app);
    let resume = app.ui.type_panels.spell.as_ref().and_then(|d| d.resume);
    let (layer, selected) = match app.ui.type_panels.spell.as_ref().filter(|_| resume.is_some()) {
        Some(d) => (d.layer, d.selected.clone()),
        None => app.session.active().map_or((None, Vec::new()), |st| (st.active_layer, st.selected_layers().to_vec())),
    };
    // Opened while editing type (a Type Mask is not measured): that layer from the caret to the end, or the selection
    // (#14186). A played step keeps its own scope.
    let edit_scope = crate::type_tool::active_edit(app).filter(|ed| !ed.mask && resume.is_none()).map(|ed| {
        let len = text_of(app, ed.layer).chars().count();
        let (start, end) = if ed.caret == ed.anchor { (ed.caret, len) } else { (ed.caret.min(ed.anchor), ed.caret.max(ed.anchor)) };
        EditScope { layer: LayerId(ed.layer), start: start.min(len), after: len - end.min(len) }
    });
    let mut params = json!({ "action": "list", "allLayers": all_layers });
    if !all_layers || edit_scope.is_some() {
        let scope = scope(app, all_layers, layer, &selected, edit_scope).ok_or("no layer was selected for this spelling check")?;
        if let (Some(params), Value::Object(scope)) = (params.as_object_mut(), scope) {
            params.extend(scope);
        }
    }
    app.session.execute("edit.checkSpelling", params).map_err(|e| e.to_string())?;
    // A run opened again starts over: the last run's prompt and dialog close without an answer.
    let ctx = app.ctx().clone();
    close_prompt(app, &ctx);
    if app.framework.dialogs.is_open::<CheckSpellingDialog>() {
        app.framework.dialogs.cancel::<CheckSpellingDialog>(&ctx);
        let _ = app.framework.dialogs.take::<CheckSpellingDialog>();
    }
    let (raw, skipped) = list(app, all_layers, layer, &selected, edit_scope, &[]);
    let type_edit = crate::type_tool::active_edit(app).zip(app.session.active()).map(|(ed, st)| (st.doc.id, ed.session.clone()));
    // Revisions advance on corrections and undo, so another run after a changed run gets a new
    // generation. Reopening a no-op run may reuse its key because it made no history to join.
    let history = if resume.is_none() && type_edit.is_none() {
        app.session.active().map(|st| (st.doc.id, format!("spellCheck:{}:{}", st.doc.id.0, st.revision)))
    } else {
        None
    };
    let items = to_items(app, &raw);
    let passed: Vec<Value> =
        skipped.iter().map(|p| json!({ "layer": p.layer.0, "reason": if p.why == Pass::Hidden { "hidden" } else { "locked" }, "at": p.at })).collect();
    // The dialog opens after the prompts of the hidden and locked layers before its first word, and not at all when
    // the scope has no misspelling: then only "Spell check complete." shows (#14175, #14178).
    let run = SpellRun { skipped, pending: Some(items), ..SpellRun::default() };
    let opened_on =
        app.session.active().map(|st| OpenedOn { document: st.doc.id, active: st.active_layer, selected: st.selected_layers.clone(), anchor: st.layer_anchor });
    app.ui.type_panels.spell =
        Some(SpellDialog { all_layers, layer, selected, type_edit, resume, history, run, edit_scope, opened_on, shown: None, highlighted: None });
    advance(app);
    Ok(json!({ "dialog": SPELLING, "misspellings": raw, "skipped": passed }))
}

/// Done: an action being recorded gets one Check Spelling step with Check All Layers as the dialog
/// has it, and an action paused at a Check Spelling step continues on the document it was playing
/// on. When recording the step fails, the status keeps that error with the playback's outcome.
/// A dialog still open is cancelled through the host, which releases its layers. Check All Layers is remembered for
/// the next open, except from a played step, which has its own.
pub(crate) fn close_spelling(app: &mut PhotocraftApp, ctx: &egui::Context) {
    close_prompt(app, ctx);
    if app.framework.dialogs.is_open::<CheckSpellingDialog>() {
        app.framework.dialogs.cancel::<CheckSpellingDialog>(ctx);
        let _ = app.framework.dialogs.take::<CheckSpellingDialog>();
    }
    end_follow(app);
    let Some(d) = app.ui.type_panels.spell.take() else { return };
    if d.resume.is_none() {
        app.ui.type_panels.spell_all_layers = Some(d.all_layers);
    }
    let mut recording_error = None;
    if app.session.recording.target.is_some() && run(app, "edit.checkSpelling", json!({ "allLayers": d.all_layers })).is_none() {
        recording_error = Some(app.ui.status.clone());
    }
    if let Some(token) = d.resume {
        let _ = crate::actions::resume_spelling(app, token);
        if let Some(error) = recording_error {
            app.ui.status = format!("{error} ({})", app.ui.status);
            app.ui.status_error = true;
        }
    }
}

/// Reports an engine refusal in the status line.
fn report(app: &mut PhotocraftApp, result: Result<Value, String>) {
    if let Err(error) = result {
        app.ui.status = error;
        app.ui.status_error = true;
    }
}

/// A correction and its subsequent relist belong to the ordinary run's opening document.
fn ordinary_run_guard(app: &PhotocraftApp) -> Result<(), String> {
    let source = app.ui.type_panels.spell.as_ref().filter(|dialog| dialog.resume.is_none()).and_then(|dialog| dialog.history.as_ref());
    if source.is_some_and(|(document, _)| app.session.active().map(|st| st.doc.id) != Some(*document)) {
        return Err(tl!("The active document changed while Check Spelling was open").into());
    }
    Ok(())
}

/// The ordinary dialog owns its coalescing key; another document must not adopt that run.
fn ordinary_history(app: &PhotocraftApp, params: &mut Value) -> Result<(), String> {
    ordinary_run_guard(app)?;
    if let Some((_, key)) = app.ui.type_panels.spell.as_ref().filter(|dialog| dialog.resume.is_none()).and_then(|dialog| dialog.history.as_ref()) {
        params["coalesce"] = json!(key);
    }
    Ok(())
}

/// Replaces the one listed occurrence.
fn change(app: &mut PhotocraftApp, item: &SpellingItem, to: &str) {
    let opened_edit = app.ui.type_panels.spell.as_ref().filter(|dialog| dialog.resume.is_none()).and_then(|dialog| dialog.type_edit.as_ref());
    let active_document = app.session.active().map(|st| st.doc.id);
    if opened_edit.is_some_and(|(document, _)| Some(*document) != active_document) {
        report(app, Err(tl!("The active document changed while Check Spelling was open").into()));
        return;
    }
    let chars = char_range(&text_of(app, item.object), item.range.clone());
    let mut p = json!({ "action": "change", "layer": item.object, "start": chars.start, "end": chars.end, "word": item.word, "replace": to });
    if let Err(error) = ordinary_history(app, &mut p) {
        report(app, Err(error));
        return;
    }
    // Check All Layers can correct another layer. The live edit's history restores the whole document.
    let session = opened_edit.and_then(|(_, session)| crate::type_tool::active_edit(app).filter(|ed| &ed.session == session).map(|ed| ed.session.as_str()));
    if let Some(session) = session {
        p["coalesce"] = json!(session);
    }
    let join_edit = session.is_some();
    let result = crate::actions::spelling_change(app, p);
    if join_edit && result.is_ok() {
        crate::type_tool::name_edit_history(app);
    }
    report(app, result);
}

/// Replaces the listed item's word in its own text object only, also with Check All Layers on: the same word in
/// another layer is still listed when the run gets there (#14176).
fn change_all(app: &mut PhotocraftApp, item: &SpellingItem, to: &str) {
    let mut p = json!({ "action": "changeAll", "word": item.word, "replace": to, "layer": item.object });
    if let Err(error) = ordinary_history(app, &mut p) {
        report(app, Err(error));
        return;
    }
    let result = crate::actions::spelling_change(app, p);
    report(app, result);
}

/// Carries out one button of the dialog. The list is read again by the caller.
fn run_action(app: &mut PhotocraftApp, action: SpellingAction) {
    match action {
        SpellingAction::Change { item, to, .. } => change(app, &item, &to),
        SpellingAction::ChangeAll { item, to, .. } => change_all(app, &item, &to),
        SpellingAction::Add(word) => {
            let _ = run(app, "edit.checkSpelling", json!({ "action": "addToDictionary", "word": word }));
        }
        // The relist after the actions reads the dialog's Check All Layers; Ignore All's word is kept for its layer.
        SpellingAction::Relist => note_ignore_all(app),
        _ => {}
    }
}

/// The result pump (`dialogs::TAKERS`): while the dialog is open, runs its actions and lists again, then moves the run
/// on ([`advance`]); a result of any kind ends the session, as does the run's prompt closed without an answer. A
/// second pass in a frame finds no action left, so it applies nothing twice.
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    // `prompts_take` ran first: a prompt still asked about but no longer open was closed from outside.
    if app.ui.type_panels.spell.as_ref().is_some_and(|spell| spell.run.asking.is_some()) && crate::dialogs::alerts::prompt_tagged::<SpellAsk>(app).is_none() {
        close_spelling(app, ctx);
        return;
    }
    let mut acted = false;
    while let Some(action) = app.framework.dialogs.get_mut::<CheckSpellingDialog>().and_then(|d| d.take_action()) {
        run_action(app, action);
        acted = true;
    }
    if acted {
        let items = relist(app);
        if let Some(dialog) = app.framework.dialogs.get_mut::<CheckSpellingDialog>() {
            dialog.set_items(items);
        }
    }
    if app.framework.dialogs.take::<CheckSpellingDialog>().is_some() {
        close_spelling(app, ctx);
        return;
    }
    advance(app);
    follow(app);
}

#[cfg(test)]
mod tests {
    use craft::ui::dialog::StackDialog as _;
    use photocraft_engine::actions_cmds::ActionStep;
    use photocraft_engine::actions_cmds::ActionsExt;

    use super::*;

    fn app_with_text(text: &str) -> Box<PhotocraftApp> {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
        app.run("type.create", json!({"x": 10, "y": 60, "text": text})).unwrap();
        app.sync_views();
        app
    }

    fn items(app: &PhotocraftApp) -> Vec<SpellingItem> {
        app.framework.dialogs.get::<CheckSpellingDialog>().unwrap().items().to_vec()
    }

    fn layer_text(app: &PhotocraftApp, id: LayerId) -> String {
        let photocraft_doc::LayerContent::Text(text) = &app.session.active().unwrap().doc.layer(id).unwrap().content else { panic!("not text") };
        text.text.clone()
    }

    #[test]
    fn opening_and_relisting_german_spelling_preserves_suggestions() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
        app.run("type.create", json!({"x": 10, "y": 40, "text": "Hallo Welt", "language": "de"})).unwrap();
        let correct = app.session.active().unwrap().active_layer.unwrap();
        app.run("type.create", json!({"x": 10, "y": 80, "text": "Hallo zxqv Weltt", "language": "de"})).unwrap();
        let with_typos = app.session.active().unwrap().active_layer.unwrap();

        app.session.select_layer(correct).unwrap();
        assert_eq!(open_spelling(&mut app, false).unwrap()["misspellings"], json!([]));
        assert!(relist(&mut app).is_empty());

        app.session.select_layer(with_typos).unwrap();
        let opened = open_spelling(&mut app, false).unwrap();
        let misspellings = opened["misspellings"].as_array().unwrap();
        assert_eq!(misspellings.iter().map(|row| row["word"].as_str().unwrap()).collect::<Vec<_>>(), ["zxqv", "Weltt"]);
        assert!(misspellings.iter().all(|row| row["language"] == "de" && row["layer"] == with_typos.0));
        assert_eq!(misspellings[1]["suggestions"][0], "Welt");
        let original_items = items(&app);
        assert_eq!(relist(&mut app), original_items);
        assert_eq!(open_spelling(&mut app, false).unwrap(), opened);
    }

    #[test]
    /// Single-layer Change All edits the listed text layer even after the host selects another layer.
    fn change_all_keeps_the_listed_layer_after_a_session_selection_change() {
        for all_layers in [false, true] {
            let mut app = app_with_text("Teh cat");
            let listed = app.session.active().unwrap().active_layer.unwrap();
            app.run("type.create", json!({"x":10,"y":90,"text":"Teh dog"})).unwrap();
            let other = app.session.active().unwrap().active_layer.unwrap();
            app.session.select_layer(listed).unwrap();
            open_spelling(&mut app, false).unwrap();
            app.session.select_layer(other).unwrap();
            let item = relist(&mut app).remove(0);
            assert_eq!(item.object, listed.0);
            // PLAN: `SpellingAction::ChangeAll` is `#[non_exhaustive]`, so a test outside craft-text cannot build it;
            // the test drives `change_all`, which `run_action` calls for that action.
            if all_layers {
                let ctx = app.ctx().clone();
                app.framework.dialogs.get_mut::<CheckSpellingDialog>().unwrap().set_json_field(&ctx, "allLayers", json!(true)).unwrap();
            }
            change_all(&mut app, &item, "The");
            let items = relist(&mut app);
            assert!(items.iter().all(|i| i.object != listed.0), "the listed layer is corrected");
            // With Check All Layers on too, only the listed layer changes (#14176).
            for (id, expected) in [(listed, "The cat"), (other, "Teh dog")] {
                assert_eq!(layer_text(&app, id), expected);
            }
        }
    }

    #[test]
    /// Relisting and toggling Check All Layers keep the original single-layer receiver, including the absent-layer case.
    fn spelling_refresh_and_all_layers_toggles_keep_the_opening_layer() {
        let mut app = app_with_text("Teh cat");
        let ctx = app.ctx().clone();
        let original = app.session.active().unwrap().active_layer.unwrap();
        app.run("type.create", json!({"x":10,"y":90,"text":"Teh dog"})).unwrap();
        let other = app.session.active().unwrap().active_layer.unwrap();
        app.session.select_layer(original).unwrap();
        open_spelling(&mut app, false).unwrap();
        app.session.select_layer(other).unwrap();
        for all_layers in [false, true, false] {
            let dialog = app.framework.dialogs.get_mut::<CheckSpellingDialog>().unwrap();
            dialog.set_json_field(&ctx, "allLayers", json!(all_layers)).unwrap();
            take(&mut app, &ctx);
            // A second pass in the same frame finds nothing left to apply.
            take(&mut app, &ctx);
            let listed = items(&app);
            assert!(listed.iter().any(|item| item.object == original.0));
            assert_eq!(listed.iter().any(|item| item.object == other.0), all_layers);
        }
        app.session.restore_layer_selection(None, &[], None).unwrap();
        open_spelling(&mut app, true).unwrap();
        assert!(app.ui.type_panels.spell.as_ref().unwrap().layer.is_none());
        app.session.select_layer(other).unwrap();
        let dialog = app.framework.dialogs.get_mut::<CheckSpellingDialog>().unwrap();
        dialog.set_json_field(&ctx, "allLayers", json!(false)).unwrap();
        take(&mut app, &ctx);
        assert!(items(&app).is_empty(), "a missing opening target must not adopt the new active layer");
    }

    #[test]
    fn recording_the_dialog_records_one_step_with_its_dialog_on() {
        let mut app = app_with_text("Teh caat");
        let ctx = app.ctx().clone();
        app.run("actions.record", json!({"name": "Spell"})).unwrap();
        let before = app.session.active().unwrap().history.entries().len();
        open_spelling(&mut app, true).unwrap();
        // Change and Change All, as the dialog's buttons run them, then untick Check All Layers and press Done.
        let item = items(&app).remove(0);
        change(&mut app, &item, "The");
        let item = relist(&mut app).remove(0);
        change_all(&mut app, &item, "cat");
        let dialog = app.framework.dialogs.get_mut::<CheckSpellingDialog>().unwrap();
        dialog.set_json_field(&ctx, "allLayers", json!(false)).unwrap();
        take(&mut app, &ctx);
        let id = app.framework.dialogs.get::<CheckSpellingDialog>().unwrap().id();
        crate::dialogs::confirm(&mut app, &ctx, id).expect("Done is accepted");
        take(&mut app, &ctx);
        app.run("actions.stop", json!({})).unwrap();
        assert!(app.ui.type_panels.spell.is_none());
        assert!(!app.framework.dialogs.is_open::<CheckSpellingDialog>());
        let action = app.session.actions().list.action(0).unwrap();
        assert_eq!(action.steps, vec![ActionStep::new("edit.checkSpelling", json!({"allLayers": false}))]);
        assert_eq!(action.dialogs.iter().copied().collect::<Vec<_>>(), [0]);
        assert_eq!(app.session.active().unwrap().history.entries()[before..], ["Spell Check"], "one state for both corrections");
    }
}

#[cfg(test)]
#[path = "../type_spell_order_ui_tests.rs"]
mod spell_order_ui_tests;

#[cfg(test)]
#[path = "../type_spell_keys_tests.rs"]
mod spell_keys_tests;

#[cfg(test)]
#[path = "../type_spell_history_tests.rs"]
mod spell_history_tests;

#[cfg(test)]
#[path = "../type_spell_sticky_tests.rs"]
mod spell_sticky_tests;

#[cfg(test)]
#[path = "../type_spell_selected_ui_tests.rs"]
mod spell_selected_ui_tests;

#[cfg(test)]
#[path = "../type_spell_skip_prompt_tests.rs"]
mod spell_skip_prompt_tests;

#[cfg(test)]
#[path = "../type_spell_per_layer_tests.rs"]
mod spell_per_layer_tests;

#[cfg(test)]
#[path = "../type_spell_complete_tests.rs"]
mod spell_complete_tests;

#[cfg(test)]
#[path = "../type_spell_change_to_tests.rs"]
mod spell_change_to_tests;

#[cfg(test)]
#[path = "../type_spell_edit_mode_tests.rs"]
mod spell_edit_mode_tests;

#[cfg(test)]
#[path = "../type_spell_highlight_tests.rs"]
mod spell_highlight_tests;
