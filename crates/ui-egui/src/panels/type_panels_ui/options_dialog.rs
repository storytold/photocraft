//! The Character Style Options dialog (#28050) and the Paragraph Style Options dialog (#29166): the options of one
//! style on pages. The dialog edits a copy of the style; OK runs the whole edit as one `type.characterStyle.set` or
//! `type.paragraphStyle.set`, Cancel leaves the document as it was. While Preview is on, the canvas and the Properties
//! panel show the copy (#28051); a paragraph style's always shows.

use std::borrow::Cow;

use craft::behavior::{DisplayOrder, EditEvent, IconId, ItemSource};
use craft::text::ui::DocUnit;
use craft::text::ui::character::{StyleAttribute, TextStyleOptions};
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft::ui::dialog::{
    ButtonPlace, DialogId, DialogResult, DialogStack, FieldRefusal, HeldAnswer, HeldOk, PromptChoice, StackDialog, StandardPrompt, dialog_id,
};
use craft::ui::layout_components::Stack;
use craft::ui::list::ListRow;
use craft::ui::patterns::form_dialogs::{FormDialog, SectionList};
use craft::ui::runtime::env::Label;
use photocraft_doc::text_styles::{ParagraphStyleDef, StyleAttrs};
use photocraft_doc::{Color, DocId, TextStyles};
use photocraft_engine::DocState;
use photocraft_engine::type_styles_cmds::{StyleNameFault, check_character_style_name, edited_styles};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::color_picker::{self, Kind};
use super::style_options::{Edit, edit_of, feature_source, merged_features, option_values, switch_boxes_back};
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
    Hyphenation,
}

impl Page {
    /// The pages of a style of `kind`. A paragraph style's Composition (#29171) and Justification (#29173) have no
    /// settings here yet, so they are not listed.
    fn all(kind: Kind) -> &'static [Page] {
        const PAGES: [Page; 5] = [Page::Basic, Page::Advanced, Page::OpenType, Page::Indents, Page::Hyphenation];
        if kind.paragraph() { &PAGES } else { &[Page::Basic, Page::Advanced, Page::OpenType] }
    }

    fn title(self) -> &'static str {
        match self {
            Page::Basic => tl!("Basic Character Formats"),
            Page::Advanced => tl!("Advanced Character Formats"),
            Page::OpenType => tl!("OpenType Features"),
            Page::Indents => tl!("Indents and Spacing"),
            Page::Hyphenation => tl!("Hyphenation"),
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
            Page::Advanced => &[StyleAttribute::VerticalScale, StyleAttribute::HorizontalScale, StyleAttribute::BaselineShift, StyleAttribute::Language],
            Page::OpenType => &[StyleAttribute::OpenType],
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

/// The choices of `page`'s Language row, none for a page without one: the Character panel's, then the language the
/// style holds, by its tag, when a command or a file set one that is not among them.
fn languages(page: Page, held: Option<&str>) -> Vec<(String, String)> {
    if !page.rows().contains(&StyleAttribute::Language) {
        return Vec::new();
    }
    let mut entries = crate::type_tool::language_entries();
    if let Some(tag) = held.filter(|tag| !tag.is_empty() && !entries.iter().any(|(listed, _)| listed == tag)) {
        entries.push((tag.to_owned(), tag.to_owned()));
    }
    entries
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
pub(crate) struct TextStyleOptionsDialog {
    kind: Kind,
    document: DocId,
    /// The document's styles as of `revision`, which the pending style is resolved against.
    styles: TextStyles,
    /// The document's revision `styles` is from.
    revision: u64,
    /// The history state `styles` is from, and the newest one there was then ([`replaced`]).
    state: u64,
    newest: u64,
    /// A command took the style out of the document: a later one may have given its id to another style.
    lost: bool,
    /// The style as the document has it: what Reset brings back. A character style is held as one without paragraph
    /// attributes.
    opening: ParagraphStyleDef,
    /// The style as the edits of `pending` are told from: the style as it was when each edit began. It follows the
    /// document except where an edit is pending, so an edit stays one when a command gives the style the same value
    /// ([`rebased`]). Reset brings it back to `opening`.
    origin: ParagraphStyleDef,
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
    /// Why the last edit was refused, until [`take`] shows it in the status line.
    refusal: Option<String>,
    /// OK waits here for [`take`] to run the command, so a command that fails leaves the dialog open with its edits.
    held: HeldAnswer<ParagraphStyleDef>,
    /// Why the last OK refused the name, for automation: the window shows it in [`NameAlert`], not in the dialog.
    name_refused: Option<&'static str>,
}

/// `styles` without the file's own style records: the dialog resolves a style on every pass and never reads them.
fn without_records(styles: &TextStyles) -> TextStyles {
    let TextStyles { character, paragraph, basic, psd_raw: _ } = styles;
    TextStyles { character: character.clone(), paragraph: paragraph.clone(), basic: basic.clone(), psd_raw: None }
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

/// The keys that make up one value with `key`: the kerning and its number, the parts of a font.
fn one_value(key: &str) -> &'static [&'static str] {
    const VALUES: [&[&str]; 2] = [&["kerning", "kern"], &["font_family", "font_style", "postscript_name", "weight", "italic"]];
    VALUES.into_iter().find(|keys| keys.contains(&key)).unwrap_or_default()
}

/// Applies one edit of a field to `pending`. A paragraph style's fields have no include check, so an attribute the style
/// did not set at the opening is one only while it differs from the value the dialog opened with (`styles`). Keys that
/// are [`one_value`] count together: half of them would mix with a later change of Basic Paragraph.
fn edit(styles: &TextStyles, kind: Kind, pending: &mut ParagraphStyleDef, params: Value) -> Result<(), String> {
    let mut next = edited(styles, kind, pending, params)?;
    // A character style's own list: a box switched off and on again gets its alternate back as well.
    if !kind.paragraph()
        && let (Some(features), Some(opening)) = (next.char_attrs.get_mut("features"), styles.char_style(pending.id))
    {
        switch_boxes_back(features, &Value::Object(pending.char_attrs.clone()), &Value::Object(opening.attrs.clone()), false);
    }
    if kind.paragraph()
        && let Some(opening) = styles.para_style(pending.id)
    {
        let resolved = &entry(styles, kind, opening)["resolved"];
        let before = &resolved["character"];
        if let Some(features) = next.char_attrs.get_mut("features") {
            switch_boxes_back(features, &entry(styles, kind, pending)["resolved"]["character"], before, true);
        }
        let own = next.char_attrs.clone();
        let changed = |key: &str| own.get(key).is_some_and(|value| !same(before.get(key), value));
        next.char_attrs.retain(|key, _| opening.char_attrs.contains_key(key) || changed(key) || one_value(key).iter().any(|key| changed(key)));
        next.para_attrs.retain(|key, value| opening.para_attrs.contains_key(key) || !same(resolved["paragraph"].get(key), value));
    }
    *pending = next;
    Ok(())
}

/// Whether a style that results in `resolved` already has `value`. A resolved number has been through the model's `f32`.
fn same(resolved: Option<&Value>, value: &Value) -> bool {
    match (resolved.and_then(Value::as_f64), value.as_f64()) {
        (Some(a), Some(b)) => a as f32 == b as f32,
        _ => resolved == Some(value),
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

    /// Whether Preview is on.
    pub(super) fn previews(&self) -> bool {
        self.preview
    }

    /// Sets the pending colour the picker gave: `params` as [`color_picker`] builds them for the command.
    pub(super) fn set_color(&mut self, params: Value) -> Result<(), String> {
        let before = self.pending.clone();
        let result = edit(&self.styles, self.kind, &mut self.pending, params);
        touched(&mut self.origin, &self.opening, &before, &self.pending);
        result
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
        let TextStyleOptionsDialog { kind, styles, opening, origin, pending, page, preview, unit, fonts, pick_color, refusal, held, .. } = self;
        let kind = *kind;
        let title = Label::from(title(kind));
        let before = pending.clone();
        let shown = FormDialog::new(title.clone(), Bind::bound(&mut *pending))
            .opening(opening.clone())
            .held(held)
            .button_place(ButtonPlace::Side)
            // The page scrolls, not the whole body: Preview stays in view under it at any size.
            .collection_body(true)
            .shaped(|dialog| {
                dialog.id(dialog_id(key(kind))).resizable(true).overlay(|overlay| {
                    // design: allow[literal-size/vec2](the options dialogs' opening and minimum sizes in points: every page fits)
                    overlay.size(egui::vec2(760.0, 580.0)).min_size(egui::vec2(640.0, 580.0))
                })
            })
            .show(ui, |ui, _, pending| {
                let shown_page = *page;
                let mut changes = Vec::new();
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
                            let (values, char_style) = option_values(&entry, kind.paragraph(), shown_page.rows());
                            let (families, faces) =
                                (crate::type_tool::families_unless_scanning(), crate::type_tool::styles_unless_scanning(&char_style.font_family));
                            let languages = languages(shown_page, char_style.language.as_deref());
                            let mut editor = TextStyleOptions::new(title.clone(), &values, shown_page.rows(), &families, &faces)
                                .unit(*unit)
                                .page(shown_page.title())
                                .languages(&languages);
                            if kind.paragraph() {
                                // Basic Paragraph (0) keeps its name.
                                editor = editor.unchecked().renamable(pending.id != 0);
                            }
                            if let Some(fonts) = fonts.as_mut() {
                                editor = editor.font_picker(fonts.source());
                            }
                            let mut out = editor.show(ui);
                            *pick_color |= out.requests.take_color().is_some();
                            for event in &out.edits {
                                if let EditEvent::Set { after, .. } | EditEvent::Commit { after, .. } = event {
                                    changes.push(after.clone());
                                }
                            }
                        },
                    );
                    if shown.is_some() {
                        picked = shown;
                    }
                });
                // Each change is read against the style with the ones before it: the `features` list is stored as a whole.
                for change in changes {
                    let Some(change) = edit_of(&entry(styles, kind, pending), kind.paragraph(), &change) else { continue };
                    match change {
                        Edit::Rename(name) => pending.name = name,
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
        // What the pass changed, also Reset and Undo of the form, is the user's.
        touched(origin, opening, &before, pending);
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
        let before = self.pending.clone();
        match field {
            "name" if self.kind.paragraph() && self.pending.id == 0 => Err(FieldRefusal::Inactive.message(field)),
            "name" => match value.as_str().map(str::trim) {
                Some(name) if !name.is_empty() => {
                    name.clone_into(&mut self.pending.name);
                    touched(&mut self.origin, &self.opening, &before, &self.pending);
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
            "attrs" => {
                let Value::Object(mut attrs) = value else { return Err(FieldRefusal::Rejects(&value).message(field)) };
                let replaced = |attrs: &StyleAttrs| edited(&self.styles, self.kind, &self.pending, json!({ "attrs": attrs, "replace": true }));
                if let Ok(next) = replaced(&attrs) {
                    self.pending = next;
                    touched(&mut self.origin, &self.opening, &before, &self.pending);
                    return Ok(());
                }
                // This build may not know an attribute a newer file's style has: one sent back as it was read is kept as it is.
                let kept = |own: &StyleAttrs| -> StyleAttrs {
                    own.iter().filter(|(key, value)| attrs.get(*key) == Some(value)).map(|(k, v)| (k.clone(), v.clone())).collect()
                };
                let (kept_char, kept_para) = (kept(&self.pending.char_attrs), kept(&self.pending.para_attrs));
                attrs.retain(|key, _| !kept_char.contains_key(key) && !kept_para.contains_key(key));
                let mut next = replaced(&attrs)?;
                for (own, kept) in [(&mut next.char_attrs, kept_char), (&mut next.para_attrs, kept_para)] {
                    for (key, value) in kept {
                        own.entry(key).or_insert(value);
                    }
                }
                self.pending = next;
                touched(&mut self.origin, &self.opening, &before, &self.pending);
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
        self.origin = self.opening.clone();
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
    let st = app.session.active().ok_or("no active document")?;
    let styles = without_records(&st.doc.text_styles);
    let opening = style_of(&styles, kind, id).ok_or("the style is gone")?;
    let dialog = TextStyleOptionsDialog {
        kind,
        state: st.history.current_id(),
        newest: st.history.row_ids().max().unwrap_or_default(),
        lost: false,
        revision: st.revision,
        document,
        styles,
        pending: opening.clone(),
        origin: opening.clone(),
        opening,
        page: Page::default(),
        preview: true,
        unit: crate::type_tool::doc_unit(app),
        fonts: None,
        pick_color: false,
        refusal: None,
        held: HeldAnswer::new(),
        name_refused: None,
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

/// Notes after each command whether the document still has the style of the open dialog. The commands between two passes
/// may delete it and give its id to another one.
pub(crate) fn after_command(app: &mut PhotocraftApp) {
    let Some((kind, document, style)) = current(app).map(|open| (open.kind, open.document, open.style())) else { return };
    let gone = app.session.active().is_some_and(|st| st.doc.id == document && style_of(&st.doc.text_styles, kind, style).is_none());
    if let Some(open) = app.framework.dialogs.get_mut::<TextStyleOptionsDialog>().filter(|_| gone) {
        open.lost = true;
    }
}

/// Whether another style took over the id of the style `open` edits: a deleted style's id is given out again. A command
/// that took the style away is noted ([`after_command`]); a move in the history can pass over that. The paragraph
/// styles' states show it: one between where the style was read and now does not have it. The character styles' do not,
/// as their list changes without a history step, nor does a state that is gone: any difference counts there. Basic
/// Paragraph is always itself.
fn replaced(st: &DocState, open: &TextStyleOptionsDialog) -> bool {
    if open.kind.paragraph() && open.style() == 0 {
        return false;
    }
    let (current, of) = (st.history.current_id(), |styles: &TextStyles| style_of(styles, open.kind, open.style()));
    let moved = current != open.state && current <= open.newest;
    if open.lost || !moved {
        return open.lost;
    }
    match (st.history.row_of(open.state), st.history.row_of(current)) {
        (Some(then), Some(now)) if open.kind.paragraph() => {
            (then.min(now)..=then.max(now)).any(|row| st.history.row_doc(row, &st.doc).is_some_and(|doc| of(&doc.text_styles).is_none()))
        }
        _ => of(&st.doc.text_styles).as_ref() != Some(&open.opening),
    }
}

/// The keys of `to` that differ from `from`, each with the other keys that are [`one_value`] with it: half of a font
/// would mix with a later change of the style.
fn changed_keys(from: &StyleAttrs, to: &StyleAttrs) -> std::collections::BTreeSet<String> {
    let differs = |key: &str| from.get(key) != to.get(key);
    from.keys()
        .chain(to.keys())
        .filter(|key| differs(key))
        .flat_map(|key| std::iter::once(key.as_str()).chain(one_value(key).iter().copied()))
        .map(str::to_owned)
        .collect()
}

/// Sets `key` of `attrs` to `value`, or takes it out when there is none.
fn put(attrs: &mut StyleAttrs, key: &str, value: Option<&Value>) {
    match value {
        Some(value) => attrs.insert(key.to_owned(), value.clone()),
        None => attrs.remove(key),
    };
}

/// Notes in `origin` that the user changed `before` to `after`: what they changed is told from `opening` from now on, so
/// it is an edit only while it differs from that, whatever a command does to the style in the meantime.
fn touched(origin: &mut ParagraphStyleDef, opening: &ParagraphStyleDef, before: &ParagraphStyleDef, after: &ParagraphStyleDef) {
    if before.name != after.name {
        origin.name.clone_from(&opening.name);
    }
    for (kept, own, from, to) in [
        (&mut origin.char_attrs, &opening.char_attrs, &before.char_attrs, &after.char_attrs),
        (&mut origin.para_attrs, &opening.para_attrs, &before.para_attrs, &after.para_attrs),
    ] {
        for key in changed_keys(from, to) {
            put(kept, &key, own.get(&key));
        }
    }
}

/// The edits of a draft, from `origin` to `pending` in `before`, on the style as `now` has it, and the origin they are
/// told from next: `now`'s style, with what the draft edits as `origin` has it, so an edit that a command gives the
/// style as well stays one.
fn rebased(
    kind: Kind,
    before: &TextStyles,
    origin: &ParagraphStyleDef,
    pending: &ParagraphStyleDef,
    now: &TextStyles,
) -> Option<(ParagraphStyleDef, ParagraphStyleDef)> {
    let current = style_of(now, kind, pending.id)?;
    let (mut next, mut base) = (current.clone(), current.clone());
    if pending.name != origin.name {
        next.name.clone_from(&pending.name);
        base.name.clone_from(&origin.name);
    }
    for (own, kept, from, to) in [
        (&mut next.char_attrs, &mut base.char_attrs, &origin.char_attrs, &pending.char_attrs),
        (&mut next.para_attrs, &mut base.para_attrs, &origin.para_attrs, &pending.para_attrs),
    ] {
        for key in changed_keys(from, to) {
            put(own, &key, to.get(&key));
            put(kept, &key, from.get(&key));
        }
    }
    if pending.char_attrs.get("features") != origin.char_attrs.get("features")
        && let Some(features) = pending.char_attrs.get("features")
    {
        let was = feature_source(&entry(before, kind, origin), kind.paragraph());
        let list = feature_source(&entry(now, kind, &current), kind.paragraph());
        next.char_attrs.insert("features".into(), merged_features(features, &was, &list));
        // The list as it was before the edits, on the one the style has now.
        base.char_attrs.insert("features".into(), merged_features(&was, features, &list));
    }
    Some((next, base))
}

/// Whether the open dialog still stands on its style, and brings its draft onto the document as it is now: the edits stay,
/// on the document's styles as they are now. `false` when its document is no longer the active one, its style is gone or
/// another one has its id. Without a dialog, `true`.
pub(super) fn sync(app: &mut PhotocraftApp) -> bool {
    let Some((kind, document, style)) = current(app).map(|open| (open.kind, open.document, open.style())) else { return true };
    if !holds(app, kind, document, style) {
        return false;
    }
    let changed = app.session.active().zip(current(app)).filter(|(st, open)| st.revision != open.revision);
    if let Some((st, open)) = changed {
        if replaced(st, open) {
            return false;
        }
        let (revision, state, styles) = (st.revision, st.history.current_id(), without_records(&st.doc.text_styles));
        let newest = st.history.row_ids().max().unwrap_or_default();
        let draft = rebased(kind, &open.styles, &open.origin, &open.pending, &styles).zip(style_of(&styles, kind, style));
        if let (Some(((pending, origin), opening)), Some(open)) = (draft, app.framework.dialogs.get_mut::<TextStyleOptionsDialog>()) {
            (open.revision, open.state, open.newest, open.styles, open.pending, open.origin, open.opening) =
                (revision, state, newest, styles, pending, origin, opening);
        }
    }
    true
}

/// Once per pass before the host runs: hands the dialog the font picker's settings and the type unit, or cancels it
/// when its document is no longer the active one or its style is gone or another one has its id ([`sync`]). After a
/// change from outside the edits stay.
pub(crate) fn check(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(kind) = current(app).map(|open| open.kind) else { return };
    if !sync(app) {
        app.framework.dialogs.cancel_by_id(ctx, dialog_id(key(kind)));
        return;
    }
    let (fonts, unit) = (crate::type_tool::font_state(app), crate::type_tool::doc_unit(app));
    if let Some(open) = app.framework.dialogs.get_mut::<TextStyleOptionsDialog>() {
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
    let Some(id) = current(app).map(StackDialog::id) else { return };
    app.framework.dialogs.cancel_by_id(&ctx, id);
    take(app, &ctx);
}

/// Stores what the pass changed in the font picker, opens the colour picker the Color row asked for and runs the
/// command of a held OK: the dialog closes once it succeeded and shows why it failed otherwise. A name
/// the document can't take gets its message instead.
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if let Some(open) = app.framework.dialogs.get_mut::<TextStyleOptionsDialog>() {
        let (kind, style, fonts, refusal) = (open.kind, open.style(), open.fonts.take(), open.refusal.take());
        let pick_color = std::mem::take(&mut open.pick_color);
        if let Some(fonts) = fonts {
            crate::type_tool::finish_font_state(app, fonts);
        }
        let picker = if pick_color { color_picker::open(app, kind, style).err() } else { None };
        if let Some(error) = refusal.or(picker) {
            show_error(app, error);
        }
    }
    let filed = app.framework.dialogs.get_mut::<TextStyleOptionsDialog>().and_then(|open| open.held.take().map(|_| (open.kind, open.document, open.params())));
    if let Some((kind, document, params)) = filed {
        let fault = if kind.paragraph() { None } else { name_fault(app, document, &params) };
        let ran = if fault.is_none() { app.with_document(document, |app| app.run(set_command(kind), params)).map(|_| ()) } else { Ok(()) };
        if let Some(open) = app.framework.dialogs.get_mut::<TextStyleOptionsDialog>() {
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
        && let Some(open) = app.framework.dialogs.get_mut::<TextStyleOptionsDialog>()
    {
        open.name_refused = None;
    }
    if app.framework.dialogs.take::<TextStyleOptionsDialog>().is_some() {
        app.text_style_preview = None;
    }
}

pub(super) fn show_error(app: &mut PhotocraftApp, error: String) {
    app.ui.status = error;
    app.ui.status_error = true;
}
