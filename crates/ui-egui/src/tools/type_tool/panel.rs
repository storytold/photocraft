use craft::behavior::{CancelReason, EditEvent, IconId, Mixed};
use craft::text::ui::DocUnit;
use craft::text::ui::character::{CharacterChange, CharacterControls, OpenTypeRow, ParagraphChange, ParagraphControls};
use craft::text::ui::type_bar::TypeBarChange;
use craft::text::ui::type_options::{TextAntiAlias, TextOrientation, TypeOptionWords};
use craft::ui::buttons::ToggleButton;
use craft::ui::choice::{Checkbox, Segmented};
use craft::ui::contract::{Bind, Entry, GlyphLabel, LabelKind, Props as _, Show as _, ShowContainer as _, SideLabel, Sizing};
use craft::ui::display::Text;
use craft::ui::form::Field;
use craft::ui::layout_components::Row;
use craft::ui::pickers::Select;
use craft::ui::runtime::env::{Env, UnitKind};
use craft::ui::sections::Section;
use craft::ui::style::TypeRole;
use photocraft_doc::text::{Kinsoku, Mojikumi};
use photocraft_engine::type_extra_cmds::{KANA_FEATURE_TAG, PROPORTIONAL_METRICS_COMMAND, ROMAN_ITALIC_FEATURE_TAG};

use super::defaults::{apply, apply_defaults, formatting_params, opentype_props, target, target_text};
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

/// Properties panel sections for a type layer: Character, Paragraph, Dynamic Text, Bullets and Numbering (#31511) and Type
/// Options (#155).
pub fn type_properties(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    type_sections(app, ui, true, true, false);
    super::dynamic_text::section(app, ui);
    if target_text(app).is_some() {
        page_section(ui, "lists", tl!("Bullets and Numbering"), |ui| list_buttons(app, ui));
    }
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
    let size_refused = !anti_alias && refuse_locked_size(app, &mut out.edits, out.out_of_range.is_some());
    values::apply_character_events(app, &out.edits);
    // A typed value outside a field's range committed the closest limit (#17864); text that is not a valid number
    // kept the size (#17865). Either opens its alert once.
    if let Some(alert) = out.invalid_size.take() {
        crate::tools::option_cells::invalid_entry_alert(app, ui, &alert);
    } else if let Some(alert) = out.out_of_range.take().filter(|_| !size_refused) {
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

/// Takes the size changes out of `edits` while the one selected layer is a fully locked type layer, and shows the
/// locked-layer alert when a gesture ends with another size (#31539), or with an entry `out_of_range`, which at the largest
/// size ends with the same one. Returns whether it showed the alert, so the caller
/// shows no range alert for the same entry. Several layers, and a layer locked through its group, were not measured:
/// `type.setStyle` refuses those as before, in the status bar.
fn refuse_locked_size(app: &mut PhotocraftApp, edits: &mut Vec<EditEvent<CharacterChange>>, out_of_range: bool) -> bool {
    let locked = app.ui.text_edit.is_none()
        && app.session.active().is_some_and(|st| {
            let [id] = st.selected_layers() else { return false };
            super::text_layer(&st.doc, *id).is_some() && st.doc.layer(*id).is_some_and(|l| l.locks.all)
        });
    if !locked {
        return false;
    }
    let size = |change: &CharacterChange| matches!(change, CharacterChange::Size(_));
    let mut refused = false;
    edits.retain_mut(|event| match event {
        EditEvent::Update { value, .. } => !size(value),
        EditEvent::Set { before, after, .. } if size(after) => {
            refused |= out_of_range || *before != Mixed::Same(after.clone());
            false
        }
        // The gesture ends without a size, so nothing it began is kept.
        EditEvent::Commit { id, before, after, .. } if size(after) => {
            refused |= out_of_range || *before != Mixed::Same(after.clone());
            *event = EditEvent::cancel(*id, CancelReason::Refused, None);
            true
        }
        EditEvent::Cancel { before, .. } => {
            if matches!(before, Some(Mixed::Same(value)) if size(value)) {
                *before = None;
            }
            true
        }
        _ => true,
    });
    if refused {
        crate::transform_tool::refuse_locked(app, crate::canvas::CONTROLS_LOCKED);
    }
    refused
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
    // The East Asian lists stand between the spacing fields and Hyphenate, which is then drawn here.
    let east_asian = standalone_panel && app.ui.view.language_features == "eastAsianFeatures";
    let controls = ParagraphControls::new(tl!("Paragraph"), &shown).unit(unit).point_text(values::point_text(app)).vertical(vertical);
    let out = controls.invalid_entries(alerts).hyphenate(!east_asian).show(ui);
    let mut edits = out.edits;
    if east_asian {
        kinsoku_mojikumi_lists(app, ui);
        let hyphenate = Checkbox::new(Bind::given(values::shown(shown.hyphenate))).label(tl!("Hyphenate")).show(ui);
        edits.extend(hyphenate.events.map(ParagraphChange::Hyphenate));
    }
    values::apply_paragraph_events(app, &edits);
    // Text that is no number kept the value; a number outside the field's range committed the closest limit.
    if let Some(alert) = out.invalid_entry.filter(|_| alerts) {
        crate::tools::option_cells::invalid_entry_alert(app, ui, &alert);
    } else if let Some(alert) = out.out_of_range.filter(|_| alerts) {
        crate::tools::option_cells::range_alert(app, ui, &alert);
    }
    if standalone_panel {
        Text::new(tl!("Bullets and Numbering")).role(TypeRole::BodyStrong).show(ui);
        list_buttons(app, ui);
    }
}

/// The Paragraph panel's Kinsoku and Mojikumi lists for East Asian text (#31542): what every targeted paragraph has,
/// "Mixed" where they differ, a file's own set by its name. The layout does not follow them yet, and a line says so
/// while a set is chosen.
fn kinsoku_mojikumi_lists(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let (kinsoku, mojikumi) = values::kinsoku_mojikumi(app);
    let has_set = kinsoku != Mixed::Same(Kinsoku::None) || mojikumi != Mixed::Same(Mojikumi::None);
    let kinsoku_entries =
        [("none", Kinsoku::None, tl!("None")), ("jisWeak", Kinsoku::JisWeak, tl!("JIS Weak")), ("jisMaximum", Kinsoku::JisMaximum, tl!("JIS Maximum"))];
    let mojikumi_entries = [
        ("none", Mojikumi::None, tl!("None")),
        ("set1", Mojikumi::Set1, tl!("Mojikumi Set 1")),
        ("set2", Mojikumi::Set2, tl!("Mojikumi Set 2")),
        ("set3", Mojikumi::Set3, tl!("Mojikumi Set 3")),
        ("set4", Mojikumi::Set4, tl!("Mojikumi Set 4")),
    ];
    let other = match &kinsoku {
        Mixed::Same(Kinsoku::Other(name)) => name.clone(),
        _ => String::new(),
    };
    if let Some(name) = set_list(ui, tl!("Kinsoku"), kinsoku, &kinsoku_entries, other) {
        apply_to_paragraphs(app, json!({ "kinsoku": name }));
    }
    let other = match &mojikumi {
        Mixed::Same(Mojikumi::Other(name)) => name.clone(),
        _ => String::new(),
    };
    if let Some(name) = set_list(ui, tl!("Mojikumi"), mojikumi, &mojikumi_entries, other) {
        apply_to_paragraphs(app, json!({ "mojikumi": name }));
    }
    if has_set {
        Text::new(tl!("Kept with the text; line breaks and spacing do not follow it yet.")).role(TypeRole::Caption).show(ui);
    }
}

/// One list of [`kinsoku_mojikumi_lists`]: the command's name of the entry picked, if one was. `other` is shown for a
/// value that is none of the entries.
fn set_list<T: Clone + PartialEq + std::fmt::Debug + 'static>(
    ui: &mut egui::Ui,
    label: &'static str,
    value: Mixed<T>,
    entries: &[(&'static str, T, &'static str)],
    other: String,
) -> Option<&'static str> {
    // The select picks among the command's names; a set of the file is no entry.
    let current = match value {
        Mixed::Same(value) => Some(entries.iter().find(|(_, entry, _)| *entry == value).map_or("", |(name, ..)| *name)),
        Mixed::Mixed => None,
    };
    let shown = current.map_or(Mixed::Mixed, Mixed::Same);
    let rows: Vec<Entry<&'static str>> = entries.iter().map(|(name, _, label)| Entry::new(*name, *label)).collect();
    let side = SideLabel::new().kind(LabelKind::Short(label.into()));
    let picked = Field::new(label)
        .side(side)
        .show(ui, |ui, _| Select::new(label, Bind::given(shown), &rows).unlisted_label(other.clone()).sizing(Sizing::FillWidth).show(ui).events);
    // Picking the entry in force changes nothing, so it is no step.
    picked.inner.and_then(|events| events.committed().copied()).filter(|name| current != Some(*name))
}

/// The list buttons at the foot of the Paragraph panel (#26175) and on a type layer's Properties page (#31511), each under
/// its own heading: Bulleted list and Numbered list, one pressed when every targeted paragraph has that kind of list
/// ([`values::paragraph_panel_list`]). A click on the
/// pressed one ends the list, on the other one makes every targeted paragraph that kind of list, replacing the other
/// kind, as in the reference application. Without a type target it sets the list of new type.
fn list_buttons(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let shown = values::paragraph_panel_list(app);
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
    if let Some(list) = picked {
        apply_to_paragraphs(app, json!({ "list": list }));
    }
}

/// Sets the paragraph `props` on every targeted paragraph, in one step; without a type target, for new type.
fn apply_to_paragraphs(app: &mut PhotocraftApp, props: serde_json::Value) {
    // An edit of another document (switched to this frame, not yet committed) is not this document's target.
    if app.ui.text_edit.as_ref().is_some_and(|ed| edit_home(app, ed) != app.session.active_index()) {
        return;
    }
    // A bare caret changes only its own paragraph, the one the panel shows; with no range the command would take the
    // whole text.
    match app.ui.text_edit.as_ref().filter(|ed| ed.caret == ed.anchor) {
        Some(ed) => {
            let mut p = json!({"layer": ed.layer, "range": [ed.caret, ed.caret], "coalesce": ed.session});
            for (key, value) in props.as_object().into_iter().flatten() {
                p[key] = value.clone();
            }
            if let Err(e) = app.run("type.setStyle", p) {
                app.ui.status = e;
                app.ui.status_error = true;
            }
        }
        None => apply(app, props, None),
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
    });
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
#[path = "paragraph_panel_east_asian_tests.rs"]
mod paragraph_panel_east_asian_tests;

#[cfg(test)]
#[path = "character_panel_tsume_tests.rs"]
mod character_panel_tsume_tests;

#[cfg(test)]
#[path = "character_panel_east_asian_opentype_tests.rs"]
mod character_panel_east_asian_opentype_tests;

#[cfg(test)]
#[path = "paragraph_panel_entry_alert_tests.rs"]
mod paragraph_panel_entry_alert_tests;
