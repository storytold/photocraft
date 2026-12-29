//! The Retouch options bar's toning family: Dodge and Burn, Sponge, Blur, Sharpen and Smudge, Color Replacement.

use craft::behavior::{IconId, NumberCodec};
use craft::ui::buttons::ToggleButton;
use craft::ui::choice::{Checkbox, Segmented};
use craft::ui::contract::{
    Bind, EditResponse, Entry, FieldLayout, GlyphLabel, LabelKind, Props as _, Show as _, ShowContainer as _, SideLabel, Sizing, bind_tracked,
};
use craft::ui::dialog::{Alert, DialogId, DialogResult, DialogStack, HostedAlert, StackDialog, dialog_id};
use craft::ui::display::Divider;
use craft::ui::form::Field;
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::env::Env;
use craft::ui::style::TextInk;
use craft::ui::text::{NumberField, NumberValue, RangeAlert, TextWords};
use photocraft_color::BlendMode;

use super::heal::{check, choose, string_entries};
use super::history::{BrushToggle, brush_toggle};
use crate::PhotocraftApp;
use crate::option_cells::number;
use crate::state::Tool;

/// The Blur, Sharpen and Smudge tools' Mode list, a separator before Darken and before Hue.
fn painting_modes() -> Vec<Entry<BlendMode>> {
    let mut entries = Vec::new();
    for m in crate::blend_keys::FOCUS_MODES {
        if matches!(m, BlendMode::Darken | BlendMode::Hue) {
            entries.push(Entry::separator());
        }
        entries.push(Entry::new(m, m.label()));
    }
    entries
}

/// The options of Dodge and Burn.
pub(super) fn dodge_burn(ui: &mut egui::Ui, app: &mut PhotocraftApp, tool: Tool) -> Option<RangeAlert> {
    // Each tool has its own Range, Exposure and Protect Tones (#33244).
    let burn = tool == Tool::Burn;
    let (range, exposure) =
        if burn { bind_tracked!(app.ui.tool_options => burn.range, burn.exposure) } else { bind_tracked!(app.ui.tool_options => dodge.range, dodge.exposure) };
    let ranges = string_entries(&[("shadows", tl!("Shadows")), ("midtones", tl!("Midtones")), ("highlights", tl!("Highlights"))]);
    choose(ui, tl!("Range"), range, &ranges, true, Some(tl!("Painting Mode")));
    // Whole numbers 1..100 with the range alert and a slider arrow (#12669).
    let exposure =
        number(tl!("Exposure"), exposure, 1.0..=100.0).whole().unit("%").popup_slider().tooltip(tl!("Set exposure for stroke")).show(ui).out_of_range;
    // The Airbrush toggle, right after Exposure (#12682, #12665): the Build-up of the tool's own
    // brush, as the Brush bar's Airbrush button writes it, so Reset Tool turns it off with the rest
    // of that brush.
    if matches!(app.ui.tool, Tool::Dodge | Tool::Burn) {
        brush_toggle(ui, app, BrushToggle::Airbrush);
    }
    let before = (*app.session.tools.brush).clone();
    let mut brush = before.clone();
    let angle = number(tl!("Angle"), Bind::bound(&mut brush.angle), -180.0..=180.0)
        .whole()
        .unit("°")
        .icon(IconSpec::svg(IconId::new("rotate_cw")))
        .tooltip(tl!("Set the brush angle"))
        .show(ui);
    let mut key = angle.events.iter().find_map(|event| crate::history_keys::coalesce("brush", event));

    // Bound after the Airbrush toggle, which takes the whole app.
    let protect = if burn { bind_tracked!(app.ui.tool_options => burn.protect_tones) } else { bind_tracked!(app.ui.tool_options => dodge.protect_tones) };
    check(ui, tl!("Protect Tones"), protect, true, Some(tl!("Minimizes clipping in shadows and highlights, and keeps colors from shifting hue")));

    let pressure = ToggleButton::new(tl!("Always use pressure for size"), Bind::given(brush.pressure_size))
        .icon(IconId::new("target"))
        .icon_only()
        .tooltip(tl!("Always use Pressure for Size. When off, Brush Preset controls pressure"))
        .show(ui);
    if let Some(on) = pressure.value().copied() {
        brush.pressure_size = on;
        key = pressure.events.iter().find_map(|event| crate::history_keys::coalesce("brush", event)).or(key);
    }
    crate::brush_panel::commit_keyed(app, &before, &brush, key);
    exposure.or(angle.out_of_range)
}

/// The options of Sponge.
pub(super) fn sponge(ui: &mut egui::Ui, app: &mut PhotocraftApp) -> Option<RangeAlert> {
    let (sponge_mode, sponge_flow) = bind_tracked!(app.ui.tool_options => sponge_mode, sponge_flow);
    let modes = string_entries(&[("desaturate", tl!("Desaturate")), ("saturate", tl!("Saturate"))]);
    choose(ui, tl!("Mode"), sponge_mode, &modes, true, None);
    let flow = number(tl!("Flow"), sponge_flow, 1.0..=100.0).whole().unit("%").popup_slider().show(ui).out_of_range;
    // Angle and Pressure for Size edit the Sponge's own brush, like the Brush Settings panel (#13026).
    let angle = brush_angle(ui, app);
    let vibrance = bind_tracked!(app.ui.tool_options => vibrance);
    check(ui, tl!("Vibrance"), vibrance, true, None);
    brush_pressure_size(ui, app);
    flow.or(angle)
}

/// Healing, Smudge and Color Replacement truncate typed angles toward zero.
/// The shared field still owns parsing, range alerts, stepping and scrubbing.
#[derive(Clone, Copy, Debug, PartialEq)]
struct TruncatedAngle(f32);

impl NumberValue for TruncatedAngle {
    fn number(&self) -> Option<f64> {
        Some(f64::from(self.0))
    }
    fn of_number(number: f64) -> Self {
        Self(number.trunc() as f32)
    }
    fn blank() -> Option<Self> {
        None
    }
    fn named(&self) -> Option<u32> {
        None
    }
    fn from_name(_: u32) -> Option<Self> {
        None
    }
}

/// The truncating Angle field over the active tool's own brush.
fn truncated_angle(ui: &mut egui::Ui, app: &mut PhotocraftApp, invalid_alert: bool) -> Option<RangeAlert> {
    let before = (*app.session.tools.brush).clone();
    let mut brush = before.clone();
    let (key, alert) = edit_truncated_angle(ui, app, &mut brush.angle, invalid_alert);
    crate::brush_panel::commit_keyed(app, &before, &brush, key);
    alert
}

/// Edit the staged angle so callers can commit it together with other brush fields. Invalid
/// text raises an alert only for Color Replacement (#11929).
pub(super) fn edit_truncated_angle(ui: &mut egui::Ui, app: &mut PhotocraftApp, value: &mut f32, invalid_alert: bool) -> (Option<String>, Option<RangeAlert>) {
    let mut angle = TruncatedAngle(*value);
    let shown = Field::new(tl!("Angle"))
        .side(SideLabel::new().kind(LabelKind::Glyph(GlyphLabel::icon(IconId::new("rotate_cw")))).scrub(true).layout(FieldLayout::Inside))
        .sizing(Sizing::Content)
        .show(ui, |ui, _| {
            NumberField::named(tl!("Angle"), Bind::bound(&mut angle))
                .range(-180.0..=180.0)
                .step(1.0)
                .codec(NumberCodec::new(Env::of(ui).units().reader(None), 0))
                .unit("°")
                .handle_ink(if app.ui.tool == Tool::ColorReplacement { TextInk::Normal } else { TextInk::Muted })
                // Only the icon scrubs; a drag on the field selects its text (#16814).
                .label_scrub_only()
                .tooltip(tl!("Set the brush angle"))
                .show(ui)
        })
        .inner;
    let mut key = None;
    let mut alert = None;
    if let Some(shown) = shown {
        *value = angle.0;
        key = shown.edit.events.iter().find_map(|e| crate::history_keys::coalesce("brush", e));
        alert = shown.out_of_range.filter(|alert| !alert.range.contains(&alert.typed.trunc()));
        if invalid_alert {
            invalid_angle_entry(ui, app, &shown.edit);
        }
    }
    (key, alert)
}

/// Ends an Angle edit whose text does not parse: Enter lets the field go (it then restores the last
/// valid value, as leaving it does), and the end shows the reference's alert, once.
fn invalid_angle_entry<T>(ui: &egui::Ui, app: &mut PhotocraftApp, edit: &EditResponse<T>) {
    let id = edit.response.id.with("invalid_angle_entry");
    let was_unparsed = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    ui.data_mut(|d| d.insert_temp(id, edit.unparsed));
    let entered = edit.unparsed && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if entered {
        ui.memory_mut(|m| m.surrender_focus(edit.response.id));
    }
    if !entered && !(was_unparsed && edit.text_lost_focus) {
        return;
    }
    show_invalid_angle_alert(ui, app);
}

/// Shows the shared invalid-entry message for a whole angle in -180..180 degrees.
pub(super) fn show_invalid_angle_alert(ui: &egui::Ui, app: &mut PhotocraftApp) {
    crate::dialogs::alerts::alert(app, invalid_angle_message(ui));
}

fn invalid_angle_message(ui: &egui::Ui) -> String {
    let env = Env::of(ui);
    let end = |n: f64| env.words::<TextWords>().range_end.fill(&[("n", env.units().number(n, 0..=0).as_str()), ("unit", "°")]);
    crate::i18n::fmt(
        tl!("Invalid numeric entry. An integer between {low} and {high} is required. Restored last valid value."),
        &[("low", end(-180.0).as_str()), ("high", end(180.0).as_str())],
    )
}

/// The pressure-for-size switch of Smudge, Blur (#12648) and Color Replacement edits the active
/// tool's own brush through the same toggle, command and gesture path as the Background Eraser's.
fn brush_pressure_size(ui: &mut egui::Ui, app: &mut PhotocraftApp) {
    let before = (*app.session.tools.brush).clone();
    if let (Some(on), key) = crate::eraser_ui::pressure_size_toggle(ui, before.pressure_size) {
        let brush = photocraft_paint::BrushSettings { pressure_size: on, ..before.clone() };
        crate::brush_panel::commit_keyed(app, &before, &brush, key);
    }
}

/// The options of Blur, Sharpen and Smudge.
pub(super) fn blur_sharpen_smudge(ui: &mut egui::Ui, app: &mut PhotocraftApp, tool: Tool) -> Option<RangeAlert> {
    if tool == Tool::Blur {
        choose(ui, tl!("Mode"), bind_tracked!(app.ui.tool_options => blur_mode), &painting_modes(), true, Some(tl!("Painting Mode")));
    }
    if tool == Tool::Sharpen {
        choose(ui, tl!("Mode"), bind_tracked!(app.ui.tool_options => sharpen_mode), &painting_modes(), true, Some(tl!("Painting Mode")));
    }
    if tool == Tool::Smudge {
        choose(ui, tl!("Mode"), bind_tracked!(app.ui.tool_options => smudge_mode), &painting_modes(), true, Some(tl!("Painting Mode")));
    }
    // Each tool's own (#33405). The cell writes only on a commit, so a stored fraction is not rounded (#12650).
    let strength = match tool {
        Tool::Sharpen => bind_tracked!(app.ui.tool_options => sharpen_strength),
        Tool::Smudge => bind_tracked!(app.ui.tool_options => smudge_strength),
        _ => bind_tracked!(app.ui.tool_options => strength),
    };
    let strength = number(tl!("Strength"), strength, 1.0..=100.0).whole().unit("%").show(ui).out_of_range;
    let angle = match tool {
        Tool::Blur => {
            let _ = app.framework.dialogs.take::<BlurAngleAlert>();
            if brush_angle(ui, app).is_some() {
                let alert = Alert::new(tl!("PhotoCraft"), invalid_angle_message(ui));
                app.framework.dialogs.open(BlurAngleAlert(HostedAlert::new(alert)));
            }
            None
        }
        Tool::Smudge => truncated_angle(ui, app, false),
        Tool::Sharpen => brush_angle(ui, app),
        _ => None,
    };
    if let Some(all) = app.ui.tool_options.sample_all.slot(tool)
        && let Some(next) = Checkbox::new(Bind::given(all)).label(tl!("Sample All Layers").to_owned()).show(ui).value().copied()
        && let Some(slot) = app.ui.tool_options.sample_all.slot_mut(tool)
    {
        *slot = next;
    }
    if tool == Tool::Sharpen {
        check(ui, tl!("Protect Detail"), bind_tracked!(app.ui.tool_options => protect_detail), true, None);
        // Sharpen ends with Pressure for Size on its own brush, off by default (#12947).
        brush_pressure_size(ui, app);
    }
    if tool == Tool::Smudge {
        check(ui, tl!("Finger Painting"), bind_tracked!(app.ui.tool_options => finger_painting), true, None);
        brush_pressure_size(ui, app);
        let input = crate::symmetry_ui::menu_input(app, ui);
        if let Some(command) = crate::symmetry_ui::show_menu(&input, ui) {
            crate::symmetry_ui::pick(app, ui.ctx(), command);
        }
    }
    // Blur ends with Pressure for Size on its own brush, off by default, as the reference's bar does (#12648).
    if tool == Tool::Blur {
        brush_pressure_size(ui, app);
    }
    strength.or(angle)
}

/// The brush Angle cell, as the Background Eraser's: whole degrees -180..180 over the tool's own
/// brush (the shell swaps one in per tool), so it is the angle the Brush Settings panel shows.
pub(super) fn brush_angle(ui: &mut egui::Ui, app: &mut PhotocraftApp) -> Option<RangeAlert> {
    let before = (*app.session.tools.brush).clone();
    let mut brush = before.clone();
    let out = crate::eraser_ui::brush_angle_field(&mut brush.angle).show(ui);
    // One scrub is one gesture, so one history step.
    let key = out.events.iter().find_map(|e| crate::history_keys::coalesce("brush", e));
    crate::brush_panel::commit_keyed(app, &before, &brush, key);
    out.out_of_range
}

/// The Blur angle alert can stay open when another field opens a standard range alert.
struct BlurAngleAlert(HostedAlert);

impl StackDialog for BlurAngleAlert {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id("blurAngleAlert")
    }

    fn key(&self) -> Option<&str> {
        self.0.key()
    }

    fn show(&mut self, ui: &mut egui::Ui, stack: &DialogStack) -> Option<DialogResult<()>> {
        self.0.show(ui, stack)
    }

    fn confirm(&mut self, ctx: &egui::Context) -> Option<()> {
        self.0.confirm(ctx)
    }

    fn json_fields(&self) -> Option<serde_json::Value> {
        self.0.json_fields()
    }
}

/// The options of Color Replacement.
pub(super) fn color_replacement(ui: &mut egui::Ui, app: &mut PhotocraftApp) -> Option<RangeAlert> {
    let modes = string_entries(&[("hue", tl!("Hue")), ("saturation", tl!("Saturation")), ("color", tl!("Color")), ("luminosity", tl!("Luminosity"))]);
    choose(ui, tl!("Mode"), bind_tracked!(app.ui.tool_options => cr_mode), &modes, true, Some(tl!("Painting Mode")));
    Divider::vertical().show(ui);
    let sampling = [
        Entry::new("continuous".to_owned(), tl!("Sampling: Continuous")).icon(IconSpec::svg(IconId::new("eyedropper"))),
        Entry::new("once".to_owned(), tl!("Sampling: Once")).icon(IconSpec::svg(IconId::new("target"))),
        Entry::new("backgroundSwatch".to_owned(), tl!("Sampling: Background Swatch")).icon(IconSpec::svg(IconId::new("square"))),
    ];
    if let Some(picked) = Segmented::new(tl!("Sampling"), Bind::given(app.ui.tool_options.cr_sampling.clone()), &sampling).show(ui).value().cloned() {
        app.ui.tool_options.cr_sampling = picked;
    }
    Divider::vertical().show(ui);
    let limits = string_entries(&[("discontiguous", tl!("Discontiguous")), ("contiguous", tl!("Contiguous")), ("findEdges", tl!("Find Edges"))]);
    choose(ui, tl!("Limits"), bind_tracked!(app.ui.tool_options => cr_limits), &limits, true, Some(tl!("Determines the spread of replaced color")));
    let tolerance = number(tl!("Tolerance"), bind_tracked!(app.ui.tool_options => cr_tolerance), 1.0..=100.0)
        .whole()
        .unit("%")
        .tooltip(tl!("Tolerance for choosing related colors"))
        .show(ui)
        .out_of_range;
    check(ui, tl!("Anti-alias"), bind_tracked!(app.ui.tool_options => cr_anti_alias), true, Some(tl!("Anti-alias brush application")));
    // The tool's own brush tip, as the Brush Settings panel shows it (#11929).
    let angle = truncated_angle(ui, app, true);
    brush_pressure_size(ui, app);
    tolerance.or(angle)
}

#[cfg(test)]
#[path = "../../../sharpen_bar_angle_tests.rs"]
mod sharpen_bar_angle_tests;

#[cfg(test)]
#[path = "../../../blur_bar_angle_tests.rs"]
mod blur_bar_angle_tests;

#[cfg(test)]
#[path = "../../../color_replacement_bar_angle_tests.rs"]
mod color_replacement_bar_angle_tests;

#[cfg(test)]
#[path = "../../../sharpen_mode_bar_tests.rs"]
mod sharpen_mode_bar_tests;
