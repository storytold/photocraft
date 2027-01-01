//! #16974: the Pattern field of the Layer Style dialog as the reference application lays it out. Its group on the
//! Pattern Overlay page is titled "Pattern" (the page's heading already names the effect), the closed field is a
//! thumbnail of about 60 x 60, its popup opens with every folder closed, and the popup's toolbar has a gear button
//! whose menu holds the pattern library's rows: New Pattern…, Rename Pattern…, Delete Pattern…, the five views, then
//! Append Default Patterns…, Import Patterns… and Export Selected Patterns….
//!
//! The page builds the picker and keeps its value and its view state; [`settings`] adds what the app sets on it. A
//! gear row the user picks is left in the egui context for [`answer`], which runs it after the dialog's pass with the
//! Patterns panel's commands. The rows the app has no command for yet are disabled and say so.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use craft::behavior::IconId;
use craft::imaging::layer_style::{EffectId, EffectKind, LayerStylePage, StyleValue};
use craft::imaging::ui::layer_style::HostedLayerStyle;
use craft::ui::buttons::IconButton;
use craft::ui::contract::{Entry, Props as _, Show as _, Trigger};
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use craft::ui::list::{ThumbPoints, ThumbSize};
use craft::ui::menu::Menu;
use craft::ui::patterns::presets::{DefaultOpen, PresetListStyle, PresetPicker, PresetView};
use craft::ui::runtime::access::PopupKind;
use craft::ui::runtime::env::Label;
use craft::ui::tile_grid::TileZoom;
use photocraft_doc::Pattern;
use photocraft_engine::presets::PresetsExt as _;
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// The side of the closed field's thumbnail: the reference application's Pattern row shows the pattern at about
/// 60 x 60, larger than the theme's list thumbnails (`size.thumb.lg` is 48) and smaller than its card and sample
/// thumbnails, so no theme token holds it.
const FIELD_THUMB: ThumbSize = ThumbSize::Custom(ThumbPoints::new(60));

/// The popup's small thumbnails, as a factor of the browser's large thumbnail (48 pt, as the preset panels count):
/// 32 pt, pinned, so the popup has no zoom of its own beside the gear's views.
const SMALL: TileZoom = TileZoom::bounded(32.0 / 48.0, 32.0 / 48.0, 0.0, 32.0 / 48.0);

/// The popup's large thumbnails: 64 pt, pinned like [`SMALL`].
const LARGE: TileZoom = TileZoom::bounded(64.0 / 48.0, 64.0 / 48.0, 0.0, 64.0 / 48.0);

/// How the popup shows the patterns: the gear menu's five views, Small Thumbnail first checked as in the reference.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum PatternLook {
    TextOnly,
    #[default]
    SmallThumbnail,
    LargeThumbnail,
    SmallList,
    LargeList,
}

impl PatternLook {
    /// The views in the gear menu's order.
    const ALL: [PatternLook; 5] =
        [PatternLook::TextOnly, PatternLook::SmallThumbnail, PatternLook::LargeThumbnail, PatternLook::SmallList, PatternLook::LargeList];

    /// The view at `index` in [`Self::ALL`]; the default for an index out of range.
    fn at(index: u8) -> Self {
        Self::ALL.get(usize::from(index)).copied().unwrap_or_default()
    }

    /// The view's index in [`Self::ALL`].
    fn index(self) -> u8 {
        Self::ALL.iter().position(|look| *look == self).and_then(|at| u8::try_from(at).ok()).unwrap_or_default()
    }

    /// The view's row in the gear menu.
    fn label(self) -> String {
        match self {
            PatternLook::TextOnly => tl!("Text Only").to_string(),
            PatternLook::SmallThumbnail => tl!("Small Thumbnail").to_string(),
            PatternLook::LargeThumbnail => tl!("Large Thumbnail").to_string(),
            PatternLook::SmallList => tl!("Small List").to_string(),
            PatternLook::LargeList => tl!("Large List").to_string(),
        }
    }

    /// `picker` showing its presets in this view: names alone, a grid of small or large tiles, or a list with small
    /// or large thumbnails.
    fn shown(self, picker: PresetPicker<'_, String>) -> PresetPicker<'_, String> {
        match self {
            PatternLook::TextOnly => picker.view(PresetView::List).list_style(PresetListStyle::TextOnly),
            PatternLook::SmallThumbnail => picker.view(PresetView::Grid).thumb_range(SMALL),
            PatternLook::LargeThumbnail => picker.view(PresetView::Grid).thumb_range(LARGE),
            PatternLook::SmallList => picker.view(PresetView::List).list_style(PresetListStyle::Zoom).thumb_range(SMALL),
            PatternLook::LargeList => picker.view(PresetView::List).list_style(PresetListStyle::Zoom).thumb_range(LARGE),
        }
    }
}

/// A row of the gear menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PatternGear {
    New,
    Rename,
    Delete,
    Look(PatternLook),
    AppendDefaults,
    Import,
    Export,
}

/// Where the gear's pick waits for [`answer`].
fn picked_id() -> egui::Id {
    egui::Id::unique("photocraft.layerStyle.patternGear")
}

/// Where the view last picked in the Layer Style dialog's gear is kept for the next opening, while the app runs. Each
/// pattern field keeps its own, so a view picked in one does not change how the other opens.
fn look_id() -> egui::Id {
    egui::Id::unique("photocraft.layerStyle.patternLook")
}

/// The view the Layer Style dialog's gear last picked while the app runs; Small Thumbnail before any.
#[cfg(test)]
pub(crate) fn remembered_look(ctx: &egui::Context) -> PatternLook {
    remembered_look_at(ctx, look_id())
}

/// The view last picked in a gear whose pick is kept under `look`; Small Thumbnail before any.
fn remembered_look_at(ctx: &egui::Context, look: egui::Id) -> PatternLook {
    ctx.data(|data| data.get_temp::<PatternLook>(look)).unwrap_or_default()
}

/// The title of the Pattern Overlay page's group, in place of the effect's name.
pub(super) fn group_titles() -> HashMap<EffectKind, Label> {
    HashMap::from([(EffectKind::PatternOverlay, Label::from(tl!("Pattern").to_string()))])
}

/// The app's settings for the dialog's Pattern fields: the thumbnail field, every folder closed when the popup opens,
/// the toolbar with the gear and no search, and the view the gear picks (the one picked last, at first).
pub(super) fn settings(ctx: &egui::Context) -> impl for<'p> Fn(PresetPicker<'p, String>) -> PresetPicker<'p, String> + Send + Sync + 'static {
    settings_for(ctx, picked_id(), look_id())
}

/// [`settings`] for another dialog's pattern field, whose gear leaves its pick under `picked` for that dialog to take
/// ([`take_pick_from`]), so the Layer Style pass never takes it, and keeps the view it picks under `remembered`
/// ([`answer_field`]), so the two fields do not share their view.
pub(crate) fn settings_for(
    ctx: &egui::Context,
    picked: egui::Id,
    remembered: egui::Id,
) -> impl for<'p> Fn(PresetPicker<'p, String>) -> PresetPicker<'p, String> + Send + Sync + 'static {
    let look = Arc::new(AtomicU8::new(remembered_look_at(ctx, remembered).index()));
    move |picker| {
        let shown = PatternLook::at(look.load(Ordering::Relaxed));
        let gear_look = Arc::clone(&look);
        shown
            .shown(picker)
            .face_thumb_size(FIELD_THUMB)
            .default_open(DefaultOpen::None)
            .toolbar(true)
            .search(false)
            .tools(move |ui: &mut egui::Ui| gear(ui, &gear_look, picked))
    }
}

/// The gear button and its menu, at the end of the popup's toolbar. A view is shown from the next pass on; every
/// pick is left under `picked` for [`answer`].
fn gear(ui: &mut egui::Ui, look: &AtomicU8, picked_at: egui::Id) {
    let label = tl!("Pattern Options").to_string();
    let button = IconButton::new(IconId::new("settings")).label(label.clone()).tooltip(label.clone()).popup(PopupKind::Menu).show(ui);
    let shown = PatternLook::at(look.load(Ordering::Relaxed));
    let pending = tl!("Not available yet").to_string();
    let mut entries = vec![
        Entry::new(PatternGear::New, tl!("New Pattern…").to_string()),
        Entry::new(PatternGear::Rename, tl!("Rename Pattern…").to_string()).disabled_reason(pending.clone()),
        Entry::new(PatternGear::Delete, tl!("Delete Pattern…").to_string()),
        Entry::separator(),
    ];
    entries.extend(PatternLook::ALL.map(|each| Entry::new(PatternGear::Look(each), each.label()).checked(each == shown)));
    entries.extend([
        Entry::separator(),
        Entry::new(PatternGear::AppendDefaults, tl!("Append Default Patterns…").to_string()).disabled_reason(pending),
        Entry::new(PatternGear::Import, tl!("Import Patterns…").to_string()),
        Entry::new(PatternGear::Export, tl!("Export Selected Patterns…").to_string()),
    ]);
    let Some(picked) = Menu::new(label).opened_by(&button, Trigger::Press).pick(ui, &entries).picked else { return };
    if let PatternGear::Look(each) = picked {
        look.store(each.index(), Ordering::Relaxed);
    }
    ui.ctx().data_mut(|data| data.insert_temp(picked_at, Some(picked)));
}

/// The gear row picked in this pass, taken out of the egui context. The Layer Style pass takes it first thing, so a
/// pick left by a dialog that closes in the same pass never reaches a later dialog.
pub(super) fn take_pick(ctx: &egui::Context) -> Option<PatternGear> {
    take_pick_from(ctx, picked_id())
}

/// The gear row picked in this pass under `picked`, taken out of the egui context.
pub(crate) fn take_pick_from(ctx: &egui::Context, picked: egui::Id) -> Option<PatternGear> {
    ctx.data_mut(|data| data.remove_temp::<Option<PatternGear>>(picked)).flatten()
}

/// [`answer`] for the pattern field of the Pattern Fill dialog `dialog`, whose pattern is `held` and whose view is kept
/// under `remembered` ([`settings_for`]): the same commands. Delete asks first, as a child of the dialog, and
/// [`answer_delete`] then tells the dialog to move off the pattern.
pub(crate) fn answer_field(app: &mut PhotocraftApp, ctx: &egui::Context, picked: PatternGear, held: Option<String>, dialog: DialogId, remembered: egui::Id) {
    match picked {
        PatternGear::New => run(app, "pattern.presets.new", json!({})),
        PatternGear::Delete => match held {
            Some(pattern) => ask_to_delete(app, Asker::PatternFill(dialog), pattern),
            None => report(app, tl!("Choose a pattern first.").to_string()),
        },
        PatternGear::Look(look) => {
            ctx.data_mut(|data| {
                data.insert_temp(remembered, look);
            });
        }
        PatternGear::Import => import(app),
        PatternGear::Export => match held {
            Some(pattern) => export(app, pattern),
            None => report(app, tl!("Choose a pattern first.").to_string()),
        },
        // Disabled rows: the app has no command for them yet.
        PatternGear::Rename | PatternGear::AppendDefaults => {}
    }
}

/// Once per pass, after the Layer Style dialog `dialog` ran: the gear row `picked` in it, run with the Patterns
/// panel's commands. New defines a pattern as the panel's New does, Delete asks and then removes the field's pattern
/// from the library, Import reads a `.pat` file into the library and Export writes the field's pattern to one. A library
/// changed here shows in the field's popup at the next opening, as the dialog takes its patterns when it opens.
pub(super) fn answer(app: &mut PhotocraftApp, ctx: &egui::Context, picked: Option<PatternGear>, dialog: DialogId) {
    let Some(picked) = picked else { return };
    match picked {
        PatternGear::New => run(app, "pattern.presets.new", json!({})),
        PatternGear::Delete => match field_pattern(app, dialog) {
            Some((instance, pattern)) => ask_to_delete(app, Asker::Effect { dialog, instance }, pattern),
            None => report(app, tl!("Choose a pattern first.").to_string()),
        },
        PatternGear::Look(look) => {
            ctx.data_mut(|data| {
                data.insert_temp(look_id(), look);
            });
        }
        PatternGear::Import => import(app),
        PatternGear::Export => match field_pattern(app, dialog) {
            Some((_, pattern)) => export(app, pattern),
            None => report(app, tl!("Choose a pattern first.").to_string()),
        },
        // Disabled rows: the app has no command for them yet.
        PatternGear::Rename | PatternGear::AppendDefaults => {}
    }
}

/// The effect on the dialog's current page and the pattern its Pattern field shows: the one the
/// gear's Delete and Export act on. The page writes the pattern it shows into an empty value, so the value is empty
/// only while the picker has no pattern at all.
fn field_pattern(app: &PhotocraftApp, dialog: DialogId) -> Option<(EffectId, String)> {
    let draft = app.framework.dialogs.get_by_id::<HostedLayerStyle>(dialog)?.draft();
    let LayerStylePage::Effect(instance) = draft.page else { return None };
    match draft.style.effect(instance)?.params.get("pattern") {
        Some(StyleValue::Text(pattern)) if !pattern.is_empty() => Some((instance, pattern.clone())),
        _ => None,
    }
}

/// The first pattern of the picker's rows (`pattern_rows`): the first one of the first folder that holds one, else
/// the first pattern in no folder. What the page shows for an empty Pattern value.
fn first_shown(app: &PhotocraftApp) -> Option<String> {
    let patterns = super::picker_patterns(app);
    let known = |id: &String| patterns.iter().any(|pattern| &pattern.id == id);
    let groups = &app.session.presets().pattern_groups;
    groups
        .iter()
        .flat_map(|group| group.items.iter())
        .find(|id| known(id))
        .cloned()
        .or_else(|| patterns.iter().find(|pattern| !groups.iter().any(|group| group.items.contains(&pattern.id))).map(|pattern| pattern.id.clone()))
}

/// The pattern field whose gear asked to delete a pattern, and the dialog the question is a child of.
#[derive(Clone, Copy)]
enum Asker {
    /// The Pattern field of a Layer Style effect.
    Effect { dialog: DialogId, instance: EffectId },
    /// The Pattern Fill dialog's picker.
    PatternFill(DialogId),
}

impl Asker {
    /// The dialog the question closes with.
    fn dialog(self) -> DialogId {
        match self {
            Asker::Effect { dialog, .. } | Asker::PatternFill(dialog) => dialog,
        }
    }
}

/// The question Delete Pattern… asks before it removes `pattern` from the library, kept as the prompt's tag.
pub(super) struct PendingPatternDelete {
    asker: Asker,
    /// The library's entry as it was when the question was asked.
    pattern: Pattern,
}

/// Delete Pattern…: asks "Delete the pattern "<name>"?" with OK and Cancel, as the Tool Presets panel does. A pattern
/// removed from the library cannot be restored by Cancel or Undo, so nothing is deleted before OK ([`answer_delete`]).
/// `asker` is the field that asked and `key` its value, a pattern's id or name.
fn ask_to_delete(app: &mut PhotocraftApp, asker: Asker, key: String) {
    let Some(pattern) = photocraft_doc::pattern::find(&app.session.patterns.items, &key, &key).cloned() else {
        // Not in the library: the command deletes nothing and says why, so there is nothing to ask.
        return run(app, "pattern.presets.edit", json!({"action": "delete", "preset": key}));
    };
    // The library's own name: a copy the document holds can carry another one, and OK leaves that copy alone.
    let name = pattern.display_name().to_string();
    let prompt = StandardPrompt::custom(crate::i18n::fmt(tl!("Delete the pattern \"{name}\"?"), &[("name", &name)]))
        .title(tl!("Delete Pattern").to_owned())
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .tag(PendingPatternDelete { asker, pattern });
    // A child of the field's dialog, so it closes with it. One question at a time: with another one open, say why nothing happened rather than drop the request.
    if crate::dialogs::alerts::open_prompt_under(app, prompt, Some(asker.dialog())).is_err() {
        crate::dialogs::alerts::report_error(app, tl!("Answer the open question first, then delete the pattern again."));
    }
}

/// The answer of [`ask_to_delete`]'s question: OK deletes the pattern, Cancel leaves the library and the field alone.
/// A library entry renamed, replaced or removed while the question was open is not the one asked about, so OK refuses.
pub(crate) fn answer_delete(app: &mut PhotocraftApp, ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(PendingPatternDelete { asker, pattern }) = answer.take_tag::<PendingPatternDelete>() else { return false };
    if answer.choice == PromptChoice::Proceed {
        if app.session.patterns.items.contains(&pattern) {
            match asker {
                Asker::Effect { dialog, instance } => delete(app, dialog, instance, &pattern),
                Asker::PatternFill(dialog) => {
                    if remove(app, &pattern) {
                        crate::dialogs::pattern_fill_ui::deleted(app, ctx, dialog, &pattern);
                    }
                }
            }
        } else {
            crate::dialogs::alerts::report_error(app, tl!("The pattern changed. Choose it again to delete it."));
        }
    }
    true
}

/// Delete Pattern…: `pattern` out of the library, as the Patterns panel deletes it. A field still naming a pattern only
/// the library held can no longer be applied, so it moves to the picker's first pattern; OK would otherwise fail on it.
/// A field given another value while the question was open keeps it; one holding a name does not turn into another library
/// pattern of that name.
fn delete(app: &mut PhotocraftApp, dialog: DialogId, instance: EffectId, pattern: &Pattern) {
    // The field's value as the whole library resolves it, before the pattern leaves: an id of another pattern wins over a
    // name this one carries.
    let value = app
        .framework
        .dialogs
        .get_by_id::<HostedLayerStyle>(dialog)
        .and_then(|d| d.draft().style.effect(instance))
        .and_then(|effect| effect.params.get("pattern"));
    let now = match value {
        Some(StyleValue::Text(now)) => Some(now.clone()),
        _ => None,
    };
    let names_deleted =
        now.as_ref().is_some_and(|now| photocraft_doc::pattern::find(&app.session.patterns.items, now, now).is_some_and(|found| found.id == pattern.id));
    if let Err(error) = app.run("pattern.presets.edit", json!({"action": "delete", "preset": pattern.id})) {
        return report(app, error);
    }
    let Some(now) = now else { return };
    // A copy the document holds still answers to it.
    let in_document = app.session.active().is_some_and(|s| photocraft_doc::pattern::find(&s.doc.patterns, &now, &now).is_some());
    if !names_deleted || in_document {
        return;
    }
    let next = first_shown(app).unwrap_or_default();
    if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedLayerStyle>(dialog) {
        dialog.draft_mut().set_param(instance, "pattern", StyleValue::Text(next));
    }
}

/// Deletes `pattern` from the library, as the Patterns panel deletes it; a refusal goes to the status bar. Whether it
/// went.
fn remove(app: &mut PhotocraftApp, pattern: &Pattern) -> bool {
    match app.run("pattern.presets.edit", json!({"action": "delete", "preset": pattern.id})) {
        Ok(_) => true,
        Err(error) => {
            report(app, error);
            false
        }
    }
}

/// Runs `command`; a refusal goes to the status bar.
fn run(app: &mut PhotocraftApp, command: &str, params: Value) {
    if let Err(error) = app.run(command, params) {
        report(app, error);
    }
}

fn report(app: &mut PhotocraftApp, error: String) {
    app.ui.status = error;
    app.ui.status_error = true;
}

/// Import Patterns…: a `.pat` file into the library, through the same preset command as File › Open.
fn import(app: &mut PhotocraftApp) {
    let result = app.pick_file_bytes_filtered(&["pat"], |app, name, bytes| {
        let pat = std::path::Path::new(&name).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("pat"));
        if !pat {
            return Err(tl!("Choose a pattern file (.pat).").to_string());
        }
        crate::preset_files_ui::open(app, &name, &bytes).ok_or_else(|| tl!("Choose a pattern file (.pat).").to_string())??;
        Ok(Value::Null)
    });
    if let Err(error) = result
        && error != crate::file_dialog::CANCELLED
    {
        report(app, error);
    }
}

/// Export Selected Patterns…: the field's pattern to a `.pat` file the user names, through `pattern.export`.
fn export(app: &mut PhotocraftApp, pattern: String) {
    let name = app.session.patterns.items.iter().find(|held| held.id == pattern).map_or_else(|| tl!("Patterns").to_string(), |held| held.name.clone());
    let result = app.pick_save_unnamed(&format!("{name}.pat"), move |app, path| app.run("pattern.export", json!({"path": path, "patterns": [pattern]})));
    if let Err(error) = result
        && error != crate::file_dialog::CANCELLED
    {
        report(app, error);
    }
}
