//! The Retouch options bar's healing family: Remove, Patch, Content-Aware Move, Spot Healing, Clone Stamp and
//! Healing Brush. Also holds the cells the toning and selection families share.

use craft::behavior::{IconId, Value};
use craft::ui::buttons::{Button, IconButton, PopupMark, ToggleButton};
use craft::ui::choice::{Checkbox, Radio, RadioGroup, Segmented, Swatch};
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, SideLabel, Sizing, bind_tracked, clicked};
use craft::ui::display::{Divider, Shade, Text};
use craft::ui::form::Field;
use craft::ui::layout_components::Row;
use craft::ui::pickers::Select;
use craft::ui::popover::Popover;
use craft::ui::runtime::access::PopupKind;
use craft::ui::style::TypeRole;
use craft::ui::text::RangeAlert;
use photocraft_engine::presets::PresetsExt;
use serde_json::{Value as Json, json};

use crate::PhotocraftApp;
use crate::option_cells::{hint, number};
use crate::state::Tool;

/// The tooltip of the Structure field of Content-Aware Move.
const STRUCTURE_TIP: &str = "Adjust how strictly the source structure is preserved";
/// The tooltip of the Color field of Content-Aware Move.
const COLOR_TIP: &str = "Adjust how much the source color can be modified";

/// A check box over `value`, with an optional tooltip.
pub(super) fn check(ui: &mut egui::Ui, label: &str, value: Bind<'_, bool>, enabled: bool, tip: Option<&str>) {
    let mut cell = Checkbox::new(value).label(label.to_owned()).enabled(enabled);
    if let Some(tip) = tip {
        cell = cell.tooltip(tip.to_owned());
    }
    cell.show(ui);
}

/// A select over `entries` captioned by a field label, with an optional tooltip.
pub(super) fn choose<T: Value + Clone + 'static>(
    ui: &mut egui::Ui,
    caption: &str,
    mut value: Bind<'_, T>,
    entries: &[Entry<T>],
    enabled: bool,
    tip: Option<&str>,
) {
    Field::new(caption.to_owned()).show(ui, |ui, _| {
        let mut cell = Select::new(caption.to_owned(), value.reborrowed(), entries).enabled(enabled);
        if let Some(tip) = tip {
            cell = cell.tooltip(tip.to_owned());
        }
        cell.show(ui);
    });
}

/// The entries of a string option from `(engine value, label)` pairs.
pub(super) fn string_entries(items: &[(&str, &str)]) -> Vec<Entry<String>> {
    items.iter().map(|(value, label)| Entry::new((*value).to_owned(), (*label).to_owned())).collect()
}

/// A radio group over a string option, laid out on one line so the options bar does not clip the choices (#16337);
/// only the items `enabled` keeps are available.
fn radios(ui: &mut egui::Ui, label: &str, value: Bind<'_, String>, items: &[(&str, &str)], enabled: impl Fn(&str) -> bool) {
    RadioGroup::new(label.to_owned(), value).show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            for (v, l) in items {
                Radio::new((*v).to_owned()).label((*l).to_owned()).enabled(enabled(v)).show(ui);
            }
        });
    });
}

/// The first alert of two cells, both of which have been shown.
fn first(a: Option<RangeAlert>, b: Option<RangeAlert>) -> Option<RangeAlert> {
    a.or(b)
}

/// Remove's options. The apply and cancel pair belongs to the bar's pending strip.
pub(super) fn remove(ui: &mut egui::Ui, app: &mut PhotocraftApp) -> Option<RangeAlert> {
    let composite = crate::canvas::paint_target(app).as_str() == Some("pixels");
    // While strokes wait for the bar's answer the box cannot be switched (#12545); the other two
    // boxes keep today's behaviour.
    let waiting = super::strokes_wait(app);
    // Add to / Subtract from brushed area first, the bar's first control (it shows no tool preset picker), as the
    // reference's pair of brush icons (#12543). The segment's words are its hover tooltip and its
    // accessible name; Add is picked by default and after Reset Tool.
    let modes = [
        Entry::new(false, tl!("Add to brushed area").to_owned()).icon(IconId::new("plus")),
        Entry::new(true, tl!("Subtract from brushed area").to_owned()).icon(IconId::new("minus")),
    ];
    Segmented::new(tl!("Brushed area").to_owned(), bind_tracked!(app.ui.tool_options => remove_subtract), &modes).show(ui);
    // A plain Size field and the Pressure for size toggle on the tool's own brush, in place of the brush preset field
    // (#12547): whole pixels 1-5000, a one-slider popup, the range alert for a value past them.
    let before = (*app.session.tools.brush).clone();
    let mut brush = before.clone();
    let mut size = brush.size;
    let size_out = number(tl!("Size:"), Bind::bound(&mut size), 1.0..=5000.0).whole().popup_slider().tooltip(tl!("Set the brush size")).show(ui);
    let mut key = size_out.events.iter().find_map(|e| crate::history_keys::coalesce("brush", e));
    brush.size = size;
    let pressure = ToggleButton::new(tl!("Always use pressure for size"), Bind::given(brush.pressure_size))
        .icon(IconId::new("target"))
        .icon_only()
        .tooltip(tl!("Always use pressure for size").to_owned())
        .show(ui);
    if let Some(on) = pressure.value().copied() {
        brush.pressure_size = on;
        key = pressure.events.iter().find_map(|e| crate::history_keys::coalesce("brush", e)).or(key);
    }
    crate::brush_panel::commit_keyed(app, &before, &brush, key);
    Divider::vertical().show(ui);
    generative_mode(ui, app);
    let (sample_all, after_each, new_layer) = bind_tracked!(app.ui.tool_options => sample_all.remove, remove_after_each_stroke, remove_new_layer);
    // The reference's options bar, in its order and words (#12546).
    check(ui, tl!("Sample all layers"), sample_all, true, Some(tl!("Sample content from all visible layers")));
    check(ui, tl!("Remove after each stroke"), after_each, !waiting, Some(tl!("Remove area after a single stroke")));
    check(ui, tl!("Create new layer"), new_layer, composite, Some(tl!("Create new layer with results")));
    // The framework would write "5,000"; the reference writes "5000".
    if size_out.out_of_range.is_some() {
        let _ = crate::dialogs::alerts::alert(app, tl!("An integer between 1 and 5000 is required. Closest value inserted."));
    }
    Divider::vertical().show(ui);
    overlay_gear(app, ui)
}

/// Whether the Remove tool's Overlay options popup is open, kept by the framework per viewer.
#[derive(Clone, Copy, Default)]
struct OverlayGearOpen(bool);

/// The colour the Remove tool's overlay shows now and its Color Picker opens on: the person's choice,
/// or the theme's own overlay colour while none is set (#12549).
fn overlay_colour(app: &PhotocraftApp, ui: &egui::Ui) -> [f32; 3] {
    app.ui.tool_options.remove_overlay_color.unwrap_or_else(|| {
        let bad = craft::ui::runtime::env::Env::of(ui).tokens.tokens().color.status.bad.solid;
        craft::theme::Srgba::from(bad).to_rgb_array()
    })
}

/// The gear button of Remove's options bar and its "Overlay options" popup (#12549): a Color well that
/// opens the Color Picker and an Opacity field with a slider arrow. A fresh start shows #EC5AAA at 50 % (#17078).
fn overlay_gear(app: &mut PhotocraftApp, ui: &mut egui::Ui) -> Option<RangeAlert> {
    Row::new()
        .show(ui, |ui, cx| {
            let open = &mut cx.memory.shown::<OverlayGearOpen>(cx.id).0;
            let button = IconButton::new(IconId::new("settings"))
                .label(tl!("Set additional options").to_string())
                .tooltip(tl!("Set additional options"))
                .popup(PopupKind::Dialog)
                .popup_mark(PopupMark::Menu)
                .expanded(*open)
                .show(ui)
                .response;
            if clicked(&button) {
                *open = !*open;
            }
            let mut alert = None;
            Popover::new(tl!("Overlay options"), Bind::bound(open)).opened_by(&button).show(ui, |ui, _| {
                // The framework names the popup with its label; the heading is what the person reads.
                Text::new(tl!("Overlay options")).show(ui);
                let rgb = overlay_colour(app, ui);
                let well = Field::new(tl!("Color")).show(ui, |ui, _| Swatch::new(tl!("Color"), craft::theme::Srgba::from_rgb_array(rgb)).show(ui).clicked);
                if well.inner == Some(true)
                    && let Err(message) = crate::color_picker_ui::open_for_target(app, "removeOverlayColor", tl!("Color Picker"), rgb)
                {
                    crate::notices::error(app, message);
                }
                let opacity = bind_tracked!(app.ui.tool_options => remove_overlay_opacity);
                let out = number(tl!("Opacity"), opacity, 1.0..=100.0).whole().popup_slider().show(ui);
                alert = out.out_of_range;
            });
            alert
        })
        .inner
        .flatten()
}

/// Whether the Remove tool's Generative AI mode popup is open, kept by the framework per viewer.
#[derive(Clone, Copy, Default)]
struct GenerativeOpen(bool);

/// Why Auto and Generative AI on are greyed: no generative fill is wired through craft-ai-integrations yet.
const NO_GENERATIVE_FILL: &str = "Generative fill is not available in PhotoCraft yet, so the Remove tool fills without generative AI";

/// The Remove tool's Generative AI mode button and its popup (#12558): Mode (Auto, Generative AI on,
/// Generative AI off) and Generative AI processing (Cloud, Device), the processing greyed while the mode
/// is Off. The button shows the current mode. Auto and On are greyed with the reason, since no generative
/// fill is available; Off keeps today's fill.
fn generative_mode(ui: &mut egui::Ui, app: &mut PhotocraftApp) {
    use crate::state::{GenerativeMode, GenerativeProcessing};
    // Copies, written back only on a pick: a borrow of the tracked options every frame moves their revision.
    let mut picked = app.ui.tool_options.remove_generative;
    let caption = match picked.mode {
        GenerativeMode::Auto => tl!("Auto"),
        GenerativeMode::On => tl!("Generative AI on"),
        GenerativeMode::Off => tl!("Generative AI off"),
    };
    let off = picked.mode == GenerativeMode::Off;
    Row::new().show(ui, |ui, cx| {
        let open = &mut cx.memory.shown::<GenerativeOpen>(cx.id).0;
        let button = Button::new(caption.to_owned())
            .trailing_icon(IconId::new("chevron_down"))
            .popup(PopupKind::Dialog)
            .expanded(*open)
            .tooltip(tl!("Choose whether the Remove tool can use generative AI. Auto decides depending on the scene").to_owned())
            .show(ui)
            .response;
        if craft::ui::contract::clicked(&button) {
            *open = !*open;
        }
        Popover::new(tl!("Generative AI mode").to_owned(), Bind::bound(open)).opened_by(&button).show(ui, |ui, _| {
            Text::new(tl!("Mode").to_owned()).role(TypeRole::BodyStrong).show(ui);
            RadioGroup::new(tl!("Mode").to_owned(), Bind::bound(&mut picked.mode)).show(ui, |ui, _| {
                let why = tl!(NO_GENERATIVE_FILL).to_owned();
                Radio::new(GenerativeMode::Auto)
                    .label(tl!("Auto").to_owned())
                    .detail(tl!("May use generative AI").to_owned())
                    .enabled(false)
                    .tooltip(why.clone())
                    .show(ui);
                Radio::new(GenerativeMode::On).label(tl!("Generative AI on").to_owned()).enabled(false).tooltip(why).show(ui);
                Radio::new(GenerativeMode::Off).label(tl!("Generative AI off").to_owned()).show(ui);
            });
            Divider::horizontal().show(ui);
            let shade = if off { Shade::Faint } else { Shade::Normal };
            Text::new(tl!("Generative AI processing").to_owned()).role(TypeRole::BodyStrong).shade(shade).enabled(!off).show(ui);
            RadioGroup::new(tl!("Generative AI processing").to_owned(), Bind::bound(&mut picked.processing)).enabled(!off).show(ui, |ui, _| {
                Radio::new(GenerativeProcessing::Cloud).label(tl!("Cloud").to_owned()).enabled(!off).show(ui);
                Radio::new(GenerativeProcessing::Device).label(tl!("Device").to_owned()).enabled(!off).show(ui);
            });
        });
    });
    if picked != app.ui.tool_options.remove_generative {
        app.ui.tool_options.remove_generative = picked;
    }
}

/// Patch's options: the lasso's operation, then Normal (Source / Destination) or Content-Aware.
pub(super) fn patch(ui: &mut egui::Ui, app: &mut PhotocraftApp) -> Option<RangeAlert> {
    crate::panels::options_bar::selection::operation_segments(app, ui, true);
    Divider::vertical().show(ui);
    let kinds = [Entry::new(false, tl!("Normal")), Entry::new(true, tl!("Content-Aware"))];
    choose(ui, tl!("Patch"), bind_tracked!(app.ui.tool_options => patch_content_aware), &kinds, true, Some(tl!("Choose a patch mode")));
    let alert = if app.ui.tool_options.patch_content_aware {
        let (structure, color, sample_all) = bind_tracked!(app.ui.tool_options => patch_structure, patch_color, sample_all.patch);
        let structure = number(tl!("Structure"), structure, 1.0..=7.0)
            .whole()
            .popup_slider()
            .tooltip(tl!("Control how closely the patch preserves edges and texture"))
            .show(ui)
            .out_of_range;
        let color = number(tl!("Color"), color, 0.0..=10.0)
            .whole()
            .popup_slider()
            .tooltip(tl!("Control how much the patch color adapts to its surroundings"))
            .show(ui)
            .out_of_range;
        check(ui, tl!("Sample All Layers"), sample_all, true, None);
        first(structure, color)
    } else {
        // One segmented control, as measured (#12128): each segment's description is its tooltip.
        let modes = [
            Entry::new("source".to_owned(), tl!("Source")).description(tl!("Patch source from destination")),
            Entry::new("destination".to_owned(), tl!("Destination")).description(tl!("Patch destination from source")),
        ];
        Segmented::new(tl!("Patch"), bind_tracked!(app.ui.tool_options => patch_mode), &modes).show(ui);
        check(ui, tl!("Transparent"), bind_tracked!(app.ui.tool_options => patch_transparent), true, Some(tl!("Use transparency when blending patch")));
        use_pattern(ui, app);
        let diffusion = bind_tracked!(app.ui.tool_options => patch_diffusion);
        number(tl!("Diffusion"), diffusion, 1.0..=7.0).whole().popup_slider().tooltip(tl!("Adjust the degree of diffusion")).show(ui).out_of_range
    };
    Divider::vertical().show(ui);
    hint(ui, tl!("Lasso around an area, then drag the selection"));
    alert
}

/// Normal Patch's Use Pattern button and pattern picker (#12126), after Transparent and before
/// Diffusion; Content-Aware hides both with the rest of Normal. Both are greyed without a
/// selection (the picker's swatch is then empty). Picking sets the shared current pattern
/// (`pattern.presets.select`, as Pattern Stamp's bar does — app state, no History step); the
/// button runs `paint.patch` with that pattern on the active layer.
fn use_pattern(ui: &mut egui::Ui, app: &mut PhotocraftApp) {
    let has_selection = crate::tool_feedback::has_selection(app);
    let current = photocraft_engine::presets::patterns::current(&app.session).or(app.session.patterns.items.first()).map(|p| p.id.clone());
    let pressed = Button::new(tl!("Use Pattern"))
        .tooltip(tl!("Use pattern to fill the selected area and patch it").to_owned())
        .enabled(has_selection && current.is_some())
        .show(ui)
        .clicked();
    let picked = Row::new()
        .enabled(has_selection)
        .show(ui, |ui, _| crate::panels::preset_browser::pattern_picker(app, ui, current.as_deref().filter(|_| has_selection).unwrap_or("")))
        .inner
        .flatten();
    if let Some(id) = picked.filter(|_| has_selection) {
        let _ = app.run("pattern.presets.select", serde_json::json!({ "pattern": id, "applyToLayer": false }));
    } else if pressed
        && has_selection
        && let Some(id) = current
    {
        let _ = app.run("paint.patch", serde_json::json!({ "pattern": id }));
    }
}

#[cfg(test)]
#[path = "../../patch_pattern_pick_tests.rs"]
mod patch_pattern_pick_tests;

/// Content-Aware Move's options; every cell is disabled while the Transform On Drop box is up.
pub(super) fn content_aware_move(ui: &mut egui::Ui, app: &mut PhotocraftApp) -> Option<RangeAlert> {
    let live = crate::cam_transform::active(app);
    // Indexed Color refuses the move, so Sample All Layers is off there (#12181).
    let indexed = app.session.active().is_some_and(|st| st.doc.mode == photocraft_doc::ColorMode::Indexed);
    crate::panels::options_bar::selection::operation_segments(app, ui, !live);
    Divider::vertical().show(ui);
    let (mode, cam_structure, cam_color, sample_all, on_drop) =
        bind_tracked!(app.ui.tool_options => cam_mode, cam_structure, cam_color, sample_all.content_aware_move, cam_transform_on_drop);
    let modes = string_entries(&[("move", tl!("Move")), ("extend", tl!("Extend"))]);
    choose(ui, tl!("Mode"), mode, &modes, !live, Some(tl!("Choose a remix mode")));
    let structure = number(tl!("Structure"), cam_structure, 1.0..=7.0).whole().popup_slider().tooltip(tl!(STRUCTURE_TIP)).enabled(!live).show(ui).out_of_range;
    let color = number(tl!("Color"), cam_color, 0.0..=10.0).whole().popup_slider().tooltip(tl!(COLOR_TIP)).enabled(!live).show(ui).out_of_range;
    check(ui, tl!("Sample All Layers"), sample_all, !live && !indexed, Some(tl!("Enable to remix all layers")));
    check(ui, tl!("Transform On Drop"), on_drop, !live, Some(tl!("Allows rotation and scaling of selection")));
    if !live {
        Divider::vertical().show(ui);
        hint(ui, tl!("Lasso around an area, then drag the selection"));
    }
    first(structure, color)
}

/// Spot Healing's options. In an Indexed Color document, which the tool refuses, only Create Texture is offered (and
/// shown chosen) and Sample All Layers greys, as the reference's bar does; the stored choices stay for other documents
/// (#12582).
pub(super) fn spot_healing(ui: &mut egui::Ui, app: &mut PhotocraftApp) -> Option<RangeAlert> {
    const TEXTURE: &str = "createTexture";
    let indexed = crate::retouch_ui::spot_healing_indexed(app);
    let types = [("contentAware", tl!("Content-Aware")), (TEXTURE, tl!("Create Texture")), ("proximityMatch", tl!("Proximity Match"))];
    if indexed {
        let (mut shown, mut sample_all) = (TEXTURE.to_owned(), false);
        Field::new(tl!("Type")).show(ui, |ui, _| {
            radios(ui, tl!("Type"), Bind::bound(&mut shown), &types, |v| v == TEXTURE);
        });
        Divider::vertical().show(ui);
        check(ui, tl!("Sample All Layers"), Bind::bound(&mut sample_all), false, None);
        return None;
    }
    let (spot_mode, mut spot_type, sample_all) = bind_tracked!(app.ui.tool_options => spot_mode, spot_type, sample_all.spot_healing);
    let modes: Vec<_> = crate::brush_mode_menu::items(Tool::Healing)
        .into_iter()
        .map(|item| item.label().map_or_else(Entry::separator, |label| Entry::new(label.to_ascii_lowercase(), tl!(label).to_owned())))
        .collect();
    choose(ui, tl!("Mode"), spot_mode, &modes, true, None);
    Field::new(tl!("Type")).show(ui, |ui, _| {
        radios(ui, tl!("Type"), spot_type.reborrowed(), &types, |_| true);
    });
    Divider::vertical().show(ui);
    check(ui, tl!("Sample All Layers"), sample_all, true, None);
    None
}

/// Healing's Angle and Pressure for Size share one keyed brush update after Sample.
fn healing_brush_controls(ui: &mut egui::Ui, app: &mut PhotocraftApp) -> Option<RangeAlert> {
    let before = (*app.session.tools.brush).clone();
    let mut brush = before.clone();
    let (mut key, alert) = super::tone::edit_truncated_angle(ui, app, &mut brush.angle, false);
    if let (Some(on), pressure_key) = crate::eraser_ui::pressure_size_toggle(ui, brush.pressure_size) {
        brush.pressure_size = on;
        key = pressure_key.or(key);
    }
    crate::brush_panel::commit_keyed(app, &before, &brush, key);
    alert
}

/// The Healing Brush's options: its Source pair and pattern swatch (#12104), then the cells it
/// shares with the Clone Stamp.
pub(super) fn healing(ui: &mut egui::Ui, app: &mut PhotocraftApp) -> Option<RangeAlert> {
    healing_source_cells(ui, app);
    clone(ui, app)
}

/// The Healing Brush's Source pair: the Sampled · Pattern segmented control and the pattern
/// swatch after it (#12104). The swatch is greyed and empty while Source reads Sampled, as
/// measured. The pattern is the tool's own option, which Reset Tool keeps while it puts Source
/// back to Sampled; a pick also makes it the library's current pattern, as the Patch's picker
/// does, without touching a selected Pattern Fill layer.
fn healing_source_cells(ui: &mut egui::Ui, app: &mut PhotocraftApp) {
    let sources = string_entries(&[("sampled", tl!("Sampled")), ("pattern", tl!("Pattern"))]);
    Field::new(tl!("Source")).side(SideLabel::new().tooltip(tl!("Choose where the healing texture comes from"))).sizing(Sizing::Content).show(ui, |ui, _| {
        Segmented::new(tl!("Source"), bind_tracked!(app.ui.tool_options => healing_source), &sources).show(ui);
    });
    let on_pattern = app.ui.tool_options.healing_source == "pattern";
    let held = photocraft_engine::presets::patterns::current(&app.session).or(app.session.patterns.items.first()).map(|p| p.id.clone()).unwrap_or_default();
    // The tool's last pick while the library still has it; else the library's current pattern.
    let own = &app.ui.tool_options.healing_pattern;
    let shown = if app.session.patterns.items.iter().any(|p| &p.id == own) { own.clone() } else { held.clone() };
    let face = if on_pattern { shown.clone() } else { String::new() };
    let tip = on_pattern.then(|| tl!("Choose the pattern to heal with").to_owned());
    let picked =
        Row::new().enabled(on_pattern).show(ui, |ui, _| crate::panels::preset_browser::pattern_picker_with_tip(app, ui, &face, tip.clone())).inner.flatten();
    if !on_pattern {
        return;
    }
    let chosen = picked.unwrap_or(shown);
    if chosen.is_empty() || app.ui.tool_options.healing_pattern == chosen {
        return;
    }
    app.ui.tool_options.healing_pattern = chosen.clone();
    if chosen != held {
        let _ = app.run("pattern.presets.select", json!({"pattern": chosen, "applyToLayer": false}));
    }
}

/// The options of Clone Stamp and Healing Brush. In an Indexed Color document the Clone Stamp's
/// Sample greys at Current Layer and keeps the stored choice for other documents (#12613).
pub(super) fn clone(ui: &mut egui::Ui, app: &mut PhotocraftApp) -> Option<RangeAlert> {
    // A Healing stroke from a pattern needs no source point, so it gets no hint (#12104).
    let pattern_source = app.ui.tool == Tool::Healing && app.ui.tool_options.healing_source == "pattern";
    let source_unset = app.session.presets().clone.active().source.is_none() && !pattern_source;
    let clone_stamp = app.ui.tool == Tool::CloneStamp;
    let indexed = crate::retouch_ui::clone_stamp_indexed(app);
    {
        let (aligned, clone_sample) = if app.ui.tool == Tool::Healing {
            bind_tracked!(app.ui.tool_options => healing_aligned, clone_sample)
        } else {
            bind_tracked!(app.ui.tool_options => clone_aligned, clone_sample)
        };
        check(ui, tl!("Aligned"), aligned, true, clone_stamp.then(|| tl!("Keep the same source offset between strokes")));
        let samples = string_entries(&[("current", tl!("Current Layer")), ("currentAndBelow", tl!("Current & Below")), ("all", tl!("All Layers"))]);
        let mut greyed = "current".to_owned();
        let sample = if indexed { Bind::bound(&mut greyed) } else { clone_sample };
        choose(ui, tl!("Sample"), sample, &samples, !indexed, clone_stamp.then(|| tl!("Choose which layers to sample")));
    }
    // The Clone Stamp's Pressure for Size closes its members, as in the reference (#16471).
    if clone_stamp {
        Divider::vertical().show(ui);
        super::history::brush_toggle(ui, app, super::history::BrushToggle::PressureSize);
    }
    let alert = if app.ui.tool == Tool::Healing {
        let enabled = matches!(app.ui.tool_options.clone_sample.as_str(), "currentAndBelow" | "all");
        let ignore_adjustments = bind_tracked!(app.ui.tool_options => healing_ignore_adjustments);
        ToggleButton::new(tl!("Ignore adjustment layers"), ignore_adjustments)
            .icon(IconId::new("ban"))
            .icon_only()
            .enabled(enabled)
            .tooltip(tl!("Turn on to ignore adjustment layers when healing").to_owned())
            .show(ui);
        healing_brush_controls(ui, app)
    } else {
        None
    };
    if source_unset {
        Divider::vertical().show(ui);
        hint(ui, crate::i18n::fmt(tl!("{key}-click to set the source"), &[("key", &crate::shortcuts::pretty("Alt"))]));
    }
    alert
}

#[allow(dead_code)]
fn _json_is_not_used(_: Json) {}
