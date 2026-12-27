//! The Character Style Options dialog (#28050) and the Paragraph Style Options dialog (#29166): the options of one
//! style on pages. The dialog edits a copy of the style; OK runs the whole edit as one `type.characterStyle.set` or
//! `type.paragraphStyle.set`, Cancel leaves the document as it was. While Preview is on, the canvas and the Properties
//! panel show the copy (#28051); a paragraph style's always shows.

use std::borrow::Cow;

use craft::behavior::{DisplayOrder, EditEvent, ItemSource};
use craft::text::ui::DocUnit;
use craft::text::ui::character::{StyleAttribute, TextStyleOptions};
use craft::theme::variant::Tone;
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft::ui::dialog::{Alert, ButtonPlace, DialogId, DialogResult, DialogStack, FieldRefusal, HeldAnswer, HeldOk, StackDialog, dialog_id};
use craft::ui::layout_components::Stack;
use craft::ui::list::ListRow;
use craft::ui::notices::{Notice, NoticeLayout};
use craft::ui::patterns::form_dialogs::{FormDialog, SectionList};
use craft::ui::runtime::env::{Env, Label};
use craft::ui::text::RangeAlert;
use photocraft_doc::text::ParagraphStyle;
use photocraft_doc::text_styles::{ParagraphStyleDef, StyleAttrs};
use photocraft_doc::{Color, DocId, TextStyles};
use photocraft_engine::type_styles_cmds::edited_styles;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::color_picker::{self, Kind};
use super::justification_page;
use super::style_options::{Edit, edit_of, option_values};
use crate::PhotocraftApp;
use crate::type_tool::FontSourceState;

/// The key of a character style's dialog, which `ui.inspect` lists it by.
pub(crate) const KEY: &str = "characterStyleOptions";
/// The key of a paragraph style's dialog.
pub(crate) const PARAGRAPH_KEY: &str = "paragraphStyleOptions";

fn key(kind: Kind) -> &'static str {
    if kind.paragraph() { PARAGRAPH_KEY } else { KEY }
}

/// The command OK runs.
fn set_command(kind: Kind) -> &'static str {
    if kind.paragraph() { "type.paragraphStyle.set" } else { "type.characterStyle.set" }
}

fn title(kind: Kind) -> &'static str {
    if kind.paragraph() { tl!("Paragraph Style Options") } else { tl!("Character Style Options") }
}

/// A page of the dialog, in the order of the list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Page {
    #[default]
    Basic,
    Advanced,
    OpenType,
    Indents,
    Justification,
    Hyphenation,
}

impl Page {
    /// The pages of a style of `kind`. A paragraph style's OpenType Features (#29170) and Composition (#29171)
    /// have no settings here yet, so they are not listed.
    fn all(kind: Kind) -> &'static [Page] {
        if kind.paragraph() {
            &[Page::Basic, Page::Advanced, Page::Indents, Page::Justification, Page::Hyphenation]
        } else {
            &[Page::Basic, Page::Advanced, Page::OpenType]
        }
    }

    fn title(self) -> &'static str {
        match self {
            Page::Basic => tl!("Basic Character Formats"),
            Page::Advanced => tl!("Advanced Character Formats"),
            Page::OpenType => tl!("OpenType Features"),
            Page::Indents => tl!("Indents and Spacing"),
            Page::Justification => tl!("Justification"),
            Page::Hyphenation => tl!("Hyphenation"),
        }
    }

    /// The style attributes the page sets for a style of `kind`; [`justification_page`] shows the Justification page's
    /// own. A paragraph style's kerning, case, position and Roman alignment follow with #29170.
    fn rows(self, kind: Kind) -> &'static [StyleAttribute] {
        match self {
            Page::Basic if kind.paragraph() => &[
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
            Page::OpenType | Page::Justification => &[],
            Page::Indents => &[
                StyleAttribute::Align,
                StyleAttribute::StartIndent,
                StyleAttribute::EndIndent,
                StyleAttribute::FirstLineIndent,
                StyleAttribute::SpaceBefore,
                StyleAttribute::SpaceAfter,
            ],
            Page::Hyphenation => &[StyleAttribute::Hyphenate],
        }
    }
}

/// The page list's rows.
struct Pages(&'static [Page]);

impl DisplayOrder<Page> for Pages {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> Page {
        self.0.get(at).copied().unwrap_or_default()
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.0.get(at).map(|page| Cow::Borrowed(page.title()))
    }
}

impl ItemSource<Page> for Pages {}

/// The open dialog.
pub(crate) struct TextStyleOptionsDialog {
    kind: Kind,
    document: DocId,
    /// The document's styles as the dialog opened, which the pending style is resolved against.
    styles: TextStyles,
    /// The style as the dialog opened: what Reset brings back. A character style is held as one without paragraph
    /// attributes.
    opening: ParagraphStyleDef,
    /// The style as edited so far.
    pending: ParagraphStyleDef,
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
    /// The entry of the size or an indent that was no number in this pass, until [`take`] opens its alert.
    invalid_entry: Option<(RangeAlert, Env)>,
    /// The field of the Justification page left empty in this pass, until [`take`] opens its alert.
    emptied: Option<(RangeAlert, Env)>,
    /// Why the last edit was refused, until [`take`] shows it in the status line.
    refusal: Option<String>,
    /// OK waits here for [`take`] to run the command, so a command that fails leaves the dialog open with its edits.
    held: HeldAnswer<ParagraphStyleDef>,
}

/// The style `id` of `styles`.
fn style_of(styles: &TextStyles, kind: Kind, id: u32) -> Option<ParagraphStyleDef> {
    if kind.paragraph() {
        return styles.para_style(id).cloned();
    }
    let def = styles.char_style(id)?.clone();
    Some(ParagraphStyleDef { id: def.id, name: def.name, char_attrs: def.attrs, ..Default::default() })
}

/// `pending` as an entry of the kind's `list` command, resolved against `styles`.
fn entry(styles: &TextStyles, kind: Kind, pending: &ParagraphStyleDef) -> Value {
    let styles = with_style(styles, kind, pending);
    let family = photocraft_text::fonts::DEFAULT_FAMILY;
    if kind.paragraph() {
        let resolved = json!({ "paragraph": styles.resolve_para(Some(pending.id)), "character": styles.resolve_char(Some(pending.id), None, family) });
        return json!({ "id": pending.id, "name": pending.name, "paragraphAttrs": pending.para_attrs, "characterAttrs": pending.char_attrs, "resolved": resolved });
    }
    json!({ "id": pending.id, "name": pending.name, "attrs": pending.char_attrs, "resolved": styles.resolve_char(None, Some(pending.id), family) })
}

/// `styles` with `pending` in place of the style of its id.
fn with_style(styles: &TextStyles, kind: Kind, pending: &ParagraphStyleDef) -> TextStyles {
    let mut styles = styles.clone();
    if kind.paragraph() {
        if let Some(def) = styles.para_style_mut(pending.id) {
            *def = pending.clone();
        }
    } else if let Some(def) = styles.char_style_mut(pending.id) {
        def.name.clone_from(&pending.name);
        def.attrs.clone_from(&pending.char_attrs);
    }
    styles
}

/// `pending` with the parameters of the kind's `set` command (without the id) applied, by the command's own rules.
fn edited(styles: &TextStyles, kind: Kind, pending: &ParagraphStyleDef, mut params: Value) -> Result<ParagraphStyleDef, String> {
    params["id"] = json!(pending.id);
    let edited = edited_styles(&with_style(styles, kind, pending), &params, kind.paragraph()).map_err(|e| e.to_string())?;
    Ok(style_of(&edited, kind, pending.id).unwrap_or_else(|| pending.clone()))
}

/// Applies one edit of a field to `pending`. A paragraph style's fields have no include check, so an attribute the style
/// did not set at the opening is one only while it differs from the value the dialog opened with (`styles`).
fn edit(styles: &TextStyles, kind: Kind, pending: &mut ParagraphStyleDef, params: Value) -> Result<(), String> {
    let mut next = edited(styles, kind, pending, params)?;
    if kind.paragraph()
        && let Some(opening) = styles.para_style(pending.id)
    {
        let resolved = &entry(styles, kind, opening)["resolved"];
        next.char_attrs.retain(|key, value| opening.char_attrs.contains_key(key) || resolved["character"].get(key) != Some(value));
        next.para_attrs.retain(|key, value| opening.para_attrs.contains_key(key) || resolved["paragraph"].get(key) != Some(value));
    }
    *pending = next;
    Ok(())
}

/// Takes `name` as the pending name; an empty one leaves it, as the command does.
fn rename(pending: &mut ParagraphStyleDef, name: &str) {
    let name = name.trim();
    if !name.is_empty() {
        name.clone_into(&mut pending.name);
    }
}

impl TextStyleOptionsDialog {
    /// What the pending style changes: the parameters of the one `set` command that OK runs. Only what differs from the
    /// opening is in it, so an attribute this build can't read stays as the file has it.
    fn params(&self) -> Value {
        let (mut attrs, mut clear) = (StyleAttrs::new(), Vec::new());
        for (before, after) in [(&self.opening.char_attrs, &self.pending.char_attrs), (&self.opening.para_attrs, &self.pending.para_attrs)] {
            attrs.extend(after.iter().filter(|(key, value)| before.get(*key) != Some(value)).map(|(key, value)| (key.clone(), value.clone())));
            clear.extend(before.keys().filter(|key| !after.contains_key(*key)));
        }
        let mut params = json!({ "id": self.pending.id, "attrs": attrs, "clear": clear });
        if self.pending.name != self.opening.name {
            params["name"] = json!(self.pending.name);
        }
        params
    }

    /// The attributes the pending style sets, in one object as the `set` command takes them.
    fn attrs(&self) -> StyleAttrs {
        self.pending.char_attrs.iter().chain(&self.pending.para_attrs).map(|(key, value)| (key.clone(), value.clone())).collect()
    }

    /// Whether the edited style is a character or a paragraph style.
    pub(crate) fn kind(&self) -> Kind {
        self.kind
    }

    /// The document the dialog edits a style of.
    pub(super) fn document(&self) -> DocId {
        self.document
    }

    /// The id of the edited style.
    pub(super) fn style(&self) -> u32 {
        self.pending.id
    }

    /// The pending style's colour: a character style's own, a paragraph style's as it results in.
    pub(super) fn color(&self) -> Result<Color, String> {
        color_picker::color(&with_style(&self.styles, self.kind, &self.pending), self.kind, self.pending.id)
    }

    /// Sets the pending colour the picker gave: `params` as [`color_picker`] builds them for the command.
    pub(super) fn set_color(&mut self, params: Value) -> Result<(), String> {
        edit(&self.styles, self.kind, &mut self.pending, params)
    }

    /// The parameters that show the pending look on the canvas; `None` while it is the document's own or
    /// Preview is off.
    pub(super) fn shown_params(&self) -> Option<Value> {
        let changed = self.pending.char_attrs != self.opening.char_attrs || self.pending.para_attrs != self.opening.para_attrs;
        (self.preview && changed && !self.held.is_accepted()).then(|| {
            let mut params = self.params();
            if let Some(object) = params.as_object_mut() {
                object.remove("name");
            }
            params
        })
    }
}

impl StackDialog for TextStyleOptionsDialog {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id(key(self.kind))
    }

    fn key(&self) -> Option<&str> {
        Some(key(self.kind))
    }

    fn show(&mut self, ui: &mut egui::Ui, _stack: &DialogStack) -> Option<DialogResult<()>> {
        let TextStyleOptionsDialog {
            kind,
            styles,
            opening,
            pending,
            page,
            preview,
            unit,
            fonts,
            pick_color,
            out_of_range,
            invalid_entry,
            emptied,
            refusal,
            held,
            ..
        } = self;
        let kind = *kind;
        let title = Label::from(title(kind));
        let shown = FormDialog::new(title.clone(), Bind::bound(pending))
            .opening(opening.clone())
            .held(held)
            .button_place(ButtonPlace::Side)
            // The page scrolls, not the whole body: Preview stays in view under it at any size.
            .collection_body(true)
            .shaped(|dialog| {
                dialog.id(dialog_id(key(kind))).resizable(true).overlay(|overlay| {
                    // design: allow[literal-size/vec2](the options dialogs' opening and minimum sizes in points: every page fits)
                    overlay.size(egui::vec2(760.0, 540.0)).min_size(egui::vec2(640.0, 540.0))
                })
            })
            .show(ui, |ui, _, pending| {
                let shown_page = *page;
                let mut edits = Vec::new();
                let mut picked = None;
                // Preview stands at the foot of the body, so it is at the bottom left on every page.
                // A paragraph style's dialog has none yet (#29167).
                let mut sections = Stack::new().fill();
                if !kind.paragraph() {
                    sections = sections.footer(|ui, _| {
                        Checkbox::new(Bind::bound(&mut *preview)).label(tl!("Preview")).show(ui);
                    });
                }
                sections.show(ui, |ui, _| {
                    let shown = SectionList::new(tl!("Pages"), &Pages(Page::all(kind)), shown_page).framed().body_label(shown_page.title()).show(
                        ui,
                        |row| ListRow::new(row.title()),
                        |ui| {
                            let entry = entry(styles, kind, pending);
                            let (values, char_style) = option_values(&entry, kind.paragraph(), shown_page.rows(kind));
                            let (families, faces) =
                                (crate::type_tool::families_unless_scanning(), crate::type_tool::styles_unless_scanning(&char_style.font_family));
                            let mut editor = TextStyleOptions::new(title.clone(), &values, shown_page.rows(kind), &families, &faces)
                                .unit(*unit)
                                .page(shown_page.title())
                                .checked_entries();
                            if kind.paragraph() {
                                // Basic Paragraph (0) keeps its name.
                                editor = editor.unchecked().renamable(pending.id != 0);
                            }
                            if let Some(fonts) = fonts.as_mut() {
                                editor = editor.font_picker(fonts.source());
                            }
                            let mut out = editor.show(ui);
                            *pick_color |= out.requests.take_color().is_some();
                            if let Some(range) = out.out_of_range.take() {
                                *out_of_range = Some((range, Env::of(ui)));
                            }
                            if let Some(range) = out.invalid_size.take().or(out.invalid_indent.take()) {
                                *invalid_entry = Some((range, Env::of(ui)));
                            }
                            for event in &out.edits {
                                if let EditEvent::Set { after, .. } | EditEvent::Commit { after, .. } = event {
                                    edits.extend(edit_of(&entry, kind.paragraph(), after));
                                }
                            }
                            if shown_page == Page::Justification {
                                let style: ParagraphStyle = serde_json::from_value(entry["resolved"]["paragraph"].clone()).unwrap_or_default();
                                let changed = justification_page::show(ui, &style);
                                if !changed.attrs.is_empty() {
                                    edits.push(Edit::Set(json!({ "attrs": changed.attrs })));
                                }
                                if let Some(range) = changed.out_of_range {
                                    *out_of_range = Some((range, Env::of(ui)));
                                }
                                if let Some(range) = changed.emptied {
                                    *emptied = Some((range, Env::of(ui)));
                                }
                            } else if shown_page.rows(kind).is_empty() {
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
                        Edit::Rename(name) => rename(pending, &name),
                        Edit::Set(params) => {
                            if let Err(error) = edit(styles, kind, pending, params) {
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
        self.held.state()
    }

    /// `name`, `page` (one of the kind's [`Page::all`]), a character style's `preview`, and `attrs`, the attributes the
    /// style sets, in one object as the kind's `set` command takes them.
    fn json_fields(&self) -> Option<Value> {
        let mut fields = json!({ "name": self.pending.name, "page": self.page, "attrs": self.attrs() });
        if !self.kind.paragraph() {
            fields["preview"] = json!(self.preview);
        }
        Some(fields)
    }

    /// `attrs` replaces every attribute: one that is left out is no longer set by the style.
    fn set_json_field(&mut self, _ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        if self.held.is_waiting() {
            return Err(FieldRefusal::Inactive.message(field));
        }
        match field {
            "name" if self.kind.paragraph() && self.pending.id == 0 => Err(FieldRefusal::Inactive.message(field)),
            "name" => match value.as_str().map(str::trim) {
                Some(name) if !name.is_empty() => {
                    rename(&mut self.pending, name);
                    Ok(())
                }
                _ => Err(FieldRefusal::Rejects(&value).message(field)),
            },
            "page" => {
                let page = serde_json::from_value(value.clone()).ok().filter(|page| Page::all(self.kind).contains(page));
                self.page = page.ok_or_else(|| FieldRefusal::Rejects(&value).message(field))?;
                Ok(())
            }
            "preview" if !self.kind.paragraph() => {
                self.preview = value.as_bool().ok_or_else(|| FieldRefusal::Rejects(&value).message(field))?;
                Ok(())
            }
            "attrs" if value.is_object() => {
                self.pending = edited(&self.styles, self.kind, &self.pending, json!({ "attrs": value, "replace": true }))?;
                Ok(())
            }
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
pub(crate) fn current(app: &PhotocraftApp) -> Option<&TextStyleOptionsDialog> {
    app.framework.dialogs.get::<TextStyleOptionsDialog>()
}

/// The command OK of dialog `id` runs, if it is this dialog: what automation's OK is judged as.
pub(crate) fn command(app: &PhotocraftApp, id: DialogId) -> Option<(String, Value)> {
    app.framework.dialogs.get_by_id::<TextStyleOptionsDialog>(id).map(|open| (set_command(open.kind).to_owned(), open.params()))
}

/// Opens the options of character style `id` of the active document ([`open_kind`]).
#[cfg(test)]
pub(crate) fn open(app: &mut PhotocraftApp, id: u32) -> Result<DialogId, String> {
    open_kind(app, Kind::Character, id)
}

/// Opens the options of the style `id` of the active document on the first page. With that style's dialog open already,
/// answers with it. A text edit in progress is committed before a paragraph style's opens.
pub(crate) fn open_kind(app: &mut PhotocraftApp, kind: Kind, id: u32) -> Result<DialogId, String> {
    let document = app.session.active().ok_or("no active document")?.doc.id;
    if !holds(app, kind, document, id) {
        return Err(if kind.paragraph() { "no such paragraph style" } else { "no such character style" }.into());
    }
    if let Some(open) = current(app).filter(|open| open.kind == kind && open.document == document && open.style() == id) {
        return Ok(open.id());
    }
    if app.dialog_open() {
        return Err(format!("close the current dialog before opening the options of a {} style", kind.name()));
    }
    if kind.paragraph() && app.ui.text_edit.is_some() {
        crate::type_tool::commit(app);
        if app.ui.text_edit.is_some() {
            return Err("finish the text edit before opening the options of a paragraph style".into());
        }
    }
    let mut styles = app.session.active().ok_or("no active document")?.doc.text_styles.clone();
    // The file's own style data plays no part here and can be large.
    styles.psd_raw = None;
    let opening = style_of(&styles, kind, id).ok_or("the style is gone")?;
    let dialog = TextStyleOptionsDialog {
        kind,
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
        invalid_entry: None,
        emptied: None,
        refusal: None,
        held: HeldAnswer::new(),
    };
    Ok(app.framework.dialogs.open(dialog))
}

/// Whether `document` is the active one and still has the style `style`: what an open dialog stands on.
pub(super) fn holds(app: &PhotocraftApp, kind: Kind, document: DocId, style: u32) -> bool {
    app.session.active().is_some_and(|st| {
        let styles = &st.doc.text_styles;
        st.doc.id == document && if kind.paragraph() { styles.para_style(style).is_some() } else { styles.char_style(style).is_some() }
    })
}

/// Once per pass before the host runs: hands the dialog the font picker's settings and the type unit, or cancels it
/// when its document is no longer the active one or its style is gone.
pub(crate) fn check(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some((kind, document, style)) = current(app).map(|open| (open.kind, open.document, open.style())) else { return };
    if !holds(app, kind, document, style) {
        app.framework.dialogs.cancel_by_id(ctx, dialog_id(key(kind)));
        return;
    }
    let (fonts, unit) = (crate::type_tool::font_state(app), crate::type_tool::doc_unit(app));
    if let Some(open) = app.framework.dialogs.get_mut::<TextStyleOptionsDialog>() {
        open.fonts = Some(fonts);
        open.unit = unit;
    }
}

/// Stores what the pass changed in the font picker, opens the alerts of the entries the pass committed and the colour
/// picker the Color row asked for, and runs the command of a held OK: the dialog closes once it succeeded and shows why
/// it failed otherwise.
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if let Some(open) = app.framework.dialogs.get_mut::<TextStyleOptionsDialog>() {
        let (kind, style, fonts, refusal) = (open.kind, open.style(), open.fonts.take(), open.refusal.take());
        let pick_color = std::mem::take(&mut open.pick_color);
        let (out_of_range, invalid_entry, emptied) = (open.out_of_range.take(), open.invalid_entry.take(), open.emptied.take());
        if let Some(fonts) = fonts {
            crate::type_tool::finish_font_state(app, fonts);
        }
        let (title, parent) = (Label::from(title(kind)), Some(dialog_id(key(kind))));
        if let Some((range, env)) = out_of_range {
            crate::dialogs::alerts::show_under(app, Alert::range(title.clone(), &range, &env), parent);
        }
        if let Some((range, env)) = invalid_entry {
            crate::dialogs::alerts::show_under(app, Alert::restored(title.clone(), &range, &env), parent);
        }
        if let Some((range, env)) = emptied {
            crate::dialogs::alerts::show_under(app, Alert::invalid_entry(title, &range, &env), parent);
        }
        let picker = if pick_color { color_picker::open(app, kind, style).err() } else { None };
        if let Some(error) = refusal.or(picker) {
            show_error(app, error);
        }
    }
    let filed = app.framework.dialogs.get_mut::<TextStyleOptionsDialog>().and_then(|open| open.held.take().map(|_| (open.kind, open.document, open.params())));
    if let Some((kind, document, params)) = filed {
        let ran = app.with_document(document, |app| app.run(set_command(kind), params));
        if let Some(open) = app.framework.dialogs.get_mut::<TextStyleOptionsDialog>() {
            open.held.answer(ran.map(|_| ()).map_err(Label::from));
        }
        ctx.request_repaint();
    }
    if app.framework.dialogs.take::<TextStyleOptionsDialog>().is_some() {
        app.text_style_preview = None;
    }
}

pub(super) fn show_error(app: &mut PhotocraftApp, error: String) {
    app.ui.status = error;
    app.ui.status_error = true;
}
