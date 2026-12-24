//! Grain's live numeric fields and their shared slider and label gestures.

use std::ops::RangeInclusive;

use craft::behavior::nav::{StepResult, ValueAxes, ValueSteps};
use craft::behavior::{Codec, EditEvent, EditEvents, Input, NavMove, NotAValue, PartKey, Reader, Sense, ValueDrag, wheel_step};
use craft::ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, FieldLayout, Focus as _, MeasureCx, Numeric, OverlayUi, Overlays as _, PartsCx,
    Pointer as _, Props as _, Role, Scrub, Show as _, ShowContainer as _, SideLabel, TooltipSpec, Trigger,
};
use craft::ui::form::{Field, FieldGroup};
use craft::ui::menu::{EditMenu, Menu};
use craft::ui::primitives::{TextKey, TextOptions, TextRun};
use craft::ui::runtime::env::{Label, UnitKind};
use craft::ui::runtime::focus::{self, FocusTarget, KeyUse};
use craft::ui::style::StyleCx;
use craft::ui::text::FieldStyle;
use craft::ui::value_drag::Slider;
use egui::{Rect, Ui, Vec2};

use super::values::GRAIN_KEYS;

const RANGE: RangeInclusive<f64> = 0.0..=100.0;
const TEXT: TextKey<f64> = TextKey::new(PartKey::new("value"));

fn whole(value: f64) -> f64 {
    value.round().clamp(*RANGE.start(), *RANGE.end()).abs()
}

#[derive(Clone)]
pub(super) struct GrainCodec(pub(super) Reader);

impl Codec for GrainCodec {
    type Value = f64;

    fn format(&self, value: &f64) -> String {
        let value = whole(*value);
        if value > 0.0 { format!("{value:+.0}") } else { "0".to_owned() }
    }

    fn parse(&self, text: &str, _: &f64) -> Result<f64, NotAValue> {
        // The locale reader handles percentages and the usual number syntax. Scientific notation also accepts the
        // locale's decimal separator. No start operand means a leading + is an absolute sign.
        let text = text.trim();
        let value = self.0.read(text, None).or_else(|_| {
            let mantissa_and_exponent = text.strip_suffix('%').unwrap_or(text).trim_end();
            mantissa_and_exponent.replace(self.0.decimal_separator(), ".").parse::<f64>().map_err(|_| NotAValue)
        })?;
        value.is_finite().then(|| whole(value)).ok_or(NotAValue)
    }
}

#[derive(Component, craft::ui::contract::Props)]
#[component(overlay)]
struct GrainNumber<'a> {
    #[common]
    common: Common,
    value: Bind<'a, f64>,
}

impl Component for GrainNumber<'_> {
    const ROLE: Role = Role::SPIN_BUTTON;
    const INPUT: Input = Input::Text;
    const KEYS: KeyUse = KeyUse::of(Input::Text).with_moves();
    type Style = FieldStyle;
    type Output = EditResponse<f64>;

    fn style(cx: &StyleCx<'_>, _: GrainNumberStyleKey) -> FieldStyle {
        FieldStyle::at(cx).sized_by_content()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        cx.field_text(&TextRun::new("+100"))
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::DRAG | Sense::FOCUS | Sense::TAKE_FOCUS | Sense::WHEEL_Y
    }

    fn bind(&mut self) -> Option<BindMut<'_, f64>> {
        Some(self.value.reborrow())
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let codec = GrainCodec(cx.env.units().reader(Some(UnitKind::Percent)));
        let options = TextOptions { live: true, centred: true, steps_value: true, select_on_focus: true, limit: Some(128), ..TextOptions::default() };
        cx.text(TEXT, cx.content_rect, &codec, &cx.value().copied().unwrap_or_default(), &options);
    }

    fn scrub(&self) -> Option<Scrub<f64>> {
        let travel = ValueDrag::relative(1.0, RANGE).coarse(10.0).fine(0.1).hold_pointer(true);
        Some(Scrub::new(travel, |value| *value, whole).by_label().on_field())
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        while let Some((movement, modifiers)) = cx.intents().take_move() {
            let direction = match movement {
                NavMove::Up | NavMove::Forward => 1.0,
                NavMove::Down | NavMove::Back => -1.0,
                _ => continue,
            };
            let step = if modifiers.extend { 10.0 } else { 1.0 };
            cx.set(whole(cx.value().copied().unwrap_or_default() + direction * step));
        }
        if let Some(value) = cx.intents().take_set_value().filter(|value| value.is_finite()) {
            cx.set(whole(value));
        }
        if let Some(wheel) = cx.take_value_wheel() {
            let from = cx.value().copied().unwrap_or_default();
            let steps = ValueSteps::new(from, *RANGE.start(), *RANGE.end(), 1.0, 10.0).fine(1.0);
            let next = match wheel_step(&steps, ValueAxes::Both, &wheel, cx.env.direction().is_rtl()) {
                StepResult::Set(value) if whole(value) != from => Some(whole(value)),
                _ => None,
            };
            cx.wheel_run(wheel.phase, next);
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        access.numeric(Numeric::new(cx.value().copied().unwrap_or_default(), RANGE).step(1.0));
    }

    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        let popup = cx.popup(craft::ui::contract::EDIT_MENU);
        if cx.context_requested() && !popup.is_open(cx) {
            popup.open(cx);
        }
        let layer = craft::ui::menu::layer(false).opened_by(&cx.response, Trigger::Context);
        ui.show(popup, layer, |ui, _| Menu::inline(tl!("Edit")).show(ui, |ui, _| EditMenu.show(ui)));
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<f64> {
        cx.edit_response()
    }
}

fn lift_row(values: &mut [f64], index: usize, row: EditEvents<f64>, events: &mut EditEvents<Vec<f64>>) {
    let commits = |event: &EditEvent<f64>| matches!(event, EditEvent::Commit { .. } | EditEvent::Set { .. });
    let last_commit = row.iter().rposition(commits);
    for (position, event) in row.into_iter().enumerate() {
        let commit = commits(&event);
        // A step can apply the text draft and then nudge it in the same pass. Send the final value once so the
        // Properties host compares it with the committed layer, even if the nudge returns to that same value.
        if commit && Some(position) != last_commit {
            continue;
        }
        let lifted = event.map(|value| {
            let mut next = values.to_vec();
            next[index] = if commit { whole(value) } else { value };
            next
        });
        if let Some(next) = lifted.landed() {
            values.copy_from_slice(next);
        }
        events.push(lifted);
    }
}

pub(super) fn show(ui: &mut Ui, values: &mut [f64]) -> EditEvents<Vec<f64>> {
    let (amount, size, roughness) = photocraft_doc::adjust::GRAIN_DEFAULTS;
    let rows = [(tl!("Amount"), f64::from(amount)), (tl!("Size"), f64::from(size)), (tl!("Roughness"), f64::from(roughness))];
    let tooltip = TooltipSpec::new(tl!("Minimum: 0, Maximum: 100"));
    let mut events = EditEvents::new();
    FieldGroup::new(tl!("Grain")).show(ui, |ui, _| {
        let mut fields = [None; 3];
        let mut next_field = None;
        for (index, ((label, default), key)) in rows.into_iter().zip(GRAIN_KEYS).enumerate() {
            let Some(&value) = values.get(index) else { break };
            let enabled = index == 0 || values[0] > 0.0;
            let label = Label::from(label);
            let field =
                Field::new(label.clone()).id_salt(key).enabled(enabled).side(SideLabel::new().layout(FieldLayout::Line).scrub(true)).show(ui, |ui, _| {
                    GrainNumber { common: Common::new(), value: Bind::given(value).reset(default) }
                        .label(label.clone())
                        .enabled(enabled)
                        .tooltip(tooltip.clone())
                        .show(ui)
                });
            if enabled && let Some(field) = field.inner {
                fields[index] = Some(field.response.id);
                // Tab while entering a new value advances through the numeric fields. With
                // no change, leave Tab to the normal focus order including sliders and the next group.
                if field.left_by_tab == Some(true)
                    && let Some(EditEvent::Commit { before, after, .. } | EditEvent::Set { before, after, .. }) = field.events.ended()
                    && *before != craft::behavior::Mixed::Same(*after)
                {
                    next_field = Some((index + 1) % fields.len());
                }
                lift_row(values, index, field.events, &mut events);
            }
            let slider = Slider::new(Bind::given(values[index]).reset(default), RANGE)
                .id_salt((key, "slider"))
                .label(label)
                .step(1.0)
                .pointer_model_step(1.0)
                .enabled(enabled)
                .tooltip(tooltip.clone())
                .show(ui);
            if enabled {
                lift_row(values, index, slider.events, &mut events);
            }
        }
        if let Some(id) = next_field.and_then(|index| fields[index]) {
            focus::request(ui.ctx(), FocusTarget::Id(id));
            ui.ctx().request_repaint();
        }
    });
    events
}
