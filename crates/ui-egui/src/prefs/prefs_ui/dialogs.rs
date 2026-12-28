//! The Edit-menu front end (`invoke`) and the Preferences window as a dialog on the framework's host.
//!
//! The window is a [`SettingsDocument`] over the engine's preferences, shown by `PreferencesWindow` once per pass
//! while its [`PrefsDialog`] is open. Apply and OK leave the keys they changed in the document and the dialog files
//! them; `take` writes just those through `prefs.set` and `prefs.reset`, so a value changed elsewhere while the
//! window is open survives. The dialog runs inside the host and has no app: `feed` hands it the app's facts before
//! each pass, and `take` carries its requests (edits, a colour to pick) out after it.

use std::sync::Arc;

use craft::behavior::IconId;
use craft::host::Host;
use craft::i18n::matcher::Matcher;
use craft::i18n::{Collator, Folder, Lang};
use craft::theme::variant::Tone;
use craft::theme::{Rgba, Srgba};
use craft::ui::contract::Bind;
use craft::ui::dialog::{Alert, DialogId, DialogResult, DialogStack, PromptChoice, StackDialog, StandardPrompt, dialog_id};
use craft::ui::patterns::preferences::{
    Closed, PageArrangement, PageInfo, PageSpec, PrefValue, PreferencesDraft, PreferencesLayout, PreferencesModel, PreferencesState, PreferencesWindow,
    RowKind, SettingRule, SettingsDocument, SettingsDraft, StandardPage, Suggestion, results,
};
use craft::ui::runtime::env::{Label, Word, Words, WordsOverride, with_env};
use craft::ui::runtime::memory::SaveKey;
use craft::ui::runtime::requests::ColorRequest;
use photocraft_engine::prefs::{AppearanceMode, GuidesGridAndSlices, HighlightColor, Interface, SECTIONS, TransparencyAndGamut, Workspace};
use serde_json::{Value, json};

use super::custom_rows::{COLUMN_WIDTH, PRINT_RESOLUTION, PrefsCustom, RangeNotice};
use super::fields::{PrefPages, rules};
use crate::PhotocraftApp;
use crate::color_picker_ui::PickWindow;

/// The document the window edits between passes. The custom rows borrow the app, so each pass attaches `PrefsCustom`
/// for its own duration and takes it off again before the app is used mutably.
type Doc = SettingsDocument<PrefPages, ()>;

/// The window's document with the Units & Rulers groups in two columns (#26003), which a settings document has no rule
/// for: Units over Column Size in the first, New Document Preset Resolutions over Point/Pica Size in the second.
/// Everything else is the document's.
struct PageColumns<'a>(&'a mut SettingsDocument<PrefPages, PrefsCustom>);

impl PreferencesModel for PageColumns<'_> {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        let mut pages = PreferencesModel::pages(&*self.0);
        if let Some(page) = pages.iter_mut().find(|page| page.id == "unitsAndRulers") {
            page.arrangement = PageArrangement::Two;
            // Each group goes to the column that is shorter so far, the first on a tie, so the columns' groups take
            // turns: the group of the resolutions comes before Column Size.
            let of = |key: &str| page.groups.iter().position(|group| group.rows.iter().any(|row| row.key == key));
            if let (Some(column), Some(resolutions)) = (of(COLUMN_WIDTH), of(PRINT_RESOLUTION))
                && column < resolutions
            {
                page.groups.swap(column, resolutions);
            }
        }
        pages
    }

    fn set(&mut self, key: &str, value: PrefValue) {
        self.0.set(key, value);
    }

    fn set_color(&mut self, key: &str, color: Srgba) {
        self.0.set_color(key, color);
    }

    fn custom_row(&mut self, ui: &mut egui::Ui, key: &str) -> bool {
        self.0.custom_row(ui, key)
    }

    fn custom_page(&mut self, ui: &mut egui::Ui, page: &str) -> bool {
        self.0.custom_page(ui, page)
    }

    fn reset_page(&mut self, page: &str) {
        self.0.reset_page(page);
    }

    fn nested(&mut self, ui: &mut egui::Ui) {
        self.0.nested(ui);
    }

    fn nested_open(&self) -> bool {
        self.0.nested_open()
    }
}

impl PreferencesDraft for PageColumns<'_> {
    fn differs(&self) -> bool {
        self.0.differs()
    }

    fn ok_blocked(&self) -> Option<Label> {
        self.0.ok_blocked()
    }

    fn apply(&mut self) -> Result<(), String> {
        self.0.apply()
    }

    fn cancel(&mut self) {
        self.0.cancel();
    }
}

/// The dialog preference that keeps "Don't show again" for the "Do not append copy" warning.
const NO_COPY_WARNING_PREF: &str = "fileHandling.doNotAppendCopy.warning";

// ------------------------------------------------------------------ menu routing

/// Shell front ends for Edit-menu commands invoked without parameters (dialogs, pickers).
/// `None` when `id` isn't handled here.
pub fn invoke(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str, params: &Value) -> Option<Result<Value, String>> {
    let empty = params.as_object().is_none_or(|o| o.is_empty());
    if !empty {
        return None;
    }
    if let Some(section) = id.strip_prefix("edit.preferences.") {
        open_preferences(app, section);
        // The id `ui.inspect` lists the window under, as every hosted dialog replies (#15544); the status says why it
        // did not open.
        let opened = app.framework.dialogs.get::<PrefsDialog>().map(|d| json!({"dialog": d.id().value().to_string()}));
        return Some(opened.ok_or_else(|| app.ui.status.clone()));
    }
    let dialog = |d: Result<DialogId, String>| Some(d.map(|d| json!({"dialog": d.value().to_string()})));
    match id {
        "edit.keyboardShortcuts" => {
            super::shortcuts::open(app, 0);
            Some(Ok(super::shortcuts::control_reply()))
        }
        "edit.menus" => {
            super::shortcuts::open(app, 1);
            Some(Ok(super::shortcuts::control_reply()))
        }
        photocraft_engine::prefs::save_formats::COMMAND => dialog(Ok(crate::dialogs::save_formats_customize::open(app))),
        // Its own dialog, Customize Toolbar (#14616), as in the reference application; the rail's "…" button opens it too.
        "edit.toolbar" => Some(Ok(json!({"dialog": super::customize_toolbar::open(app).value().to_string()}))),
        "edit.colorSettings" => {
            // What Monitor Profile resolves to, so a fallback to sRGB is visible (#569): read the displays again now. The
            // dialog draws the line from the note's cell, which `read_now` fills before the dialog's first frame.
            crate::monitor_status::read_now(app);
            dialog(crate::filter_dialog::open(app, "edit.colorSettings"))
        }
        "edit.findAndReplaceText"
            if app
                .session
                .active()
                .is_some_and(|st| st.doc.walk().iter().all(|(_, _, layer)| !matches!(layer.content, photocraft_doc::LayerContent::Text(_)))) =>
        {
            Some(Ok(Value::Null))
        }
        crate::dialogs::find_replace_ui::COMMAND => Some(crate::dialogs::find_replace_ui::open(app)),
        // A path with no area opens no dialog, as in Photoshop (#14295): an alert, or nothing for a subtract-only path.
        "edit.defineCustomShape"
            if app.session.is_enabled_with(id, &custom_shape_params(app))
                && photocraft_engine::edit_menu_cmds::define_custom_shape_refusal(&app.session, crate::menus::targeted_custom_shape_path(app).as_deref())
                    .is_some() =>
        {
            let refusal =
                photocraft_engine::edit_menu_cmds::define_custom_shape_refusal(&app.session, crate::menus::targeted_custom_shape_path(app).as_deref());
            if refusal == Some(photocraft_engine::edit_menu_cmds::ShapeRefusal::Empty) {
                let _ = crate::dialogs::alerts::alert(app, tl!("Could not define the custom shape because the current path is empty."));
            }
            Some(Ok(json!({})))
        }
        "edit.fade" | "edit.defineBrushPreset" | "edit.defineCustomShape" | "edit.autoAlignLayers" | "edit.autoBlendLayers" => {
            // Define Custom Shape judges and stores the path targeted in the Paths panel, as the menu item does.
            let params = custom_shape_params(app);
            if !app.session.is_enabled_with(id, &params) {
                return Some(Err(photocraft_engine::commands::find(id)
                    .map_or("not available".into(), |c| format!("{} is not available right now", c.label.trim_end_matches('…')))));
            }
            // Auto-Blend Layers: the Blend Method radios with their pictures and the two boxes (#14207).
            if id == crate::dialogs::auto_blend_ui::COMMAND {
                return dialog(Ok(crate::dialogs::auto_blend_ui::open(app)));
            }
            if id == "edit.defineBrushPreset" {
                dialog(crate::filter_dialog::open_define_brush_preset(app))
            } else {
                dialog(crate::filter_dialog::open(app, id))
            }
        }
        // Photoshop's Content-Aware Fill workspace (caf_ui); the engine command with params
        // still runs directly.
        "edit.contentAwareFill" => Some(crate::caf_ui::open(app).map(|_| json!({"contentAwareFill": crate::caf_ui::describe(app)}))),
        // Photoshop has no dialog: the menu opens the scale box (with params: the engine).
        crate::cas_transform::COMMAND => Some(crate::cas_transform::begin(app, ctx)),
        "edit.presets.presetManager" => Some(Ok(json!({"dialog": super::presets::open_manager(app).value().to_string()}))),
        "edit.presets.migratePresets" => dialog(open_nothing_to_migrate(app)),
        "edit.presets.exportImportPresets" => Some(Ok(json!({"dialog": super::presets::open_io(app).value().to_string()}))),
        _ => None,
    }
}

/// Migrate Presets without a file: installed versions share one settings folder, so an upgrade leaves nothing to bring
/// over, and an information box says so (#30854); no other folder is searched. No `PROMPTS` row takes
/// its answer: OK and Escape only close it.
fn open_nothing_to_migrate(app: &mut PhotocraftApp) -> Result<DialogId, String> {
    let prompt = StandardPrompt::custom(tl!("There are no presets to migrate from an earlier version."))
        .title(tl!("PhotoCraft"))
        .icon(IconId::new("info"))
        .button(PromptChoice::Proceed, tl!("OK"));
    crate::dialogs::alerts::open_prompt(app, prompt).map_err(|_| tl!("Another question is open.").to_owned())
}

// ------------------------------------------------------------------ the window

/// The edits Apply or OK made, as the `values` of `prefs.set` and the paths `prefs.reset` takes.
type Edits = (Value, Vec<String>);

/// What OK answers with: the edits the window made that no pass has handed on yet, and the range alert of a value
/// clamped in the pass that closed it (Enter in a field is also the window's OK).
pub(crate) struct PrefsAnswer(Vec<Edits>, Option<RangeNotice>);

/// The open Preferences window, a dialog on the framework's host under the key `preferences`.
pub(crate) struct PrefsDialog {
    // Reopening Preferences reuses its dialog ID. An outstanding picker belongs to this instance only.
    instance: Arc<()>,
    /// The saved values, the draft and the rows' rules. Taken out while a pass runs, because the custom rows attach to
    /// it by value.
    doc: Option<Doc>,
    /// The page, search text and Apply error the window keeps.
    state: PreferencesState,
    /// The page the last pass drew. A search that hides the chosen page (`state.selected`) shows another one.
    shown_page: Option<String>,
    /// The engine's preferences revision the document was last based on.
    saved_rev: u64,
    /// How many languages the picker lists.
    languages: usize,
    /// The language the document's labels are in: the draft's language, which previews before Apply.
    labels: Lang,
    /// The app's own language, whose rules the window's search matches and sorts by whatever the draft previews.
    host_lang: Lang,
    /// Cached framework words for that same draft language, including the footer and window title.
    words: Arc<Words>,
    /// What the custom rows read from the app, as of the last `feed`.
    custom: PrefsCustom,
    /// The colour row whose swatch was pressed, until `take` opens the picker for it.
    pick: Option<ColorRequest>,
    /// The transparency grid pair shown when its picker opened: a preset saved meanwhile does not mix into the edit.
    grid_pair: Option<[[u8; 3]; 2]>,
    /// A typed value a custom row could not keep, until `take` opens its alert.
    range_alert: Option<RangeNotice>,
    /// "Do not append copy" was ticked in a pass, until `take` opens its warning.
    no_copy_ticked: bool,
    /// The edits Apply or OK made, until `take` writes them.
    edits: Vec<Edits>,
}

impl PrefsDialog {
    /// Moves the keys the document's last Apply changed into `edits`.
    fn file_edits(&mut self) {
        if let Some(edits) = self.doc.as_mut().and_then(Doc::take_applied_edits) {
            self.edits.push(PrefPages::edits_to_values(edits));
        }
    }

    /// After a refused write, takes the engine's preferences (revision `rev`) back as the document's saved base and
    /// keeps the draft, so the rows the engine did not save stay changed: a rebase keeps them as the user's edits, and
    /// the next Apply or OK writes what they show then, failing again while the refusal holds (#26500).
    fn keep_unsaved(&mut self, rev: u64, committed: PrefPages) {
        let Some(doc) = self.doc.as_mut() else { return };
        let draft = doc.draft().clone();
        if doc.rebase(committed).is_ok() {
            *doc.draft_mut() = draft;
            self.saved_rev = rev;
        }
    }

    /// Every setting the search text matches, in the order the search's results panel lists them.
    fn results(&self) -> Vec<Suggestion> {
        let Some(doc) = self.doc.as_ref().filter(|_| !self.state.search.trim().is_empty()) else { return Vec::new() };
        let code = crate::i18n::framework_i18n().code(self.host_lang);
        let collator = Collator::new(code);
        results(&doc.pages(), &Matcher::new(&Folder::new(code), self.state.search.trim()), |a, b| collator.compare(a, b))
    }

    /// Applies the draft as the Apply button does. `Err` when a dialog the window opened is still open or the
    /// draft doesn't fit the settings; the message also shows in the window's footer.
    fn apply(&mut self) -> Result<(), String> {
        let Some(doc) = self.doc.take() else { return Err("Preferences is not open".into()) };
        let mut with_custom = doc.custom(self.custom.clone());
        let applied = if let Some(refusal) = self.custom.nested_refusal() { Err(refusal.to_string()) } else { with_custom.apply() };
        self.doc = Some(with_custom.custom(()));
        self.file_edits();
        self.state.error = applied.as_ref().err().cloned();
        applied
    }

    /// Updates what the window reads of the app before a pass: the custom rows' facts, the saved values (an unedited row
    /// follows them; `Err` from the rebase keeps the document as it was) and the labels' language.
    /// `offered` is how many languages the interface can be shown in now, with the rules made again when that changed.
    fn feed(&mut self, custom: PrefsCustom, saved: Option<(u64, PrefPages)>, offered: Option<(usize, Vec<SettingRule>)>, host: &Host) {
        self.custom = custom;
        let Some(mut doc) = self.doc.take() else { return };
        if let Some((languages, rules)) = offered {
            doc = doc.rules(rules);
            self.languages = languages;
        }
        if let Some((rev, pages)) = saved {
            let _ = doc.rebase(pages);
            self.saved_rev = rev;
        }
        self.host_lang = host.lang();
        // The draft's language previews inside the window; the main window keeps the committed one.
        let wanted = draft_language(&doc).map_or_else(|| host.lang(), |code| language_of(host, &code));
        if wanted != self.labels {
            doc = doc.pages(pages_with_agents(wanted, &self.custom, host));
            doc.relabel(&host.with_lang(wanted));
            self.labels = wanted;
            self.words = Arc::new(Words::from_i18n(Arc::clone(crate::i18n::framework_i18n()), wanted));
        }
        self.doc = Some(doc);
    }
}

impl StackDialog for PrefsDialog {
    type Result = PrefsAnswer;

    fn id(&self) -> DialogId {
        dialog_id("photocraft.preferences")
    }

    fn key(&self) -> Option<&str> {
        Some("preferences")
    }

    /// A pass applies only its own output: `pick_color`, `closed` and the applied edits are each filed once, so a second
    /// pass in the same frame, which gets no input, files nothing again.
    fn show(&mut self, ui: &mut egui::Ui, _stack: &DialogStack) -> Option<DialogResult<PrefsAnswer>> {
        let doc = self.doc.take()?;
        let overlay_before = draft_overlay_key(doc.draft());
        let theme_before = theme_picks(doc.draft());
        let no_copy_before = no_copy(doc.draft());
        let mut with_custom = doc.custom(self.custom.clone());
        // Relabeling the document covers its rows, but the framework draws its footer/title from Env.
        // Scope those words to the draft as well, without changing the main window's language.
        let words = Arc::clone(&self.words);
        let out = with_env(
            ui,
            |set| set.words = Some(WordsOverride::Replace(words)),
            |ui| {
                PreferencesWindow::new(Bind::bound(&mut self.state))
                    // The reference application's layout: framed page list and groups, OK, Cancel, Prev and Next
                    // in a column at the right (#17014).
                    .layout(PreferencesLayout::Classic)
                    .remember(SaveKey::new("photocraft.preferences"))
                    .show(ui, &mut PageColumns(&mut with_custom))
            },
        );
        // The next frame starts in the theme picked in this one (`framework_before_input`).
        if out.closed.is_some() || draft_overlay_key(with_custom.draft()) != overlay_before || theme_picks(with_custom.draft()) != theme_before {
            ui.ctx().request_repaint();
        }
        self.shown_page.clone_from(&out.page);
        // Only a tick in the window warns: `prefs.set` and a rebase change the draft outside a pass.
        self.no_copy_ticked |= !no_copy_before && no_copy(with_custom.draft());
        self.doc = Some(with_custom.custom(()));
        if let Some(request) = out.pick_color.or_else(|| self.custom.take_pending_color()) {
            self.pick = Some(request);
        }
        if let Some(notice) = ui.data_mut(|data| data.remove_temp::<RangeNotice>(super::custom_rows::range_alert_id())) {
            self.range_alert = Some(notice);
        }
        self.file_edits();
        out.closed.map(|closed| match closed {
            Closed::Ok => DialogResult::Ok(PrefsAnswer(std::mem::take(&mut self.edits), self.range_alert.take())),
            _ => DialogResult::Cancel,
        })
    }

    fn cancelled(&mut self, ctx: &egui::Context) {
        ctx.request_repaint();
    }

    fn confirm(&mut self, ctx: &egui::Context) -> Option<PrefsAnswer> {
        self.apply().ok()?;
        ctx.request_repaint();
        Some(PrefsAnswer(std::mem::take(&mut self.edits), self.range_alert.take()))
    }

    fn json_fields(&self) -> Option<Value> {
        let results: Vec<Value> =
            self.results().iter().map(|found| json!({"page": found.page, "key": found.key, "label": found.label, "description": found.description})).collect();
        let mut values = self.doc.as_ref()?.draft().to::<Value>()?;
        if let Some(general) = values.get_mut("general").and_then(Value::as_object_mut) {
            general.remove("resetWarningDialogs");
        }
        if let Some(workspace) = values.get_mut("workspace").and_then(Value::as_object_mut) {
            workspace.remove("restoreDefaultWorkspaces");
        }
        // The Notifications page's two lines have no setting behind them (#17388); keep them out of what
        // a control client reads and might write back.
        if let Some(notifications) = values.get_mut("notifications").and_then(Value::as_object_mut) {
            notifications.remove("intro");
            notifications.remove("systemAlerts");
        }
        Some(json!({"values": values, "page": self.state.selected, "search": self.state.search, "results": results}))
    }

    fn set_json_field(&mut self, ctx: &egui::Context, field: &str, mut value: Value) -> Result<(), String> {
        match field {
            "values" => {
                // The draft waits for History Log's save dialog as the window does (#25940).
                if let Some(refusal) = super::custom_rows::log_file_pick_refusal(ctx) {
                    return Err(refusal.to_string());
                }
                if let Some(general) = value.get_mut("general").and_then(Value::as_object_mut) {
                    general.insert("resetWarningDialogs".into(), json!(false));
                }
                if let Some(workspace) = value.get_mut("workspace").and_then(Value::as_object_mut) {
                    workspace.insert("restoreDefaultWorkspaces".into(), json!(false));
                }
                self.doc.as_mut().ok_or("Preferences is not open")?.draft_mut().replace(&value).map_err(|e| format!("`values` is not valid: {e}"))?;
                ctx.request_repaint();
                Ok(())
            }
            // A page picked over automation shows as a pick from the search suggestions does: the typed search
            // stays and the list closes (#18242).
            "page" => {
                self.state.pick_page(value.as_str().ok_or("`page` is not valid: not text")?);
                Ok(())
            }
            "search" => {
                value.as_str().ok_or("`search` is not valid: not text")?.clone_into(&mut self.state.search);
                Ok(())
            }
            // One of `results`, by its key: what a pick in the search's results panel does (#25898).
            "result" => {
                let key = value.as_str().ok_or("`result` is not valid: not text")?;
                let found = self.results().into_iter().find(|found| found.key == key);
                let found = found.ok_or_else(|| format!("`{key}` is not one of the `results` of the search"))?;
                self.state.pick_result(&found.page, &found.key);
                ctx.request_repaint();
                Ok(())
            }
            _ => Err(format!("the Preferences window has no field `{field}`")),
        }
    }
}

/// Whether the Preferences window is open.
pub fn window_open(app: &PhotocraftApp) -> bool {
    app.framework.dialogs.is_open::<PrefsDialog>()
}

/// The open draft the canvas reads for grid and slice display. Guides stay tied to the saved settings.
pub(crate) fn overlay_preview(app: &PhotocraftApp) -> Option<GuidesGridAndSlices> {
    app.framework.dialogs.get::<PrefsDialog>()?.doc.as_ref()?.draft().get("guidesGridAndSlices")
}

/// Whether document tabs are drawn large: the open Preferences draft while the window is open,
/// else the saved setting (#26017).
pub(crate) fn large_tabs(app: &PhotocraftApp) -> bool {
    app.framework
        .dialogs
        .get::<PrefsDialog>()
        .and_then(|dialog| draft_large_tabs(dialog.doc.as_ref()?.draft()))
        .unwrap_or(app.session.prefs().workspace.large_tabs)
}

fn draft_large_tabs(draft: &SettingsDraft) -> Option<bool> {
    draft.get::<Workspace>("workspace").map(|workspace| workspace.large_tabs)
}

/// The open draft of the canvas checkerboard. Gamut warnings use the saved settings.
pub(crate) fn transparency_grid_preview(app: &PhotocraftApp) -> Option<TransparencyAndGamut> {
    app.framework.dialogs.get::<PrefsDialog>()?.doc.as_ref()?.draft().get("transparencyAndGamut")
}

/// The appearance mode, themes and Highlight Color picked in the open Preferences window and not saved yet; `None` for one not edited.
#[derive(PartialEq)]
pub(super) struct ThemePreview {
    mode: Option<AppearanceMode>,
    light: Option<String>,
    dark: Option<String>,
    highlight: Option<HighlightColor>,
}

impl ThemePreview {
    /// `saved` with the picks over it. What was not picked stays the saved value, so a theme change made elsewhere
    /// while the window is open shows at once, also before the window's document has followed it (#11120).
    pub(super) fn over(self, saved: &Interface) -> Interface {
        let mut shown = saved.clone();
        if let Some(mode) = self.mode {
            shown.appearance_mode = mode;
        }
        if let Some(light) = self.light {
            shown.light_theme = light;
        }
        if let Some(dark) = self.dark {
            shown.dark_theme = dark;
        }
        if let Some(highlight) = self.highlight {
            shown.highlight_color = highlight;
        }
        shown
    }
}

/// The theme picks of the open Preferences window, which the whole app shows until OK, Apply or Cancel (#25942).
/// `None` when it is closed.
pub(super) fn theme_preview(app: &PhotocraftApp) -> Option<ThemePreview> {
    let doc = app.framework.dialogs.get::<PrefsDialog>()?.doc.as_ref()?;
    let (picks, saved) = (theme_picks(doc.draft()), doc.saved().interface());
    Some(ThemePreview {
        mode: picks.mode.filter(|mode| *mode != saved.appearance_mode),
        light: picks.light.filter(|light| *light != saved.light_theme),
        dark: picks.dark.filter(|dark| *dark != saved.dark_theme),
        highlight: picks.highlight.filter(|highlight| *highlight != saved.highlight_color),
    })
}

/// The draft's appearance mode, themes and Highlight Color. Read key by key, so a draft value another row holds and the settings can't
/// take does not stop the preview. A control client may set a name from before theme ids, which saving reads as its id.
fn theme_picks(draft: &SettingsDraft) -> ThemePreview {
    let theme = |key: &str| draft.get::<String>(key).map(|name| photocraft_engine::prefs::theme_ids::id_of(&name));
    ThemePreview {
        mode: draft.get("interface.appearanceMode"),
        light: theme("interface.lightTheme"),
        dark: theme("interface.darkTheme"),
        highlight: draft.get("interface.highlightColor"),
    }
}

/// The grid, slice, transparency and Large Tabs values a memoized document area shows while Preferences is open.
pub(crate) fn overlay_preview_key(app: &PhotocraftApp) -> Option<u128> {
    app.framework.dialogs.get::<PrefsDialog>().and_then(|dialog| draft_overlay_key(dialog.doc.as_ref()?.draft()))
}

/// Whether the draft has "Do not append copy" ticked.
fn no_copy(draft: &SettingsDraft) -> bool {
    draft.get::<bool>("fileHandling.doNotAppendCopy") == Some(true)
}

fn draft_overlay_key(draft: &SettingsDraft) -> Option<u128> {
    // Each part counts on its own: a draft without a guides section still keys the Large Tabs preview.
    let guides = draft
        .get::<GuidesGridAndSlices>("guidesGridAndSlices")
        .map(|g| (g.grid_color, g.grid_style.name(), g.gridline_every.to_bits(), g.grid_unit.name(), g.subdivisions, g.slice_color, g.show_slice_numbers));
    let checker = draft.get::<TransparencyAndGamut>("transparencyAndGamut").map(|t| (t.grid_size.name(), t.colors()));
    let large_tabs = draft_large_tabs(draft);
    if guides.is_none() && checker.is_none() && large_tabs.is_none() {
        return None;
    }
    Some(craft::ui::contract::MemoKey::of(&(guides, checker, large_tabs)))
}

/// Opens Edit › Preferences on `section` (`general` for an unknown one). With the window open only its page changes.
pub fn open_preferences(app: &mut PhotocraftApp, section: &str) {
    let section = if SECTIONS.iter().any(|(id, _)| *id == section) { section } else { "general" };
    if let Some(open) = app.framework.dialogs.get_mut::<PrefsDialog>() {
        open.state.selected = section.to_string();
        return;
    }
    super::fields::raw_workflow_presets::forget_prompt(app.ctx());
    super::fields::raw_opening_defaults::forget_controls(app.ctx());
    super::custom_rows::forget_scratch_disk_selection(app.ctx());
    super::custom_rows::forget_advanced_gpu(app.ctx());
    super::custom_rows::forget_memory_amount(app.ctx());
    // A save dialog a closed window left out is not this window's to answer: its answer would land on a draft that
    // never asked for the file.
    super::custom_rows::drop_stray_log_file_pick(app.ctx(), app.framework.host().files(), false);
    let doc = match SettingsDocument::new(PrefPages::of(app.session.prefs())) {
        Ok(doc) => doc,
        Err(error) => {
            app.ui.status = error.to_string();
            return;
        }
    };
    let host = Arc::clone(app.framework.host());
    let custom = PrefsCustom::new(app, false);
    let doc = doc.pages(pages_with_agents(host.lang(), &custom, &host)).rules(rules(app.ctx())).custom_page("cursors");
    // Agents reach the desktop app only; the web build shows the settings it had before as rows.
    #[cfg(not(target_arch = "wasm32"))]
    let doc = doc.custom_page(super::custom_rows::AGENTS_PAGE);
    let mut doc = doc;
    doc.relabel(&host);
    let mut state = PreferencesState::default();
    state.selected = section.to_string();
    let saved_rev = app.session.prefs.rev();
    let words = Arc::new(Words::from_i18n(Arc::clone(crate::i18n::framework_i18n()), host.lang()));
    let dialog = PrefsDialog {
        instance: Arc::new(()),
        doc: Some(doc),
        state,
        shown_page: None,
        saved_rev,
        languages: crate::i18n::Lang::all().count(),
        labels: host.lang(),
        host_lang: host.lang(),
        words,
        custom,
        pick: None,
        grid_pair: None,
        range_alert: None,
        no_copy_ticked: false,
        edits: Vec::new(),
    };
    app.framework.dialogs.open(dialog);
}

/// [`preference_pages`] with the settings the Agents page draws in this app, for the search.
fn pages_with_agents(lang: Lang, custom: &PrefsCustom, host: &Host) -> Vec<PageInfo> {
    let pages = preference_pages(lang);
    // The web build shows that page's settings as rows.
    #[cfg(not(target_arch = "wasm32"))]
    let pages = pages
        .into_iter()
        .map(|page| if page.id == super::custom_rows::AGENTS_PAGE { page.settings(custom.agents_settings(host.app().name)) } else { page })
        .collect();
    #[cfg(target_arch = "wasm32")]
    let _ = (custom, host);
    pages
}

pub(crate) fn preference_pages(lang: craft::i18n::Lang) -> Vec<PageInfo> {
    let app_lang = crate::i18n::Lang::from_code(crate::i18n::framework_i18n().code(lang)).unwrap_or(crate::i18n::Lang::EN);
    let mut pages: Vec<_> = StandardPage::ALL
        .into_iter()
        .map(|page| match page {
            StandardPage::Integrations => {
                PageInfo::new("integrations", crate::i18n::tr_id(app_lang, "edit.preferences.integrations", "AI Integrations…").trim_end_matches('…'))
                    .search_words([Word::plain("AI Integrations")])
            }
            // Search also finds Units & Rulers by its groups and by the names its rows had before (#26003).
            StandardPage::UnitsAndRulers => page.info().search_words(
                ["Column Size", "New Document Preset Resolutions", "Point/Pica Size", "Type units", "Column width", "Point size"].map(Word::plain),
            ),
            // Cursors draws its own rows, so Search needs their words to find it by a setting (#19430).
            StandardPage::Cursors => {
                page.info().search_words(super::custom_rows::CURSORS_SEARCH_WORDS.iter().copied()).settings(super::custom_rows::cursors_settings())
            }
            // History Log is one group the app draws, in place of its generated rows (#25940); its title names Content Credentials too (#16838).
            StandardPage::HistoryLog => page_info(page).search_words(super::custom_rows::HISTORY_LOG_SEARCH_WORDS.iter().copied()),
            _ => page.info(),
        })
        .collect();
    // The reference application's page order puts Notifications between Workspace and Tools (#17388); the framework
    // has no such standard page, so the app adds it to its list and the sort below places it.
    if !pages.iter().any(|page| page.id == "notifications") {
        pages.push(PageInfo::new("notifications", "Notifications"));
    }
    pages.sort_by_key(|page| SECTIONS.iter().position(|(id, _)| *id == page.id).unwrap_or(SECTIONS.len()));
    pages
}

/// The language the draft's `interface.language` names, as the code stored in the draft.
fn draft_language(doc: &Doc) -> Option<String> {
    doc.pages().iter().filter(|page| page.id == "interface").flat_map(|page| page.groups.iter()).flat_map(|group| group.rows.iter()).find_map(|row| match &row
        .kind
    {
        RowKind::Choice { value, .. } if row.key == "interface.language" => Some((*value).to_string()),
        _ => None,
    })
}

/// The language `code` stands for, `host`'s own where it names none.
fn language_of(host: &Host, code: &str) -> Lang {
    let Some(i18n) = host.i18n_shared() else { return host.lang() };
    // As the interface resolves it, which on the web leaves out languages it has no font for.
    let lang = if code == "auto" { Some(crate::i18n::system_lang()) } else { crate::i18n::Lang::from_code(code) };
    lang.and_then(|lang| i18n.from_code(lang.code())).unwrap_or_else(|| host.lang())
}

/// Writes the keys Apply or OK changed through the engine, and returns the `prefs.set` reply. Only these keys go,
/// so a setting changed elsewhere while the window is open is not overwritten. Keys Reset Section removed go through
/// `prefs.reset`.
fn write_edits(app: &mut PhotocraftApp, (values, resets): Edits) -> Result<Value, String> {
    let mut reply = json!({});
    if values.as_object().is_some_and(|map| !map.is_empty()) {
        reply = app.run("prefs.set", json!({"values": values}))?;
    }
    for path in resets {
        app.run("prefs.reset", json!({"path": path}))?;
    }
    Ok(reply)
}

/// Writes every batch of edits; the reply of the last `prefs.set`. The first refusal stops the rest: the open window
/// keeps every row the engine did not save as changed, for its next Apply or OK.
fn write_all(app: &mut PhotocraftApp, batches: Vec<Edits>) -> Result<Value, String> {
    let mut reply = json!({});
    for edits in batches {
        match write_edits(app, edits) {
            Ok(written) => reply = written,
            Err(error) => {
                let (rev, committed) = (app.session.prefs.rev(), PrefPages::of(app.session.prefs()));
                if let Some(dialog) = app.framework.dialogs.get_mut::<PrefsDialog>() {
                    dialog.keep_unsaved(rev, committed);
                }
                return Err(error);
            }
        }
    }
    Ok(reply)
}

/// Hands the open window what it reads of the app, before the host runs it.
pub(crate) fn feed(app: &mut PhotocraftApp) {
    let Some((shown_rev, shown_languages)) = app.framework.dialogs.get::<PrefsDialog>().map(|d| (d.saved_rev, d.languages)) else { return };
    let custom = PrefsCustom::new(&*app, crate::color_picker_ui::window_picker_open(app, PickWindow::Preferences));
    let rev = app.session.prefs.rev();
    let saved = (rev != shown_rev).then(|| (rev, PrefPages::of(app.session.prefs())));
    // On the web the host's font list can arrive while the window is open and add languages to its picker.
    let languages = crate::i18n::Lang::all().count();
    let offered = (languages != shown_languages).then(|| (languages, rules(app.ctx())));
    let host = Arc::clone(app.framework.host());
    if saved.is_some() || offered.is_some() {
        app.ctx().request_repaint();
    }
    if let Some(dialog) = app.framework.dialogs.get_mut::<PrefsDialog>() {
        dialog.feed(custom, saved, offered, &host);
    }
}

/// Carries the window's requests out after a host pass: the answer it ended with, the edits Apply filed, the colour
/// picker its swatch asked for and the picker's answer. A window that is gone takes its picker with it.
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let mut confirmed = false;
    let log_page_shown = app.framework.dialogs.get::<PrefsDialog>().is_some_and(|dialog| dialog.shown_page.as_deref() == Some("historyLog"));
    if super::custom_rows::drop_stray_log_file_pick(ctx, app.framework.host().files(), log_page_shown)
        && let Some(doc) = app.framework.dialogs.get_mut::<PrefsDialog>().and_then(|dialog| dialog.doc.as_mut())
    {
        super::custom_rows::log_destination_needs_file(doc.draft_mut());
    }
    let (mut batches, mut range_alert) = match app.framework.dialogs.take::<PrefsDialog>() {
        Some(DialogResult::Ok(PrefsAnswer(edits, range_alert))) => {
            confirmed = true;
            (edits, range_alert)
        }
        _ => (Vec::new(), None),
    };
    let mut picked = None;
    let mut no_copy_warning = None;
    if let Some(dialog) = app.framework.dialogs.get_mut::<PrefsDialog>() {
        batches.append(&mut dialog.edits);
        picked = dialog.pick.take();
        if let Some((request, doc)) = picked.as_ref().zip(dialog.doc.as_ref()) {
            dialog.grid_pair = super::custom_rows::grid_pair_for(doc.draft(), &request.key);
        }
        range_alert = dialog.range_alert.take().or(range_alert);
        no_copy_warning = std::mem::take(&mut dialog.no_copy_ticked).then(|| dialog.id());
    } else {
        crate::color_picker_ui::cancel_window_picker(app, ctx, PickWindow::Preferences);
    }
    if let Some(request) = picked {
        crate::color_picker_ui::open_for_window(app, PickWindow::Preferences, request);
    }
    if super::fields::raw_opening_defaults::take_import_request(ctx) && window_open(app) {
        import_raw_develop_preset(app);
    }
    // The messages below show over the window while it is open; one that closed in this pass leaves them to the main window.
    let window = app.framework.dialogs.get::<PrefsDialog>().map(StackDialog::id);
    if let Some(notice) = range_alert {
        let alert =
            if notice.error_icon { Alert::new(notice.title, Label::Empty).tone(Tone::Bad, notice.message) } else { Alert::new(notice.title, notice.message) };
        let _ = crate::dialogs::alerts::show_under(app, alert, window);
    }
    // Without " copy", Save a Copy proposes the original's own name, so ticking the box warns once over the window
    // (#25907). The box stays ticked whatever the answer.
    if let Some(window) = no_copy_warning {
        let message = tl!(
            "Save a Copy will stop adding \"copy\" to the suggested file name. If the copy has the same file name and folder as another document, saving it can accidentally overwrite that document and cause loss of work."
        );
        let _ = crate::dialogs::alerts::preferences_warning_once(app, message, NO_COPY_WARNING_PREF, window);
    }
    // The reset button requests its own confirmation, even when Preferences closes in this pass.
    if ctx.data_mut(|data| data.remove_temp::<bool>(super::custom_rows::reset_warning_dialogs_id())).unwrap_or(false) {
        crate::dialogs::alerts::ask_reset_warning_dialogs(app, window);
    }
    if ctx.data_mut(|data| data.remove_temp::<bool>(super::custom_rows::reset_preferences_on_quit_id())).unwrap_or(false) {
        crate::dialogs::alerts::ask_reset_preferences_on_quit(app, window);
    }
    if ctx.data_mut(|data| data.remove_temp::<bool>(super::custom_rows::restore_default_workspaces_id())).unwrap_or(false) {
        crate::workspace_ui::restore_defaults_clicked(app, ctx, window);
    }
    if let Some((key, color)) = crate::color_picker_ui::answer_for_window(app, PickWindow::Preferences)
        && let Some(dialog) = app.framework.dialogs.get_mut::<PrefsDialog>()
        && let Some(doc) = dialog.doc.as_mut()
    {
        use super::custom_rows::{grid_color_picked, grid_pair_for, screen_mode_canvas};

        let next = match grid_pair_for(doc.draft(), &key) {
            Some(shown) => {
                let next = grid_color_picked(ctx, doc.draft_mut(), &key, dialog.grid_pair.take().unwrap_or(shown), color);
                dialog.grid_pair = next.as_ref().and_then(|request| grid_pair_for(doc.draft(), &request.key));
                next
            }
            None => {
                // Custom colour rows use the same `#rrggbb` text as the window's own colour rows.
                let [r, g, b, _] = Rgba::from(color).0;
                doc.draft_mut().set(&key, &Rgba::rgb(r, g, b).to_hex());
                // Select Custom Color… (#25946): the picked colour is the one Custom applies, and that row chooses Custom.
                if let Some(slot) = screen_mode_canvas::slot_of_custom(&key) {
                    doc.draft_mut().set(slot.color_key(), &"custom");
                }
                None
            }
        };
        if let Some(request) = next {
            crate::color_picker_ui::open_for_window(app, PickWindow::Preferences, request);
        }
        ctx.request_repaint();
    }
    if let Err(error) = write_all(app, batches) {
        match app.framework.dialogs.get_mut::<PrefsDialog>() {
            Some(dialog) => dialog.state.error = Some(error),
            // OK closed the window: nothing was saved, and the status line says why.
            None => {
                app.ui.status = crate::i18n::fmt(tl!("Preferences weren't saved: {error}"), &[("error", &error)]);
                app.ui.status_error = true;
            }
        }
    }
    // OK ends the window's picks: what is on screen is the saved look from here on, also for a theme chosen before the
    // next frame starts (#25942).
    if confirmed {
        super::appearance::sync_appearance(app, ctx);
    }
}

fn import_raw_develop_preset(app: &mut PhotocraftApp) {
    use super::fields::raw_opening_defaults::{PRESETS, parse_preset, upsert_preset};
    use craft::host::{PickRequest, Picked};
    let Some(owner) = app.framework.dialogs.get::<PrefsDialog>().map(|dialog| Arc::clone(&dialog.instance)) else { return };
    let request = PickRequest::open("raw-develop-preset").filter(tl!("RAW Develop Settings").to_string(), &["xmp"]);
    let result = app.ask_file(request, move |app, picked| {
        let Some(dialog) = app.framework.dialogs.get_mut::<PrefsDialog>().filter(|dialog| Arc::ptr_eq(&dialog.instance, &owner)) else {
            return Ok(Value::Null);
        };
        let (path, bytes) = match picked {
            Picked::Paths(paths) => {
                let path = paths.first().ok_or(crate::file_dialog::CANCELLED)?;
                let bytes =
                    photocraft_format::read_file_limited(path, photocraft_io::camera_raw_xmp::MAX_XMP_BYTES as u64).map_err(|error| error.to_string())?;
                (path.to_string_lossy().into_owned(), bytes)
            }
            Picked::Contents(contents) => contents.into_iter().next().ok_or(crate::file_dialog::CANCELLED)?,
            _ => return Err(crate::file_dialog::CANCELLED.into()),
        };
        let preset = parse_preset(&path, &bytes)?;
        if let Some(doc) = dialog.doc.as_mut() {
            let draft = doc.draft_mut();
            let mut presets = draft.get(PRESETS).unwrap_or_default();
            upsert_preset(&mut presets, preset);
            draft.set(PRESETS, &presets);
            app.ctx().request_repaint();
        }
        Ok(json!({}))
    });
    if let Err(error) = result
        && let Some(dialog) = app.framework.dialogs.get_mut::<PrefsDialog>()
    {
        dialog.state.error = Some(error);
    }
}

#[cfg(test)]
#[path = "../reset_warning_dialogs_tests.rs"]
mod reset_warning_dialogs_tests;

#[cfg(test)]
#[path = "../reset_preferences_on_quit_tests.rs"]
mod reset_preferences_on_quit_tests;

#[cfg(test)]
#[path = "messages_over_window_tests.rs"]
mod messages_over_window_tests;

#[cfg(test)]
#[path = "no_copy_warning_tests.rs"]
mod no_copy_warning_tests;

/// Applies the open window's draft as its Apply button does and keeps the window open. `Err` when it is closed, a
/// colour picker it opened is still open, or the engine refuses a value.
pub fn apply_window(app: &mut PhotocraftApp) -> Result<Value, String> {
    // The window judges Apply on what it reads of the app (an open picker among it), as its button does after a feed.
    feed(app);
    let Some(dialog) = app.framework.dialogs.get_mut::<PrefsDialog>() else { return Err("Preferences is not open".into()) };
    let applied = dialog.apply().map(|()| std::mem::take(&mut dialog.edits));
    let result = applied.and_then(|batches| write_all(app, batches));
    if let Err(error) = &result
        && let Some(dialog) = app.framework.dialogs.get_mut::<PrefsDialog>()
    {
        dialog.state.error = Some(error.clone());
    }
    // What was written is the saved look from here on, also for a theme chosen before the next frame starts, and after a
    // refusal that stopped a later batch (#25942).
    let ctx = app.ctx().clone();
    super::appearance::sync_appearance(app, &ctx);
    result
}

/// Checks the `values` a control client hands the open window (`ui.dialog.set`) before the draft takes them: the keys
/// they change from the saved preferences, as Apply would write them, go through a trial `prefs.set` (each value and
/// the whole batch, with its message, nothing kept), and the last enabled scratch disk stays enabled, as on the page.
/// `Err` leaves the draft as it was (#26500).
pub(crate) fn check_values(app: &PhotocraftApp, values: &Value) -> Result<(), String> {
    let Some(shown) = app.framework.dialogs.get::<PrefsDialog>().and_then(StackDialog::json_fields) else { return Err("Preferences is not open".into()) };
    let shown = &shown["values"];
    let saved = serde_json::to_value(PrefPages::of(app.session.prefs())).map_err(|e| e.to_string())?;
    let mut edits = Vec::new();
    for (page, keys) in values.as_object().into_iter().flatten() {
        for (key, value) in keys.as_object().into_iter().flatten() {
            if saved.get(page).and_then(|keys| keys.get(key)) != Some(value) {
                edits.push((format!("{page}.{key}"), Some(value.clone())));
            }
        }
    }
    let (writes, _) = PrefPages::edits_to_values(edits);
    if let Some(writes) = writes.as_object() {
        photocraft_engine::prefs::check_values(&app.session, writes)?;
    }
    if let Some(disks) = writes.get(super::custom_rows::SCRATCH_DISKS).and_then(Value::as_array) {
        let enabled = |disks: &[Value]| disks.iter().any(|disk| disk.get("enabled").and_then(Value::as_bool).unwrap_or(false));
        let before = shown.pointer("/scratchDisks/disks").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        if enabled(before) && !enabled(disks) {
            return Err(format!("`{}` must keep one disk enabled", super::custom_rows::SCRATCH_DISKS));
        }
    }
    Ok(())
}

/// Sets a row of the open window's draft as the user editing it would (type and range checks included).
/// `false` when the window is closed.
#[cfg(test)]
pub(crate) fn set_draft(app: &mut PhotocraftApp, key: &str, value: PrefValue) -> bool {
    match app.framework.dialogs.get_mut::<PrefsDialog>().and_then(|d| d.doc.as_mut()) {
        Some(doc) => {
            doc.set(key, value);
            true
        }
        None => false,
    }
}

#[cfg(test)]
mod find_replace_empty_tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn find_replace_empty_menu_invocation_is_silent() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let ctx = app.ctx().clone();
        let command = "edit.findAndReplaceText";
        assert!(!crate::menus::is_enabled(&app, command));
        assert!(crate::menus::invoke(&mut app, &ctx, command, json!({})).is_err());

        app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
        assert!(crate::menus::is_enabled(&app, command));
        let before = app.session.active().unwrap().doc.clone();
        let history = app.session.active().unwrap().history.entries();
        let status = (app.ui.status.clone(), app.ui.status_error);
        assert_eq!(crate::menus::invoke(&mut app, &ctx, command, json!({})).unwrap(), Value::Null);
        assert!(!app.dialog_open() && crate::dialogs::find_replace_ui::inspect(&app).is_none());
        assert_eq!((app.ui.status.clone(), app.ui.status_error), status);
        assert!(Arc::ptr_eq(&before, &app.session.active().unwrap().doc));
        assert_eq!(app.session.active().unwrap().history.entries(), history);

        app.run("type.create", json!({"text": "word", "size": 8})).unwrap();
        app.run("layer.setProps", json!({"locked": true})).unwrap();
        assert!(!crate::menus::is_enabled(&app, command));
        assert!(crate::menus::invoke(&mut app, &ctx, command, json!({})).is_err());
        assert!(!app.dialog_open() && crate::dialogs::find_replace_ui::inspect(&app).is_none());
        app.run("layer.setProps", json!({"locked": false})).unwrap();
        assert!(crate::menus::is_enabled(&app, command));
        let result = crate::menus::invoke(&mut app, &ctx, command, json!({})).unwrap();
        assert!(result.get("dialog").is_some(), "{result}");
        // The modeless window (#14656) lives outside the modal dialog stack.
        assert!(crate::dialogs::find_replace_ui::inspect(&app).is_some());
    }
}

#[cfg(test)]
#[path = "grid_live_preview_tests.rs"]
mod grid_live_preview_tests;

/// The framework's page, under the title PhotoCraft gives it: History Log is History & Content Credentials, as the
/// page also holds the Content Credentials settings (#16838). Translated under the same `settingsPage.<id>` key.
fn page_info(page: StandardPage) -> PageInfo {
    let mut info = page.info();
    if info.id == "historyLog" {
        info.title = "History & Content Credentials".into();
    }
    info
}

#[cfg(test)]
mod page_title_tests {
    use super::{StandardPage, page_info};

    #[test]
    fn the_history_log_page_reads_history_and_content_credentials() {
        let info = page_info(StandardPage::HistoryLog);
        assert_eq!((info.id.as_str(), info.title.as_str()), ("historyLog", "History & Content Credentials"));
        // The other pages keep the framework's titles.
        for page in StandardPage::ALL.into_iter().filter(|p| *p != StandardPage::HistoryLog) {
            assert_eq!(page_info(page), page.info());
        }
    }
}
#[cfg(test)]
#[path = "transparency_live_preview_tests.rs"]
mod transparency_live_preview_tests;

#[cfg(test)]
#[path = "theme_live_preview_tests.rs"]
mod theme_live_preview_tests;

#[cfg(test)]
#[path = "highlight_color_tests.rs"]
mod highlight_color_tests;

/// The params Define Custom Shape runs with: the path targeted in the Paths panel, if any.
fn custom_shape_params(app: &PhotocraftApp) -> Value {
    match crate::menus::targeted_custom_shape_path(app) {
        Some(path) => json!({"path": path}),
        None => Value::Null,
    }
}

#[cfg(test)]
#[path = "notifications_page_tests.rs"]
mod notifications_page_tests;

#[cfg(test)]
#[path = "quiet_mode_tests.rs"]
mod quiet_mode_tests;

#[cfg(test)]
#[path = "interface_show_menu_colors_tests.rs"]
mod interface_show_menu_colors_tests;

#[cfg(test)]
#[path = "file_handling_tests.rs"]
mod file_handling_tests;

#[cfg(test)]
mod language_preview_tests {
    use super::*;
    use craft::ui::patterns::preferences::list_pages;

    #[test]
    fn changing_language_preserves_the_draft_rebase_and_custom_pages() {
        if !crate::i18n::needs_catalogs() {
            return;
        }
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).unwrap();
        app.run("prefs.set", json!({"path": "general.autoShowHomeScreen", "value": true})).unwrap();
        app.run("prefs.set", json!({"path": "interface.showTooltips", "value": true})).unwrap();
        open_preferences(&mut app, "cursors");
        assert!(set_draft(&mut app, "general.autoShowHomeScreen", PrefValue::Bool(false)));
        assert!(set_draft(&mut app, "interface.language", PrefValue::Choice("zh-hans".into())));
        app.run("prefs.set", json!({"path": "interface.showTooltips", "value": false})).unwrap();

        feed(&mut app);

        let dialog = app.framework.dialogs.get::<PrefsDialog>().unwrap();
        let doc = dialog.doc.as_ref().unwrap();
        let pages = doc.pages();
        assert_eq!(dialog.state.selected, "cursors");
        assert_eq!(pages[0].id, "general");
        assert_eq!(pages[1].id, "integrations");
        assert!(pages.iter().any(|page| page.id == "cursors" && page.custom));
        #[cfg(not(target_arch = "wasm32"))]
        assert!(pages[1].custom);

        let lang = crate::i18n::Lang::from_code("zh-hans").unwrap();
        let menu = crate::i18n::tr_id(lang, "edit.preferences.integrations", "AI Integrations…");
        assert_eq!(crate::i18n::framework_i18n().code(dialog.labels), "zh-hans");
        assert_eq!(pages[1].title, menu.trim_end_matches('…'));
        assert!(pages[1].keywords.lines().any(|word| word == "AI Integrations"));
        let matcher = Matcher::new(&Folder::new("zh-hans"), "AI Integrations");
        assert!(list_pages(&pages, &matcher).iter().any(|entry| pages[entry.index].id == "integrations"));
        assert_eq!(draft_language(doc).as_deref(), Some("zh-hans"));
        assert_eq!(doc.draft().get::<bool>("general.autoShowHomeScreen"), Some(false));
        assert_eq!(doc.draft().get::<bool>("interface.showTooltips"), Some(false));
        assert_eq!(app.session.prefs().interface.language, "en");
        assert!(app.session.prefs().general.auto_show_home_screen);
    }

    /// The window's labels follow the interface: on the web not into a saved language that has no font there.
    #[test]
    fn the_labels_keep_to_the_offered_languages() {
        if !crate::i18n::needs_catalogs() {
            return;
        }
        let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let host = app.framework.host();
        let labels = || crate::i18n::framework_i18n().code(language_of(host, "gu"));
        assert_eq!(labels(), "gu", "the desktop");
        crate::i18n::as_on_web(|| assert_eq!(labels(), crate::i18n::framework_i18n().code(host.lang())));
        assert_ne!(crate::i18n::framework_i18n().code(host.lang()), "gu");
    }

    /// On the web a font the host serves can be listed while the window is open: its language joins the picker and
    /// the draft stays.
    #[test]
    fn a_language_offered_later_joins_the_open_picker() {
        if !crate::i18n::needs_catalogs() {
            return;
        }
        let listed = |app: &PhotocraftApp| {
            let doc = app.framework.dialogs.get::<PrefsDialog>().unwrap().doc.as_ref().unwrap();
            let mut rows = doc.pages().into_iter().filter(|page| page.id == "interface").flat_map(|page| page.groups).flat_map(|group| group.rows);
            let row = rows.find(|row| row.key == "interface.language").expect("the language row");
            let RowKind::Choice { options, .. } = row.kind else { panic!("the language row is a choice") };
            options.iter().any(|option| option.value() == Some(&"or"))
        };
        crate::i18n::as_on_web(|| {
            let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
            app.run("prefs.set", json!({"path": "general.autoShowHomeScreen", "value": true})).unwrap();
            open_preferences(&mut app, "interface");
            assert!(set_draft(&mut app, "general.autoShowHomeScreen", PrefValue::Bool(false)));
            feed(&mut app);
            assert!(!listed(&app), "no font for Odia yet");
            {
                let _catalog = crate::served_fonts::changing_catalog();
                photocraft_text::served::add_fonts(&crate::served_fonts::parse_manifest("Served Test Odia | Regular | fonts/o/O.ttf | Orya\n").0);
            }
            feed(&mut app);
            assert!(listed(&app));
            let doc = app.framework.dialogs.get::<PrefsDialog>().unwrap().doc.as_ref().unwrap();
            assert_eq!(doc.draft().get::<bool>("general.autoShowHomeScreen"), Some(false));
        });
    }
}

#[cfg(test)]
#[test]
fn a_late_raw_preset_answer_cannot_edit_reopened_preferences() {
    use craft::host::{Picked, ScriptedFiles};
    let files = Arc::new(ScriptedFiles::held());
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services { files: Some(files.clone()), ..Default::default() });
    open_preferences(&mut app, "rawDefaults");
    import_raw_develop_preset(&mut app);
    assert!(app.file_dialog_open());
    crate::dialogs::testing::cancel(&mut app, dialog_id("photocraft.preferences")).unwrap();
    open_preferences(&mut app, "rawDefaults");
    let mut settings = photocraft_algo::camera_raw::CameraRaw::default();
    settings.exposure = 0.75;
    let xmp = photocraft_io::camera_raw_xmp::save(&settings);
    files.answer(Picked::Contents(vec![("late.xmp".into(), xmp.into_bytes())])).unwrap();
    app.poll_file_dialog();
    let dialog = app.framework.dialogs.get::<PrefsDialog>().unwrap();
    let draft = dialog.doc.as_ref().unwrap().draft();
    assert_eq!(draft.get::<Value>(super::fields::raw_opening_defaults::PRESETS), Some(json!([])));
}
