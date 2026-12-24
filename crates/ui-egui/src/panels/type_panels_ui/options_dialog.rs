//! The Character Style Options dialog (#28050): the options of one character style on three pages. The dialog edits a
//! copy of the style; OK runs the whole edit as one `type.characterStyle.set`, Cancel leaves the document as it was.

use std::borrow::Cow;

use craft::behavior::{DisplayOrder, EditEvent, IconId, ItemSource};
use craft::text::ui::DocUnit;
use craft::text::ui::character::{StyleAttribute, TextStyleOptions};
use craft::theme::variant::Tone;
use craft::ui::contract::{Bind, Props as _, Show as _};
use craft::ui::dialog::{
    ButtonPlace, DialogId, DialogResult, DialogStack, FieldRefusal, HeldAnswer, HeldOk, PromptChoice, StackDialog, StandardPrompt, dialog_id,
};
use craft::ui::list::ListRow;
use craft::ui::notices::{Notice, NoticeLayout};
use craft::ui::patterns::form_dialogs::{FormDialog, SectionList};
use craft::ui::runtime::env::Label;
use photocraft_doc::text_styles::{CharacterStyleDef, StyleAttrs};
use photocraft_doc::{DocId, TextStyles};
use photocraft_engine::type_styles_cmds::{StyleNameFault, check_character_style_name, edited_styles};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::color_picker;
use super::style_options::{Edit, edit_of, option_values};
use crate::PhotocraftApp;
use crate::type_tool::FontSourceState;

/// The dialog's key, which `ui.inspect` lists it by.
pub(crate) const KEY: &str = "characterStyleOptions";
const SET: &str = "type.characterStyle.set";

/// A page of the dialog, in the order of the list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Page {
    #[default]
    Basic,
    Advanced,
    OpenType,
}

impl Page {
    const ALL: [Page; 3] = [Page::Basic, Page::Advanced, Page::OpenType];

    fn title(self) -> &'static str {
        match self {
            Page::Basic => tl!("Basic Character Formats"),
            Page::Advanced => tl!("Advanced Character Formats"),
            Page::OpenType => tl!("OpenType Features"),
        }
    }

    /// The style attributes the page sets.
    fn rows(self) -> &'static [StyleAttribute] {
        match self {
            Page::Basic => &[
                StyleAttribute::Font,
                StyleAttribute::Size,
                StyleAttribute::Leading,
                StyleAttribute::Tracking,
                StyleAttribute::Color,
                StyleAttribute::FauxBold,
                StyleAttribute::FauxItalic,
                StyleAttribute::Underline,
                StyleAttribute::Strikethrough,
            ],
            Page::Advanced => &[StyleAttribute::BaselineShift],
            Page::OpenType => &[],
        }
    }
}

/// The page list's rows.
struct Pages;

impl DisplayOrder<Page> for Pages {
    fn len(&self) -> usize {
        Page::ALL.len()
    }

    fn key(&self, at: usize) -> Page {
        Page::ALL.get(at).copied().unwrap_or_default()
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        Page::ALL.get(at).map(|page| Cow::Borrowed(page.title()))
    }
}

impl ItemSource<Page> for Pages {}

/// The message about a name OK refused, over the dialog.
struct NameAlert(&'static str);

impl StackDialog for NameAlert {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id("photocraft.characterStyleName")
    }

    fn key(&self) -> Option<&str> {
        Some("characterStyleName")
    }

    fn show(&mut self, ui: &mut egui::Ui, _stack: &DialogStack) -> Option<DialogResult<()>> {
        let shown =
            StandardPrompt::custom(self.0).title(tl!("Character Style Options")).icon(IconId::new("info")).button(PromptChoice::Proceed, tl!("OK")).show(ui);
        shown.closed.map(|_| DialogResult::Ok(()))
    }

    fn confirm(&mut self, _ctx: &egui::Context) -> Option<()> {
        Some(())
    }

    fn json_fields(&self) -> Option<Value> {
        Some(json!({ "title": tl!("Character Style Options"), "message": self.0 }))
    }
}

/// What OK answers with: the document the dialog opened on and the parameters of its one `type.characterStyle.set`.
#[derive(Clone)]
pub(crate) struct Answer {
    document: DocId,
    params: Value,
}

/// The open dialog.
pub(crate) struct CharacterStyleOptions {
    document: DocId,
    /// The document's styles as the dialog opened, which the pending style is resolved against.
    styles: TextStyles,
    /// The style as the dialog opened: what Reset brings back.
    opening: CharacterStyleDef,
    /// The style as edited so far.
    pending: CharacterStyleDef,
    page: Page,
    unit: DocUnit,
    /// The font picker's settings of this pass, from [`check`] until [`take`].
    fonts: Option<FontSourceState>,
    /// The Color row's swatch was pressed, until [`take`] opens the picker.
    pick_color: bool,
    /// Why the last edit was refused, until [`take`] shows it in the status line.
    refusal: Option<String>,
    /// OK waits here until [`take`] has checked the name.
    held: HeldAnswer<Answer>,
}

/// `pending` as an entry of `type.characterStyle.list`, resolved against `styles`.
fn entry(styles: &TextStyles, pending: &CharacterStyleDef) -> Value {
    let styles = with_style(styles, pending);
    let resolved = styles.resolve_char(None, Some(pending.id), photocraft_text::fonts::DEFAULT_FAMILY);
    json!({ "id": pending.id, "name": pending.name, "attrs": pending.attrs, "resolved": resolved })
}

/// `styles` with `pending` in place of the style of its id.
fn with_style(styles: &TextStyles, pending: &CharacterStyleDef) -> TextStyles {
    let mut styles = styles.clone();
    if let Some(def) = styles.char_style_mut(pending.id) {
        *def = pending.clone();
    }
    styles
}

/// Applies the parameters of a `type.characterStyle.set` (without the id) to `pending`, by the command's own rules.
fn edit(styles: &TextStyles, pending: &mut CharacterStyleDef, mut params: Value) -> Result<(), String> {
    params["id"] = json!(pending.id);
    let edited = edited_styles(&with_style(styles, pending), &params, false).map_err(|e| e.to_string())?;
    if let Some(def) = edited.char_style(pending.id) {
        *pending = def.clone();
    }
    Ok(())
}

impl CharacterStyleOptions {
    /// What the pending style changes: the parameters of the one `type.characterStyle.set` that OK runs. Only what
    /// differs from the opening is in it, so an attribute this build can't read stays as the file has it.
    fn params(&self) -> Value {
        let (before, after) = (&self.opening.attrs, &self.pending.attrs);
        let attrs: StyleAttrs = after.iter().filter(|(key, value)| before.get(*key) != Some(value)).map(|(key, value)| (key.clone(), value.clone())).collect();
        let clear: Vec<&String> = before.keys().filter(|key| !after.contains_key(*key)).collect();
        let mut params = json!({ "id": self.pending.id, "attrs": attrs, "clear": clear });
        if self.pending.name != self.opening.name {
            params["name"] = json!(self.pending.name);
        }
        params
    }

    /// The document the dialog edits a style of.
    pub(super) fn document(&self) -> DocId {
        self.document
    }

    /// The id of the edited style.
    pub(super) fn style(&self) -> u32 {
        self.pending.id
    }

    /// The pending style's own attributes.
    pub(super) fn attrs(&self) -> &StyleAttrs {
        &self.pending.attrs
    }

    /// Sets the pending colour the picker gave: `params` as [`color_picker`] builds them for the command.
    pub(super) fn set_color(&mut self, params: Value) -> Result<(), String> {
        edit(&self.styles, &mut self.pending, params)
    }

    /// The parameters that show the pending look on the canvas; `None` while it is the document's own.
    pub(super) fn shown_params(&self) -> Option<Value> {
        (self.pending.attrs != self.opening.attrs).then(|| {
            let mut params = self.params();
            if let Some(object) = params.as_object_mut() {
                object.remove("name");
            }
            params
        })
    }

    /// OK: files the edit for [`take`], which checks the name before the dialog closes.
    fn file_ok(&mut self) {
        if !self.held.is_waiting() {
            self.held.file(Answer { document: self.document, params: self.params() });
        }
    }
}

impl StackDialog for CharacterStyleOptions {
    type Result = Answer;

    fn id(&self) -> DialogId {
        dialog_id(KEY)
    }

    fn key(&self) -> Option<&str> {
        Some(KEY)
    }

    fn held_state(&self) -> Option<HeldOk> {
        self.held.state()
    }

    fn show(&mut self, ui: &mut egui::Ui, _stack: &DialogStack) -> Option<DialogResult<Answer>> {
        let measuring = craft::ui::runtime::measure::active(ui.ctx());
        if !measuring && let Some(answer) = self.held.finish() {
            return Some(DialogResult::Ok(answer));
        }
        let CharacterStyleOptions { styles, opening, pending, page, unit, fonts, pick_color, refusal, .. } = self;
        let title = Label::from(tl!("Character Style Options"));
        let shown = FormDialog::new(title.clone(), Bind::bound(pending))
            .opening(opening.clone())
            .button_place(ButtonPlace::Side)
            .accept_stays_open(true)
            .shaped(|dialog| {
                dialog.id(dialog_id(KEY)).overlay(|overlay| {
                    // design: allow[literal-size/vec2](Character Style Options' fixed size in points: every page fits)
                    overlay.size(egui::vec2(760.0, 440.0))
                })
            })
            .show(ui, |ui, _, pending| {
                let shown_page = *page;
                let mut edits = Vec::new();
                let picked = SectionList::new(tl!("Pages"), &Pages, shown_page).framed().body_label(shown_page.title()).show(
                    ui,
                    |row| ListRow::new(row.title()),
                    |ui| {
                        let entry = entry(styles, pending);
                        let (values, char_style) = option_values(&entry, false, shown_page.rows());
                        let (families, faces) = (crate::type_tool::families(), crate::type_tool::styles(&char_style.font_family));
                        let mut editor =
                            TextStyleOptions::new(title.clone(), &values, shown_page.rows(), &families, &faces).unit(*unit).page(shown_page.title());
                        if let Some(fonts) = fonts.as_mut() {
                            editor = editor.font_picker(fonts.source());
                        }
                        let mut out = editor.show(ui);
                        *pick_color |= out.requests.take_color().is_some();
                        for event in &out.edits {
                            if let EditEvent::Set { after, .. } | EditEvent::Commit { after, .. } = event {
                                edits.extend(edit_of(&entry, false, after));
                            }
                        }
                        if shown_page.rows().is_empty() {
                            Notice::new(Tone::Info, tl!("There are no OpenType settings here yet.")).layout(NoticeLayout::Centred).show(ui);
                        }
                    },
                );
                for change in edits {
                    match change {
                        Edit::Rename(name) => pending.name = name,
                        Edit::Set(params) => {
                            if let Err(error) = edit(styles, pending, params) {
                                *refusal = Some(error);
                            }
                        }
                    }
                }
                if let Some(picked) = picked {
                    *page = picked;
                }
                true
            });
        if measuring {
            return None;
        }
        if shown.accepted.is_some() || shown.picked == Some(0) {
            self.file_ok();
            return None;
        }
        shown.closed.map(|_| DialogResult::Cancel)
    }

    fn confirm(&mut self, _ctx: &egui::Context) -> Option<Answer> {
        let accepted = self.held.finish();
        if accepted.is_none() {
            self.file_ok();
        }
        accepted
    }

    /// `name`, `page` (`basic`, `advanced`, `openType`) and `attrs`, the attributes the style sets, keyed and valued as
    /// `type.characterStyle.list` gives them.
    fn json_fields(&self) -> Option<Value> {
        Some(json!({ "name": self.pending.name, "page": self.page, "attrs": self.pending.attrs }))
    }

    /// `attrs` replaces every attribute: one that is left out is no longer set by the style.
    fn set_json_field(&mut self, _ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        match field {
            "name" => match value.as_str().map(str::trim) {
                Some(name) if !name.is_empty() => {
                    name.clone_into(&mut self.pending.name);
                    Ok(())
                }
                _ => Err(FieldRefusal::Rejects(&value).message(field)),
            },
            "page" => {
                self.page = serde_json::from_value(value.clone()).map_err(|_| FieldRefusal::Rejects(&value).message(field))?;
                Ok(())
            }
            "attrs" if value.is_object() => edit(&self.styles, &mut self.pending, json!({ "attrs": value, "replace": true })),
            "attrs" => Err(FieldRefusal::Rejects(&value).message(field)),
            _ => Err(FieldRefusal::Unknown.message(field)),
        }
    }

    fn can_reset(&self) -> bool {
        self.pending != self.opening
    }

    fn reset(&mut self, _ctx: &egui::Context) -> bool {
        self.pending = self.opening.clone();
        true
    }
}

/// The open dialog, if any.
pub(crate) fn current(app: &PhotocraftApp) -> Option<&CharacterStyleOptions> {
    app.framework.dialogs.get::<CharacterStyleOptions>()
}

/// Opens the options of character style `id` of the active document on the first page. With that style's dialog open
/// already, answers with it.
pub(crate) fn open(app: &mut PhotocraftApp, id: u32) -> Result<DialogId, String> {
    let st = app.session.active().ok_or("no active document")?;
    let opening = st.doc.text_styles.char_style(id).ok_or("no such character style")?.clone();
    let (document, styles) = (st.doc.id, st.doc.text_styles.clone());
    if let Some(open) = current(app).filter(|open| open.document == document && open.style() == id) {
        return Ok(open.id());
    }
    if app.dialog_open() {
        return Err("close the current dialog before opening the options of a character style".into());
    }
    let dialog = CharacterStyleOptions {
        document,
        styles,
        pending: opening.clone(),
        opening,
        page: Page::default(),
        unit: crate::type_tool::doc_unit(app),
        fonts: None,
        pick_color: false,
        refusal: None,
        held: HeldAnswer::new(),
    };
    Ok(app.framework.dialogs.open(dialog))
}

/// Once per pass before the host runs: hands the dialog the font picker's settings and the type unit, or cancels it
/// when its document is no longer the active one or its style is gone.
pub(crate) fn check(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some((document, style)) = current(app).map(|open| (open.document, open.style())) else { return };
    if !app.session.active().is_some_and(|st| st.doc.id == document && st.doc.text_styles.char_style(style).is_some()) {
        app.framework.dialogs.cancel_by_id(ctx, dialog_id(KEY));
        return;
    }
    let (fonts, unit) = (crate::type_tool::font_state(app), crate::type_tool::doc_unit(app));
    if let Some(open) = app.framework.dialogs.get_mut::<CharacterStyleOptions>() {
        open.fonts = Some(fonts);
        open.unit = unit;
    }
}

/// Whether the document can take the name in `answer`: refused with the message that says why. An OK that leaves the
/// name as it was is never refused, also when a file gave two styles one name.
fn check_name(app: &PhotocraftApp, answer: &Answer) -> Result<(), &'static str> {
    let Some(name) = answer.params["name"].as_str() else { return Ok(()) };
    let styles = app.session.active().filter(|st| st.doc.id == answer.document).map(|st| &st.doc.text_styles);
    let (Some(styles), Some(id)) = (styles, answer.params["id"].as_u64().and_then(|id| u32::try_from(id).ok())) else { return Ok(()) };
    check_character_style_name(styles, id, name).map_err(|fault| match fault {
        StyleNameFault::Empty => tl!("The style needs a name. Type one and try again."),
        StyleNameFault::InUse => tl!("Another style already has this name. Type a different one."),
    })
}

/// Answers an OK the dialog filed: a name the document can't take keeps the dialog open under a message.
fn answer_ok(app: &mut PhotocraftApp) {
    let Some(answer) = app.framework.dialogs.get_mut::<CharacterStyleOptions>().and_then(|open| open.held.take()) else { return };
    let checked = check_name(app, &answer);
    if let Some(open) = app.framework.dialogs.get_mut::<CharacterStyleOptions>() {
        open.held.answer(checked.map_err(Label::from));
    }
    if let Err(message) = checked {
        app.framework.dialogs.open_child(NameAlert(message), dialog_id(KEY));
    }
}

/// Stores what the pass changed in the font picker, opens the colour picker the Color row asked for, answers an OK and
/// runs the answer of a finished dialog.
pub(crate) fn take(app: &mut PhotocraftApp, _ctx: &egui::Context) {
    if let Some(open) = app.framework.dialogs.get_mut::<CharacterStyleOptions>() {
        let (style, fonts, refusal) = (open.style(), open.fonts.take(), open.refusal.take());
        let pick_color = std::mem::take(&mut open.pick_color);
        if let Some(fonts) = fonts {
            crate::type_tool::finish_font_state(app, fonts);
        }
        let picker = if pick_color { color_picker::open(app, color_picker::Kind::Character, style).err() } else { None };
        if let Some(error) = refusal.or(picker) {
            show_error(app, error);
        }
    }
    // The message carries no answer.
    let _ = app.framework.dialogs.take::<NameAlert>();
    answer_ok(app);
    let Some(result) = app.framework.dialogs.take::<CharacterStyleOptions>() else { return };
    app.text_style_preview = None;
    if let DialogResult::Ok(answer) = result
        && let Err(error) = app.with_document(answer.document, |app| app.run(SET, answer.params))
    {
        show_error(app, error);
    }
}

pub(super) fn show_error(app: &mut PhotocraftApp, error: String) {
    app.ui.status = error;
    app.ui.status_error = true;
}
