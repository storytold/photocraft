use craft::behavior::geometry::TransformMode;
use craft::behavior::{IconId, RulerUnits, Ticks};
use craft::draw::ui::transform::{BarSlot, TransformBar, TransformEdit, TransformGroups, TransformRequest};
use craft::imaging::ui::warp::{CylinderValues, WarpFieldValues, WarpFields, WarpFieldsEdit, WarpFieldsOutput, WarpGridChoice, WarpStyleEntry};
use craft::theme::Srgba;
use craft::ui::buttons::{IconButton, PopupMark};
use craft::ui::canvas::RulerText;
use craft::ui::choice::{Checkbox, Radio, RadioGroup};
use craft::ui::contract::{Bind, Entry, PopupKind, Props as _, Show as _, ShowContainer as _, clicked};
use craft::ui::display::{Divider, Text};
use craft::ui::layout_components::Row;
use craft::ui::pickers::Select;
use craft::ui::popover::Popover;
use craft::ui::runtime::env::{Env, Label, UnitKind};
use craft::ui::text::RangeAlert;
use photocraft_engine::prefs::Unit;

use super::begin::{enter_warp, warps_type};
use super::commit::{cancel, commit};
use super::warp::{edit_session_warp, set_warp};
use super::{BezierMesh, PhotocraftApp, Warp, WarpStyle, json};
use crate::option_cells::number;
use crate::state::{SessionWarp, WarpGuideColor, WarpGuideOptions, WarpGuideShow};

/// Free Transform's options bar: the framework's [`TransformBar`] over the open session. The bar
/// reports edits and the app applies them in the order they came; the persisted choices (unit,
/// aspect link, interpolation and relative position) go to `tool_options.transform`. The
/// reference point's visibility is shared with Preferences › Tools.
///
/// Content-Aware Scale shows the reference point, position and size groups and its own Amount and
/// Protect group. The Warp phase shows the warp group in place of the fields. Each pass applies
/// only the edits its own bar reported: a second pass of a frame gets no input events, so it
/// reports none.
pub fn options_bar(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    // The bar reads a copy of the session; its edits are applied to the open one after `show`.
    let Some(t) = app.ui.transform.as_mut() else { return };
    let reference_point = app.session.prefs().tools.show_reference_point;
    let now = ui.input(|i| i.time);
    if t.session.reference_point() != reference_point {
        t.session.apply(TransformEdit::ReferencePoint(reference_point), now);
    }
    let t = t.clone();
    let ctx = ui.ctx().clone();
    let (x_text, y_text) = ruler_texts(app);
    let units = size_unit_entries();
    // A copy too, so the Content-Aware Scale group can borrow the app while the bar holds it.
    let mut settings = app.ui.tool_options.transform.clone();
    settings.show_reference_point = reference_point;
    let styles = style_entries();
    let split = app.transform_preview.as_ref().and_then(|pv| pv.split);
    let mut warp_out = WarpFieldsOutput::default();
    // Held outside the bar's block: the warp slot borrows them for as long as the bar lives.
    let warp = t.session.warp().map(|w| (warp_values(w), w.on_type));
    // The guide-line options as a copy: the popup edits the copy while the bar holds the app, and
    // the bar writes it back after its show (#12501).
    let mut guides = app.ui.tool_options.warp_guides;
    let mut guide_alert: Option<RangeAlert> = None;
    let smart_object = transforms_smart_object(app, &t);
    let out = {
        let mut bar =
            TransformBar::new(Label::from(tl!("Free Transform").to_string()), &t.session, Bind::bound(&mut settings)).units(x_text, y_text).size_units(&units);
        if t.content_aware.is_some() {
            // `TransformGroups` is non-exhaustive: start from none and switch the shown groups on.
            let mut groups = TransformGroups::NONE;
            groups.reference = true;
            groups.position = true;
            groups.size = true;
            bar = bar.groups(groups).extra(BarSlot::new(|ui| crate::cas_transform::fields(app, ui, &t)));
        }
        if smart_object && t.session.current_mode() == TransformMode::Free {
            // A smart object has no skew fields and no Interpolation menu; a greyed Anti-alias box follows the angle
            // instead (#17883). The handles still skew it.
            let mut groups = TransformGroups::ALL;
            groups.skew = false;
            groups.interpolation = false;
            bar = bar.groups(groups).after_fields(BarSlot::new(|ui| {
                Checkbox::new(Bind::given(false)).label(tl!("Anti-alias").to_owned()).enabled(false).show(ui);
            }));
        }
        if let Some((values, on_type)) = &warp {
            bar = bar.warp_fields(BarSlot::new(|ui| {
                let mut fields = WarpFields::new(&styles, values.clone());
                if *on_type {
                    fields = fields.on_type();
                }
                if let Some(armed) = split {
                    fields = fields.split(armed);
                }
                warp_out = fields.show(ui);
                Divider::vertical().show(ui);
                guide_gear(&mut guides, &mut guide_alert, ui);
            }));
        }
        bar.show(ui)
    };
    // The framework returns the checkbox through a session edit as well as its settings.
    settings.show_reference_point = app.ui.tool_options.transform.show_reference_point;
    if settings != app.ui.tool_options.transform {
        app.ui.tool_options.transform = settings;
    }
    if guides != app.ui.tool_options.warp_guides {
        app.ui.tool_options.warp_guides = guides;
    }
    if let Some(alert) = guide_alert.as_ref() {
        crate::option_cells::range_alert(app, ui, alert);
    }
    for edit in out.edits {
        if let TransformEdit::ReferencePoint(show) = edit {
            if app.run("prefs.set", json!({"path": "tools.showReferencePoint", "value": show})).is_err() {
                continue;
            }
            ctx.request_repaint();
        }
        let request = app.ui.transform.as_mut().and_then(|open| open.session.apply(edit, now));
        if let Some(TransformRequest::NeedWarp { .. }) = request {
            enter_warp(app, &ctx);
        }
    }
    for edit in warp_out.edits {
        warp_edit(app, edit);
    }
    if out.reset_warp {
        reset_warp(app);
    }
    if out.apply {
        commit(app);
    } else if out.discard {
        cancel(app);
    }
}

/// Whether the Warp guide-line popup is open, kept by the framework per viewer (#12501).
#[derive(Clone, Copy, Default)]
struct GuideGearOpen(bool);

/// The Color dropdown's entries (#12501): the reference application's named list in the order the
/// maintainers measured it on 2026-11-26, each entry on its own swatch, and a separator after
/// Classic and Default. Classic's swatch is the theme's own overlay line, since that is what it
/// paints; the named hues take the values of `WarpGuideColor::rgb`.
fn colour_entries(overlay: Srgba) -> Vec<Entry<WarpGuideColor>> {
    let mut entries = Vec::with_capacity(WarpGuideColor::ALL.len() + 1);
    for (at, which) in WarpGuideColor::ALL.into_iter().enumerate() {
        if at == 2 {
            entries.push(Entry::separator());
        }
        let swatch = which.rgb().map_or(overlay, |c| Srgba::from_rgb_array(c.map(|byte| f32::from(byte) / 255.0)));
        entries.push(Entry::new(which, Label::from(which.label().to_string())).swatch(swatch));
    }
    entries
}

/// The gear right of the Warp style dropdown and its popup of guide-line options (#12501, the
/// entries and values as the maintainers measured them on 2026-11-26): Color, a dropdown of the named
/// entries with Default picked; Opacity, whole percents 1-100 from 70; Density, whole lines per cell
/// 1-10 from 2, drawn in every patch; and the three Show Guides rows. It edits the `guides` copy the
/// bar holds and hands back any range alert, because the bar, not the slot, holds the app.
fn guide_gear(guides: &mut WarpGuideOptions, alert: &mut Option<RangeAlert>, ui: &mut egui::Ui) {
    let title = tl!("Set warp guide line display options").to_string();
    Row::new().show(ui, |ui, cx| {
        let open = &mut cx.memory.shown::<GuideGearOpen>(cx.id).0;
        let button = IconButton::new(IconId::new("settings"))
            .label(title.clone())
            .tooltip(tl!("Set warp guide line display options"))
            .popup(PopupKind::Dialog)
            .popup_mark(PopupMark::Menu)
            .expanded(*open)
            .show(ui)
            .response;
        if clicked(&button) {
            *open = !*open;
        }
        Popover::new(title.clone(), Bind::bound(open)).opened_by(&button).show(ui, |ui, _| {
            Text::new(Label::from(tl!("Warp guide lines").to_string())).show(ui);
            // The dropdown of named colours, Classic and Default first and a separator after them,
            // each entry on its swatch. Classic's swatch and its lines are the theme's own overlay
            // line, the look the grid painted before a host had a say.
            let overlay = Srgba::from(Env::of(ui).tokens.tokens().color.overlay.line);
            let entries = colour_entries(overlay);
            let picked = Select::new(Label::from(tl!("Color").to_string()), Bind::given(guides.color), &entries).show(ui).events.committed().copied();
            if let Some(picked) = picked {
                guides.color = picked;
            }
            let opacity = number(Label::from(tl!("Opacity").to_string()), Bind::bound(&mut guides.opacity), 1.0..=100.0)
                .whole_alerting_fractions()
                .popup_slider()
                .show(ui);
            *alert = alert.take().or(opacity.out_of_range);
            // Density is a plain field: the grid always draws its lines, two of them per cell to
            // start, and the framework inserts them in every patch of the mesh, split ones included.
            let lines = number(Label::from(tl!("Density").to_string()), Bind::bound(&mut guides.density), 1.0..=10.0).whole().popup_slider().show(ui);
            *alert = alert.take().or(lines.out_of_range);
            let picked = RadioGroup::new(tl!("Show guides"), Bind::given(guides.show))
                .show(ui, |ui, _| {
                    for (show, name) in [
                        (WarpGuideShow::Auto, tl!("Auto Show Guides")),
                        (WarpGuideShow::Always, tl!("Always Show Guides")),
                        (WarpGuideShow::Never, tl!("Never Show Guides")),
                    ] {
                        Radio::new(show).label(name.to_string()).show(ui);
                    }
                })
                .output
                .value()
                .cloned();
            if let Some(picked) = picked {
                guides.show = picked;
            }
        });
    });
}

/// A key of what the bar shows of the open session: the box, its skew, the phase, the interpolation, the reference
/// point, the Warp group's values and the armed split. A drag on the canvas changes them without a command, so the
/// options bar's content version holds this key.
pub(crate) fn bar_key(app: &PhotocraftApp) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let t = app.ui.transform.as_ref()?;
    let s = &t.session;
    let state = s.state();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for p in state.quad.iter().chain([&state.pivot]) {
        (p.x.to_bits(), p.y.to_bits()).hash(&mut hasher);
    }
    (s.skew_v().to_bits(), s.phase(), s.interpolation(), s.reference_point(), s.allows()).hash(&mut hasher);
    if let Some(w) = s.warp() {
        let v = warp_values(w);
        (v.style, v.vertical, v.bend.to_bits(), v.horizontal.to_bits(), v.vertical_distortion.to_bits(), v.grid, w.on_type).hash(&mut hasher);
    }
    app.transform_preview.as_ref().and_then(|pv| pv.split).hash(&mut hasher);
    Some(hasher.finish())
}

/// What decides how the bar lays out, of what [`bar_key`] holds: the phase, the interpolation, the reference point,
/// what the session allows, the Warp group's choices and the armed split. Not the values its number fields show (the
/// box, its skew, the Warp group's amounts), which a drag changes in every frame (#21698).
pub(crate) fn bar_layout_key(app: &PhotocraftApp) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let t = app.ui.transform.as_ref()?;
    let s = &t.session;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (s.phase(), s.interpolation(), s.reference_point(), s.allows()).hash(&mut hasher);
    if let Some(w) = s.warp() {
        let v = warp_values(w);
        (v.style, v.vertical, v.grid, w.on_type).hash(&mut hasher);
    }
    app.transform_preview.as_ref().and_then(|pv| pv.split).hash(&mut hasher);
    Some(hasher.finish())
}

/// The units of the W and H menu, in Photoshop's order.
fn size_unit_entries() -> Vec<Entry<UnitKind>> {
    let name = |name: &str| Label::from(name.to_string());
    vec![
        Entry::new(UnitKind::Pixels, name(tl!("Pixels"))),
        Entry::new(UnitKind::Inches, name(tl!("Inches"))),
        Entry::new(UnitKind::Centimetres, name(tl!("Centimeters"))),
        Entry::new(UnitKind::Millimetres, name(tl!("Millimeters"))),
        Entry::new(UnitKind::Points, name(tl!("Points"))),
        Entry::new(UnitKind::Picas, name(tl!("Picas"))),
        Entry::new(UnitKind::Percent, name(tl!("Percent"))),
    ]
}

// PLAN: the `RulerText` construction below repeats `panels/layer_props_ui.rs` `ruler_text` (private there); panels-w36 owns the file and should expose one helper for both callers.
/// The rulers' text for X and Y: the Units & Rulers unit at the document's resolution, with
/// Percent measured against the document's width and height.
fn transforms_smart_object(app: &PhotocraftApp, t: &crate::state::FreeTransform) -> bool {
    t.layers.is_empty()
        && !t.selection
        && t.target.is_none()
        && t.path.is_none()
        && t.content_aware.is_none()
        && app
            .session
            .active()
            .and_then(|st| st.doc.layer(photocraft_doc::LayerId(t.layer)))
            .is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Smart(_)))
}

fn ruler_texts(app: &PhotocraftApp) -> (RulerText, RulerText) {
    let ur = &app.session.prefs().units_and_rulers;
    let dpi = app.session.active().map_or(72.0, |s| f64::from(s.doc.resolution_dpi));
    let ppi = ur.point_size.per_inch();
    let (dw, dh) = app.session.active().map_or((1.0, 1.0), |s| (f64::from(s.doc.size.width), f64::from(s.doc.size.height)));
    let text = |extent: f64| {
        let unit = ur.rulers;
        RulerText::new(RulerUnits::new(unit.from_px(1.0, dpi, extent, ppi), Ticks::decimal(unit == Unit::Pixels)), crate::prefs::unit_kind(unit))
    };
    (text(dw), text(dh))
}

/// The Warp menu's styles in Photoshop's order: None, Custom and the presets, then Cylinder
/// (#4112). Over type, None and Cylinder are not offered and Custom is listed greyed (#3004: Warp
/// Text has neither Custom nor Cylinder; #12499: the reference lists Custom greyed and no None),
/// and a cylinder has no splits or grid (its handles are its own).
pub(super) fn style_entries() -> Vec<WarpStyleEntry> {
    let entry = |s: WarpStyle| WarpStyleEntry::new(s.id(), s.label()).preset(s.is_preset());
    WarpStyle::all()
        .map(|s| match s {
            WarpStyle::None => entry(s).over_type(false),
            WarpStyle::Custom => entry(s).greyed_over_type(true),
            _ => entry(s),
        })
        .chain(std::iter::once(entry(WarpStyle::Cylinder).over_type(false).splits(false)))
        .collect()
}

/// What the warp group shows for the session's warp.
pub(super) fn warp_values(w: &SessionWarp) -> WarpFieldValues {
    let mut values = WarpFieldValues::new(w.warp.style.id());
    values.vertical = w.warp.vertical;
    values.bend = w.warp.bend;
    values.horizontal = w.warp.h_distort;
    values.vertical_distortion = w.warp.v_distort;
    values.grid = WarpGridChoice::of(&w.mesh);
    values
}

/// The cylinder the Warp menu starts with over the box `b`; `None` for a box too thin for one.
fn cylinder_default(b: [f64; 4]) -> Option<Warp> {
    (b[2] > b[0] && b[3] > b[1]).then(|| Warp::cylinder(&CylinderValues::for_box(b).to_array(), b)).flatten()
}

/// Applies one edit of the warp group to the session's warp. Each edit reads the warp as the
/// edits before it left it.
fn warp_edit(app: &mut PhotocraftApp, edit: WarpFieldsEdit) {
    let Some(w) = app.ui.transform.as_ref().and_then(|t| t.session.warp()).map(|w| w.warp.clone()) else { return };
    let b = w.bounds;
    let preset = w.style.is_preset();
    let next = match edit {
        WarpFieldsEdit::Split(s) => {
            if let Some(pv) = app.transform_preview.as_mut() {
                pv.split = s;
            }
            return;
        }
        WarpFieldsEdit::Grid(n) => {
            let _ = edit_session_warp(app, "edit.transform.warpGrid", &json!({ "size": n }));
            return;
        }
        WarpFieldsEdit::Style(key) => {
            let Some(style) = WarpStyle::parse(&key) else { return };
            let on_type = warps_type(app);
            match style {
                WarpStyle::Custom => Warp::custom(w.to_mesh(1, 1), b),
                WarpStyle::None if on_type => Warp::none(b),
                WarpStyle::None => Warp::custom(BezierMesh::identity(b, 1, 1), b),
                // A box too thin for a cylinder keeps its shape.
                WarpStyle::Cylinder => cylinder_default(b).unwrap_or_else(|| Warp::custom(w.to_mesh(1, 1), b)),
                s => Warp { style: s, bend: if preset { w.bend } else { 50.0 }, ..Warp::none(b) },
            }
        }
        // The orientation and the fields act on a preset style only.
        _ if !preset => return,
        WarpFieldsEdit::Orientation { vertical, .. } => Warp { vertical, ..w },
        WarpFieldsEdit::Bend(event) => match event.landed() {
            Some(v) => Warp { bend: *v, ..w },
            None => return,
        },
        WarpFieldsEdit::Horizontal(event) => match event.landed() {
            Some(v) => Warp { h_distort: *v, ..w },
            None => return,
        },
        WarpFieldsEdit::Vertical(event) => match event.landed() {
            Some(v) => Warp { v_distort: *v, ..w },
            None => return,
        },
        _ => return,
    };
    set_warp(app, next);
}

/// Back to the untouched box: the default one-patch grid over the box, no bend (over type, Arc at
/// Bend 0, as Warp opens there, #12499). One undo step through the session, and no Split tool armed.
pub fn reset_warp(app: &mut PhotocraftApp) {
    let Some((b, on_type)) = app.ui.transform.as_ref().and_then(|t| t.session.warp()).map(|w| (w.warp.bounds, w.on_type)) else { return };
    set_warp(app, if on_type { Warp { style: WarpStyle::Arc, ..Warp::none(b) } } else { Warp::custom(BezierMesh::identity(b, 1, 1), b) });
    if let Some(pv) = app.transform_preview.as_mut() {
        pv.split = None;
    }
}
