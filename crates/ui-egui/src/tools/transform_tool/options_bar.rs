use craft::behavior::geometry::TransformMode;
use craft::behavior::kurbo::Point;
use craft::behavior::{IconId, RulerUnits, Ticks};
use craft::draw::ui::transform::{BarSlot, TransformBar, TransformEdit, TransformGroups, TransformPhase, TransformRequest};
use craft::imaging::ui::warp::{CylinderValues, WarpFieldValues, WarpFields, WarpFieldsEdit, WarpFieldsOutput, WarpGridChoice, WarpStyleEntry};
use craft::theme::Srgba;
use craft::ui::buttons::{IconButton, PopupMark};
use craft::ui::canvas::RulerText;
use craft::ui::choice::{Checkbox, Radio, RadioGroup};
use craft::ui::contract::{Bind, Entry, PopupKind, Props as _, Show as _, ShowContainer as _, clicked};
use craft::ui::display::{Divider, Text};
use craft::ui::layout_components::Row;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::pickers::Select;
use craft::ui::popover::Popover;
use craft::ui::runtime::env::{Env, Label, UnitKind};
use craft::ui::runtime::{focus, overlay};
use craft::ui::text::RangeAlert;
use photocraft_engine::prefs::Unit;

use super::begin::{apply_edit, depth_unavailable_interpolations, enter_warp, warp_refusal, warps_type};
use super::commit::{apply_box, cancel};
use super::warp::{change_grid, grid_refusal, set_reset_warp, set_warp};
use super::{BezierMesh, PhotocraftApp, Warp, WarpStyle, json};
use crate::dialogs::filter_dialog::warp_text_styles;
use crate::option_cells::number;
use crate::state::{MadeLayer, SessionWarp, WarpGuideColor, WarpGuideOptions, WarpGuideShow};

/// Free Transform's options bar: the framework's [`TransformBar`] over the open session. The bar
/// reports edits and the app applies them in the order they came; the persisted choices (unit,
/// aspect link, interpolation and relative position) go to `tool_options.transform`. The
/// reference point's visibility is shared with Preferences › Tools.
///
/// A place (#14113) shows the reference application's place layout: no H/V skew or
/// Interpolation, and an Anti-alias check right after the angle field, live only for a PDF source. It takes the
/// smart-object spot (`after_fields`, #17883), so it stays put for a later Free Transform of the same layer.
///
/// Content-Aware Scale shows the reference point, position and size groups and its own Amount and
/// Protect group. The Warp phase shows the warp group in place of the fields. Each pass applies
/// only the edits its own bar reported: a second pass of a frame gets no input events, so it
/// reports none.
pub fn options_bar(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    // The bar reads a copy of the session; its edits are applied to the open one after `show`.
    let Some(t) = app.ui.transform.as_mut() else { return };
    let place = t.made == Some(MadeLayer::Place);
    let now = ui.input(|i| i.time);
    // A place turns the reference point on for its own box (#14113), so its session keeps its own
    // state; a toggle there still goes to the preference below. Other boxes follow the preference.
    let reference_point = if place { t.session.reference_point() } else { app.session.prefs().tools.show_reference_point };
    if t.session.reference_point() != reference_point {
        t.session.apply(TransformEdit::ReferencePoint(reference_point), now);
    }
    let t = t.clone();
    let ctx = ui.ctx().clone();
    // A closed Warp list or Content-Aware Scale's Protect list hands the keys back to the canvas (#27757, #30932).
    let popup_picked = (t.session.warp().is_some() || t.content_aware.is_some()) && bar_popup_closed(ui);
    let popup_open = !overlay::open_popups(&ctx).is_empty();
    let (x_text, y_text) = ruler_texts(app);
    let position_zero = position_zero(app, &t);
    let units = size_unit_entries();
    // A copy too, so the Content-Aware Scale group can borrow the app while the bar holds it.
    let mut settings = app.ui.tool_options.transform.clone();
    settings.show_reference_point = reference_point;
    // Content-Aware Scale shows its own link, not the one Free Transform remembers (#30922).
    let session_link = t.content_aware.as_ref().map(|o| o.aspect_linked);
    if let Some(linked) = session_link {
        settings.aspect_linked = linked;
    }
    let styles = style_entries();
    let split = app.transform_preview.as_ref().and_then(|pv| pv.split);
    let mut warp_out = WarpFieldsOutput::default();
    // Held outside the bar's block: the warp slot borrows them for as long as the bar lives.
    let warp = t.session.warp().map(|w| (warp_values(w), w.on_type));
    let anti_alias_id = egui::Id::unique("photocraft-place-anti-alias").with(t.id);
    let anti_alias = ctx.data(|d| d.get_temp::<bool>(anti_alias_id)).unwrap_or(true);
    let pdf = place && placed_pdf(app, t.layer);
    let mut anti_alias_picked = None;
    // The guide-line options as a copy: the popup edits the copy while the bar holds the app, and
    // the bar writes it back after its show (#12501).
    let mut guides = app.ui.tool_options.warp_guides;
    let mut guide_alert: Option<RangeAlert> = None;
    let smart_object_bar = shows_smart_object_bar(app, &t);
    // Several layers or a group keep the warp switch greyed in its place, as the reference does (#18499); a lone mask
    // or channel and Content-Aware Scale keep it hidden.
    let warp_greyed = t.content_aware.is_none() && warp_refusal(app).is_some();
    // A 32-bit document lists Bicubic greyed; the session opened at Bilinear in its place (#17881).
    let unavailable = depth_unavailable_interpolations(app, t.target.as_ref());
    let out = {
        let mut bar = TransformBar::new(Label::from(tl!("Free Transform").to_string()), &t.session, Bind::bound(&mut settings))
            .units(x_text, y_text)
            .position_decimals(position_decimals)
            .position_zero(position_zero)
            .size_units(&units)
            .unavailable_interpolations(unavailable)
            .warp_switch_greyed(warp_greyed);
        if t.content_aware.is_some() {
            // `TransformGroups` is non-exhaustive: start from none and switch the shown groups on.
            let mut groups = TransformGroups::NONE;
            groups.reference = true;
            groups.position = true;
            groups.size = true;
            bar = bar.groups(groups).extra(BarSlot::new(|ui| crate::cas_transform::fields(app, ui, &t)));
        } else if place {
            let mut groups = TransformGroups::ALL;
            groups.skew = false;
            groups.interpolation = false;
            bar = bar.groups(groups).after_fields(BarSlot::new(|ui| {
                let check = Checkbox::new(Bind::given(anti_alias)).label(tl!("Anti-alias").to_owned()).enabled(pdf).show(ui);
                anti_alias_picked = check.value().copied();
            }));
        }
        if !place && smart_object_bar {
            // A smart object has no skew fields and no Interpolation menu in Free Transform, Skew, Distort and Perspective;
            // a greyed Anti-alias box follows the angle instead (#17883, #25394). The handles still skew it. A place has its
            // own Anti-alias box (#14113).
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
        focus::focus_in_run(&ctx, || bar.show(ui))
    };
    let (out, bar_focus) = out;
    if let Some(on) = anti_alias_picked {
        ctx.data_mut(|d| d.insert_temp(anti_alias_id, on));
    }
    // The framework returns the checkbox through a session edit as well as its settings.
    settings.show_reference_point = app.ui.tool_options.transform.show_reference_point;
    if let Some(shown) = session_link {
        // The session keeps the click; the remembered link stays as it was.
        if settings.aspect_linked != shown
            && let Some(options) = app.ui.transform.as_mut().and_then(|t| t.content_aware.as_mut())
        {
            options.aspect_linked = settings.aspect_linked;
        }
        settings.aspect_linked = app.ui.tool_options.transform.aspect_linked;
    }
    if settings != app.ui.tool_options.transform {
        app.ui.tool_options.transform = settings;
    }
    if guides != app.ui.tool_options.warp_guides {
        app.ui.tool_options.warp_guides = guides;
    }
    if let Some(alert) = guide_alert.as_ref() {
        crate::option_cells::range_alert(app, ui, alert);
    }
    for mut edit in out.edits {
        if let Some(current) = app.ui.transform.as_ref().filter(|t| t.content_aware.is_some())
            && !crate::cas_transform::keep_valid_size(current, &mut edit)
        {
            continue;
        }
        if let TransformEdit::ReferencePoint(show) = edit {
            if app.run("prefs.set", json!({"path": "tools.showReferencePoint", "value": show})).is_err() {
                continue;
            }
            ctx.request_repaint();
        }
        let request = apply_edit(app, edit, now);
        if let Some(TransformRequest::NeedWarp { .. }) = request
            && let Err(error) = enter_warp(app, &ctx)
        {
            app.ui.status = error;
        }
    }
    // A click on one of the Warp group's buttons leaves the key focus on it, where Enter would press it again. A button
    // pressed with the keyboard keeps the focus, so the bar stays usable by keyboard.
    let button_pressed = out.reset_warp || warp_out.edits.iter().any(|edit| matches!(edit, WarpFieldsEdit::Split(_) | WarpFieldsEdit::Orientation { .. }));
    let hand_over = popup_picked || (button_pressed && ctx.input(|i| i.pointer.any_released()));
    for edit in warp_out.edits {
        warp_edit(app, edit);
    }
    if out.reset_warp {
        reset_warp(app);
    }
    if hand_over && let Some(transform) = app.ui.transform.as_mut() {
        // The canvas takes the keys once no popup or dialog is up, so the next Enter applies the warp (#27757).
        transform.canvas_focus_pending = true;
        ctx.request_repaint();
    }
    if out.apply && !app.properties_transform_holds_enter {
        match app.ui.transform.as_ref().filter(|t| t.session.warp().is_some()).map(|t| t.id) {
            // After the canvas has read its keys: an arrow pressed with Enter belongs to the warp.
            Some(session) => {
                app.warp_apply_waits = Some(session);
                ctx.request_repaint();
            }
            None => apply_box(app),
        }
    } else if out.discard {
        cancel(app);
    } else if bar_focus.is_some() && !popup_open && crate::window_keys::take_escape(&ctx) {
        // A focused button or closed list has no use for Escape, so it is the session's, as on the canvas (#29240). A
        // text field keeps its own, and an open list or popup closes first.
        super::escape(app);
    }
}

/// Whether the placed layer `layer` is a smart object whose source is a PDF (embedded bytes, or a
/// linked `.pdf` file): the place's Anti-alias check is live only for it.
fn placed_pdf(app: &PhotocraftApp, layer: u64) -> bool {
    let Some(layer) = app.session.active().and_then(|st| st.doc.layer(photocraft_doc::LayerId(layer))) else { return false };
    match &layer.content {
        photocraft_doc::LayerContent::Smart(so) => match &so.source {
            photocraft_doc::SmartSource::Embedded { bytes, .. } => bytes.starts_with(b"%PDF-"),
            photocraft_doc::SmartSource::Linked { path } => std::path::Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")),
        },
        _ => false,
    }
}

/// Whether a list or popup opened from the Warp bar was open when the bar last ran.
#[derive(Clone, Copy, Default)]
struct BarPopupOpen(bool);

/// The window's last press, as far as it can have closed a list of the Warp bar.
#[derive(Clone, Copy, Default)]
enum LastPress {
    /// Enter or Space, the keys that press a row or a list's button.
    Pick,
    /// A pointer press: its viewport, where it landed and whether that was in an open popup.
    Pointer { viewport: egui::ViewportId, at: egui::Pos2, in_popup: bool },
    /// Any other key (Escape backs out of a list, Tab leaves it), or no press yet.
    #[default]
    Other,
}

/// Notes the frame's last press for [`bar_popup_closed`]. It reads the raw input before the frame: an open list takes
/// its keys before the bar runs, and closes a pass or two later. The popups are the ones the press lands on.
pub(crate) fn note_press(ctx: &egui::Context, input: &egui::RawInput) {
    let last = input.events.iter().rev().find_map(|event| match event {
        egui::Event::Key { key: egui::Key::Enter | egui::Key::Space, pressed: true, .. } => Some(LastPress::Pick),
        egui::Event::Key { pressed: true, .. } => Some(LastPress::Other),
        egui::Event::PointerButton { pos, pressed: true, .. } => {
            let in_popup = overlay::open_popups(ctx).iter().any(|(.., popup)| popup.contains(*pos));
            Some(LastPress::Pointer { viewport: input.viewport_id, at: *pos, in_popup })
        }
        _ => None,
    });
    if let Some(press) = last {
        ctx.data_mut(|data| {
            data.insert_temp(egui::Id::unique("pc-warp-bar-press"), press);
            // Any new press ends the pick before it.
            data.remove_temp::<u64>(egui::Id::unique("pc-popup-click"));
        });
    }
    // The press or release of a click in a popup, for `popup_just_clicked`.
    if input.events.iter().any(|event| matches!(event, egui::Event::PointerButton { .. })) {
        let pass = ctx.cumulative_pass_nr();
        ctx.data_mut(|data| {
            let press = data.get_temp::<LastPress>(egui::Id::unique("pc-warp-bar-press"));
            if matches!(press, Some(LastPress::Pointer { in_popup: true, .. })) {
                data.insert_temp(egui::Id::unique("pc-popup-click"), pass);
            }
        });
    }
}

/// The passes a list may take to report the row a click picked.
const PICK_PASSES: u64 = 4;

/// Whether the pointer has just clicked in an open popup, so a change that arrives now is a pick from it.
pub(crate) fn popup_just_clicked(ctx: &egui::Context) -> bool {
    let clicked = ctx.data(|data| data.get_temp::<u64>(egui::Id::unique("pc-popup-click")));
    clicked.is_some_and(|pass| ctx.cumulative_pass_nr().saturating_sub(pass) <= PICK_PASSES)
}

/// Whether a list or popup opened from this bar (Grid, Warp, the guide-line gear) has closed since the bar last ran, by
/// Enter, Space or a press in a popup or the bar. Any other close leaves the key focus alone: it stays where Escape, Tab
/// or a press elsewhere put it.
fn bar_popup_closed(ui: &egui::Ui) -> bool {
    let bar = ui.max_rect();
    let viewport = ui.ctx().viewport_id();
    let open = overlay::open_popups(ui.ctx()).iter().any(|(_, anchor, _)| bar.intersects(*anchor));
    ui.data_mut(|data| {
        let was = std::mem::replace(data.get_temp_mut_or_default::<BarPopupOpen>(egui::Id::unique("pc-warp-bar-popup")), BarPopupOpen(open));
        let by_pick = match data.get_temp::<LastPress>(egui::Id::unique("pc-warp-bar-press")).unwrap_or_default() {
            LastPress::Pick => true,
            LastPress::Pointer { viewport: pressed_in, at, in_popup } => pressed_in == viewport && (in_popup || bar.contains(at)),
            LastPress::Other => false,
        };
        was.0 && !open && by_pick
    })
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
                guides.set_show(picked);
            }
        });
    });
}

/// A key of what the bar shows of the open session: the box, its skew, the phase, the mode, the interpolation, the
/// reference point, whether it is a place (#14113), the Warp group's values and the armed split. A drag on the canvas, or
/// a mode picked from the box's right-click menu (#22318), changes them without a command, so the options bar's content
/// version holds this key.
pub(crate) fn bar_key(app: &PhotocraftApp) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let t = app.ui.transform.as_ref()?;
    let s = &t.session;
    let state = s.state();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for p in state.quad.iter().chain([&state.pivot]) {
        (p.x.to_bits(), p.y.to_bits()).hash(&mut hasher);
    }
    (s.skew_v().to_bits(), s.phase(), s.current_mode(), s.interpolation(), s.reference_point(), s.allows(), t.made == Some(MadeLayer::Place)).hash(&mut hasher);
    if let Some(w) = s.warp() {
        let v = warp_values(w);
        (v.style, v.vertical, v.bend.to_bits(), v.horizontal.to_bits(), v.vertical_distortion.to_bits(), v.grid, w.on_type).hash(&mut hasher);
    }
    app.transform_preview.as_ref().and_then(|pv| pv.split).hash(&mut hasher);
    Some(hasher.finish())
}

/// What decides how the bar lays out, of what [`bar_key`] holds: the phase, the mode (a smart object's Free Transform
/// bar has no skew fields, #22318), the interpolation, the reference point, what the session allows, the Warp group's
/// choices and the armed split. Not the values its number fields show (the box, its skew, the Warp group's amounts),
/// which a drag changes in every frame (#21698).
pub(crate) fn bar_layout_key(app: &PhotocraftApp) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let t = app.ui.transform.as_ref()?;
    let s = &t.session;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (s.phase(), s.current_mode(), s.interpolation(), s.reference_point(), s.allows()).hash(&mut hasher);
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

/// Whether the bar is a lone smart object's, without the Interpolation menu: Free Transform, Skew, Distort and Perspective.
/// Scale and Rotate show the menu there too.
fn shows_smart_object_bar(app: &PhotocraftApp, t: &crate::state::FreeTransform) -> bool {
    transforms_smart_object(app, t)
        && matches!(t.session.current_mode(), TransformMode::Free | TransformMode::Skew | TransformMode::Distort | TransformMode::Perspective)
}

/// Whether a lone smart object's bar has no Interpolation menu: its bar in Free Transform, Skew, Distort and Perspective,
/// and the Warp phase in any mode, whose bar holds the Warp fields only.
pub(super) fn hides_interpolation_menu(app: &PhotocraftApp, t: &crate::state::FreeTransform) -> bool {
    shows_smart_object_bar(app, t) || (transforms_smart_object(app, t) && t.session.phase() == TransformPhase::Warp)
}

/// Where X and Y count from: the active artboard's corner for a path's box (#28379), else the canvas corner. A layer
/// inside an artboard and a painting symmetry were not measured and keep the canvas corner.
fn position_zero(app: &PhotocraftApp, t: &crate::state::FreeTransform) -> Point {
    let path = t.path.as_ref().is_some_and(|params| params.get("symmetry").is_none());
    let board = app.session.active().filter(|_| path).and_then(|st| st.doc.layer(st.active_layer?)?.artboard());
    board.map_or(Point::ZERO, |board| Point::new(f64::from(board.rect.x0), f64::from(board.rect.y0)))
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

/// The most decimals X and Y show: two in pixels, so a reference point on half a pixel reads as it is (#25396, #28332);
/// the other ruler units keep their own.
fn position_decimals(kind: UnitKind) -> usize {
    if kind == UnitKind::Pixels { 2 } else { *kind.decimals().end() }
}

/// The Warp menu's styles in Photoshop's order: Custom and the presets, then Cylinder (#4112).
/// The list has no None (#12500: the reference starts it at Custom; a None warp reads as Custom,
/// [`warp_values`]). Over type, Cylinder is not offered and Custom is listed greyed (#3004: Warp
/// Text has neither Custom nor Cylinder; #12499: the reference lists Custom greyed and no None),
/// and a cylinder has no splits or grid (its handles are its own).
pub(super) fn style_entries() -> Vec<WarpStyleEntry> {
    let entry = |s: WarpStyle| WarpStyleEntry::new(s.id(), s.label()).preset(s.is_preset());
    // The icons and groups of the reference's menu, shared with Warp Text (#29007).
    let entry = |s: WarpStyle| entry(s).icon(warp_text_styles::style_icon(s)).starts_group(warp_text_styles::starts_transform_group(s));
    WarpStyle::all()
        .filter(|s| *s != WarpStyle::None)
        .map(|s| match s {
            WarpStyle::Custom => entry(s).greyed_over_type(true),
            _ => entry(s),
        })
        .chain(std::iter::once(entry(WarpStyle::Cylinder).over_type(false).splits(false)))
        .collect()
}

/// What the warp group shows for the session's warp. Off type a None warp (a saved file, a
/// command) shows as Custom, the untouched grid it is: the menu has no None (#12500).
pub(super) fn warp_values(w: &SessionWarp) -> WarpFieldValues {
    let style = if !w.on_type && w.warp.style == WarpStyle::None { WarpStyle::Custom } else { w.warp.style };
    let mut values = WarpFieldValues::new(style.id());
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
            if let Err(error) = change_grid(app, n, n) {
                crate::dialogs::alerts::report_error(app, error);
            }
            return;
        }
        // Grid › Custom… asks for the columns and rows first (#12502).
        WarpFieldsEdit::CustomGrid => {
            open_custom_grid(app);
            return;
        }
        WarpFieldsEdit::Style(key) => {
            let Some(style) = WarpStyle::parse(&key) else { return };
            let on_type = warps_type(app);
            match style {
                WarpStyle::Custom => Warp::custom(w.to_mesh(1, 1), b).with_corners(&w.corners),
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
    set_reset_warp(app, if on_type { Warp { style: WarpStyle::Arc, ..Warp::none(b) } } else { Warp::custom(BezierMesh::identity(b, 1, 1), b) });
    if let Some(pv) = app.transform_preview.as_mut() {
        pv.split = None;
    }
}

/// The Custom Grid Size dialog's key: it sizes the grid of the warp being edited and is not
/// `edit.transform.warpGrid`'s own form, so it carries a key of its own.
pub(crate) const CUSTOM_GRID: &str = "transform.warpCustomGrid";
const COLUMNS: &str = "columns";
const ROWS: &str = "rows";
/// The reference's Custom Grid Size range and default, for both fields.
const CUSTOM_GRID_RANGE: (f64, f64) = (1.0, 50.0);
const CUSTOM_GRID_DEFAULT: f64 = 3.0;

/// Whether `key` is the Custom Grid Size dialog's.
pub(crate) fn owns_custom_grid(key: &str) -> bool {
    key == CUSTOM_GRID
}

/// Grid › Custom… (#12502): the Custom Grid Size dialog, Columns 3 and Rows 3, whole numbers 1…50.
/// A value typed past the range takes the closest end with the "Closest value inserted" alert,
/// titled with the dialog's name. Each open starts at 3 × 3 (what the dialog remembers was not measured).
fn open_custom_grid(app: &mut PhotocraftApp) {
    let row = |key: &str, label: &str| {
        let kind = ParamKind::number(Some(CUSTOM_GRID_RANGE.0), Some(CUSTOM_GRID_RANGE.1), CUSTOM_GRID_DEFAULT, 1.0, 0);
        Param::new(key, tl!(label).to_string(), kind).not_remembered().whole_only()
    };
    let rows = vec![row(COLUMNS, "Columns:"), row(ROWS, "Rows:")];
    let fields = DialogFields::from_pairs([(COLUMNS, FieldValue::Number(CUSTOM_GRID_DEFAULT)), (ROWS, FieldValue::Number(CUSTOM_GRID_DEFAULT))]);
    crate::dialogs::params::open_param_unsaved(app, CUSTOM_GRID, fields, serde_json::Value::Null, move |fields: &mut DialogFields| {
        ParamDialog::new(CUSTOM_GRID, tl!("Custom Grid Size"), rows.clone()).values(Bind::bound(fields))
    });
}

/// The columns and rows the Custom Grid Size dialog's `fields` give, whole numbers within the dialog's range.
fn custom_grid_counts(fields: &DialogFields) -> Option<(usize, usize)> {
    let count = |key: &str| fields.number(key).filter(|n| n.is_finite()).map(|n| n.round().clamp(CUSTOM_GRID_RANGE.0, CUSTOM_GRID_RANGE.1) as usize);
    Some((count(COLUMNS)?, count(ROWS)?))
}

/// The command OK in the Custom Grid Size dialog runs, with its values, for the automation policy to judge when the
/// dialog is confirmed (the dialog's own key is no command); `None` for fields that give no grid.
pub(crate) fn custom_grid_command(fields: serde_json::Value) -> Option<(String, serde_json::Value)> {
    let (columns, rows) = custom_grid_counts(&serde_json::from_value::<DialogFields>(fields).ok()?)?;
    Some(("edit.transform.warpGrid".to_owned(), json!({ "columns": columns, "rows": rows })))
}

/// Judges OK in Custom Grid Size before it closes: a grid change that has to ask while another question is open is
/// refused with the reason under the rows, so the dialog stays open and nothing is dropped.
pub(crate) fn check_custom_grid(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    let Some((columns, rows)) = custom_grid_counts(&result.fields) else { return Ok(()) };
    grid_refusal(app, columns, rows).map_or(Ok(()), |reason| Err(Label::from(reason)))
}

/// OK in Custom Grid Size: an even columns × rows grid over the warp being edited, as one step of
/// the transform session ([`change_grid`]). Cancel never gets here and changes nothing.
pub(crate) fn run_custom_grid(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let Some((columns, rows)) = custom_grid_counts(&result.fields) else {
        crate::dialogs::alerts::report_error(app, "the Custom Grid Size dialog has no columns or rows");
        return;
    };
    if let Err(error) = change_grid(app, columns, rows) {
        crate::dialogs::alerts::report_error(app, error);
    }
}

#[cfg(test)]
#[path = "warp_bend_decimal_tests.rs"]
mod warp_bend_decimal_tests;

#[cfg(test)]
#[path = "warp_custom_grid_dialog_tests.rs"]
mod warp_custom_grid_dialog_tests;

#[cfg(test)]
#[path = "warp_grid_change_tests.rs"]
mod warp_grid_change_tests;

#[cfg(test)]
#[path = "interpolation_label_tests.rs"]
mod interpolation_label_tests;

#[cfg(test)]
#[path = "place_options_bar_tests.rs"]
mod place_options_bar_tests;

#[cfg(test)]
#[path = "warp_style_menu_tests.rs"]
mod warp_style_menu_tests;

#[cfg(test)]
#[path = "warp_bar_enter_tests.rs"]
mod warp_bar_enter_tests;
