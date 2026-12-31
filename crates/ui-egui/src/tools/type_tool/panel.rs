use craft::behavior::{EditEvent, IconId, Mixed};
use craft::text::ui::DocUnit;
use craft::text::ui::character::{CharacterControls, OpenTypeRow, ParagraphControls};
use craft::text::ui::type_bar::TypeBarChange;
use craft::text::ui::type_options::{TextAntiAlias, TextOrientation, TypeOptionWords};
use craft::ui::buttons::{Button, ToggleButton};
use craft::ui::choice::Segmented;
use craft::ui::contract::{Bind, Entry, GlyphLabel, LabelKind, PopupKind, Props as _, Show as _, ShowContainer as _, SideLabel, Sizing, Trigger};
use craft::ui::display::Text;
use craft::ui::form::Field;
use craft::ui::layout_components::Row;
use craft::ui::menu::Menu;
use craft::ui::pickers::Select;
use craft::ui::runtime::env::{Env, UnitKind};
use craft::ui::sections::Section;
use craft::ui::style::TypeRole;
use photocraft_engine::type_extra_cmds::{KANA_FEATURE_TAG, NumeralsStyle, OpenTypePosition, PROPORTIONAL_METRICS_COMMAND, ROMAN_ITALIC_FEATURE_TAG};

use super::defaults::{apply, apply_defaults, formatting_params, formatting_targets, opentype_props, remember_opentype_result, target, target_text};
use super::editing::{edit_home, name_edit_history};
use super::{PhotocraftApp, fonts, json, values};

/// The Character panel's OpenType buttons, in Photoshop's order: (feature tag, command id,
/// tooltip). The tooltips are the Type › OpenType menu labels.
pub(crate) const OPENTYPE_BUTTONS: [(&str, &str, &str); 8] = [
    ("liga", "type.openType.standardLigatures", "Standard Ligatures"),
    ("calt", "type.openType.contextualAlternates", "Contextual Alternates"),
    ("dlig", "type.openType.discretionaryLigatures", "Discretionary Ligatures"),
    ("swsh", "type.openType.swash", "Swash"),
    ("salt", "type.openType.stylisticAlternates", "Stylistic Alternates"),
    ("titl", "type.openType.titlingAlternates", "Titling Alternates"),
    ("ordn", "type.openType.ordinals", "Ordinals"),
    ("frac", "type.openType.fractions", "Fractions"),
];

/// The Character panel's OpenType buttons after the eight [`OPENTYPE_BUTTONS`], in Type › OpenType's order (#21404):
/// (feature tag, command id, tooltip, icon). Each is enabled and pressed as its Type menu row is.
const EAST_ASIAN_OPENTYPE_BUTTONS: [(&str, &str, &str, &str); 3] = [
    ("palt", PROPORTIONAL_METRICS_COMMAND, "Proportional Metrics", "text"),
    (KANA_FEATURE_TAG, "type.openType.kana", "Kana", "text"),
    (ROMAN_ITALIC_FEATURE_TAG, "type.openType.romanItalics", "Roman Italics", "text_italic"),
];

/// The command of the Character panel's OpenType button for the feature `tag`.
pub(crate) fn opentype_command(tag: &str) -> Option<&'static str> {
    let eight = OPENTYPE_BUTTONS.iter().map(|&(t, id, _)| (t, id));
    let east_asian = EAST_ASIAN_OPENTYPE_BUTTONS.iter().map(|&(t, id, _, _)| (t, id));
    eight.chain(east_asian).find(|&(button, _)| button == tag).map(|(_, id)| id)
}

/// [`EAST_ASIAN_OPENTYPE_BUTTONS`] as the Character controls draw them, pressed and enabled as the Type menu shows the
/// same rows: Kana and Roman Italics need Japanese text in a font with the feature, Proportional Metrics is always on
/// and greyed. A greyed button's tooltip says why. A pixel layer selected beside the type layers greys only the menu's
/// rows (#32344). With `preview`, a preview of the target's document, Kana and Roman Italics are pressed as it has them.
fn east_asian_opentype_rows(app: &PhotocraftApp, preview: Option<&photocraft_doc::Document>) -> Vec<OpenTypeRow> {
    EAST_ASIAN_OPENTYPE_BUTTONS
        .iter()
        .map(|&(tag, id, name, icon)| {
            let previewed = (id != PROPORTIONAL_METRICS_COMMAND).then(|| values::japanese_toggle_in(app, preview, tag)).flatten();
            let on = previewed.or_else(|| crate::view_cmds::checked(app, id)).unwrap_or(false);
            let row = OpenTypeRow::new(tag, tl!(name), icon).on(Some(on));
            if crate::menus::is_enabled_after_transform(app, id) {
                row
            } else if id == PROPORTIONAL_METRICS_COMMAND {
                row.disabled(tl!("Proportional Metrics is always on"))
            } else {
                row.disabled(tl!("Needs Japanese text in a font that has this feature"))
            }
        })
        .collect()
}

/// Runs an OpenType toggle command on the Character panel's scope: the edited layer's selected
/// characters (or its whole text) while typing, else every selected type layer. The new state
/// is explicit, so it follows the button the user saw rather than the layer's first run. The new
/// state is also new type's (#12463).
pub(crate) fn toggle_opentype(app: &mut PhotocraftApp, id: &str, shown_on: bool) {
    let props = OPENTYPE_BUTTONS.iter().find(|(_, command, _)| *command == id).map(|(tag, _, _)| opentype_props(tag, !shown_on));
    let Some(mut p) = formatting_params(app) else {
        if let Some(props) = props {
            apply_defaults(app, &props);
        }
        return;
    };
    p["on"] = json!(!shown_on);
    if app.run(id, p).is_ok()
        && let Some(props) = props
    {
        apply_defaults(app, &props);
    }
}

/// Properties panel sections for a type layer: Character, Paragraph and Type Options (#155).
pub fn type_properties(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    type_sections(app, ui, true, true, false);
    super::dynamic_text::section(app, ui);
    type_options(app, ui);
}

/// Window › Character / Paragraph (#150): the same controls as Properties, in their own dock
/// group. Without a type target they edit the defaults for the next Type-tool layer.
pub fn character_panel(app: &mut PhotocraftApp, ui: &mut egui::Ui, paragraph: bool) {
    type_sections(app, ui, !paragraph, paragraph, true);
}

/// A section of a type layer's Properties page. The inspector's widget ids change with the layer, so each would start open
/// on every layer: the open state is kept for the session under `name`, for every type layer in every document (#31507).
pub(super) fn page_section(ui: &mut egui::Ui, name: &'static str, title: &'static str, mut body: impl FnMut(&mut egui::Ui)) {
    let key = egui::Id::unique("properties.type_layer.section_open").with(name);
    let mut open = ui.ctx().data(|data| data.get_temp(key)).unwrap_or(true);
    Section::new(title).open(Bind::bound(&mut open)).show(ui, |ui, _| body(ui));
    ui.ctx().data_mut(|data| data.insert_temp(key, open));
}

/// The Character and/or Paragraph sections.
fn type_sections(app: &mut PhotocraftApp, ui: &mut egui::Ui, character: bool, paragraph: bool, standalone_panel: bool) {
    if !standalone_panel && target(app).is_none() {
        return;
    }
    let unit = values::doc_unit(app);
    if character {
        // Only the Character panel has the anti-aliasing select; Properties has it in Type Options.
        if standalone_panel {
            Section::new(tl!("Character")).show(ui, |ui, _| character_controls(app, ui, unit, true));
        } else {
            page_section(ui, "character", tl!("Character"), |ui| character_controls(app, ui, unit, false));
        }
    }
    if paragraph {
        if standalone_panel {
            Section::new(tl!("Paragraph")).show(ui, |ui, _| paragraph_controls(app, ui, unit, true));
        } else {
            page_section(ui, "paragraph", tl!("Paragraph"), |ui| paragraph_controls(app, ui, unit, false));
        }
    }
}

fn character_controls(app: &mut PhotocraftApp, ui: &mut egui::Ui, unit: DocUnit, anti_alias: bool) {
    // Properties shows the pending style of the Character Style Options dialog, as the canvas does (#28051).
    let pending = if anti_alias { None } else { crate::type_panels_ui::color_picker::pending_doc(app) };
    let pending = pending.as_deref();
    let shown = values::character_values_in(app, pending);
    let families = fonts::families_unless_scanning();
    let styles = values::style_names_in(app, pending, &shown);
    let face = values::face_axes(app, pending);
    let mut font_state = fonts::font_state(app);
    let digits = values::digit_entries();
    let languages = values::language_entries();
    let east_asian = east_asian_opentype_rows(app, pending);
    // Size and leading shown in points go down to 0.01 pt, as `type.setStyle` takes them (#17864).
    let mut controls =
        CharacterControls::new(tl!("Character"), &shown, &families, &styles).unit(unit).fine_point_sizes(true).digits(&digits).languages(&languages);
    controls = controls.rows(values::character_rows(app, anti_alias)).font_picker(font_state.source()).opentype_rows(&east_asian);
    // The size list starts with a greyed Other row; the kerning list sets 0 apart and greys its numbers unless the
    // text is being edited (#17961).
    controls = controls.grouped_menus(true);
    if let Some(editing) = values::editing_text(app) {
        controls = controls.editing_text(editing);
    }
    if let Some(face) = &face {
        controls = controls.axes(face.view());
    }
    controls = controls.mixed_mark(craft::ui::primitives::MixedMark::QuestionOnWhite);
    // A Type Mask edit has no text colour: the well shows "?", as the options bar's does (#12081).
    if !super::options_bar::colour_applies(app) {
        controls = controls.color_placeholder(craft::behavior::IconId::new(super::options_bar::NO_COLOUR_GLYPH));
    }
    let mut out = controls.show(ui);
    fonts::finish_font_state(app, font_state);
    values::apply_character_events(app, &out.edits);
    // A typed value outside a field's range committed the closest limit (#17864); text that is not a valid number
    // kept the size (#17865). Either opens its alert once.
    if let Some(alert) = out.invalid_size.take() {
        crate::tools::option_cells::invalid_entry_alert(app, ui, &alert);
    } else if let Some(alert) = out.out_of_range.take() {
        crate::tools::option_cells::range_alert(app, ui, &alert);
    }
    let owner = if anti_alias { crate::type_font_preview::PreviewOwner::CharacterPanel } else { crate::type_font_preview::PreviewOwner::PropertiesPanel };
    values::follow_family(app, owner, std::mem::take(&mut out.preview_family), out.rested_family.as_deref());
    if let Some(request) = out.requests.take_color() {
        values::pick_color(app, request.color.map(|c| [c.r, c.g, c.b]));
    }
    if anti_alias {
        anti_alias_select(app, ui);
    }
}

/// The Character panel's anti-aliasing select under an "aa" mark: the Type Options methods, the Windows ones after a
/// separator. A pick goes the Type Options way: `type.antiAlias.*` on the selected type layers, else the Type tool's
/// option alone.
fn anti_alias_select(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let words = Env::of(ui).words::<TypeOptionWords>();
    let windows = |m: TextAntiAlias| matches!(m, TextAntiAlias::WindowsLcd | TextAntiAlias::Windows);
    let mut entries: Vec<Entry<TextAntiAlias>> = Vec::new();
    let mut previous = None;
    for m in values::anti_alias_methods() {
        if windows(m) && previous.is_some_and(|p| !windows(p)) {
            entries.push(Entry::separator());
        }
        entries.push(Entry::new(m, m.label(&words).clone()));
        previous = Some(m);
    }
    let side = SideLabel::new().kind(LabelKind::Glyph(GlyphLabel::text("aa")));
    let shown = Field::new(words.anti_alias.clone()).side(side).show(ui, |ui, _| {
        let method = Bind::given(values::shown(values::anti_alias(app)));
        Select::new(words.anti_alias.clone(), method, &entries).placeholder("—").sizing(Sizing::FillWidth).show(ui).events
    });
    let edits: Vec<EditEvent<TypeBarChange>> = shown.inner.unwrap_or_default().map(TypeBarChange::AntiAlias).into_iter().collect();
    values::apply_bar_events(app, &edits);
}

fn paragraph_controls(app: &mut PhotocraftApp, ui: &mut egui::Ui, unit: DocUnit, standalone_panel: bool) {
    let shown = if standalone_panel { values::paragraph_panel_values(app) } else { values::paragraph_values(app) };
    let vertical = values::orientation(app) == TextOrientation::Vertical;
    // The reference's alerts were measured with the fields in points; in another unit they stay silent (#31463).
    let alerts = unit.kind == UnitKind::Points;
    let controls = ParagraphControls::new(tl!("Paragraph"), &shown).unit(unit).point_text(values::point_text(app)).vertical(vertical);
    let out = controls.invalid_entries(alerts).show(ui);
    values::apply_paragraph_events(app, &out.edits);
    // Text that is no number kept the value; a number outside the field's range committed the closest limit.
    if let Some(alert) = out.invalid_entry.filter(|_| alerts) {
        crate::tools::option_cells::invalid_entry_alert(app, ui, &alert);
    } else if let Some(alert) = out.out_of_range.filter(|_| alerts) {
        crate::tools::option_cells::range_alert(app, ui, &alert);
    }
    if standalone_panel {
        list_buttons(app, ui);
    }
}

/// The Paragraph panel's list buttons under a heading at the panel's foot (#26175): Bulleted list and Numbered list,
/// one pressed when every targeted paragraph has that kind of list ([`values::paragraph_panel_list`]). A click on the
/// pressed one ends the list, on the other one makes every targeted paragraph that kind of list, replacing the other
/// kind, as in the reference application. Without a type target it sets the list of new type.
fn list_buttons(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let shown = values::paragraph_panel_list(app);
    Text::new(tl!("Bullets and Numbering")).role(TypeRole::BodyStrong).show(ui);
    let buttons =
        [(values::ListKind::Bulleted, tl!("Bulleted list"), "list", "bullet"), (values::ListKind::Numbered, tl!("Numbered list"), "list_numbered", "numbered")];
    let mut picked = None;
    Row::new().show(ui, |ui, _| {
        for (kind, name, icon, list) in buttons {
            let on = shown == Some(kind);
            let out = ToggleButton::new(name, Bind::given(on)).icon(IconId::new(icon)).icon_only().tooltip(name).show(ui);
            if out.events.committed().is_some() {
                picked = Some(if on { "none" } else { list });
            }
        }
    });
    let Some(list) = picked else { return };
    // An edit of another document (switched to this frame, not yet committed) is not this document's target.
    if app.ui.text_edit.as_ref().is_some_and(|ed| edit_home(app, ed) != app.session.active_index()) {
        return;
    }
    // A bare caret lists only its own paragraph, the one the buttons show; with no range the command would take the
    // whole text.
    match app.ui.text_edit.as_ref().filter(|ed| ed.caret == ed.anchor) {
        Some(ed) => {
            let p = json!({"layer": ed.layer, "range": [ed.caret, ed.caret], "list": list, "coalesce": ed.session});
            if let Err(e) = app.run("type.setStyle", p) {
                app.ui.status = e;
                app.ui.status_error = true;
            }
        }
        None => apply(app, json!({ "list": list }), None),
    }
    name_edit_history(app);
}

/// Type Options: anti-aliasing and orientation of the whole layer (the Type menu's commands).
fn type_options(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    if target_text(app).is_none() {
        return;
    }
    let words = Env::of(ui).words::<TypeOptionWords>();
    let methods = values::anti_alias_methods();
    let method_entries: Vec<Entry<TextAntiAlias>> = methods.iter().map(|&m| Entry::new(m, m.label(&words).clone())).collect();
    let orientation_entries =
        [Entry::new(TextOrientation::Horizontal, words.horizontal.clone()), Entry::new(TextOrientation::Vertical, words.vertical.clone())];
    page_section(ui, "options", tl!("Type Options"), |ui| {
        let mut edits: Vec<EditEvent<TypeBarChange>> = Vec::new();
        let method = Select::new(words.anti_alias.clone(), Bind::given(values::shown(values::anti_alias(app))), &method_entries).show(ui);
        edits.extend(method.events.map(TypeBarChange::AntiAlias));
        let orientation = Segmented::new(words.orientation.clone(), Bind::given(Mixed::Same(values::orientation(app))), &orientation_entries).show(ui);
        edits.extend(orientation.events.map(TypeBarChange::Orientation));
        values::apply_bar_events(app, &edits);
        opentype_lists(app, ui);
    });
}

/// The Figure list's styles in the reference application's order (#31509); `Default` reads "Default Figure" there.
pub(crate) const FIGURE_STYLES: [NumeralsStyle; 5] = [
    NumeralsStyle::Default,
    NumeralsStyle::TabularLining,
    NumeralsStyle::ProportionalOldstyle,
    NumeralsStyle::ProportionalLining,
    NumeralsStyle::TabularOldstyle,
];

/// The Figure list's word for a style.
fn figure_label(style: NumeralsStyle) -> &'static str {
    if style == NumeralsStyle::Default { tl!("Default Figure") } else { tl!(style.label()) }
}

/// The character styles the Type Options lists describe and their commands format: the runs of the edited layer's
/// selected characters (else all its runs), else every run of every selected type layer (`formatting_targets`).
fn formatted_styles(app: &PhotocraftApp) -> Vec<photocraft_doc::text::CharStyle> {
    let mut styles = Vec::new();
    for (text, range) in formatting_targets(app) {
        let byte = |ci: usize| text.text.char_indices().nth(ci).map_or(text.text.len(), |(at, _)| at);
        let bytes = range.map(|[a, b]| (byte(a), byte(b)));
        let mut at = 0usize;
        for run in text.char_runs() {
            let end = at.saturating_add(run.len);
            if bytes.is_none_or(|(a, b)| at < b && end > a) {
                styles.push(run.style);
            }
            at = end;
        }
    }
    styles
}

/// The one value every style has, `None` where they differ or one of them has none (the lists' mixed row). No style at
/// all, an empty layer, reads as `empty`.
fn shared_value<T: PartialEq>(styles: &[photocraft_doc::text::CharStyle], empty: T, of: impl Fn(&photocraft_doc::text::CharStyle) -> Option<T>) -> Option<T> {
    let mut values = styles.iter().map(of);
    let Some(first) = values.next() else { return Some(empty) };
    let first = first?;
    values.all(|value| value.as_ref() == Some(&first)).then_some(first)
}

/// The figure style the Figure list shows: the one all formatted runs have, `None` (the mixed row) where they differ, or
/// have one of the Type › OpenType › Numerals styles the list does not offer.
pub(crate) fn shown_figure(app: &PhotocraftApp) -> Option<NumeralsStyle> {
    shared_value(&formatted_styles(app), NumeralsStyle::Default, photocraft_engine::type_extra_cmds::numerals_style_of)
        .filter(|style| FIGURE_STYLES.contains(style))
}

/// The position the Position list shows: the one all formatted runs have, `None` (the mixed row) where they differ.
pub(crate) fn shown_position(app: &PhotocraftApp) -> Option<OpenTypePosition> {
    shared_value(&formatted_styles(app), OpenTypePosition::Default, photocraft_engine::type_extra_cmds::position_of)
}

/// The command of stylistic set `n` (1 to 20).
fn stylistic_set_command(n: usize) -> String {
    format!("type.openType.stylisticSets.set{n}")
}

/// The Stylistic Sets menu's entries, Set 1 to Set 20: checked and greyed as the Type › OpenType › Stylistic Sets rows
/// are, so a set the font lacks is greyed. Several can be checked at once.
pub(crate) fn stylistic_set_entries(app: &PhotocraftApp) -> Vec<Entry<usize>> {
    (1..=photocraft_engine::type_extra_cmds::STYLISTIC_SET_TAGS.len())
        .map(|n| {
            let id = stylistic_set_command(n);
            let on = crate::view_cmds::checked(app, &id).unwrap_or(false);
            Entry::new(n, format!("{} {n}", tl!("Set"))).checked(on).enabled(crate::menus::is_enabled_after_transform(app, &id))
        })
        .collect()
}

/// Runs a Type › OpenType command of the lists on the Type Options scope (`formatting_params`): one history step on the
/// edited layer's selected characters, else on every selected type layer. New type takes the choice too.
fn run_opentype_choice(app: &mut PhotocraftApp, id: &str, extra: serde_json::Value) -> Option<serde_json::Value> {
    let mut params = formatting_params(app)?;
    if let (Some(params), Some(extra)) = (params.as_object_mut(), extra.as_object()) {
        params.extend(extra.clone());
    }
    match app.run(id, params) {
        Ok(result) => Some(result),
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
            None
        }
    }
}

/// A click on Set `n` of the Stylistic Sets menu: the set goes on where the menu showed it off, and off where on.
pub(crate) fn pick_stylistic_set(app: &mut PhotocraftApp, n: usize) {
    let id = stylistic_set_command(n);
    if !crate::menus::is_enabled_after_transform(app, &id) {
        return;
    }
    let on = crate::view_cmds::checked(app, &id).unwrap_or(false);
    if let Some(result) = run_opentype_choice(app, &id, json!({"on": !on})) {
        remember_opentype_result(app, &result);
    }
}

/// A pick in the Figure list.
pub(crate) fn pick_figure(app: &mut PhotocraftApp, style: NumeralsStyle) {
    if let Some(result) = run_opentype_choice(app, &format!("type.openType.numerals.{}", style.id()), json!({})) {
        remember_opentype_result(app, &result);
    }
}

/// A pick in the Position list: the position's own font feature goes on and the other positions' go off.
pub(crate) fn pick_position(app: &mut PhotocraftApp, position: OpenTypePosition) {
    if run_opentype_choice(app, &format!("type.openType.position.{}", position.id()), json!({})).is_some() {
        let features: serde_json::Map<String, serde_json::Value> =
            photocraft_engine::type_extra_cmds::POSITION_FEATURE_TAGS.into_iter().map(|tag| (tag.into(), json!(position.tags().contains(&tag)))).collect();
        apply_defaults(app, &json!({"features": features}));
    }
}

/// A list of Type Options whose first row, greyed, stands for mixed values (`None`): the list shows it where the
/// formatted text has no single value.
fn list_with_mixed_row<T: Copy + PartialEq + Send + Sync + 'static>(
    ui: &mut egui::Ui,
    name: &'static str,
    shown: Option<T>,
    rows: &[(T, &'static str)],
) -> Option<T> {
    let mut entries = vec![Entry::new(None, tl!("Mixed")).enabled(false)];
    entries.extend(rows.iter().map(|&(value, label)| Entry::new(Some(value), label)));
    let out = Field::new(name).show(ui, |ui, _| Select::new(name, Bind::given(Mixed::Same(shown)), &entries).sizing(Sizing::FillWidth).show(ui).events);
    out.inner.unwrap_or_default().committed().copied().flatten()
}

/// Type Options' OpenType rows (#31509): the Stylistic Sets menu, the Figure list and the Position list.
fn opentype_lists(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let sets = stylistic_set_entries(app);
    let button = Button::new(tl!("Stylistic Sets")).tooltip(tl!("Choose the font's stylistic sets")).popup(PopupKind::Menu).show(ui).response;
    if let Some(n) = Menu::new(tl!("Stylistic Sets")).opened_by(&button, Trigger::Click).pick(ui, &sets).picked {
        pick_stylistic_set(app, n);
    }
    let figures: Vec<(NumeralsStyle, &'static str)> = FIGURE_STYLES.iter().map(|&style| (style, figure_label(style))).collect();
    if let Some(style) = list_with_mixed_row(ui, tl!("Figure"), shown_figure(app), &figures) {
        pick_figure(app, style);
    }
    let positions: Vec<(OpenTypePosition, &'static str)> = OpenTypePosition::ALL.iter().map(|&position| (position, tl!(position.label()))).collect();
    if let Some(position) = list_with_mixed_row(ui, tl!("Position"), shown_position(app), &positions) {
        pick_position(app, position);
    }
}

#[cfg(test)]
#[path = "character_panel_leading_auto_display_tests.rs"]
mod character_panel_leading_auto_display_tests;

#[cfg(test)]
#[path = "character_panel_preset_lists_tests.rs"]
mod character_panel_preset_lists_tests;

#[cfg(test)]
#[path = "character_panel_digits_tests.rs"]
mod character_panel_digits_tests;

#[cfg(test)]
#[path = "character_panel_anti_alias_tests.rs"]
mod character_panel_anti_alias_tests;

#[cfg(test)]
#[path = "character_panel_language_tests.rs"]
mod character_panel_language_tests;

#[cfg(test)]
#[path = "character_panel_range_alert_tests.rs"]
mod character_panel_range_alert_tests;

#[cfg(test)]
#[path = "character_panel_invalid_entry_tests.rs"]
mod character_panel_invalid_entry_tests;

#[cfg(test)]
#[path = "character_panel_leading_auto_tests.rs"]
mod character_panel_leading_auto_tests;

#[cfg(test)]
#[path = "character_panel_axes_tests.rs"]
mod character_panel_axes_tests;

#[cfg(test)]
#[path = "character_panel_tsume_tests.rs"]
mod character_panel_tsume_tests;

#[cfg(test)]
#[path = "character_panel_east_asian_opentype_tests.rs"]
mod character_panel_east_asian_opentype_tests;

#[cfg(test)]
#[path = "paragraph_panel_entry_alert_tests.rs"]
mod paragraph_panel_entry_alert_tests;

#[cfg(test)]
#[path = "../../panels/type_opentype_lists_tests.rs"]
mod type_opentype_lists_tests;
