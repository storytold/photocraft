//! The Gradient tool's options-bar cells: Mode (live Gradient or Classic gradient), the gradient swatch and the arrow
//! that opens the gradient presets, the style, then Mode and Opacity when painting a layer mask or using Classic
//! gradient, followed by Reverse and Dither.

use craft::behavior::{IconId, NumberCodec};
use craft::color_ui::ui::gradient::GradientStops;
use craft::draw::ui::gradient::{GradientFillWords, GradientStyle, GradientSwatch};
use craft::ui::buttons::IconButton;
use craft::ui::choice::{Checkbox, Segmented};
use craft::ui::contract::{Bind, Entry, LabelKind, Props as _, Show as _, ShowContainer as _, SideLabel};
use craft::ui::display::Divider;
use craft::ui::form::Field;
use craft::ui::patterns::blend_keys::{BlendKeyEntry, blend_entries};
use craft::ui::pickers::Select;
use craft::ui::runtime::access::PopupKind;
use craft::ui::runtime::env::{Env, Label};
use craft::ui::text::NumberField;
use photocraft_doc::BlendMode;
use photocraft_engine::channel_cmds::ChannelTarget;
use photocraft_engine::presets::PresetsExt;

use super::{fill_layer_active, options_changed, stops};
use crate::state::Tool;
use crate::{PhotocraftApp, panel_docking};

/// The modes a layer mask has no use for: they need colour (#18634). The reference greys them, with Behind, while a
/// layer mask is the target.
const COLOUR_MODES: [BlendMode; 6] =
    [BlendMode::DarkerColor, BlendMode::LighterColor, BlendMode::Hue, BlendMode::Saturation, BlendMode::Color, BlendMode::Luminosity];

/// The modes the Classic gradient lists, with a rule above each group: `None` is Behind, third
/// after Normal and Dissolve, and greyed where `behind_enabled` is false (the Background, as the
/// Paint Bucket's). The list has no Clear (#12011). With `on_mask` (a layer mask targeted) the
/// [`COLOUR_MODES`] are greyed too.
fn blend_modes(behind_enabled: bool, on_mask: bool) -> Vec<Entry<Option<BlendMode>>> {
    static CACHE: crate::i18n::LangCache<(bool, bool), Vec<Entry<Option<BlendMode>>>> = crate::i18n::LangCache::new();
    CACHE.get_or_build((behind_enabled, on_mask), || {
        let mut keys: Vec<BlendKeyEntry<Option<BlendMode>>> = crate::blend_keys::tool_modes(Tool::Gradient)
            .unwrap_or_default()
            .into_iter()
            .flatten()
            .map(|mode| crate::panels::blend_entry(Some(mode), mode))
            .collect();
        let at = keys.iter().position(|k| k.key == Some(BlendMode::Dissolve)).map_or(keys.len(), |i| i + 1);
        keys.insert(at, BlendKeyEntry::behind(None));
        blend_entries(&keys, |entry| Label::from(tl!(entry.key.map_or("Behind", BlendMode::label)).to_string()))
            .into_iter()
            .map(|entry| match entry.value().copied() {
                Some(None) => entry.enabled(behind_enabled),
                Some(Some(mode)) if on_mask && COLOUR_MODES.contains(&mode) => entry.enabled(false),
                _ => entry,
            })
            .collect()
    })
}

/// The Classic gradient's Mode list for the current target.
pub(crate) fn mode_entries(app: &PhotocraftApp) -> Vec<Entry<Option<BlendMode>>> {
    // Behind paints under a layer's pixels: greyed on a mask, a channel or Quick Mask, as the engine refuses it there.
    let target = crate::canvas::paint_target(app);
    let pixels = target == serde_json::json!("pixels");
    blend_modes(pixels && crate::brush_mode_menu::enabled(app, crate::brush_mode_menu::Item::Behind), target == serde_json::json!("mask"))
}

/// `add` captioned `label` as a field of the bar.
fn labelled(ui: &mut egui::Ui, label: &str, mut add: impl FnMut(&mut egui::Ui)) {
    Field::new(label.to_owned()).show(ui, |ui, _| add(ui));
}

/// The Gradient options cells over the tool options. Every change that also edits a selected gradient fill layer
/// (style, Reverse, Dither) goes through [`options_changed`], once, after the cells.
pub(crate) fn bar(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let before = app.ui.tool_options.clone();
    // A selected gradient fill layer is edited live whatever the stored choice: the Mode cell reads Gradient and is greyed.
    let locked_live = fill_layer_active(app);
    let (fg, bg) = (app.session.tools.foreground, app.session.tools.background);
    let tool_stops = stops::of_preset(&app.session.presets().gradient, fg, bg);
    let sample = stops::sampler(fg, bg);
    let words = Env::of(ui).words::<GradientFillWords>();
    let styles: Vec<Entry<GradientStyle>> = GradientStyle::ALL.iter().map(|style| Entry::new(*style, style.label(&words)).icon(style.icon())).collect();
    let modes = [Entry::new(false, tl!("Gradient").to_owned()), Entry::new(true, tl!("Classic gradient").to_owned())];
    let target = crate::canvas::paint_target(app);
    let pixels = target.as_str() == Some("pixels");
    // A hidden Gradient Fill still has a targetable mask, but keeps its Gradient-mode layout.
    let mask_controls = target.as_str() == Some("mask")
        && app.session.active().is_some_and(|st| {
            !matches!(st.channel_view.target, ChannelTarget::VectorMask)
                && st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(|layer| super::fill_of(layer).is_none())
        });
    let blends = mode_entries(app);
    let open_editor;
    let presets;
    {
        let mut classic = app.ui.tool_options.gradient_classic && !locked_live;
        Field::new(tl!("Gradient mode").to_owned()).side(SideLabel::new().kind(LabelKind::Hidden)).show(ui, |ui, _| {
            Select::new(tl!("Gradient mode").to_owned(), Bind::bound(&mut classic), &modes).enabled(!locked_live).show(ui);
        });
        if !locked_live && classic != app.ui.tool_options.gradient_classic {
            app.ui.tool_options.gradient_classic = classic;
        }
        let opacity = if classic { app.ui.tool_options.fill_opacity.clamp(0.0, 100.0) / 100.0 } else { 1.0 };
        let sampler = move |stops: &GradientStops, at| {
            let color = sample(stops, at);
            color.with_alpha(color.a * opacity)
        };
        let swatch = GradientSwatch::new(tl!("Gradient picker").to_string(), &tool_stops).sampler(&sampler).show(ui);
        open_editor = swatch.clicked;
        presets = preset_arrow(ui, swatch.response.rect);
        Divider::vertical().show(ui);
        let style = stops::style_named(&app.ui.tool_options.gradient_style);
        if let Some(next) = Segmented::new(Label::from(tl!("Gradient style").to_string()), Bind::given(style), &styles).show(ui).value().copied() {
            app.ui.tool_options.gradient_style = stops::style_name(next).to_owned();
        }
        if classic || mask_controls {
            let fill_opacity = app.ui.tool_options.fill_opacity;
            {
                let o = &app.ui.tool_options;
                let shown = if o.gradient_behind && pixels { None } else { Some(o.gradient_blend_mode) };
                let mut mode = shown;
                labelled(ui, tl!("Mode"), |ui| {
                    Select::new(tl!("Blend Mode").to_owned(), Bind::bound(&mut mode), &blends).show(ui);
                });
                if mode != shown {
                    let o = &mut app.ui.tool_options;
                    o.gradient_behind = mode.is_none();
                    // Behind names no blend: the stored mode reads Normal while it is chosen, as the Paint Bucket's.
                    o.gradient_blend_mode = mode.unwrap_or(BlendMode::Normal);
                }
            }
            labelled(ui, tl!("Opacity"), |ui| {
                let reader = Env::of(ui).units().reader(None);
                // The codec displays existing fractional values; the field rounds typed commits.
                let codec = NumberCodec::new(reader, 3).filtered_decimal();
                // The overlay layer takes Escape and a press outside out of the input, so a close with no Enter, no pointer
                // release and no press outside the popup is the Escape (the press is read from the pointer's own record,
                // not egui's).
                // The value to restore is the one shown while no keys popup was open: the value at the moment it opened (#18643).
                let escape_key = ui.make_persistent_id("classic_gradient_opacity_escape");
                let keys_filter = craft::ui::runtime::overlay::OpenFilter::Keys;
                let enter = ui.input(|i| i.raw.events.iter().any(|e| matches!(e, egui::Event::Key { key: egui::Key::Enter, pressed: true, .. })));
                let mut held = ui.data(|d| d.get_temp::<OpacityBeforePopup>(escape_key)).unwrap_or_default();
                if !craft::ui::runtime::overlay::any_open(ui.ctx(), keys_filter) && !held.ours {
                    held.at_open = fill_opacity;
                }
                let shown = NumberField::new(tl!("Opacity").to_owned(), Bind::given(Some(f64::from(fill_opacity))))
                    .range(1.0..=100.0)
                    .commit_decimals(0)
                    .unit("%")
                    .scrub_by_label()
                    .popup_slider(1.0..=100.0)
                    .codec(codec)
                    .show(ui);
                let open_after = craft::ui::runtime::overlay::any_open(ui.ctx(), keys_filter);
                // A drag from the arrow closes the popup with its release, which is not an Escape.
                let released = ui.input(|i| i.pointer.primary_released());
                if let Some(next) = shown.value().copied().flatten() {
                    app.ui.tool_options.fill_opacity = next as f32;
                }
                if open_after && !held.was_open {
                    held.ours = true;
                    held.popup = craft::ui::runtime::overlay::top(ui.ctx());
                    held.clicked_away = false;
                }
                // A press outside the popup closes it a pass later, with the press already out of egui's input.
                if held.ours && open_after && pressed_outside(ui.ctx(), held.popup) {
                    held.clicked_away = true;
                }
                // An edit after Enter is a new one: Escape restores the value at popup open again.
                if held.ours && !enter && shown.value().copied().flatten().is_some() {
                    held.accepted = false;
                }
                // Enter accepts the slider value. The popup may close a pass after the key that asked for it.
                held.accepted |= held.ours && enter;
                if held.ours && !open_after {
                    // A click away, Enter or the release of a drag keeps the slider value; only Escape restores. The popup
                    // may close a pass after the release.
                    if !held.clicked_away && !held.accepted && !released && !held.released {
                        app.ui.tool_options.fill_opacity = held.at_open;
                    }
                    held.ours = false;
                    held.accepted = false;
                    held.clicked_away = false;
                }
                held.was_open = open_after;
                held.released = released;
                ui.data_mut(|d| d.insert_temp(escape_key, held));
            });
        }
        if let Some(on) = Checkbox::new(Bind::given(app.ui.tool_options.gradient_reverse)).label(tl!("Reverse").to_owned()).show(ui).value().copied() {
            app.ui.tool_options.gradient_reverse = on;
        }
        if let Some(on) = Checkbox::new(Bind::given(app.ui.tool_options.gradient_dither)).label(tl!("Dither").to_owned()).show(ui).value().copied() {
            app.ui.tool_options.gradient_dither = on;
        }
    }
    if open_editor {
        let _ = panel_docking::show_panel(app, "gradientEditor", None);
    }
    if let Some(at) = presets {
        preset_picker(app, ui, at);
    }
    if before.fill_opacity != app.ui.tool_options.fill_opacity {
        // The swatch painted before the Opacity field accepted the edit.
        craft::ui::runtime::frame::request_repaint(ui.ctx());
    }
    options_changed(app, &before);
}

/// The classic gradient Opacity popup slider's Escape restore state (#18643).
#[derive(Clone, Copy, Debug, Default)]
struct OpacityBeforePopup {
    /// The primary button was released on the last pass.
    released: bool,
    /// Opacity as of the last pass with no keys popup open: the value when the popup opened.
    at_open: f32,
    /// The open keys popup is this field's slider.
    ours: bool,
    /// Enter was pressed while the popup was open.
    accepted: bool,
    /// A keys popup was open at the end of the last pass.
    was_open: bool,
    /// The slider popup's layer, to find where a press landed against it.
    popup: Option<egui::Id>,
    /// A primary press landed outside the popup while it was open.
    clicked_away: bool,
}

/// Whether this pass brought a primary press outside the layer `popup`.
fn pressed_outside(ctx: &egui::Context, popup: Option<egui::Id>) -> bool {
    let Some(rect) = popup.and_then(|id| craft::ui::runtime::overlay::entry(ctx, id)).map(|entry| entry.rect) else { return false };
    craft::ui::runtime::pointer::press_state(ctx)
        .press
        .is_some_and(|press| press.button == craft::behavior::PointerButton::Primary && !rect.contains(press.origin))
}

#[cfg(test)]
#[path = "../../gradient_opacity_slider_popup_tests.rs"]
mod gradient_opacity_slider_popup_tests;
#[cfg(test)]
#[path = "../../gradient_preview_swatch_opacity_tests.rs"]
mod gradient_preview_swatch_opacity_tests;

/// The gradient preset picker's open state between passes, kept in egui's memory: it is the bar's popup, not a setting.
#[derive(Clone, Copy, Default)]
struct PresetPopup {
    /// The picker is open.
    open: bool,
    /// The start time of the press on the arrow that closed the open picker: the click it ends in must not open it again.
    closed_by_press: Option<f64>,
}

fn preset_popup_id() -> egui::Id {
    egui::Id::unique("gradient-tool-preset-picker")
}

fn keep_popup(ui: &egui::Ui, popup: PresetPopup) {
    ui.data_mut(|data| data.insert_temp(preset_popup_id(), popup));
}

/// The arrow right of the gradient swatch (`swatch`, its rect): a click, Enter or Space opens the gradient preset
/// picker below the swatch, and closes it again. Returns where the picker hangs while it is open.
fn preset_arrow(ui: &mut egui::Ui, swatch: egui::Rect) -> Option<egui::Pos2> {
    let mut popup = ui.data(|data| data.get_temp::<PresetPopup>(preset_popup_id())).unwrap_or_default();
    let label = tl!("Gradient presets").to_string();
    let arrow = IconButton::new(IconId::new("chevron_down")).label(label.clone()).tooltip(label).popup(PopupKind::Listbox).expanded(popup.open).show(ui);
    // The picker would read a press on the arrow as a press outside and close, and the click would open it again:
    // the press closes it here, and its click is swallowed. Another press forgets it (a press dragged off the arrow
    // ends in no click); the same press seen again, in a frame egui lays out twice, keeps it.
    let (pressed, press_time) = ui.input(|input| (input.pointer.primary_pressed(), input.pointer.press_start_time()));
    if pressed {
        if popup.open && arrow.response.contains_pointer() {
            popup.open = false;
            popup.closed_by_press = press_time;
        } else if popup.closed_by_press != press_time {
            popup.closed_by_press = None;
        }
    }
    if arrow.clicked() && popup.closed_by_press.take().is_none() {
        popup.open = !popup.open;
    }
    keep_popup(ui, popup);
    popup.open.then(|| swatch.left_bottom())
}

/// Shows the open gradient preset picker at `at`; a close (a pick that closes, Escape, a press outside) closes the
/// arrow's popup too.
fn preset_picker(app: &mut PhotocraftApp, ui: &mut egui::Ui, at: egui::Pos2) {
    let mut open = true;
    crate::panels::preset_browser::gradient_picker_at(app, ui, at, &mut open);
    if !open && let Some(popup) = ui.data(|data| data.get_temp::<PresetPopup>(preset_popup_id())) {
        keep_popup(ui, PresetPopup { open: false, ..popup });
    }
}

#[cfg(test)]
#[path = "../../gradient_opacity_whole_numbers_tests.rs"]
mod gradient_opacity_whole_numbers_tests;

#[cfg(test)]
#[path = "../../gradient_mask_target_greyed_modes_tests.rs"]
mod gradient_mask_target_greyed_modes_tests;

#[cfg(test)]
#[path = "../gradient_bar_mask_target_tests.rs"]
mod gradient_bar_mask_target_tests;

#[cfg(test)]
#[path = "../../gradient_opacity_text_filter_tests.rs"]
mod gradient_opacity_text_filter_tests;
