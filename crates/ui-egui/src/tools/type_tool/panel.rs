use craft::behavior::{ColumnWidth, EditEvent, IconId, Mixed};
use craft::text::ui::DocUnit;
use craft::text::ui::character::{CharacterChange, CharacterControls, CharacterValues, CharacterWords, OpenTypeRow, ParagraphControls};
use craft::text::ui::type_bar::TypeBarChange;
use craft::text::ui::type_options::{TextAntiAlias, TextOrientation, TypeOptionWords};
use craft::ui::buttons::ToggleButton;
use craft::ui::choice::Segmented;
use craft::ui::contract::{Bind, Entry, GlyphLabel, LabelKind, Props as _, Show as _, ShowContainer as _, SideLabel, Sizing};
use craft::ui::display::Text;
use craft::ui::form::Field;
use craft::ui::layout_components::{Grid, Row};
use craft::ui::pickers::Select;
use craft::ui::runtime::env::Env;
use craft::ui::sections::Section;
use craft::ui::style::TypeRole;
use craft::ui::text::{NumberField, NumberPick};
use photocraft_engine::type_extra_cmds::{KANA_FEATURE_TAG, PROPORTIONAL_METRICS_COMMAND, ROMAN_ITALIC_FEATURE_TAG};

use super::defaults::{apply, apply_defaults, formatting_params, opentype_props, target, target_text};
use super::editing::edit_home;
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
/// and greyed. A greyed button's tooltip says why.
fn east_asian_opentype_rows(app: &PhotocraftApp) -> Vec<OpenTypeRow> {
    EAST_ASIAN_OPENTYPE_BUTTONS
        .iter()
        .map(|&(tag, id, name, icon)| {
            let row = OpenTypeRow::new(tag, tl!(name), icon).on(Some(crate::view_cmds::checked(app, id).unwrap_or(false)));
            if crate::menus::is_enabled(app, id) {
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

/// The Character and/or Paragraph sections.
fn type_sections(app: &mut PhotocraftApp, ui: &mut egui::Ui, character: bool, paragraph: bool, standalone_panel: bool) {
    if !standalone_panel && target(app).is_none() {
        return;
    }
    let unit = values::doc_unit(app);
    if character {
        // Only the Character panel has the anti-aliasing select; Properties has it in Type Options.
        Section::new(tl!("Character")).show(ui, |ui, _| character_controls(app, ui, unit, standalone_panel));
    }
    if paragraph {
        Section::new(tl!("Paragraph")).show(ui, |ui, _| paragraph_controls(app, ui, unit, standalone_panel));
    }
}

fn character_controls(app: &mut PhotocraftApp, ui: &mut egui::Ui, unit: DocUnit, anti_alias: bool) {
    let shown = values::character_values(app);
    let families = fonts::families_unless_scanning();
    let styles = values::style_names(app, &shown);
    let face = values::face_axes(app);
    let mut font_state = fonts::font_state(app);
    let digits = values::digit_entries();
    let languages = values::language_entries();
    let east_asian = east_asian_opentype_rows(app);
    // Size and leading shown in points go down to 0.01 pt, as `type.setStyle` takes them (#17864).
    let mut controls =
        CharacterControls::new(tl!("Character"), &shown, &families, &styles).unit(unit).fine_point_sizes(true).digits(&digits).languages(&languages);
    controls = controls.rows(values::character_rows()).font_picker(font_state.source()).opentype_rows(&east_asian);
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
        if app.ui.view.language_features == "middleEasternFeatures" {
            diacritic_fields(app, ui, &shown);
        }
    }
}

/// The preset positions of [`diacritic_fields`], those of the reference application.
const DIACRITIC_PRESETS: [i32; 9] = [-100, -50, -20, -10, 0, 10, 20, 50, 100];

/// The Character panel's horizontal and vertical diacritic positions, its last row with Middle Eastern Features
/// (#32331): whole thousandths of an em.
fn diacritic_fields(app: &mut PhotocraftApp, ui: &mut egui::Ui, shown: &CharacterValues) {
    const COLUMNS: [ColumnWidth; 2] = [ColumnWidth::fill(1.0), ColumnWidth::fill(1.0)];
    let words = Env::of(ui).words::<CharacterWords>();
    let presets: Vec<Entry<NumberPick>> = DIACRITIC_PRESETS.iter().map(|&v| Entry::new(NumberPick::Number(f64::from(v)), v.to_string())).collect();
    let range = -photocraft_engine::type_cmds::DIACRITIC_MAX..=photocraft_engine::type_cmds::DIACRITIC_MAX;
    // A value being typed stays with the text it was typed for.
    let edited =
        (app.session.active_tracked().map(|st| st.source()), target(app).map(|(layer, _)| layer), app.ui.text_edit.as_ref().map(|ed| ed.session.as_str()));
    let edit_target = egui::Id::unique("photocraft.diacritics").with(edited);
    type Change = fn(f32) -> CharacterChange;
    let fields: [(_, _, _, Change); 2] = [
        (words.diacritic_x.clone(), "Á↔", shown.diacritic_x, CharacterChange::DiacriticX),
        (words.diacritic_y.clone(), "Á↕", shown.diacritic_y, CharacterChange::DiacriticY),
    ];
    let mut edits: Vec<EditEvent<CharacterChange>> = Vec::new();
    let mut alert = None;
    Grid::new(&COLUMNS).fill_width().show(ui, |ui, _| {
        for &(ref label, mark, value, change) in &fields {
            let side = SideLabel::new().kind(LabelKind::Glyph(GlyphLabel::text(mark)));
            let value = value.map_or(Mixed::Mixed, |v| Mixed::Same(Some(f64::from(v))));
            let field = Field::new(label.clone()).side(side).show(ui, |ui, _| {
                NumberField::new(label.clone(), Bind::given(value))
                    .range(range.clone())
                    .commit_decimals(0)
                    .presets(&presets)
                    .scrub_by_label()
                    .sizing(Sizing::FillWidth)
                    .edit_target(edit_target.with(mark))
                    .show(ui)
            });
            let Some(out) = field.inner else { continue };
            alert = out.out_of_range.or(alert.take());
            let events = out.edit.events.into_iter().filter(|event| !matches!(event.value(), Some(None)));
            edits.extend(events.map(|event| event.map(|v| change(v.unwrap_or_default().round() as f32))));
        }
    });
    values::apply_character_events(app, &edits);
    if let Some(alert) = alert {
        crate::tools::option_cells::range_alert(app, ui, &alert);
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
    let out = ParagraphControls::new(tl!("Paragraph"), &shown).unit(unit).point_text(values::point_text(app)).vertical(vertical).show(ui);
    values::apply_paragraph_events(app, &out.edits);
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
    Section::new(tl!("Type Options")).show(ui, |ui, _| {
        let mut edits: Vec<EditEvent<TypeBarChange>> = Vec::new();
        let method = Select::new(words.anti_alias.clone(), Bind::given(values::shown(values::anti_alias(app))), &method_entries).show(ui);
        edits.extend(method.events.map(TypeBarChange::AntiAlias));
        let orientation = Segmented::new(words.orientation.clone(), Bind::given(Mixed::Same(values::orientation(app))), &orientation_entries).show(ui);
        edits.extend(orientation.events.map(TypeBarChange::Orientation));
        values::apply_bar_events(app, &edits);
    });
}

#[cfg(test)]
#[path = "character_panel_leading_auto_display_tests.rs"]
mod character_panel_leading_auto_display_tests;

#[cfg(test)]
#[path = "character_panel_preset_lists_tests.rs"]
mod character_panel_preset_lists_tests;

#[cfg(test)]
#[path = "character_panel_diacritics_tests.rs"]
mod character_panel_diacritics_tests;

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
#[path = "character_panel_east_asian_opentype_tests.rs"]
mod character_panel_east_asian_opentype_tests;
