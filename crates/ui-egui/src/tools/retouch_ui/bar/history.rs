//! The options-bar members of the History Brush, Art History Brush, Pattern Stamp and Red Eye
//! tools. Mode, Opacity and Flow come before them, from the bar's stamp arm.

use craft::behavior::{IconId, NumberCodec};
use craft::ui::buttons::ToggleButton;
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Entry, FieldLayout, GlyphLabel, LabelKind, Props as _, Show as _, ShowContainer as _, SideLabel, Sizing, bind_tracked};
use craft::ui::display::{Divider, Shade, Text};
use craft::ui::form::Field;
use craft::ui::pickers::Select;
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::env::{Env, UnitKind};
use craft::ui::text::{NumberField, RangeAlert, TextWords};
use photocraft_doc::{ColorMode, SampleType};

use crate::PhotocraftApp;
use crate::tools::option_cells::{hint, number};

#[cfg(test)]
#[path = "../../art_history_angle_invalid_entry_tests.rs"]
mod art_history_angle_invalid_entry_tests;

#[cfg(test)]
#[path = "../../art_history_pasteboard_click_tests.rs"]
mod art_history_pasteboard_click_tests;

/// What the History Brush paints from.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SourceCaption {
    /// The document's opening state.
    Opening,
    /// A snapshot or history state, by name.
    Named(String),
    /// The source no longer exists.
    Deleted,
}

/// The History Brush's source as the bar names it.
pub(crate) fn source_caption(app: &PhotocraftApp) -> SourceCaption {
    use photocraft_engine::history_source_cmds::{HistorySource, is_open_snapshot, source};
    let Some(st) = app.session.active() else { return SourceCaption::Deleted };
    let named = || match source(st)? {
        // The default source, the open snapshot (#12845), keeps the bar's opening-state wording;
        // any other snapshot is named.
        src @ HistorySource::Snapshot(id) => {
            if is_open_snapshot(st, src) {
                Some(SourceCaption::Opening)
            } else {
                st.snapshots().iter().find(|s| s.id == id).map(|s| SourceCaption::Named(s.name.clone()))
            }
        }
        HistorySource::State(idx) => {
            let entries = st.history.entries();
            let name = if idx < entries.len() { entries.get(idx).cloned() } else { st.history.redo_labels().nth(idx - entries.len()).map(str::to_string) }?;
            // The opening state is "Open" for a file and "New" for a new document (#14029).
            Some(if idx == 0 && matches!(name.as_str(), "Open" | "New") {
                SourceCaption::Opening
            } else {
                SourceCaption::Named(crate::panels::history::step_text(&name))
            })
        }
    };
    named().unwrap_or(SourceCaption::Deleted)
}

/// History Brush: the caption of its source.
pub(super) fn history_brush(ui: &mut egui::Ui, app: &mut PhotocraftApp) -> Option<RangeAlert> {
    let text = match source_caption(app) {
        SourceCaption::Opening => tl!("Paints from the document's opening state").to_string(),
        SourceCaption::Named(name) => crate::i18n::fmt(tl!("Source: {name}"), &[("name", &name)]),
        SourceCaption::Deleted => tl!("The History Brush source was deleted: set a new source in the History panel").to_string(),
    };
    hint(ui, text);
    None
}

/// Art History Brush: Style, Area, Tolerance. Its alerts carry the reference's words, so it opens them itself.
pub(super) fn art_history(ui: &mut egui::Ui, app: &mut PhotocraftApp) -> Option<RangeAlert> {
    let styles: Vec<Entry<String>> = [
        ("tightShort", tl!("Tight Short")),
        ("tightMedium", tl!("Tight Medium")),
        ("tightLong", tl!("Tight Long")),
        ("looseMedium", tl!("Loose Medium")),
        ("looseLong", tl!("Loose Long")),
        ("dab", tl!("Dab")),
        ("tightCurl", tl!("Tight Curl")),
        ("looseCurl", tl!("Loose Curl")),
    ]
    .into_iter()
    .map(|(k, l)| Entry::new(k.to_string(), l.to_string()))
    .collect();
    {
        let mut style = bind_tracked!(app.ui.tool_options => art_history_style);
        Field::new(tl!("Style")).side(SideLabel::new().scrub(true)).sizing(Sizing::Content).show(ui, |ui, _| {
            Select::new(tl!("Style"), style.reborrowed(), &styles).show(ui);
        });
    }
    // Area: whole pixels 0..500, no slider; Tolerance: whole percents 0..100 with a slider. A value
    // typed past either range becomes the closest one with the reference's own alert (#12630).
    let area = number(tl!("Area"), bind_tracked!(app.ui.tool_options => art_history_area), 0.0..=500.0)
        .whole()
        .unit("px")
        .tooltip(tl!("Painting area diameter"))
        .show(ui);
    note_commit(ui, area.events.committed().is_some() && area.out_of_range.is_none());
    let area = area.out_of_range;
    let tolerance = number(tl!("Tolerance"), bind_tracked!(app.ui.tool_options => art_history_tolerance), 0.0..=100.0)
        .whole()
        .unit("%")
        .popup_slider()
        .tooltip(tl!("Painting tolerance"))
        .show(ui);
    note_commit(ui, tolerance.events.committed().is_some() && tolerance.out_of_range.is_none());
    let tolerance = tolerance.out_of_range;
    // Angle and Pressure for Size follow Tolerance (#12629); an Angle typed past its range gets
    // the bar's own alert.
    let angle = art_history_angle_pressure(ui, app);
    if area.is_some() {
        let _ = crate::dialogs::alerts::alert(app, tl!(ART_HISTORY_AREA_ALERT));
    } else if tolerance.is_some() {
        let _ = crate::dialogs::alerts::alert(app, tl!(ART_HISTORY_TOLERANCE_ALERT));
    }
    angle
}

/// The Art History Brush's Angle and Pressure for Size, after Tolerance (#12629). They edit the
/// tool's own brush, as the Background Eraser's do.
fn art_history_angle_pressure(ui: &mut egui::Ui, app: &mut PhotocraftApp) -> Option<RangeAlert> {
    let before = (*app.session.tools.brush).clone();
    let mut brush = before.clone();
    let measured = app.session.active().is_some_and(|state| state.doc.mode == ColorMode::Rgb && state.doc.depth == SampleType::U8);
    let (mut key, alert) = if measured {
        art_history_angle(ui, app, &mut brush.angle)
    } else {
        let out = number(tl!("Angle"), Bind::bound(&mut brush.angle), -180.0..=180.0)
            .whole()
            .unit("°")
            // The field draws the degree symbol, so a typed "30°" is read back as 30 instead of being
            // refused; past the range it still clamps and the bar shows its own alert (#18225).
            .unit_kind(UnitKind::Degrees)
            .icon(IconSpec::svg(IconId::new("rotate_cw")))
            .tooltip(tl!("Set the brush angle"))
            .show(ui);
        note_commit(ui, out.events.committed().is_some() && out.out_of_range.is_none());
        (out.events.iter().find_map(|e| crate::history_keys::coalesce("brush", e)), out.out_of_range)
    };
    let pressure = ToggleButton::new(tl!("Always use pressure for size"), Bind::given(brush.pressure_size))
        .icon(IconId::new("target"))
        .icon_only()
        .tooltip(tl!("Always use Pressure for Size. When off, Brush Preset controls pressure").to_owned())
        .show(ui);
    if let Some(on) = pressure.value().copied() {
        brush.pressure_size = on;
        key = pressure.events.iter().find_map(|e| crate::history_keys::coalesce("brush", e)).or(key);
    }
    crate::brush_panel::commit_keyed(app, &before, &brush, key);
    alert
}

/// In RGB/8, valid numbers apply as whole degrees while typing. A rejected commit keeps the last live angle.
fn art_history_angle(ui: &mut egui::Ui, app: &mut PhotocraftApp, angle: &mut f32) -> (Option<String>, Option<RangeAlert>) {
    let range = -180.0..=180.0;
    let mut value = Some(f64::from(*angle));
    let shown = Field::new(tl!("Angle"))
        // An inside label draws a glyph only: `SideLabel::icon` decorates a text leaf that `FieldLayout::Inside` never
        // shows, so the icon would get no slot to scrub from (#18226).
        .side(SideLabel::new().kind(LabelKind::Glyph(GlyphLabel::icon(IconId::new("rotate_cw")))).scrub(true).layout(FieldLayout::Inside))
        .sizing(Sizing::Content)
        .show(ui, |ui, _| {
            NumberField::new(tl!("Angle"), Bind::bound(&mut value))
                .range(range.clone())
                .step(1.0)
                .codec(NumberCodec::new(Env::of(ui).units().reader(Some(UnitKind::Degrees)), 0))
                .whole_only(true)
                .truncate_typed()
                .cancel_rejected_submit()
                .unit("°")
                // Only the icon scrubs; a drag on the field selects its text (#16814).
                .label_scrub_only()
                .tooltip(tl!("Set the brush angle"))
                .show(ui)
        })
        .inner;
    let Some(shown) = shown else { return (None, None) };
    let edit = shown.edit;
    // Coalesce live updates and Escape with the original edit gesture.
    let key = edit.events.iter().find_map(|e| crate::history_keys::coalesce("brush", e));
    // The field restores its focus-start value on rejection. Keep the angle already applied to the brush.
    if edit.rejected {
        if value != Some(f64::from(*angle)) {
            // Refresh the memoized bar if this pass drew the restored value.
            craft::ui::runtime::frame::request_repaint(ui.ctx());
        }
        super::tone::show_invalid_angle_alert(ui, app);
        return (key, None);
    }
    if let Some(value) = value {
        *angle = value as f32;
    }
    if edit.escaped {
        return (key, None);
    }
    let fractional = shown.out_of_range.as_ref().is_some_and(|alert| range.contains(&alert.typed));
    if fractional {
        super::tone::show_invalid_angle_alert(ui, app);
        return (key, None);
    }
    if shown.out_of_range.is_none() && edit.events.committed().is_some_and(Option::is_none) {
        // A blank commit has no typed number to report. Use the field's usual range warning.
        let env = Env::of(ui);
        let words = env.words::<TextWords>();
        let end = |n| words.range_end.fill(&[("n", env.units().number(n, 0..=0).as_str()), ("unit", "°")]);
        let message = words.range_integer.fill(&[("low", end(*range.start()).as_str()), ("high", end(*range.end()).as_str())]);
        crate::dialogs::alerts::alert(app, message);
    }
    note_commit(ui, shown.out_of_range.is_none() && edit.events.committed().is_some_and(Option::is_some));
    (key, shown.out_of_range)
}

fn commit_press_id() -> egui::Id {
    egui::Id::unique("art_history_commit_press")
}

/// Remember the press that committed a `valid` value in one of the tool's fields, for [`press_committed`].
fn note_commit(ui: &egui::Ui, valid: bool) {
    if valid && let Some(press) = ui.input(|input| input.pointer.press_start_time()) {
        ui.data_mut(|data| data.insert_temp(commit_press_id(), press));
    }
}

/// Whether the press now down committed a valid value typed in the Art History Brush's Area, Tolerance or Angle
/// field. On the pasteboard such a press only commits (#27170).
pub(crate) fn press_committed(ctx: &egui::Context) -> bool {
    let press = ctx.input(|input| input.pointer.press_start_time());
    press.is_some() && press == ctx.data(|data| data.get_temp::<f64>(commit_press_id()))
}

/// The reference's alert for an Art History Brush Area typed past 0..500 px (#12630).
pub(crate) const ART_HISTORY_AREA_ALERT: &str = "An integer between 0 pixel and 500 Pixels is required. Closest value inserted.";

/// The reference's alert for an Art History Brush Tolerance typed past 0..100 (#12630).
pub(crate) const ART_HISTORY_TOLERANCE_ALERT: &str = "An integer between 0 and 100 is required. Closest value inserted.";

/// Pattern Stamp: the pattern swatch, Aligned, Impressionist, Scale, Angle.
pub(super) fn pattern_stamp(ui: &mut egui::Ui, app: &mut PhotocraftApp) -> Option<RangeAlert> {
    // The current pattern as a swatch that opens the pattern picker, before Aligned, as in the reference (#12872).
    let id = crate::retouch_ui::pattern_stamp_pattern_id(app);
    let tip = id.as_deref().and_then(|id| app.session.patterns.items.iter().find(|p| p.id == id)).map(crate::panels::options_bar::fill::pattern_tip);
    let picked = match &id {
        Some(id) => crate::panels::preset_browser::pattern_picker_with_tip(app, ui, id, tip),
        None => {
            Text::new(tl!("No patterns")).shade(Shade::Faint).show(ui);
            None
        }
    };
    let (aligned, impressionist) = bind_tracked!(app.ui.tool_options => pattern_stamp_aligned, pattern_stamp_impressionist);
    Checkbox::new(aligned).label(tl!("Aligned")).tooltip(tl!("Use same offset for each stroke").to_owned()).show(ui);
    Checkbox::new(impressionist).label(tl!("Impressionist")).tooltip(tl!("Render the pattern as paint dabs for an impressionist effect").to_owned()).show(ui);
    Divider::vertical().show(ui);
    let scale = number(tl!("Scale"), bind_tracked!(app.ui.tool_options => pattern_stamp_scale), 1.0..=1000.0).unit("%").show(ui).out_of_range;
    let angle = number(tl!("Pattern Angle"), bind_tracked!(app.ui.tool_options => pattern_stamp_angle), -180.0..=180.0).unit("°").show(ui).out_of_range;
    // Pressure for Size closes the bar (#12878).
    brush_toggle(ui, app, BrushToggle::PressureSize);
    // A pick is the Pattern Stamp's own choice (#12868): it must not change the shared pattern that Fill and the
    // Paint Bucket paint with.
    if let Some(pattern) = picked {
        app.ui.tool_options.pattern_stamp_pattern = Some(pattern);
    }
    scale.or(angle)
}

/// The brush toggles the Pattern Stamp's bar carries (#12878): each edits the tool's own brush.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BrushToggle {
    /// Always use pressure for opacity.
    PressureOpacity,
    /// Airbrush-style build-up.
    Airbrush,
    /// Always use pressure for size.
    PressureSize,
}

/// One icon toggle over the tool's brush, a flip being one history step.
pub(crate) fn brush_toggle(ui: &mut egui::Ui, app: &mut PhotocraftApp, which: BrushToggle) {
    let brush = (*app.session.tools.brush).clone();
    let (label, icon, tip, now) = match which {
        BrushToggle::PressureOpacity => (
            tl!("Always use pressure for opacity"),
            "target",
            tl!("Always use Pressure for Opacity. When off, Brush Preset controls pressure"),
            brush.pressure_opacity,
        ),
        BrushToggle::Airbrush => (tl!("Enable airbrush-style build-up effects"), "sparkles", tl!("Enable airbrush-style build-up effects"), brush.build_up),
        BrushToggle::PressureSize => {
            (tl!("Always use pressure for size"), "target", tl!("Always use Pressure for Size. When off, Brush Preset controls pressure"), brush.pressure_size)
        }
    };
    let shown = ToggleButton::new(label, Bind::given(now)).icon(IconId::new(icon)).icon_only().tooltip(tip.to_owned()).show(ui);
    if let Some(on) = shown.value().copied() {
        let mut after = brush.clone();
        match which {
            BrushToggle::PressureOpacity => after.pressure_opacity = on,
            BrushToggle::Airbrush => after.build_up = on,
            BrushToggle::PressureSize => after.pressure_size = on,
        }
        let key = shown.events.iter().find_map(|e| crate::history_keys::coalesce("brush", e));
        crate::brush_panel::commit_keyed(app, &brush, &after, key);
    }
}

/// The brush tip's Angle field (whole degrees, -180 to 180) over the tool's own brush; a scrub is one history step.
pub(crate) fn brush_angle(ui: &mut egui::Ui, app: &mut PhotocraftApp) {
    let before = (*app.session.tools.brush).clone();
    let mut angle = before.angle;
    let out = number(tl!("Angle"), Bind::bound(&mut angle), -180.0..=180.0)
        .whole()
        .unit("°")
        .icon(IconSpec::svg(IconId::new("rotate_cw")))
        .tooltip(tl!("Set the brush angle"))
        .show(ui);
    let key = out.events.iter().find_map(|e| crate::history_keys::coalesce("brush", e));
    let mut after = before.clone();
    after.angle = angle;
    crate::brush_panel::commit_keyed(app, &before, &after, key);
}

/// Red Eye: Pupil Size and Darken Amount, whole percents 1..100 with a popup slider each. A value
/// typed past the range becomes the closest one with the reference's own alert (#12570), so the
/// bar's generic alert is not returned.
pub(super) fn red_eye(ui: &mut egui::Ui, app: &mut PhotocraftApp) -> Option<RangeAlert> {
    let pupil = number(tl!("Pupil Size:"), bind_tracked!(app.ui.tool_options => red_eye_pupil_size), 1.0..=100.0)
        .whole()
        .unit("%")
        .popup_slider()
        .show(ui)
        .out_of_range;
    let darken =
        number(tl!("Darken Amount:"), bind_tracked!(app.ui.tool_options => red_eye_darken), 1.0..=100.0).whole().unit("%").popup_slider().show(ui).out_of_range;
    if pupil.is_some() || darken.is_some() {
        let _ = crate::dialogs::alerts::alert(app, tl!(RED_EYE_RANGE_ALERT));
    }
    None
}

/// The reference's alert for a Red Eye Pupil Size or Darken Amount typed past 1..100 (#12570).
/// The framework's own whole-percent alert writes "1 %"; the reference has no space.
pub(crate) const RED_EYE_RANGE_ALERT: &str = "An integer between 1% and 100% is required. Closest value inserted.";
