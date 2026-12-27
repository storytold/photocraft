//! The Character Style Options dialog (#28050): the options of one character style on three pages. The dialog edits a
//! copy of the style; OK runs the whole edit as one `type.characterStyle.set`, Cancel leaves the document as it was.
//! While Preview is on, the canvas and the Properties panel show the copy (#28051).

use std::borrow::Cow;

use craft::behavior::{DisplayOrder, EditEvent, IconId, ItemSource};
use craft::text::ui::DocUnit;
use craft::text::ui::character::{StyleAttribute, TextStyleOptions};
use craft::theme::variant::Tone;
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft::ui::dialog::{
    Alert, ButtonPlace, DialogId, DialogResult, DialogStack, FieldRefusal, HeldAnswer, HeldOk, PromptChoice, StackDialog, StandardPrompt, dialog_id,
};
use craft::ui::layout_components::Stack;
use craft::ui::list::ListRow;
use craft::ui::notices::{Notice, NoticeLayout};
use craft::ui::patterns::form_dialogs::{FormDialog, SectionList};
use craft::ui::runtime::env::{Env, Label};
use craft::ui::text::RangeAlert;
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
                StyleAttribute::Kerning,
                StyleAttribute::Tracking,
                StyleAttribute::Case,
                StyleAttribute::Position,
                StyleAttribute::Color,
                StyleAttribute::FauxBold,
                StyleAttribute::FauxItalic,
                StyleAttribute::Underline,
                StyleAttribute::Strikethrough,
                StyleAttribute::UprightRoman,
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
    /// Whether the document's window shows the pending style. On at every opening.
    preview: bool,
    unit: DocUnit,
    /// The font picker's settings of this pass, from [`check`] until [`take`].
    fonts: Option<FontSourceState>,
    /// The Color row's swatch was pressed, until [`take`] opens the picker.
    pick_color: bool,
    /// The number typed outside its range in this pass, until [`take`] opens its alert.
    out_of_range: Option<(RangeAlert, Env)>,
    /// The size's entry that was no number in this pass, until [`take`] opens its alert.
    invalid_size: Option<(RangeAlert, Env)>,
    /// Why the last edit was refused, until [`take`] shows it in the status line.
    refusal: Option<String>,
    /// OK waits here for [`take`] to run the command, so a command that fails leaves the dialog open with its edits.
    held: HeldAnswer<CharacterStyleDef>,
    /// Why the last OK refused the name, for automation: the window shows it in [`NameAlert`], not in the dialog.
    name_refused: Option<&'static str>,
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

    /// Whether Preview is on.
    pub(super) fn previews(&self) -> bool {
        self.preview
    }

    /// Sets the pending colour the picker gave: `params` as [`color_picker`] builds them for the command.
    pub(super) fn set_color(&mut self, params: Value) -> Result<(), String> {
        edit(&self.styles, &mut self.pending, params)
    }

    /// The parameters that show the pending look on the canvas; `None` while it is the document's own or
    /// Preview is off.
    pub(super) fn shown_params(&self) -> Option<Value> {
        (self.preview && self.pending.attrs != self.opening.attrs && !self.held.is_accepted()).then(|| {
            let mut params = self.params();
            if let Some(object) = params.as_object_mut() {
                object.remove("name");
            }
            params
        })
    }
}

impl StackDialog for CharacterStyleOptions {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id(KEY)
    }

    fn key(&self) -> Option<&str> {
        Some(KEY)
    }

    fn show(&mut self, ui: &mut egui::Ui, _stack: &DialogStack) -> Option<DialogResult<()>> {
        let CharacterStyleOptions { styles, opening, pending, page, preview, unit, fonts, pick_color, out_of_range, invalid_size, refusal, held, .. } = self;
        let title = Label::from(tl!("Character Style Options"));
        let shown = FormDialog::new(title.clone(), Bind::bound(pending))
            .opening(opening.clone())
            .held(held)
            .button_place(ButtonPlace::Side)
            // The page scrolls, not the whole body: Preview stays in view under it at any size.
            .collection_body(true)
            .shaped(|dialog| {
                dialog.id(dialog_id(KEY)).resizable(true).overlay(|overlay| {
                    // design: allow[literal-size/vec2](Character Style Options' opening and minimum sizes in points: every page fits)
                    overlay.size(egui::vec2(760.0, 540.0)).min_size(egui::vec2(640.0, 540.0))
                })
            })
            .show(ui, |ui, _, pending| {
                let shown_page = *page;
                let mut edits = Vec::new();
                let mut picked = None;
                // Preview stands at the foot of the body, so it is at the bottom left on every page.
                let sections = Stack::new().fill().footer(|ui, _| {
                    Checkbox::new(Bind::bound(&mut *preview)).label(tl!("Preview")).show(ui);
                });
                sections.show(ui, |ui, _| {
                    let shown = SectionList::new(tl!("Pages"), &Pages, shown_page).framed().body_label(shown_page.title()).show(
                        ui,
                        |row| ListRow::new(row.title()),
                        |ui| {
                            let entry = entry(styles, pending);
                            let (values, char_style) = option_values(&entry, false, shown_page.rows());
                            let (families, faces) =
                                (crate::type_tool::families_unless_scanning(), crate::type_tool::styles_unless_scanning(&char_style.font_family));
                            let mut editor = TextStyleOptions::new(title.clone(), &values, shown_page.rows(), &families, &faces)
                                .unit(*unit)
                                .page(shown_page.title())
                                .checked_entries();
                            if let Some(fonts) = fonts.as_mut() {
                                editor = editor.font_picker(fonts.source());
                            }
                            let mut out = editor.show(ui);
                            *pick_color |= out.requests.take_color().is_some();
                            if let Some(range) = out.out_of_range.take() {
                                *out_of_range = Some((range, Env::of(ui)));
                            }
                            if let Some(range) = out.invalid_size.take() {
                                *invalid_size = Some((range, Env::of(ui)));
                            }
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
                    if shown.is_some() {
                        picked = shown;
                    }
                });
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
        match (shown.accepted, shown.closed) {
            (Some(_), _) => Some(DialogResult::Ok(())),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn confirm(&mut self, _ctx: &egui::Context) -> Option<()> {
        if self.held.finish().is_some() {
            return Some(());
        }
        if !self.held.is_waiting() {
            self.held.file(self.pending.clone());
        }
        None
    }

    fn held_state(&self) -> Option<HeldOk> {
        self.held.state().or_else(|| self.name_refused.map(|reason| HeldOk::Refused(reason.into())))
    }

    /// `name`, `page` (`basic`, `advanced`, `openType`), `preview` and `attrs`, the attributes the style sets, keyed
    /// and valued as `type.characterStyle.list` gives them.
    fn json_fields(&self) -> Option<Value> {
        Some(json!({ "name": self.pending.name, "page": self.page, "preview": self.preview, "attrs": self.pending.attrs }))
    }

    /// `attrs` replaces every attribute: one that is left out is no longer set by the style.
    fn set_json_field(&mut self, _ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        if self.held.is_waiting() {
            return Err(FieldRefusal::Inactive.message(field));
        }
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
            "preview" => {
                self.preview = value.as_bool().ok_or_else(|| FieldRefusal::Rejects(&value).message(field))?;
                Ok(())
            }
            "attrs" => {
                let Value::Object(mut attrs) = value else { return Err(FieldRefusal::Rejects(&value).message(field)) };
                if edit(&self.styles, &mut self.pending, json!({ "attrs": attrs, "replace": true })).is_ok() {
                    return Ok(());
                }
                // This build may not know an attribute a newer file's style has: one sent back as it was read is kept as it is.
                let kept: StyleAttrs =
                    self.pending.attrs.iter().filter(|(key, value)| attrs.get(*key) == Some(value)).map(|(k, v)| (k.clone(), v.clone())).collect();
                attrs.retain(|key, _| !kept.contains_key(key));
                edit(&self.styles, &mut self.pending, json!({ "attrs": attrs, "replace": true }))?;
                for (key, value) in kept {
                    self.pending.attrs.entry(key).or_insert(value);
                }
                Ok(())
            }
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

/// The command OK of dialog `id` runs, if it is this dialog: what automation's OK is judged as.
pub(crate) fn command(app: &PhotocraftApp, id: DialogId) -> Option<(String, Value)> {
    app.framework.dialogs.get_by_id::<CharacterStyleOptions>(id).map(|open| (SET.to_owned(), open.params()))
}

/// Opens the options of character style `id` of the active document on the first page. With that style's dialog open
/// already, answers with it.
pub(crate) fn open(app: &mut PhotocraftApp, id: u32) -> Result<DialogId, String> {
    let st = app.session.active().ok_or("no active document")?;
    let opening = st.doc.text_styles.char_style(id).ok_or("no such character style")?.clone();
    let document = st.doc.id;
    if let Some(open) = current(app).filter(|open| open.document == document && open.style() == id) {
        return Ok(open.id());
    }
    if app.dialog_open() {
        return Err("close the current dialog before opening the options of a character style".into());
    }
    // Without the file's own style records: the dialog resolves a style on every pass and never reads them.
    let styles = {
        let TextStyles { character, paragraph, basic, psd_raw: _ } = &st.doc.text_styles;
        TextStyles { character: character.clone(), paragraph: paragraph.clone(), basic: basic.clone(), psd_raw: None }
    };
    let dialog = CharacterStyleOptions {
        document,
        styles,
        pending: opening.clone(),
        opening,
        page: Page::default(),
        preview: true,
        unit: crate::type_tool::doc_unit(app),
        fonts: None,
        pick_color: false,
        out_of_range: None,
        invalid_size: None,
        refusal: None,
        held: HeldAnswer::new(),
        name_refused: None,
    };
    Ok(app.framework.dialogs.open(dialog))
}

/// Whether `document` is the active one and still has character style `style`: what an open dialog stands on.
pub(super) fn holds(app: &PhotocraftApp, document: DocId, style: u32) -> bool {
    app.session.active().is_some_and(|st| st.doc.id == document && st.doc.text_styles.char_style(style).is_some())
}

/// Once per pass before the host runs: hands the dialog the font picker's settings and the type unit, or cancels it
/// when its document is no longer the active one or its style is gone.
pub(crate) fn check(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some((document, style)) = current(app).map(|open| (open.document, open.style())) else { return };
    if !holds(app, document, style) {
        app.framework.dialogs.cancel_by_id(ctx, dialog_id(KEY));
        return;
    }
    let (fonts, unit) = (crate::type_tool::font_state(app), crate::type_tool::doc_unit(app));
    if let Some(open) = app.framework.dialogs.get_mut::<CharacterStyleOptions>() {
        open.fonts = Some(fonts);
        open.unit = unit;
    }
}

/// The message for a name in `params` that the document can't give the style. An OK that leaves the name as it was is
/// never refused, also when a file gave two styles one name.
fn name_fault(app: &PhotocraftApp, document: DocId, params: &Value) -> Option<&'static str> {
    let name = params["name"].as_str()?;
    let id = u32::try_from(params["id"].as_u64()?).ok()?;
    let styles = &app.session.active().filter(|st| st.doc.id == document)?.doc.text_styles;
    check_character_style_name(styles, id, name).err().map(|fault| match fault {
        StyleNameFault::Empty => tl!("The style needs a name. Type one and try again."),
        StyleNameFault::InUse => tl!("Another character style already has this name. Type a different one."),
    })
}

/// Closes the open dialog, as Cancel would: nothing is applied and the preview of its pending values ends. For a caller
/// that opened it and then failed, so the dialog does not stay open behind its error.
pub(crate) fn abandon(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.cancel_by_id(&ctx, dialog_id(KEY));
    take(app, &ctx);
}

/// Stores what the pass changed in the font picker, opens the alerts of the entries the pass committed and the colour
/// picker the Color row asked for, and runs the command of a held OK: the dialog closes once it succeeded and shows why
/// it failed otherwise. A name the document can't take gets its message instead.
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if let Some(open) = app.framework.dialogs.get_mut::<CharacterStyleOptions>() {
        let (style, fonts, refusal) = (open.style(), open.fonts.take(), open.refusal.take());
        let pick_color = std::mem::take(&mut open.pick_color);
        let (out_of_range, invalid_size) = (open.out_of_range.take(), open.invalid_size.take());
        if let Some(fonts) = fonts {
            crate::type_tool::finish_font_state(app, fonts);
        }
        // Before the alerts: the picker opens only while the options are the top dialog.
        let picker = if pick_color { color_picker::open(app, color_picker::Kind::Character, style).err() } else { None };
        let title = Label::from(tl!("Character Style Options"));
        if let Some((range, env)) = out_of_range {
            crate::dialogs::alerts::show(app, Alert::range(title.clone(), &range, &env));
        }
        if let Some((range, env)) = invalid_size {
            crate::dialogs::alerts::show(app, Alert::restored(title, &range, &env));
        }
        if let Some(error) = refusal.or(picker) {
            show_error(app, error);
        }
    }
    let filed = app.framework.dialogs.get_mut::<CharacterStyleOptions>().and_then(|open| open.held.take().map(|_| (open.document, open.params())));
    if let Some((document, params)) = filed {
        let fault = name_fault(app, document, &params);
        let ran = if fault.is_none() { app.with_document(document, |app| app.run(SET, params)).map(|_| ()) } else { Ok(()) };
        if let Some(open) = app.framework.dialogs.get_mut::<CharacterStyleOptions>() {
            open.name_refused = fault;
            if fault.is_some() {
                open.held.withdraw();
            } else {
                open.held.answer(ran.map_err(Label::from));
            }
        }
        if let Some(message) = fault {
            app.framework.dialogs.open_child(NameAlert(message), dialog_id(KEY));
        }
        ctx.request_repaint();
    }
    // The message carries no answer; once it is closed, OK is open again.
    if app.framework.dialogs.take::<NameAlert>().is_some()
        && let Some(open) = app.framework.dialogs.get_mut::<CharacterStyleOptions>()
    {
        open.name_refused = None;
    }
    if app.framework.dialogs.take::<CharacterStyleOptions>().is_some() {
        app.text_style_preview = None;
    }
}

pub(super) fn show_error(app: &mut PhotocraftApp, error: String) {
    app.ui.status = error;
    app.ui.status_error = true;
}
