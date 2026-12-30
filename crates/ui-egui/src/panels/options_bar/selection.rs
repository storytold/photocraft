//! The options-bar members of the selection tools: the marquees, the lassos, the Magic Wand and the Selection Brush.

use std::ops::RangeInclusive;

use craft::behavior::geometry::{Constraint, SelectionOperation};
use craft::behavior::quantity::Reader;
use craft::behavior::{DocKey, IconId, NumberCodec, PixelSize};
use craft::color_ui::ui::{SampleSize, SampleSizeSelect};
use craft::imaging::ui::select::{SelectionOpWords, selection_operations};
use craft::ui::bars::ConstraintFields;
use craft::ui::buttons::{Button, IconButton, ToggleButton};
use craft::ui::choice::{Checkbox, Segmented};
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, SideLabel, Sizing, clicked};
use craft::ui::display::{Divider, Elide, Shade, Text};
use craft::ui::form::Field;
use craft::ui::layout_components::Row;
use craft::ui::pickers::Select;
use craft::ui::popover::Popover;
use craft::ui::primitives::ContentPainterCx;
use craft::ui::runtime::access::PopupKind;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use craft::ui::runtime::env::{Env, Label, UnitKind, with_env};
use craft::ui::text::NumberField;
use photocraft_engine::prefs::Unit;

use crate::PhotocraftApp;
use crate::state::{SelectionOverlayColor, Tool};

/// The ruler units Fixed Size can show, with the framework's kind of each.
const FIXED_SIZE_UNITS: [(Unit, UnitKind); 7] = [
    (Unit::Pixels, UnitKind::Pixels),
    (Unit::Inches, UnitKind::Inches),
    (Unit::Centimeters, UnitKind::Centimetres),
    (Unit::Millimeters, UnitKind::Millimetres),
    (Unit::Points, UnitKind::Points),
    (Unit::Picas, UnitKind::Picas),
    (Unit::Percent, UnitKind::Percent),
];

/// A divider between two groups of members.
fn divider(ui: &mut egui::Ui) {
    Divider::vertical().show(ui);
}

/// The text of `english`, translated, as a label.
fn label(english: &str) -> Label {
    Label::from(tl!(english).to_string())
}

/// The selection operation `selection_mode` (0 New, 1 Add, 2 Subtract, 3 Intersect) stands for.
fn operation_of(selection_mode: u8) -> SelectionOperation {
    SelectionOperation::ALL.get(usize::from(selection_mode)).copied().unwrap_or_default()
}

/// The `selection_mode` of an operation; the inverse of [`operation_of`].
fn selection_mode_of(operation: SelectionOperation) -> u8 {
    SelectionOperation::ALL.iter().position(|o| *o == operation).map_or(0, |at| at as u8)
}

/// The active tool's New, Add, Subtract and Intersect segments. Content-Aware Move disables these
/// while its transform box is up. While [`shift_adds`], Add shows as chosen; the stored mode stays.
pub(crate) fn operation_segments(app: &mut PhotocraftApp, ui: &mut egui::Ui, enabled: bool) {
    let words = Env::of(ui).words::<SelectionOpWords>();
    let entries = selection_operations(&words);
    let current = if shift_adds(app) { SelectionOperation::Add } else { operation_of(app.ui.selection_mode()) };
    let picked = Segmented::new(label("Selection mode"), Bind::given(current), &entries).enabled(enabled).show(ui).value().copied();
    if let Some(operation) = picked {
        app.ui.set_selection_mode(selection_mode_of(operation));
    }
}

/// Whether ⇧ alone is held with a marquee over the active canvas, no dialog open: a drag started now adds to the
/// selection, so the segments show Add until the key is released (#18124). ⌥ and ⇧⌥, the lassos and the Magic Wand
/// keep showing the stored mode.
pub(crate) fn shift_adds(app: &PhotocraftApp) -> bool {
    let marquee = matches!(app.ui.tool, Tool::RectMarquee | Tool::EllipseMarquee | Tool::SingleRowMarquee | Tool::SingleColumnMarquee);
    let ctx = app.ctx();
    marquee
        && ctx.input(|i| i.modifiers) == egui::Modifiers::SHIFT
        && !app.dialog_open()
        && ctx.pointer_hover_pos().is_some_and(|at| crate::canvas::document_display::doc_point_at(app, at).is_some())
}

/// A captioned number cell over `value`; the new value when the user edited it. A body can run more
/// than once in a pass and only the run that reads the input reports, so an edit is kept once seen.
fn number(
    ui: &mut egui::Ui,
    key: &'static str,
    caption: Label,
    value: f64,
    range: RangeInclusive<f64>,
    unit: Option<UnitKind>,
    tip: Option<Label>,
) -> Option<f64> {
    let mut edited = None;
    Field::new(caption.clone()).side(SideLabel::new().scrub(true)).id_salt(key).sizing(Sizing::Content).show(ui, |ui, _| {
        let mut field = NumberField::new(caption.clone(), Bind::given(Some(value))).range(range.clone()).commit_decimals(0).label_scrub_only().bar_steps();
        if let Some(kind) = unit {
            field = field.unit_kind(kind);
        }
        if let Some(tip) = tip.clone() {
            field = field.tooltip(tip);
        }
        if let Some(next) = field.show(ui).value().copied().flatten() {
            edited = Some(next);
        }
    });
    edited
}

/// A checkbox over `value`; the new value when the user flipped it.
fn check(ui: &mut egui::Ui, caption: Label, value: bool, enabled: bool) -> Option<bool> {
    Checkbox::new(Bind::given(value)).label(caption).enabled(enabled).show(ui).value().copied()
}

/// `tool`'s own Feather field, on the marquees' and the lassos' bars. Its ids are the tool's too, so an edit left
/// open on one tool's bar never commits to the next tool's Feather.
fn feather(app: &mut PhotocraftApp, ui: &mut egui::Ui, tool: Tool) {
    let caption = label("Feather");
    let env = Env::of(ui);
    let (decimal, group) = env.format().separators();
    let units = env.units();
    // A leading `+` sets the number instead of adding to the old value (#16813); arithmetic keeps working.
    let mut reader = Reader::new()
        .leading_plus_absolute(true)
        .decimal(decimal)
        .unit("px", 1.0)
        .unit("pixels", 1.0)
        .unit(&units.symbol(UnitKind::Pixels), 1.0)
        .unit(units.name(UnitKind::Pixels).as_str(), 1.0);
    // The other decimal mark (a comma in a dot region, a dot in a comma region) is read by `other_mark_entry`, not
    // as the reader's grouping. Other locales keep their grouping.
    let other = if decimal == ',' { '.' } else { ',' };
    if decimal != ','
        && let Some(group) = group.filter(|group| *group != other)
    {
        reader = reader.group(group);
    }
    let stored = app.ui.tool_options.feather(tool);
    let value = f64::from(stored);
    // Recover an exact tenth after f32 storage so NumberField steps from the point on its grid.
    let tenth = (value * 10.0).round() / 10.0;
    let value = if tenth as f32 == stored { tenth } else { value };
    let entered = ui.input(|input| input.key_pressed(egui::Key::Enter));
    // The keys go to the field's text part, a widget over the field's area of the last pass (it widens as text is typed).
    let field_id = egui::Id::unique(("pc-feather-field", tool));
    let area = ui.data(|data| data.get_temp::<egui::Rect>(field_id));
    let focused =
        ui.memory(|memory| memory.focused()).filter(|id| area.zip(ui.ctx().read_response(*id)).is_some_and(|(area, text)| area.intersects(text.rect)));
    // The field applies what is typed as it goes: the value from before the edit is what a refused letter gives back.
    let start_id = field_id.with("start");
    let start = ui.data_mut(|data| match focused {
        Some(_) => Some(*data.get_temp_mut_or_insert_with(start_id, || app.ui.tool_options.feather(tool))),
        None => data.remove_temp::<f32>(start_id).and(None),
    });
    let refused = focused.is_some() && refuse_tool_letters(app, ui, &unit_letters(&units));
    // The value the running edit started from, for an operator before the other mark (`*1,000`): `other_mark_entry`
    // runs outside the codec, which keeps that operand to itself. A new edit starts from the stored value.
    let edit_start_id = ui.scope_id().with(("feather-edit-start", tool));
    let edit_start = ui.data(|data| data.get_temp::<f64>(edit_start_id)).unwrap_or(value);
    // Dragging the marquees' label moves the value 1 px per point (#27212). The lassos' was not measured and keeps 0.1 px.
    let scrub = if matches!(app.ui.tool, Tool::Lasso | Tool::PolygonLasso | Tool::MagneticLasso) { 0.1 } else { 1.0 };
    let shown = Field::new(caption.clone())
        .side(SideLabel::new().scrub(true))
        .id_salt(("feather", tool))
        .sizing(Sizing::Content)
        .show(ui, |ui, _| {
            NumberField::new(caption.clone(), Bind::given(Some(value)))
                .range(0.0..=1000.0)
                .step(0.1)
                .scrub_step(scrub)
                .commit_decimals(1)
                .unit_kind(UnitKind::Pixels)
                .codec(NumberCodec::new(reader.clone(), 1).fixed().or_parse(feather_fallback(reader.clone(), other, edit_start)))
                // Only the label scrubs; a drag on the field selects its text (#16814).
                .label_scrub_only()
                // Up and Down step 0.1 px from the value as it is, Shift 1 px (#16807).
                .bar_steps()
                .show(ui)
        })
        .inner;
    let Some(shown) = shown else {
        ui.data_mut(|data| data.remove::<f64>(edit_start_id));
        return;
    };
    let editing = shown.edit.response.has_focus() && !shown.edit.submitted && !shown.edit.escaped && !shown.edit.text_lost_focus;
    ui.data_mut(|data| {
        if editing {
            data.insert_temp(edit_start_id, edit_start);
        } else {
            data.remove::<f64>(edit_start_id);
        }
    });
    // A body can run more than once in a pass; a measuring run lays the field out at no size.
    if shown.edit.response.rect.is_positive() {
        ui.data_mut(|data| data.insert_temp(field_id, shown.edit.response.rect));
    }
    let invalid_id = shown.edit.response.id.with("invalid-feather-entry");
    // A refused letter abandons the draft: the commit its focus loss brings in the next pass, a value or an alert, is
    // dropped. The flag holds the pass of the refusal.
    let abandoned_id = field_id.with("abandoned");
    let pass = ui.ctx().cumulative_pass_nr();
    if let Some(text) = focused.filter(|_| refused) {
        ui.data_mut(|data| data.insert_temp(abandoned_id, pass));
        if let Some(start) = start {
            app.ui.tool_options.set_feather(tool, start);
        }
        ui.memory_mut(|memory| memory.surrender_focus(text));
        return;
    }
    if let Some(refused_in) = ui.data(|data| data.get_temp::<u64>(abandoned_id)) {
        // The letter's tool switch runs before the next pass. A field it takes off the bar gets no commit, and finds
        // the flag stale when it comes back.
        let fresh = pass.saturating_sub(refused_in) <= 1;
        let ended = fresh && (shown.edit.text_lost_focus || shown.value().is_some() || shown.out_of_range.is_some());
        if !fresh || ended || focused.is_some() {
            ui.data_mut(|data| data.remove_temp::<u64>(abandoned_id));
        }
        if ended {
            ui.data_mut(|data| data.insert_temp(invalid_id, false));
            return;
        }
    }
    // An emptied field commits no number; the reference application reads it as 0. A value outside 0 to 1000 is
    // clamped without an alert, as in the reference application (#19768).
    if let Some(next) = shown.value().copied() {
        let next = next.unwrap_or(0.0);
        app.ui.tool_options.set_feather(tool, next as f32);
    }
    // A press that began outside the field's own area is a drag on the label, which focuses the field on its way
    // (#27194). While it runs, and on the pass that ends it, the value it leaves, not one from the middle of the drag,
    // is what a refused letter gives back and what an operator starts from. A press inside the field (a text selection)
    // and values typed or stepped there keep the value from before the edit.
    let drag_id = field_id.with("label-drag");
    let (pressed, down, released, at) = ui.input(|input| {
        // The press event's own position: `interact_pos()` follows a move that arrives in the same pass.
        let at = input.events.iter().find_map(|event| match event {
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, .. } => Some(*pos),
            _ => None,
        });
        (input.pointer.primary_pressed(), input.pointer.primary_down(), input.pointer.primary_released(), at)
    });
    if pressed {
        let outside = area.zip(at).is_some_and(|(area, at)| !area.contains(at));
        ui.data_mut(|data| data.insert_temp(drag_id, outside));
    }
    if (down || released) && ui.data(|data| data.get_temp::<bool>(drag_id)).unwrap_or(false) {
        let stored = app.ui.tool_options.feather(tool);
        let tenth = (f64::from(stored) * 10.0).round() / 10.0;
        let current = if tenth as f32 == stored { tenth } else { f64::from(stored) };
        ui.data_mut(|data| {
            data.insert_temp(start_id, stored);
            if editing {
                data.insert_temp(edit_start_id, current);
            }
        });
    } else if !down {
        ui.data_mut(|data| data.remove::<bool>(drag_id));
    }
    let was_unparsed = ui.data(|data| data.get_temp::<bool>(invalid_id)).unwrap_or(false);
    ui.data_mut(|data| data.insert_temp(invalid_id, shown.edit.unparsed));
    let entered = entered && shown.edit.unparsed;
    if entered {
        ui.memory_mut(|memory| memory.surrender_focus(shown.edit.response.id));
    }
    if entered || (was_unparsed && shown.edit.text_lost_focus) {
        let low = env.units().number(0.0, 1..=1);
        let high = env.units().number(1000.0, 1..=1);
        let message = crate::i18n::fmt(
            tl!("Enter a pixel value between {low} and {high}. The previous value was kept."),
            &[("low", low.as_str()), ("high", high.as_str())],
        );
        crate::dialogs::alerts::alert(app, message);
    }
}

/// The letters a unit typed into Feather can hold: those of the pixel unit's names and of the ruler units' symbols
/// (`5 cm` keeps its refusal on commit). Picas are left out: their `a` is Path Selection's key.
fn unit_letters(units: &craft::ui::runtime::env::Units) -> String {
    let mut letters = String::from("pixels");
    letters.push_str(&units.symbol(UnitKind::Pixels));
    letters.push_str(units.name(UnitKind::Pixels).as_str());
    for kind in [UnitKind::Inches, UnitKind::Centimetres, UnitKind::Millimetres, UnitKind::Points] {
        letters.push_str(&units.symbol(kind));
    }
    letters.to_lowercase()
}

/// Takes the letters typed into the focused Feather field that no unit holds out of this pass's text, as the reference
/// application does (#18133): the field's draft is abandoned ([`feather`] drops its commit) and each such letter, with
/// what was typed after it, taps its tool key. True when one was taken.
fn refuse_tool_letters(app: &mut PhotocraftApp, ui: &mut egui::Ui, unit_letters: &str) -> bool {
    let refused = ui.input_mut(|input| {
        let mut letters = Vec::new();
        let mut taken = false;
        for event in &mut input.events {
            let egui::Event::Text(text) = event else { continue };
            let from = if taken { Some(0) } else { text.find(|c: char| c.is_ascii_alphabetic() && !unit_letters.contains(c.to_ascii_lowercase())) };
            let Some(from) = from else { continue };
            taken = true;
            letters.extend(text[from..].chars().filter(char::is_ascii_alphabetic));
            text.truncate(from);
        }
        taken.then_some((letters, input.modifiers.shift, input.time))
    });
    let Some((letters, shift, at)) = refused else { return false };
    for letter in letters {
        crate::shortcut_dispatch::tap_tool_letter(app, letter, shift, at);
    }
    true
}

/// What Feather reads when `reader` refuses the text, as the reference application does: `50%` is 50 px (#19768). A
/// space before the percent sign and a signed percentage (`+50%`) stay refused as on main (not measured). The codec
/// trims only the ends of the text, so the check sees that space, which the reader would otherwise drop. Text holding
/// the other decimal mark goes to [`other_mark_entry`] (on a comma region `2.5` is 0, #18132, and `1.000` is 1000,
/// #19768), and a number with an exponent reads as such (`1e2` is 100, #18132).
fn feather_fallback(reader: Reader, other: char, start: f64) -> impl Fn(&str) -> Option<f64> + Send + Sync + 'static {
    let other_mark = other_mark_entry(reader.clone(), other, Some(start));
    move |text| {
        if let Some(number) = text.strip_suffix('%').filter(|number| !number.ends_with(char::is_whitespace) && !number.contains(['+', '-'])) {
            return reader.read(number, Some(start)).ok().or_else(|| other_mark(number));
        }
        if let Some(value) = other_mark(text) {
            return Some(value);
        }
        let decimal = reader.decimal_separator();
        let digits = |part: &str| part.chars().any(|c| c.is_ascii_digit()) && part.chars().all(|c| c.is_ascii_digit() || c == decimal);
        let (mantissa, exponent) = text.split_once(['e', 'E'])?;
        if !digits(mantissa) {
            return None;
        }
        let value = reader.read(mantissa, None).ok()? * 10f64.powi(exponent.parse().ok()?);
        value.is_finite().then_some(value)
    }
}

/// What Feather reads when `reader` refuses text holding `other`, the other decimal mark, as the reference application
/// does (#19768): marks that each sit after a digit and before exactly three digits group thousands (`1,000` in a dot
/// region, `1.000` in a comma region); any other use makes the entry 0 (`2,5` in a dot region, `2.5` in a comma
/// region). A lone zero before the number's only mark does not group: `0,125` in a dot region is 0.125, and `0.125` in a
/// comma region is 0, but `0.125,5` there is 125.5, as the reader reads it. Text that does not read as a number either
/// way stays refused. Spaces don't count, as the reader drops them (`1, 000` groups), and an operator acts on `start`,
/// the value the edit started from (`*1,000`; `*2,5` is 0 too).
fn other_mark_entry(reader: Reader, other: char, start: Option<f64>) -> impl Fn(&str) -> Option<f64> + Send + Sync + 'static {
    let grouped = reader.clone().group(other);
    move |text| {
        if !text.contains(other) {
            return None;
        }
        let chars: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
        let groups = chars.iter().enumerate().filter(|(_, c)| **c == other).all(|(at, _)| {
            // Digits of any script, as the reader reads them (`١,٠٠٠` groups); it refuses one number mixing two sets.
            let digit = |c: &char| craft_i18n::decimal_digit(*c).is_some();
            let after_digit = at.checked_sub(1).and_then(|before| chars.get(before)).is_some_and(digit);
            let digits = chars.iter().skip(at.saturating_add(1)).take_while(|c| digit(c)).count();
            after_digit && digits == 3
        });
        // The reader reads a lone zero before a period or comma as a decimal (`0.125` is 0.125) when that mark is the
        // number's only one: the digits after it end the number (`0.125,5` and `0.125.000` group). In a comma region
        // main read a number written with a period as 0, so such a lone zero there keeps that reading (not measured).
        let digit = |c: &char| craft_i18n::decimal_digit(*c).is_some();
        let first = chars.iter().position(|c| *c == other).unwrap_or(0);
        let lead = chars.get(..first).unwrap_or_default();
        let run: Vec<&char> = lead.iter().rev().take_while(|c| digit(c)).collect();
        let after = chars.iter().skip(first.saturating_add(1)).find(|c| !digit(c));
        let only_mark = after.is_none_or(|c| *c != other && *c != reader.decimal_separator());
        let lone_zero = only_mark && run.len() == 1 && run.first().and_then(|c| craft_i18n::decimal_digit(**c)).is_some_and(|d| d.ascii() == '0');
        if groups && !(other == '.' && lone_zero) {
            return grouped.read(text, start).ok();
        }
        let decimal = reader.decimal_separator().to_string();
        reader.read(&text.replace(other, &decimal), start).is_ok().then_some(0.0)
    }
}

/// The Anti-alias checkbox over `tool`'s option.
fn anti_alias(app: &mut PhotocraftApp, ui: &mut egui::Ui, tool: Tool, enabled: bool) {
    if let Some(next) = check(ui, label("Anti-alias"), app.ui.tool_options.selection_anti_alias(tool), enabled) {
        app.ui.tool_options.set_selection_anti_alias(tool, next);
    }
}

/// The command the Select and Mask… button runs.
pub(crate) const SELECT_AND_MASK: &str = "select.selectAndMask";

/// The Select and Mask… button's state for the frame input: live in a supported document, even with no
/// selection (the Select menu still follows `select.refineEdge`).
pub(crate) fn command_states(app: &PhotocraftApp) -> Vec<(CommandRef, CommandState)> {
    let enabled = photocraft_engine::smartselect_cmds::select_mask_document(&app.session).is_ok();
    vec![(CommandRef::new(SELECT_AND_MASK), CommandState::new().enabled(enabled))]
}

/// [`command_states`], derived from what the rules read.
pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<crate::app::framework::SourceStates> {
    crate::app::framework::derived_states(app, name, &crate::menus::facts::RuleFacts::of(app), || command_states(app))
}

/// The Select and Mask… button; enabled from [`command_states`]. A click opens the workspace
/// even with no selection (which greys the Select menu): with one it goes through `menus::invoke`. The narrow
/// options bar keeps the icon form.
fn select_and_mask(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let enabled = command_states(app).into_iter().find(|(c, _)| *c == CommandRef::new(SELECT_AND_MASK)).is_some_and(|(_, s)| s.is_enabled());
    let out = if app.session.prefs().workspace.narrow_options_bar() {
        IconButton::new(IconId::new("layer_mask")).label(label("Select and Mask…")).tooltip(label("Select and Mask…")).enabled(enabled).show(ui)
    } else {
        Button::new(label("Select and Mask…")).enabled(enabled).show(ui)
    };
    if clicked(&out.response) {
        // With a selection or a layer mask it is the Select menu's own path. With neither, the menu is greyed and
        // its path refuses, so the button opens the workspace itself (#18178).
        let opened = if crate::menus::is_enabled(app, SELECT_AND_MASK) {
            let ctx = app.ctx().clone();
            crate::menus::invoke(app, &ctx, SELECT_AND_MASK, serde_json::json!({})).map(|_| ())
        } else {
            crate::select_mask_ui::open_without_selection(app).map(|_| ())
        };
        if let Err(e) = opened {
            app.ui.status = crate::app::refusal_status(&e);
            app.ui.status_error = true;
        }
    }
}

/// The Select Subject action shared by the selection tools.
pub(crate) fn select_subject(app: &mut PhotocraftApp, ui: &mut egui::Ui, empty: &str) {
    let compact = app.session.prefs().workspace.narrow_options_bar();
    if crate::option_cells::action(ui, label("Select Subject"), IconId::new("object_select"), true, compact).clicked() {
        let result = app.run("select.subject", serde_json::json!({}));
        crate::retouch_ui::report_smart_result(app, result, empty);
    }
}

/// The framework's kind of the stored unit `name`; pixels for a unit Fixed Size does not offer.
fn unit_kind(name: &str) -> UnitKind {
    let unit = Unit::parse(name).unwrap_or_default();
    FIXED_SIZE_UNITS.iter().find(|(u, _)| *u == unit).map_or(UnitKind::Pixels, |(_, k)| *k)
}

/// The stored name of the unit `kind` picked from a units menu.
fn unit_name(kind: UnitKind) -> Option<String> {
    FIXED_SIZE_UNITS.iter().find(|(_, k)| *k == kind).map(|(unit, _)| unit.name().into())
}

/// `tool`'s Style, Width, swap and Height cells, greyed and empty for a tool without them. Fixed Size keeps exact
/// pixels and shows Width and Height each in its own stored unit (#18145).
fn constraint_fields(app: &mut PhotocraftApp, ui: &mut egui::Ui, tool: Tool) {
    let Some(marquee) = app.ui.tool_options.marquee(tool) else {
        ConstraintFields::new(Bind::given(Constraint::Free)).unavailable().show(ui);
        return;
    };

    let mut constraint = marquee.constraint();
    let (width_kind, height_kind) = (unit_kind(&marquee.unit), unit_kind(marquee.height_unit()));
    let entries: Vec<Entry<UnitKind>> = FIXED_SIZE_UNITS.iter().map(|(u, k)| Entry::new(*k, label(unit_text(*u)))).collect();
    let (dpi, size) = app
        .session
        .active()
        .map_or((72.0, PixelSize::new(1, 1)), |d| (f64::from(d.doc.resolution_dpi.max(1.0)), PixelSize::new(d.doc.size.width, d.doc.size.height)));
    // The cells' ids are the tool's, so an edit left open on one marquee's bar never commits to the other's.
    let out = with_env(
        ui,
        |env| env.id_salt = Some(egui::Id::unique(("marquee-constraint", tool))),
        |ui| ConstraintFields::new(Bind::bound(&mut constraint)).size_units(width_kind, &entries, dpi, size).height_unit(height_kind).show(ui),
    );
    // Only an edit borrows the tracked options mutably.
    if !out.changed && out.unit_picked.is_none() {
        return;
    }
    let Some(marquee) = app.ui.tool_options.marquee_mut(tool) else { return };
    if out.changed {
        let (style, w, h) = match constraint {
            Constraint::Ratio(w, h) => ("fixedRatio", w, h),
            Constraint::Size(w, h) => ("fixedSize", w, h),
            _ => ("normal", 1.0, 1.0),
        };
        if style == marquee.style {
            (marquee.width, marquee.height) = (w as f32, h as f32);
        } else {
            // A Style pick: the cells start from 1 : 1 or 64 x 64, but each Style shows the pair it kept.
            marquee.set_style(style);
        }
    }
    if let Some(unit) = out.width_unit_picked.and_then(unit_name) {
        // Height keeps the unit it showed, also where it still followed Width's.
        marquee.height_unit = Some(marquee.height_unit().to_owned());
        marquee.unit = unit;
    }
    if let Some(unit) = out.height_unit_picked.and_then(unit_name) {
        marquee.height_unit = Some(unit);
    }
}

#[cfg(test)]
#[path = "../../single_line_marquee_options_bar_tests.rs"]
mod single_line_marquee_options_bar_tests;

/// The English name of a ruler unit in the units menu.
fn unit_text(unit: Unit) -> &'static str {
    match unit {
        Unit::Inches => "Inches",
        Unit::Centimeters => "Centimeters",
        Unit::Millimeters => "Millimeters",
        Unit::Points => "Points",
        Unit::Picas => "Picas",
        Unit::Percent => "Percent",
        _ => "Pixels",
    }
}

/// The marquees: operations, Feather, Anti-alias, the constraint cells and Select and Mask.
fn marquee(app: &mut PhotocraftApp, ui: &mut egui::Ui, tool: Tool) {
    operation_segments(app, ui, true);
    divider(ui);
    feather(app, ui, tool);
    let sized = matches!(tool, Tool::RectMarquee | Tool::EllipseMarquee);
    if sized {
        // Photoshop greys Anti-alias for the Rectangular Marquee (its edges are always hard).
        anti_alias(app, ui, tool, tool == Tool::EllipseMarquee);
    } else {
        let _ = check(ui, label("Anti-alias"), false, false);
    }
    divider(ui);
    // A single row or column has no style or size: Photoshop greys them.
    constraint_fields(app, ui, tool);
    divider(ui);
    select_and_mask(app, ui);
    crate::genai_ui::options_bar_button(app, ui);
}

/// A faint hint after the members. It stays one line, cut at the end when the bar runs out of room: a wrapped hint
/// makes the bar's line taller than the shell's options slot (#21965).
fn hint(ui: &mut egui::Ui, text: String) {
    Text::new(text).shade(Shade::Faint).elide(Elide::End).show(ui);
}

/// The lassos: operations, Feather, Anti-alias, the Magnetic Lasso's settings, Select and Mask and
/// the hint for what is being drawn.
fn lasso(app: &mut PhotocraftApp, ui: &mut egui::Ui, tool: Tool) {
    operation_segments(app, ui, true);
    divider(ui);
    feather(app, ui, tool);
    anti_alias(app, ui, tool, true);
    divider(ui);
    if tool == Tool::MagneticLasso {
        magnetic_settings(app, ui);
        divider(ui);
    }
    select_and_mask(app, ui);
    crate::genai_ui::options_bar_button(app, ui);
    let enter = crate::shortcuts::pretty("Enter");
    // The framework's selection tools own the open outline the hints follow.
    if tool == Tool::MagneticLasso {
        if app.canvas_tools.selection.outline_open() {
            let del = crate::shortcuts::pretty("Backspace");
            hint(
                ui,
                crate::i18n::fmt(tl!("Click the first point or press {key} to close · {del} removes a point · Esc cancels"), &[("key", &enter), ("del", &del)]),
            );
        }
    } else if app.canvas_tools.selection.outline_open() {
        hint(ui, crate::i18n::fmt(tl!("Click the first point or press {key} to close · Esc cancels"), &[("key", &enter)]));
    } else if tool == Tool::Lasso {
        hint(ui, tl!("Hold Alt while drawing for straight segments").to_string());
    }
}

/// The Magnetic Lasso's Width, Contrast, Frequency and pen-pressure toggle.
fn magnetic_settings(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let o = &app.ui.tool_options;
    let (width, contrast, frequency, pressure) =
        (f64::from(o.magnetic.width), f64::from(o.magnetic.contrast), f64::from(o.magnetic.frequency), o.magnetic.pressure_width);
    let width = number(
        ui,
        "magnetic-width",
        label("Width"),
        width,
        1.0..=256.0,
        Some(UnitKind::Pixels),
        Some(label("Follows only edges this close to the pointer ([ and ] change it)")),
    );
    let contrast = number(
        ui,
        "magnetic-contrast",
        label("Contrast"),
        contrast,
        1.0..=100.0,
        Some(UnitKind::Percent),
        Some(label("Higher values follow only edges that contrast sharply with their surroundings")),
    );
    let frequency =
        number(ui, "magnetic-frequency", label("Frequency"), frequency, 0.0..=100.0, None, Some(label("How often fastening points are placed by themselves")));
    let toggled = ToggleButton::new(label("Use tablet pressure to change pen width"), Bind::given(pressure))
        .icon(craft::behavior::IconId::new("target"))
        .icon_only()
        .show(ui)
        .value()
        .copied();
    let o = &mut app.ui.tool_options;
    if let Some(v) = width {
        o.magnetic.width = v as f32;
    }
    if let Some(v) = contrast {
        o.magnetic.contrast = v as f32;
    }
    if let Some(v) = frequency {
        o.magnetic.frequency = v as f32;
    }
    if let Some(on) = toggled {
        o.magnetic.pressure_width = on;
    }
}

/// The Magic Wand: operations, Sample Size, Tolerance, Anti-alias, Contiguous, Sample All Layers,
/// Select Subject and Select and Mask.
fn wand(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    operation_segments(app, ui, true);
    divider(ui);
    // The wand's own Sample Size (#11777), not the Eyedropper's shared one.
    let mut size = SampleSize::from_pixels(app.ui.tool_options.magic_wand_sample_size).unwrap_or_default();
    SampleSizeSelect::new(Bind::bound(&mut size)).show(ui);
    if size.pixels() != app.ui.tool_options.magic_wand_sample_size {
        app.ui.tool_options.magic_wand_sample_size = size.pixels();
    }
    divider(ui);
    if let Some(next) = number(ui, "tolerance", label("Tolerance"), f64::from(app.ui.tool_options.magic_wand_tolerance), 0.0..=255.0, None, None) {
        app.ui.tool_options.magic_wand_tolerance = next as f32;
    }
    if let Some(next) = check(ui, label("Anti-alias"), app.ui.tool_options.magic_wand_anti_alias, true) {
        app.ui.tool_options.magic_wand_anti_alias = next;
    }
    if let Some(next) = check(ui, label("Contiguous"), app.ui.tool_options.magic_wand_contiguous, true) {
        app.ui.tool_options.magic_wand_contiguous = next;
    }
    if let Some(next) = check(ui, label("Sample All Layers"), app.ui.tool_options.sample_all.magic_wand, true) {
        app.ui.tool_options.sample_all.magic_wand = next;
    }
    divider(ui);
    select_subject(app, ui, tl!("No subject found — try Object Selection or the Lasso"));
    select_and_mask(app, ui);
    crate::genai_ui::options_bar_button(app, ui);
}

/// Whether the Selection Brush's Overlay Option popup is open, kept by the framework per viewer.
#[derive(Clone, Copy, Default)]
struct OverlayOpen(bool);

/// The swatch of an overlay colour, in its dropdown row and on the closed dropdown.
fn overlay_swatch(color: &SelectionOverlayColor, cx: &ContentPainterCx, rect: egui::Rect) {
    let [r, g, b] = color.rgb();
    cx.painter.add(egui::Shape::rect_filled(rect, egui::CornerRadius::same(1), egui::Color32::from_rgb(r, g, b)));
}

/// The gear at the bar's right end and its Overlay Option popup (#16849): one Color dropdown of the
/// thirteen tint colours, each named and with its swatch. A pick recolours the tint at once.
fn selection_brush_overlay(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let colors: Vec<Entry<SelectionOverlayColor>> = SelectionOverlayColor::ALL.iter().map(|c| Entry::new(*c, label(c.name()))).collect();
    // A copy, written back only on a pick: a borrow of the tracked options every frame moves their revision.
    let mut picked = app.ui.tool_options.selection_brush_overlay;
    let current = &mut picked;
    Row::new().show(ui, |ui, cx| {
        let open = &mut cx.memory.shown::<OverlayOpen>(cx.id).0;
        let button = IconButton::new(IconId::new("settings")).label(label("Overlay Option")).popup(PopupKind::Dialog).expanded(*open).show(ui).response;
        if craft::ui::contract::clicked(&button) {
            *open = !*open;
        }
        Popover::new(label("Overlay Option"), Bind::bound(open)).opened_by(&button).show(ui, |ui, _| {
            Text::new(label("Overlay Option")).show(ui);
            Field::new(label("Color:")).show(ui, |ui, _| {
                Select::new(label("Color:"), Bind::bound(&mut *current), &colors)
                    .picture(|c: &SelectionOverlayColor, cx: &ContentPainterCx, rect: egui::Rect| overlay_swatch(c, cx, rect))
                    .show(ui);
            });
        });
    });
    if picked != app.ui.tool_options.selection_brush_overlay {
        app.ui.tool_options.selection_brush_overlay = picked;
    }
}

/// The Selection Brush's Opacity field, which its Enter puts the keyboard in (#20341).
const SELECTION_BRUSH_OPACITY: DocKey = DocKey::new("photocraft.selection-brush-opacity");

/// The Selection Brush (#16848): Add and Subtract (no New, no Intersect; Subtract is greyed while
/// there is no selection), Opacity 1-100 % with a pop-up slider, then the brush field, whose picker
/// holds Size and Hardness alone. Opacity, Size and Hardness are the tool's own brush, kept per tool.
/// Enter on the canvas with no stroke puts the keyboard in Opacity with its value selected (#20341).
fn selection_brush(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    crate::retouch_ui::settle_selection_brush_mode(app);
    let selected = crate::tool_feedback::has_selection(app);
    let modes = [Entry::new(false, label("Add")).icon(IconId::new("plus")), Entry::new(true, label("Subtract")).icon(IconId::new("minus")).enabled(selected)];
    let subtract = crate::retouch_ui::selection_brush_subtracts(app);
    if let Some(next) = Segmented::new(label("Selection Brush mode"), Bind::given(subtract), &modes).show(ui).value().copied() {
        // A greyed Subtract takes no pick.
        app.ui.tool_options.selection_brush_subtract = next && selected;
    }
    divider(ui);
    let mut opacity = (app.session.tools.brush.opacity * 100.0).round();
    let focus = app.ui.focus_selection_brush_opacity;
    let out = crate::tools::option_cells::number(label("Opacity"), Bind::bound(&mut opacity), 1.0..=100.0)
        .whole()
        .unit("%")
        .popup_slider()
        .take_focus(SELECTION_BRUSH_OPACITY, focus)
        .show(ui);
    if out.focused {
        app.ui.focus_selection_brush_opacity = false;
    }
    super::edit_brush(app, &out.events.map(|percent| percent / 100.0), |b, v| b.opacity = v);
    if let Some(alert) = &out.out_of_range {
        crate::tools::option_cells::range_alert(app, ui, alert);
    }
    crate::brush_picker::show_field(ui, app, true);
    selection_brush_overlay(app, ui);
}

/// Shows the members of `tool`'s bar; false for a tool without selection members.
pub(super) fn members(app: &mut PhotocraftApp, ui: &mut egui::Ui, tool: Tool) -> bool {
    match tool {
        Tool::RectMarquee | Tool::EllipseMarquee | Tool::SingleRowMarquee | Tool::SingleColumnMarquee => marquee(app, ui, tool),
        Tool::Lasso | Tool::PolygonLasso | Tool::MagneticLasso => lasso(app, ui, tool),
        Tool::MagicWand => wand(app, ui),
        Tool::SelectionBrush => selection_brush(app, ui),
        _ => return false,
    }
    true
}

#[cfg(test)]
#[path = "../../marquee_feather_field_tests.rs"]
mod feather_tests;

#[cfg(test)]
#[path = "../../marquee_feather_letter_keys_tests.rs"]
mod feather_letter_keys_tests;

#[cfg(test)]
#[path = "../../marquee_feather_text_entry_tests.rs"]
mod feather_text_entry_tests;

#[cfg(test)]
#[path = "marquee_held_shift_mode_tests.rs"]
mod marquee_held_shift_mode_tests;

#[cfg(test)]
#[path = "marquee_size_unit_label_tests.rs"]
mod marquee_size_unit_label_tests;

#[cfg(test)]
#[path = "marquee_unit_per_field_tests.rs"]
mod marquee_unit_per_field_tests;

#[cfg(test)]
#[path = "marquee_style_pairs_tests.rs"]
mod marquee_style_pairs_tests;

#[cfg(test)]
#[path = "marquee_typed_unit_tests.rs"]
mod marquee_typed_unit_tests;

#[cfg(test)]
#[path = "marquee_ratio_range_tests.rs"]
mod marquee_ratio_range_tests;

#[cfg(test)]
#[path = "../../marquee_feather_other_separator_tests.rs"]
mod feather_other_separator_tests;

#[cfg(test)]
#[path = "../../marquee_feather_label_drag_tests.rs"]
mod feather_label_drag_tests;

#[cfg(test)]
#[path = "../../selection_brush_options_tests.rs"]
mod selection_brush_options_tests;

#[cfg(test)]
#[path = "../../selection_brush_overlay_tests.rs"]
mod selection_brush_overlay_tests;

#[cfg(test)]
#[path = "../../select_and_mask_button_enabled_tests.rs"]
mod select_and_mask_button_enabled_tests;
