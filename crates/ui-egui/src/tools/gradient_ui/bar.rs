//! The Gradient tool's options-bar cells: Mode (live Gradient or Classic gradient), the gradient swatch and the arrow
//! that opens the gradient presets, the style, then Mode and Opacity when painting a layer mask or using Classic
//! gradient, followed by Reverse and Dither.

use craft::behavior::{CancelReason, EditEvent, IconId, Mixed, NumberCodec};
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
use craft::ui::text::{NumberField, PopupSliderEscape};
use photocraft_doc::BlendMode;
use photocraft_engine::channel_cmds::ChannelTarget;
use photocraft_engine::presets::PresetsExt;

use super::{fill_layer_active, stops};
use crate::PhotocraftApp;
use crate::state::Tool;

/// The modes a layer mask has no use for: they need colour (#18634). The reference greys them, with Behind, while a
/// layer mask is the target.
const COLOUR_MODES: [BlendMode; 6] =
    [BlendMode::DarkerColor, BlendMode::LighterColor, BlendMode::Hue, BlendMode::Saturation, BlendMode::Color, BlendMode::Luminosity];

/// The modes the Classic gradient lists, with a rule above each group: `None` is Behind, third
/// after Normal and Dissolve, and greyed where `behind_enabled` is false (the Background, as the
/// Paint Bucket's). The list has no Clear (#12011). With `on_mask` (a layer mask targeted) the
/// [`COLOUR_MODES`] are greyed too, and so are the `document` modes the active document can't use (#17543). In an
/// Indexed Color document (#17537) Normal reads Threshold, and only Threshold and Dissolve stay enabled (Behind and
/// the rest are greyed).
fn blend_modes(behind_enabled: bool, on_mask: bool, indexed: bool, document: &'static [BlendMode]) -> Vec<Entry<Option<BlendMode>>> {
    type Key = (bool, bool, bool, &'static [BlendMode]);
    static CACHE: crate::i18n::LangCache<Key, Vec<Entry<Option<BlendMode>>>> = crate::i18n::LangCache::new();
    CACHE.get_or_build((behind_enabled, on_mask, indexed, document), || {
        let mut keys: Vec<BlendKeyEntry<Option<BlendMode>>> = crate::blend_keys::tool_modes(Tool::Gradient)
            .unwrap_or_default()
            .into_iter()
            .flatten()
            .map(|mode| crate::panels::blend_entry(Some(mode), mode))
            .collect();
        let at = keys.iter().position(|k| k.key == Some(BlendMode::Dissolve)).map_or(keys.len(), |i| i + 1);
        keys.insert(at, crate::panels::painting_mode_entry(None, true));
        blend_entries(&keys, |entry| {
            let label = match entry.key {
                Some(BlendMode::Normal) if indexed => "Threshold",
                Some(mode) => BlendMode::label(mode),
                None => "Behind",
            };
            Label::from(tl!(label).to_string())
        })
        .into_iter()
        .map(|entry| match entry.value().copied() {
            Some(None) => entry.enabled(behind_enabled && !indexed),
            Some(Some(mode)) if indexed => entry.enabled(!greyed(mode, on_mask, indexed, document)),
            Some(Some(mode)) if greyed(mode, on_mask, indexed, document) => entry.enabled(false),
            _ => entry,
        })
        .collect()
    })
}

/// Whether the Mode list greys `mode`: in Indexed Color all but Threshold (Normal) and Dissolve, else the colour modes on
/// a layer mask and the `document` modes.
fn greyed(mode: BlendMode, on_mask: bool, indexed: bool, document: &[BlendMode]) -> bool {
    if indexed {
        return !matches!(mode, BlendMode::Normal | BlendMode::Dissolve);
    }
    (on_mask && COLOUR_MODES.contains(&mode)) || document.contains(&mode)
}

/// Whether the Mode list greys `mode` for the document and the target: the current one, or the one a request leaves
/// that also sets the Layers panel's mask target to `mask_target`, or targets the smart object's filter mask
/// (`filter_mask`), which takes the target off a layer mask. `ui.set` refuses it, as the list does (#26504).
pub(crate) fn mode_greyed(app: &PhotocraftApp, mode: BlendMode, mask_target: Option<bool>, filter_mask: bool, layer: Option<photocraft_doc::LayerId>) -> bool {
    let target = if filter_mask {
        serde_json::json!("filterMask")
    } else {
        mask_target.map_or_else(|| crate::canvas::paint_target(app), |m| crate::canvas::paint_target_with_mask_target(app, m, layer))
    };
    greyed(
        mode,
        target.as_str() == Some("mask"),
        app.session.active().is_some_and(|st| st.doc.mode == photocraft_doc::ColorMode::Indexed),
        document_greyed(app),
    )
}

/// Whether Behind can paint here: it paints under a layer's pixels, so it is greyed on a mask, channel, Quick Mask,
/// Background, Lock All / locked transparent or image pixels, and a solid colour fill (#18633).
fn behind_ok(app: &PhotocraftApp) -> bool {
    crate::canvas::paint_target(app) == serde_json::json!("pixels")
        && crate::brush_mode_menu::enabled(app, crate::brush_mode_menu::Item::Behind)
        && crate::brush_mode_menu::gradient_behind_enabled(app)
}

/// The Classic gradient's Mode list for the current target.
pub(crate) fn mode_entries(app: &PhotocraftApp) -> Vec<Entry<Option<BlendMode>>> {
    blend_modes(
        behind_ok(app),
        crate::canvas::paint_target(app) == serde_json::json!("mask"),
        app.session.active().is_some_and(|st| st.doc.mode == photocraft_doc::ColorMode::Indexed),
        document_greyed(app),
    )
}

/// The modes the active document's colour mode and depth can't use: greyed in the Classic Mode list (#17543).
fn document_greyed(app: &PhotocraftApp) -> &'static [BlendMode] {
    app.session.active().map_or(&[], |st| photocraft_engine::new_layer::greyed_modes(&st.doc))
}

/// Making a document active whose Mode list greys the tool's mode sets the mode to Normal, and it stays Normal when a
/// document that allows the old one is active again; a mode the document allows is kept (#17543).
pub(crate) fn reset_greyed_mode(app: &mut PhotocraftApp) {
    if document_greyed(app).contains(&app.ui.tool_options.gradient_blend_mode) {
        app.ui.tool_options.gradient_blend_mode = BlendMode::Normal;
    }
}

/// `add` captioned `label` as a field of the bar.
fn labelled(ui: &mut egui::Ui, label: &str, mut add: impl FnMut(&mut egui::Ui)) {
    Field::new(label.to_owned()).show(ui, |ui, _| add(ui));
}

/// The Gradient options cells over the tool options. Type, Reverse, Dither and Method set up the next gradient
/// and never edit the active layer (#32948).
pub(crate) fn bar(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let opacity_before = app.ui.tool_options.fill_opacity;
    // A drag redraws a selected gradient fill layer whatever the stored choice: the Mode cell reads Gradient and is greyed.
    let locked_live = fill_layer_active(app);
    // Any selected gradient fill layer, also a hidden or locked one, which the tool does not edit live.
    let fill_selected = app.session.active().is_some_and(|st| st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(|l| super::fill_of(l).is_some()));
    let (fg, bg) = (app.session.tools.foreground, app.session.tools.background);
    let tool_stops = stops::of_preset(&app.session.presets().gradient, fg, bg);
    let sample = stops::sampler(fg, bg);
    let words = Env::of(ui).words::<GradientFillWords>();
    let styles: Vec<Entry<GradientStyle>> = GradientStyle::ALL.iter().map(|style| Entry::new(*style, style.label(&words)).icon(style.icon())).collect();
    let modes = [Entry::new(false, tl!("Gradient").to_owned()), Entry::new(true, tl!("Classic gradient").to_owned())];
    let target = crate::canvas::paint_target(app);
    let behind_ok = behind_ok(app);
    // A hidden Gradient Fill still has a targetable mask, but keeps its Gradient-mode layout.
    let mask_controls = target.as_str() == Some("mask")
        && app.session.active().is_some_and(|st| {
            !matches!(st.channel_view.target, ChannelTarget::VectorMask)
                && st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(|layer| super::fill_of(layer).is_none())
        });
    let blends = mode_entries(app);
    let methods: Vec<Entry<String>> =
        [("perceptual", "Perceptual"), ("linear", "Linear"), ("classic", "Classic"), ("smooth", "Smooth"), ("stripes", "Stripes")]
            .iter()
            .map(|(id, label)| Entry::new((*id).to_owned(), tl!(label).to_owned()))
            .collect();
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
        app.gradient.picker_focused = swatch.response.has_focus();
        if app.gradient.refocus_picker && super::editor::open_dialog(app).is_none() {
            app.gradient.refocus_picker = false;
            if ui.ctx().cumulative_pass_nr() <= app.gradient.refocus_until {
                ui.memory_mut(|memory| memory.request_focus(swatch.response.id));
            }
        }
        // In Gradient mode the preview toggles the presets as the arrow does. With a modifier held or in Classic gradient
        // it opens the Gradient Editor dialog; with a gradient fill layer selected, the Properties panel with that
        // layer's rows (#28938, #28934).
        let picks = !classic && !fill_selected && ui.input(|input| input.modifiers.is_none());
        open_editor = swatch.clicked && !picks;
        let over = picks && swatch.response.contains_pointer();
        presets = preset_arrow(ui, swatch.response.rect, over, picks && swatch.clicked);
        Divider::vertical().show(ui);
        let style = stops::style_named(&app.ui.tool_options.gradient_style);
        if let Some(next) = Segmented::new(Label::from(tl!("Gradient style").to_string()), Bind::given(style), &styles).show(ui).value().copied() {
            app.ui.tool_options.gradient_style = stops::style_name(next).to_owned();
        }
        if classic || mask_controls {
            let fill_opacity = app.ui.tool_options.fill_opacity;
            {
                let bitmap = classic
                    && crate::brush_refusal::pixels_target(&target)
                    && app.session.active().is_some_and(|st| st.doc.mode == photocraft_doc::ColorMode::Bitmap);
                let o = &app.ui.tool_options;
                // #17540: in a Bitmap document the Mode field reads Threshold without altering the stored mode or the
                // list. Pass Through is never a gradient entry, so the field shows its unlisted label.
                let shown = if bitmap {
                    Some(BlendMode::PassThrough)
                } else if o.gradient_behind && behind_ok {
                    None
                } else {
                    Some(o.gradient_blend_mode)
                };
                let mut mode = shown;
                labelled(ui, tl!("Mode"), |ui| {
                    let select = Select::new(tl!("Blend Mode").to_owned(), Bind::bound(&mut mode), &blends);
                    let select = if bitmap { select.unlisted_label(Label::from(tl!("Threshold").to_string())) } else { select };
                    select.show(ui);
                });
                if !bitmap && mode != shown {
                    let o = &mut app.ui.tool_options;
                    o.gradient_behind = mode.is_none();
                    // Behind names no blend: the stored mode reads Normal while it is chosen, as the Paint Bucket's.
                    o.gradient_blend_mode = mode.unwrap_or(BlendMode::Normal);
                }
            }
            let mut out_of_range = None;
            let mut blank = false;
            labelled(ui, tl!("Opacity"), |ui| {
                let reader = Env::of(ui).units().reader(None);
                // Keep the typed number available to the range report before rounding it.
                let codec = NumberCodec::new(reader, 3).filtered_decimal();
                let field = NumberField::new(tl!("Opacity").to_owned(), Bind::given(Some(f64::from(fill_opacity)))).range(1.0..=100.0);
                let field = if classic { field.whole_only(true) } else { field.commit_decimals(0) };
                let shown = field
                    .unit("%")
                    // Only the label scrubs; a drag on the field selects its text (#16814).
                    .label_scrub_only()
                    .popup_slider(1.0..=100.0)
                    // The arrow is a Tab stop of its own named "Opacity slider"; Enter or Space opens the slider (#18643).
                    .popup_slider_focus_stop()
                    // The open slider is one edit: Escape puts back the value from before it opened, also while a
                    // track drag is held; Enter, a press outside and a drag's release keep the value (#18643).
                    .step(1.0)
                    .popup_slider_escape(PopupSliderEscape::Restore)
                    .codec(codec)
                    .show(ui);
                match shown.value().copied() {
                    Some(Some(next)) => app.ui.tool_options.fill_opacity = next as f32,
                    // Empty text commits no number: the value stays, as the reference keeps it.
                    Some(None) => blank = true,
                    None => {}
                }
                // Escape in the open slider cancels its edit: the cancel carries the value from before it opened, as does a
                // drag the window's focus loss ends. A field no longer drawn (the bar away) leaves the opacity as it is, so
                // a value set meanwhile stays.
                for event in &shown.edit.events {
                    if let EditEvent::Cancel { reason, before: Some(Mixed::Same(Some(before))), .. } = event
                        && *reason != CancelReason::Removed
                    {
                        app.ui.tool_options.fill_opacity = *before as f32;
                    }
                }
                // Classic rounds first. A fraction that rounds into the range needs no alert.
                // The whole-only field reports fractions as well as values outside the range.
                out_of_range = shown.out_of_range.clone().filter(|alert| !classic || !(1.0..=100.0).contains(&alert.typed.round()));
                if classic && (out_of_range.is_some() || blank) {
                    // The alert takes the keyboard. Do not return it to the opacity field on close.
                    ui.memory_mut(|memory| memory.surrender_focus(shown.edit.response.id));
                }
            });
            if classic && (out_of_range.is_some() || blank) {
                // The Classic field uses the same message for an empty or out-of-range commit.
                crate::dialogs::alerts::alert(app, tl!("An integer between 1% and 100% is required. Closest value inserted."));
            } else if let Some(out_of_range) = out_of_range {
                crate::tools::option_cells::range_alert(app, ui, &out_of_range);
            } else if blank {
                crate::tools::option_cells::blank_range_alert(app, ui, 1.0..=100.0, "%");
            }
        }
        if let Some(on) = Checkbox::new(Bind::given(app.ui.tool_options.gradient_reverse)).label(tl!("Reverse").to_owned()).show(ui).value().copied() {
            app.ui.tool_options.gradient_reverse = on;
        }
        if let Some(on) = Checkbox::new(Bind::given(app.ui.tool_options.gradient_dither)).label(tl!("Dither").to_owned()).show(ui).value().copied() {
            app.ui.tool_options.gradient_dither = on;
        }
        // Classic gradient only (the effective mode: a fill layer is live): Transparency, between Dither and Method
        // (#12009).
        if classic
            && let Some(on) =
                Checkbox::new(Bind::given(app.ui.tool_options.gradient_transparency)).label(tl!("Transparency").to_owned()).show(ui).value().copied()
        {
            app.ui.tool_options.gradient_transparency = on;
        }
        // Method: the interpolation, in both modes, Smooth by default (#12004).
        let mut method = app.ui.tool_options.gradient_method.clone();
        labelled(ui, tl!("Method:"), |ui| {
            Select::new(tl!("Method:").to_owned(), Bind::bound(&mut method), &methods).show(ui);
        });
        // Only a pick writes: every write moves the tool options' revision, which an idle bar must leave alone.
        if method != app.ui.tool_options.gradient_method {
            app.ui.tool_options.gradient_method = method;
        }
    }
    if open_editor {
        // With a gradient fill layer selected the click shows that layer's rows in Properties, even while the Layers panel
        // targets its mask: Properties shows a targeted mask's page unless it is told to show the layer's own content.
        if let Some(layer) = super::selected_gradient(app) {
            app.ui.properties_layer = Some(layer.id.0);
        }
        super::editor::open(app);
    }
    if let Some(at) = presets {
        preset_picker(app, ui, at);
    }
    if opacity_before != app.ui.tool_options.fill_opacity {
        // The swatch painted before the Opacity field accepted the edit.
        craft::ui::runtime::frame::request_repaint(ui.ctx());
    }
}

#[cfg(test)]
#[path = "../../gradient_opacity_slider_popup_tests.rs"]
mod gradient_opacity_slider_popup_tests;
#[cfg(test)]
#[path = "../../gradient_preview_swatch_opacity_tests.rs"]
mod gradient_preview_swatch_opacity_tests;

#[cfg(test)]
#[path = "../../gradient_opacity_range_alert_tests.rs"]
mod gradient_opacity_range_alert_tests;

/// The gradient preset picker's open state between passes, kept in egui's memory: it is the bar's popup, not a setting.
#[derive(Clone, Copy, Default)]
struct PresetPopup {
    /// The picker is open.
    open: bool,
    /// The press on the arrow or preview that closed the open picker, as its start time: the click it ends in must not
    /// open it again. The outer option says a press closed it; the start time is `None` when egui has already
    /// cleared it, as when the press and release come in one frame.
    closed_by_press: Option<Option<f64>>,
}

fn preset_popup_id() -> egui::Id {
    egui::Id::unique("gradient-tool-preset-picker")
}

fn keep_popup(ui: &egui::Ui, popup: PresetPopup) {
    ui.data_mut(|data| data.insert_temp(preset_popup_id(), popup));
}

/// The arrow right of the gradient swatch (`swatch`, its rect): a click, Enter or Space opens the gradient preset
/// picker below the swatch, and closes it again. A preview that toggles the picker too passes whether the pointer is
/// over it and whether it was clicked. Returns where the picker hangs while it is open.
fn preset_arrow(ui: &mut egui::Ui, swatch: egui::Rect, over_preview: bool, preview_clicked: bool) -> Option<egui::Pos2> {
    let mut popup = ui.data(|data| data.get_temp::<PresetPopup>(preset_popup_id())).unwrap_or_default();
    let label = tl!("Gradient presets").to_string();
    let arrow = IconButton::new(IconId::new("chevron_down")).label(label.clone()).tooltip(label).popup(PopupKind::Listbox).expanded(popup.open).show(ui);
    // The picker would read a press on the arrow or preview as a press outside and close, and the click would open it
    // again: the press closes it here, and its click is swallowed. Another press forgets it (a press dragged off them
    // ends in no click); the same press seen again, in a frame egui lays out twice, keeps it.
    let (pressed, press_time) = ui.input(|input| (input.pointer.primary_pressed(), input.pointer.press_start_time()));
    // A frame after the release ends the gesture, also one that opened the editor or was dragged off: a later Enter or
    // Space on the arrow is not its click. The release frame keeps the marker, as egui may lay it out again before it
    // reports the click.
    if !ui.input(|input| input.pointer.primary_down() || input.pointer.primary_released()) {
        popup.closed_by_press = None;
    }
    if pressed {
        if popup.open && (arrow.response.contains_pointer() || over_preview) {
            popup.open = false;
            popup.closed_by_press = Some(press_time);
        } else if popup.closed_by_press != Some(press_time) {
            popup.closed_by_press = None;
        }
    }
    if (arrow.clicked() || preview_clicked) && popup.closed_by_press.take().is_none() {
        popup.open = !popup.open;
    }
    keep_popup(ui, popup);
    popup.open.then(|| swatch.left_bottom())
}

/// Shows the open gradient preset picker at `at`; a close (a pick that closes, Escape, a press outside) closes the
/// arrow's popup too.
fn preset_picker(app: &mut PhotocraftApp, ui: &mut egui::Ui, at: egui::Pos2) {
    let mut open = true;
    let _ = crate::panels::preset_browser::gradient_picker_at(app, ui, at, &mut open, &crate::panels::preset_browser::GradientPickerFor::Tool);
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
#[path = "greyed_mode_reset_tests.rs"]
mod greyed_mode_reset_tests;

#[cfg(test)]
#[path = "mode_by_document_tests.rs"]
mod mode_by_document_tests;

#[cfg(test)]
#[path = "preview_click_by_mode_tests.rs"]
mod preview_click_by_mode_tests;

#[cfg(test)]
#[path = "../gradient_bar_mask_target_tests.rs"]
mod gradient_bar_mask_target_tests;

#[cfg(test)]
#[path = "../../gradient_indexed_mode_list_tests.rs"]
mod gradient_indexed_mode_list_tests;

#[cfg(test)]
#[path = "../../gradient_opacity_text_filter_tests.rs"]
mod gradient_opacity_text_filter_tests;

#[cfg(test)]
mod bitmap_threshold_label_tests {
    use egui::accesskit::Role;
    use egui::vec2;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use photocraft_doc::BlendMode;
    use serde_json::json;

    use crate::PhotocraftApp;
    use crate::state::Tool;

    #[test]
    fn classic_mode_reads_threshold_in_bitmap_and_keeps_stored_mode() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 32, "mode": "bitmap", "background": "white"})).unwrap();
        app.ui.tool = Tool::Gradient;
        app.ui.tool_options.gradient_classic = true;
        app.ui.tool_options.gradient_blend_mode = BlendMode::Multiply;
        app.sync_views();
        crate::theme::install_fonts(app.ctx());
        crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
        let ctx = app.ctx().clone();
        let mut h = Harness::builder().with_context(ctx).with_size(vec2(2400.0, 300.0)).with_step_dt(1.0 / 60.0).build_ui_state(
            move |ui, app: &mut Box<PhotocraftApp>| {
                crate::panels::options_bar(app, ui);
            },
            app,
        );
        h.run_steps(4);
        let values: Vec<String> = h.query_all_by_role(Role::ComboBox).filter_map(|n| n.accesskit_node().value()).collect();
        assert!(values.iter().any(|v| v == "Threshold"), "Bitmap Classic gradient Mode field reads Threshold: {values:?}");
        assert_eq!(h.state().ui.tool_options.gradient_blend_mode, BlendMode::Multiply, "stored mode stays unchanged");
        let entries = super::mode_entries(h.state());
        assert!(entries.iter().any(|e| e.value() == Some(&Some(BlendMode::Normal))), "the list keeps its Normal entry");
        assert!(!entries.iter().any(|e| e.label().as_str() == "Threshold"), "the list gains no Threshold entry");
    }

    /// The Threshold reading was measured on pixels: a targeted mask keeps its own Mode field and the user's choice.
    #[test]
    fn mode_field_on_a_targeted_mask_in_bitmap_keeps_the_stored_mode() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let mut doc = photocraft_doc::Document::with_background(
            "bmp",
            photocraft_geom::Size::new(64, 32),
            photocraft_color::ColorMode::Bitmap,
            photocraft_color::SampleType::U8,
            photocraft_color::Color::WHITE,
        );
        // New Layer is refused in this mode, so the document carries a masked layer, as a file can.
        let mut layer = photocraft_doc::Layer::new("masked", photocraft_doc::LayerContent::Raster(photocraft_doc::Surface::new(doc.pixel_format())));
        layer.mask = Some(photocraft_doc::LayerMask::reveal_all());
        doc.layers.push(layer);
        app.session.add_document(doc, None);
        app.session.active_mut().unwrap().channel_view.target = photocraft_engine::channel_cmds::ChannelTarget::LayerMask;
        app.ui.tool = Tool::Gradient;
        app.ui.tool_options.gradient_classic = true;
        app.ui.tool_options.gradient_blend_mode = BlendMode::Multiply;
        app.sync_views();
        crate::theme::install_fonts(app.ctx());
        crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
        let ctx = app.ctx().clone();
        let mut h = Harness::builder().with_context(ctx).with_size(vec2(2400.0, 300.0)).with_step_dt(1.0 / 60.0).build_ui_state(
            move |ui, app: &mut Box<PhotocraftApp>| {
                crate::panels::options_bar(app, ui);
            },
            app,
        );
        h.run_steps(4);
        let values: Vec<String> = h.query_all_by_role(Role::ComboBox).filter_map(|n| n.accesskit_node().value()).collect();
        assert!(!values.iter().any(|v| v == "Threshold"), "a mask target's Mode field does not read Threshold: {values:?}");
        assert_eq!(h.state().ui.tool_options.gradient_blend_mode, BlendMode::Multiply, "stored mode stays unchanged");
    }
}
