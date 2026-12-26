//! The type layer's contextual task bar: a compact floating bar left-aligned under the type layer's bounds, while
//! its text is edited and while the layer is selected with any other tool.
//!
//! Left to right:
//! 1. the grip (the widget's);
//! 2. font family picker, whose hovered family previews on the text;
//! 3. font size field, held to the engine's type size range (an entry outside it is clamped, with the range alert);
//! 4. text colour swatch, disabled while type mask text is edited;
//! 5. Left / Center / Right alignment toggles, the active one shown on;
//! 6. Dynamic Text toggle, on while the layer is Dynamic Text ([`super::dynamic_text`]);
//! 7. More text options: a popover with Leading (Auto when empty), Tracking, Faux Bold, Faux Italic and Underline;
//! 8. the ⋯ menu: More Properties, then the widget's Hide bar, Reset bar position and Pin bar position.
//!
//! Shown when Window → Contextual Task Bar is on, there is an active document and no dialog is open, and either
//! - a text-edit session is live and a Type-family tool is active: the bar is for the edited layer; or
//! - exactly one layer is selected and it is a type layer, the tool is not Crop, no transform is open and the
//!   Adjustment Brush's own bar is not showing: the bar is for that layer.

use craft::behavior::kurbo::Point;
use craft::behavior::overlay::{Align, Side};
use craft::behavior::{EditEvent, IconId};
use craft::font_manager::picker::FontPicker;
use craft::text::ui::character::{CharacterChange, CharacterWords};
use craft::theme::Srgba;
use craft::ui::buttons::{IconButton, ToggleButton};
use craft::ui::canvas_controls::{TaskBar, TaskBarCx, TaskBarHang};
use craft::ui::choice::Swatch;
use craft::ui::contract::{Bind, LabelScheme, PopupKind, Props as _, Show as _, ShowContainer as _, clicked};
use craft::ui::display::Divider;
use craft::ui::form::{Field, FieldGroup};
use craft::ui::layout_components::Row;
use craft::ui::popover::Popover;
use craft::ui::primitives::MixedMark;
use craft::ui::runtime::env::{Env, Label};
use craft::ui::text::{NumberField, NumberValue, RangeAlert};
use photocraft_engine::type_cmds::{LEADING_MAX_PT, LEADING_MIN_PT, TRACKING_MAX, TRACKING_MIN, TYPE_SIZE_MAX_PT, TYPE_SIZE_MIN_PT};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::{TaskBarContext, Tool};

/// The More text options button's icon.
const MORE_OPTIONS_ICON: &str = "adjustments";

/// Whether the More text options popover is open, kept by the framework per viewer.
#[derive(Clone, Copy, Default)]
struct MoreOptionsOpen(bool);

/// The type layer the bar is for: the edited layer while a text edit is live, else the one selected layer when it is
/// a type layer (see the module docs for the conditions).
fn target(app: &PhotocraftApp) -> Option<u64> {
    if !app.ui.panels.context_task_bar || app.dialog_open() {
        return None;
    }
    let st = app.session.active()?;
    if let Some(ed) = &app.ui.text_edit {
        return app.ui.tool.is_type().then_some(ed.layer);
    }
    // The Crop tool and a transform box have bars of their own; the Adjustment Brush's bar takes the place of this one
    // so two bars never show at once.
    if app.ui.tool == Tool::Crop || app.ui.transform.is_some() || app.transform_preview.is_some() || crate::tools::adjustment_brush::task_bar_eligible(app) {
        return None;
    }
    let [id] = st.selected_layers() else { return None };
    super::text_layer(&st.doc, *id)?;
    Some(id.0)
}

/// Returns true when the bar's conditions are met (guards `ui.inspect` too).
pub fn eligible(app: &PhotocraftApp) -> bool {
    target(app).is_some() && !crate::view_cmds::chrome_hiding(app)
}

/// Screen rect that anchors the bar: type layer `layer`'s bounding box in document coordinates.
/// For box text, uses the box's four corners; for area text, the bounds of its Type Path; for point text, unions all
/// line extents.
fn text_anchor(app: &mut PhotocraftApp, layer: u64) -> Option<[Point; 4]> {
    use photocraft_doc::text::TextShape;

    let id = super::LayerId(layer);
    let (l, aff, _) = super::layout::layout(app, id)?;

    let to_doc = |x: f32, y: f32| -> Point {
        let p = aff.apply(photocraft_geom::Point::new(f64::from(x), f64::from(y)));
        Point::new(p.x, p.y)
    };

    let (shape, vertical) = app
        .session
        .active()
        .and_then(|s| super::text_layer(&s.doc, id).map(|t| (t.shape.clone(), t.orientation == photocraft_doc::text::Orientation::Vertical)))
        .unzip();
    let vertical = vertical.unwrap_or(false);
    // Area text hangs the bar from the bounds of its Type Path, as a box does: the laid-out lines can end well above the
    // path's lower anchors, which Direct Selection must still reach. A path that layout does not accept as an area (no
    // closed subpath, no extent, a point beyond the coordinate limit) lays out as point text, so it, like a path with no
    // usable bounds, falls back to the lines.
    if let Some(TextShape::Area { path }) = &shape
        && photocraft_text::area::AreaShape::new(path, vertical).is_some()
        && let Some((x0, y0, x1, y1)) = photocraft_text::area::path_bounds(path)
    {
        let [x0, y0, x1, y1] = [x0, y0, x1, y1].map(|v| v as f32);
        return Some([to_doc(x0, y0), to_doc(x1, y0), to_doc(x1, y1), to_doc(x0, y1)]);
    }

    match shape {
        Some(TextShape::Box { x, y, width, height }) => Some([to_doc(x, y), to_doc(x + width, y), to_doc(x + width, y + height), to_doc(x, y + height)]),
        _ => {
            let mut min_x = f32::INFINITY;
            let mut min_y = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            let mut max_y = f32::NEG_INFINITY;
            for ln in &l.lines {
                let (x0, x1) = (ln.x0, ln.x1.max(ln.x0 + 1.0));
                let (y0, y1) = (ln.baseline - ln.ascent, ln.baseline + ln.descent);
                let (tx0, ty0) = l.to_text(x0, y0);
                let (tx1, ty1) = l.to_text(x1, y1);
                min_x = min_x.min(tx0).min(tx1);
                max_x = max_x.max(tx0).max(tx1);
                min_y = min_y.min(ty0).min(ty1);
                max_y = max_y.max(ty0).max(ty1);
            }
            if min_x.is_finite() && min_y.is_finite() {
                Some([to_doc(min_x, min_y), to_doc(max_x, min_y), to_doc(max_x, max_y), to_doc(min_x, max_y)])
            } else {
                None
            }
        }
    }
}

/// Shows the bar left-aligned under the target type layer, inside `area` (the canvas rect).
pub fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui, area: egui::Rect) -> bool {
    // Tab and Shift+Tab take this bar down with the chrome and the dock, as the other task bars (#20092).
    if crate::view_cmds::chrome_hiding_in(app, ui) {
        return false;
    }
    let Some(layer) = target(app) else { return false };
    let Some(corners) = text_anchor(app, layer) else { return false };
    // Another text layer or document is a new context: an unpinned bar goes back to automatic placement.
    if let Some(doc) = app.session.active().map(|d| d.doc.id.0) {
        app.ui.enter_task_bar_context(TaskBarContext::Text { doc, layer });
    }
    let mut place = app.ui.panels.task_bar;
    let output = TaskBar::new(label(tl!("Contextual Task Bar")), &corners, Bind::bound(&mut place))
        .side(Side::Below, Align::Start)
        // About as far down as the reference application's bar, which leaves room under the box for a press that turns
        // it (#33075). The turning zone reaches further (`MOVE_REACH_PT`), so a press below the bar's top edge and within
        // its width is the bar's: the bar is the zone's lower limit.
        .hang_gap(TaskBarHang::ClearOfHandles)
        .leading_more_action(label(tl!("More Properties")))
        .show(ui, area, |ui, cx| {
            contents(app, ui, cx, layer);
        });
    app.ui.panels.task_bar = place;
    if output.output.hide {
        app.ui.panels.context_task_bar = false;
        return true;
    }
    let r = output.output.rect;
    app.ui.task_bar_shown = Some([r.min.x, r.min.y, r.max.x, r.max.y]);
    // More Properties brings the panel forward and never toggles it off, so its command carries `show`.
    let ctx = ui.ctx().clone();
    if output.output.leading_action
        && let Err(e) = crate::menus::invoke(app, &ctx, "window.panel.properties", json!({"show": true}))
    {
        crate::notices::error(app, e);
    }
    true
}

fn label(text: &str) -> Label {
    Label::from(text.to_string())
}

/// The alignment toggles as (align value, icon id, tooltip), top to bottom for vertical text.
fn align_buttons(vertical: bool) -> [(&'static str, &'static str, &'static str); 3] {
    if vertical {
        [
            ("left", "text_align_top", tl!("Top align text")),
            ("center", "text_align_middle", tl!("Center text")),
            ("right", "text_align_bottom", tl!("Bottom align text")),
        ]
    } else {
        [("left", "align_left", tl!("Left align text")), ("center", "align_center", tl!("Center text")), ("right", "align_right", tl!("Right align text"))]
    }
}

/// How many of the shown type unit make one stored (PostScript) point, and the unit's mark. Points are of the size
/// Units & Rulers ▸ Point/Pica Size sets (#26009).
fn type_unit(app: &PhotocraftApp) -> (f64, &'static str) {
    let units = &app.session.prefs().units_and_rulers;
    match units.type_units {
        photocraft_engine::prefs::TypeUnit::Points => (units.point_size.per_inch() / 72.0, "pt"),
        photocraft_engine::prefs::TypeUnit::Pixels => {
            let dpi = app.session.active().map_or(72.0, |d| d.doc.resolution_dpi.max(1.0));
            (f64::from(dpi) / 72.0, "px")
        }
        photocraft_engine::prefs::TypeUnit::Millimeters => (25.4 / 72.0, "mm"),
    }
}

/// The decimals a point field shows at most (as the options bar and the Character panel do, so one size reads the same
/// in all three) and the decimals [`shown_range`] rounds its ends to.
const POINT_FIELD_DECIMALS: usize = 2;

/// The range a field takes for the stored limits `min_pt..=max_pt` shown in `unit`. Points are of the size Point/Pica
/// Size sets, so a stored limit can be a number the field cannot write (0.0100375 for 0.01 under Traditional): the field
/// would clamp the very number it shows and raise the range alert. Each end of a point
/// range is therefore the nearest number the field writes, and [`stored_points`] maps a number typed at an end back to
/// the stored limit. Other units keep the exact ends.
fn shown_range(min_pt: f64, max_pt: f64, unit: f64, unit_label: &str) -> std::ops::RangeInclusive<f64> {
    let (low, high) = (min_pt * unit, max_pt * unit);
    if unit_label == "pt" {
        let scale = 10_f64.powi(POINT_FIELD_DECIMALS as i32);
        let near = |shown: f64| (shown * scale).round() / scale;
        let (low, high) = (near(low), near(high));
        if low > 0.0 && low <= high {
            return low..=high;
        }
    }
    low..=high
}

/// The stored points a number typed in a field over `range` (from [`shown_range`]) means: the stored limit for a number
/// at an end of the range, else the number over the factor. A number inside the range is held to the stored limits,
/// because the range's rounded low end can lie a little below what the factor maps to the stored minimum (0.01002 under
/// Traditional is 0.00998 stored points, which the engine refuses). A number outside the range is not held: it is the
/// field's to report. A cancelled edit passes back its starting value, which can be a size beyond a limit or just
/// inside the rounded ends: the Size field restores it over the factor alone, without this function.
fn stored_points(shown: f64, range: &std::ops::RangeInclusive<f64>, (min_pt, max_pt): (f64, f64), unit: f64) -> f64 {
    const AT_END: f64 = 1e-9;
    if (shown - *range.start()).abs() < AT_END {
        min_pt
    } else if (shown - *range.end()).abs() < AT_END {
        max_pt
    } else if range.contains(&shown) {
        (shown / unit).clamp(min_pt, max_pt)
    } else {
        shown / unit
    }
}

/// The Size field's value. With several sizes in the target the field shows only the first one, and a number typed
/// there is a change even when it equals that size: such a value never equals a typed one, so the field reports the
/// commit.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ShownSize {
    number: f64,
    first_of_mixed: bool,
}

impl NumberValue for ShownSize {
    fn number(&self) -> Option<f64> {
        Some(self.number)
    }
    fn of_number(number: f64) -> Self {
        Self { number, first_of_mixed: false }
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

/// The Size field can only give back one value on Escape. Keep the original point sizes of
/// a mixed selection, in the character offsets used by type.setStyle.
fn size_spans(app: &PhotocraftApp) -> Vec<([usize; 2], f32)> {
    let Some(text) = super::defaults::target_text(app) else { return Vec::new() };
    if text.runs.len() < 2 {
        return Vec::new();
    }
    let [start, end] = super::defaults::target(app).and_then(|(_, range)| range).unwrap_or([0, usize::MAX]);
    let mut spans: Vec<([usize; 2], f32)> = Vec::new();
    let (mut byte, mut at) = (0_usize, 0_usize);
    for run in text.char_runs() {
        let next = at + text.text[byte..byte + run.len].chars().count();
        let (a, b) = (at.max(start), next.min(end));
        if a < b {
            if let Some((range, size)) = spans.last_mut()
                && *size == run.style.size_pt
            {
                range[1] = b;
            } else {
                spans.push(([a, b], run.style.size_pt));
            }
        }
        byte += run.len;
        at = next;
        if at >= end {
            break;
        }
    }
    spans
}

/// Keep the sizes only for the active drag. On cancellation the character handler still restores
/// the tool defaults, but its single starting value must not overwrite a mixed selection.
fn preserve_mixed_sizes(app: &mut PhotocraftApp, layer: u64, target: egui::Id, event: &mut EditEvent<CharacterChange>) {
    let Some(id) = event.id() else { return };
    let key = target.with(id);
    match event {
        EditEvent::Begin { .. } => {
            let spans = size_spans(app);
            if spans.len() > 1 {
                app.ctx().data_mut(|data| data.insert_temp(key, spans));
            }
        }
        EditEvent::Commit { .. } | EditEvent::Cancel { .. } => {
            let saved = app.ctx().data_mut(|data| data.remove_temp::<Vec<([usize; 2], f32)>>(key));
            if let Some(spans) = saved
                && let EditEvent::Cancel { before, .. } = event
                && before.take().is_some()
            {
                let coalesce = app.ui.text_edit.as_ref().map(|ed| ed.session.clone()).or_else(|| crate::history_keys::coalesce("type", event));
                for (range, size) in spans {
                    let _ = app.run("type.setStyle", json!({"layer": layer, "range": range, "size": size, "coalesce": coalesce}));
                }
            }
        }
        _ => {}
    }
}

/// The bar's contents for type layer `layer`: font family, size, colour, three alignments, Dynamic Text, More text
/// options, ⋯ menu.
fn contents(app: &mut PhotocraftApp, ui: &mut egui::Ui, cx: &mut TaskBarCx<'_>, layer: u64) {
    use super::defaults::{apply, shown_scale};
    use super::fonts::{selected_style, styles};
    use super::options_bar::styles_at;

    // Current styles — font, size, colour.
    let char_style = styles_at(app).map(|(c, _)| c);
    let scale = shown_scale(app);
    let shown = char_style.as_ref().map(|c| (c.font_family.clone(), selected_style(c), c.size_pt * scale, c.color));
    let o = app.ui.tool_options.clone();
    let (mut fam, mut style, size) = match &shown {
        Some((f, s, z, _)) => (f.clone(), if s.is_empty() { "Regular".into() } else { s.clone() }, *z),
        None => (o.type_font.clone(), o.type_style.clone(), o.type_size),
    };
    let mut alert: Option<RangeAlert> = None;

    // 1. Font family: the options bar's font picker, so a hovered family previews on the text as there (#23441).
    let mut font_state = super::fonts::font_state(app);
    let pick = {
        let source = font_state.source();
        let mut field = FontPicker::new(label(tl!("Font")), Bind::bound(&mut fam), source.catalog).served(source.served).scripts(source.scripts);
        if let Some(settings) = source.settings {
            field = field.settings(settings);
        }
        if let Some(filters) = source.filters {
            field = field.filters(filters);
        }
        if let Some(text) = source.preview_text {
            field = field.preview_text(text);
        }
        field.show(ui)
    };
    super::fonts::finish_font_state(app, font_state);
    super::values::follow_family(app, crate::type_font_preview::PreviewOwner::TaskBar, pick.preview, pick.rested.as_deref());
    if let Some(picked) = pick.picked {
        fam = picked;
        let st = styles(&fam);
        // A style row picked in an expanded family names its style; a family row keeps the current style if it has it.
        let named_style = if let Some(picked_style) = pick.picked_style.filter(|s| st.contains(s)) {
            style = picked_style;
            true
        } else if !st.contains(&style) {
            style = st.first().cloned().unwrap_or_else(|| "Regular".into());
            true
        } else {
            false
        };
        let props = if named_style { json!({"font": fam, "fontStyle": style}) } else { json!({"font": fam}) };
        // The saved width and slant are compared with the family held before this pick.
        if let Some(chosen) = props.as_object() {
            super::defaults::drop_replaced_shape_defaults(app, chosen);
        }
        app.ui.tool_options.type_font = fam.clone();
        if named_style {
            app.ui.tool_options.type_style = style.clone();
        }
        apply(app, props, None);
    }

    // 2. Keep typed sizes in the field until commit (#22348), but preview the whole drag.
    // Changing the layer or starting a new edit discards the previous draft.
    let (unit, unit_label) = type_unit(app);
    let document = app.session.active_tracked().map(|st| st.source());
    let session = app.ui.text_edit.as_ref().map(|ed| ed.session.as_str());
    let size_target = egui::Id::unique("photocraft.task-bar.size").with((document, layer, session));
    let shown_size = ShownSize { number: f64::from(size) * unit, first_of_mixed: size_spans(app).len() > 1 };
    let size_range = shown_range(TYPE_SIZE_MIN_PT, TYPE_SIZE_MAX_PT, unit, unit_label);
    let mut size_field =
        NumberField::named(label(tl!("Size")), Bind::given(shown_size)).range(size_range.clone()).unit(unit_label).edit_target(size_target).commit_typed(true);
    if unit_label == "pt" {
        size_field = size_field.max_decimals(POINT_FIELD_DECIMALS);
    }
    let size_field = size_field.show(ui);
    let size_limits = (TYPE_SIZE_MIN_PT, TYPE_SIZE_MAX_PT);
    let mut changes: Vec<_> = size_field
        .edit
        .events
        .into_iter()
        .map(|event| {
            // A cancelled edit hands back the size the layer already had: restored as it was, not held to the limits.
            let cancelled = matches!(event, EditEvent::Cancel { .. });
            event.map(|value| {
                let points = if cancelled { value.number / unit } else { stored_points(value.number, &size_range, size_limits, unit) };
                CharacterChange::Size(points as f32)
            })
        })
        .collect();
    for event in &mut changes {
        preserve_mixed_sizes(app, layer, size_target, event);
    }
    super::values::apply_character_events(app, &changes);
    alert = size_field.out_of_range.or(alert);

    Divider::vertical().show(ui);

    // 3. Text colour swatch — one rule with the options bar's well (#19548): the colour comes from every targeted
    // run. Where those differ the swatch shows the mixed well with a question mark, as the reference application
    // does, still reporting "Mixed", and `pick_color` opens Color Picker (Text Color) at white.
    let color = super::values::character_values(app).color;
    // Type mask text makes a selection, not pixels, so it has no colour: the swatch is greyed out.
    let mask = app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask);
    let swatch = Swatch::new(label(tl!("Set text color")), super::values::shown(color.map(Srgba::from)))
        .mixed_mark(MixedMark::QuestionOnWhite)
        .tooltip(tl!("Set text color"))
        .enabled(!mask)
        .show(ui);
    if swatch.clicked {
        super::values::pick_color(app, color.map(|v| v.to_rgb_array()));
    }

    Divider::vertical().show(ui);

    // 4. Alignment buttons (Left / Center / Right)
    let para = styles_at(app).map(|(_, p)| p);
    let shown_align = match &para {
        Some(p) => match p.align {
            photocraft_doc::text::TextAlign::Left => "left",
            photocraft_doc::text::TextAlign::Center => "center",
            photocraft_doc::text::TextAlign::Right => "right",
            _ => "",
        },
        None => o.type_align.as_str(),
    };
    let vertical = app.ui.tool != Tool::HorizontalTypeMask
        && match super::defaults::target_text(app) {
            Some(t) => t.orientation == photocraft_doc::text::Orientation::Vertical,
            None => app.ui.tool.is_vertical_type(),
        };
    for (align, icon, tip) in align_buttons(vertical) {
        let btn = ToggleButton::new(label(tip), Bind::given(shown_align == align)).icon(IconId::new(icon)).icon_only().show(ui);
        if btn.response.clicked() {
            app.ui.tool_options.type_align = align.into();
            apply(app, json!({"align": align}), None);
        }
    }

    Divider::vertical().show(ui);

    // 5. Dynamic Text
    super::dynamic_text::toggle(app, ui);

    Divider::vertical().show(ui);

    // 6. More text options
    let current = styles_at(app).map(|(c, _)| c);
    let values = MoreValues {
        leading: current.as_ref().and_then(|c| c.leading_pt).map(|l| f64::from(l * scale) * unit),
        tracking: current.as_ref().map(|c| f64::from(c.tracking)),
        toggles: current.as_ref().map_or([false; 3], |c| [c.faux_bold, c.faux_italic, c.underline]),
        unit,
        unit_label,
    };
    let words = Env::of(ui).words::<CharacterWords>();
    let picked = Row::new()
        .show(ui, |ui, row| {
            let open = &mut row.memory.shown::<MoreOptionsOpen>(row.id).0;
            more_options(ui, &words, &values, open)
        })
        .inner;
    if let Some((changes, out_of_range)) = picked {
        alert = out_of_range.or(alert);
        for change in changes {
            apply(app, change, None);
        }
    }

    // 7. ⋯ menu
    cx.more_menu(ui);

    if let Some(alert) = alert {
        crate::option_cells::range_alert(app, ui, &alert);
    }
}

/// What the More text options popover shows, in the field units.
struct MoreValues {
    /// The shown leading; `None` for Auto.
    leading: Option<f64>,
    tracking: Option<f64>,
    /// Faux Bold, Faux Italic and Underline.
    toggles: [bool; 3],
    unit: f64,
    unit_label: &'static str,
}

/// The More text options button and its popover. Returns the `type.setStyle` properties each change asks for and an
/// entry that was clamped to its field's range.
fn more_options(ui: &mut egui::Ui, words: &CharacterWords, v: &MoreValues, open: &mut bool) -> (Vec<serde_json::Value>, Option<RangeAlert>) {
    let mut changes = Vec::new();
    let mut alert = None;
    let name = label(tl!("More text options"));
    let button = IconButton::new(IconId::new(MORE_OPTIONS_ICON)).label(name.clone()).popup(PopupKind::Dialog).expanded(*open).show(ui).response;
    if clicked(&button) {
        *open = !*open;
    }
    let unit = v.unit;
    let leading_limits = (f64::from(LEADING_MIN_PT), f64::from(LEADING_MAX_PT));
    let leading_range = shown_range(leading_limits.0, leading_limits.1, unit, v.unit_label);
    let _ = Popover::new(name.clone(), Bind::bound(open)).opened_by(&button).show(ui, |ui, _| {
        FieldGroup::new(name.clone()).labels(LabelScheme::Inspector).show(ui, |ui, _| {
            // Leading: empty is Auto.
            let leading = Field::new(words.leading.clone()).id_salt("type-task-bar-leading").show(ui, |ui, _| {
                let mut field = NumberField::new(words.leading.clone(), Bind::given(v.leading))
                    .automatic(true)
                    .commit_typed(true)
                    .range(leading_range.clone())
                    .unit(v.unit_label);
                if v.unit_label == "pt" {
                    field = field.max_decimals(POINT_FIELD_DECIMALS);
                }
                field.show(ui)
            });
            if let Some(out) = leading.inner {
                if let Some(value) = out.edit.events.committed() {
                    changes.push(match value {
                        Some(shown) => json!({"leading": stored_points(*shown, &leading_range, leading_limits, unit), "metricsAsShown": true}),
                        None => json!({"leading": "auto"}),
                    });
                }
                alert = out.out_of_range.or(alert.take());
            }
            // Tracking, in 1/1000 em.
            let tracking = Field::new(words.tracking.clone()).id_salt("type-task-bar-tracking").show(ui, |ui, _| {
                NumberField::new(words.tracking.clone(), Bind::given(v.tracking)).commit_typed(true).range(TRACKING_MIN..=TRACKING_MAX).show(ui)
            });
            if let Some(out) = tracking.inner {
                if let Some(Some(value)) = out.edit.events.committed() {
                    changes.push(json!({"tracking": value}));
                }
                alert = out.out_of_range.or(alert.take());
            }
            Row::new().show(ui, |ui, _| {
                for ((key, icon, caption), on) in more_toggles(words).into_iter().zip(v.toggles) {
                    if ToggleButton::new(caption, Bind::given(on)).icon(IconId::new(icon)).icon_only().show(ui).response.clicked() {
                        changes.push(json!({ (key): !on }));
                    }
                }
            });
        });
    });
    (changes, alert)
}

/// The popover's toggles as (`type.setStyle` key, icon id, name): Faux Bold, Faux Italic, Underline.
fn more_toggles(words: &CharacterWords) -> [(&'static str, &'static str, Label); 3] {
    [
        ("fauxBold", "text_bold", words.faux_bold.clone()),
        ("fauxItalic", "text_italic", words.faux_italic.clone()),
        ("underline", "text_underline", words.underline.clone()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn app_with_doc() -> Box<PhotocraftApp> {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.session.execute("file.new", json!({"width": 400, "height": 200})).unwrap();
        app.sync_views();
        app
    }

    /// While a text edit is live, the bar is for the edited layer and needs a Type-family tool; with no edit and no
    /// type layer selected, the Type tool shows no bar.
    #[test]
    fn bar_shows_only_while_text_edit_is_live() {
        let mut app = app_with_doc();
        app.ui.panels.context_task_bar = true;

        // 1. Type tool without an active text-edit session or a selected type layer: not eligible.
        app.ui.tool = Tool::Type;
        app.ui.text_edit = None;
        assert!(!eligible(&app));

        // 2. Other tool (e.g. Move), even if a text_edit state existed: not eligible.
        app.ui.tool = Tool::Move;
        app.ui.text_edit = Some(crate::state::TextEdit {
            layer: 0,
            caret: 0,
            anchor: 0,
            session: String::new(),
            created: false,
            mask: false,
            mask_start_mode: None,
            document: None,
        });
        assert!(!eligible(&app));

        // 3. Various other tools: not eligible.
        for other_tool in [Tool::RectMarquee, Tool::Lasso, Tool::Crop, Tool::Brush, Tool::Eraser, Tool::Hand] {
            app.ui.tool = other_tool;
            assert!(!eligible(&app), "must not show for {other_tool:?}");
        }

        // 4. Type tool with active text-edit session: eligible.
        app.ui.tool = Tool::Type;
        assert!(eligible(&app));

        // 5. Window -> Contextual Task Bar toggle off: not eligible.
        app.ui.panels.context_task_bar = false;
        assert!(!eligible(&app));
    }

    /// An unknown icon id paints an empty button, so every alignment and More text options icon must be in the set.
    #[test]
    fn align_button_icons_resolve() {
        crate::icons::register();
        for vertical in [false, true] {
            for (_, icon, _) in align_buttons(vertical) {
                assert!(craft::ui::primitives::has_icon(&IconId::new(icon)), "{icon} is not in the icon set");
            }
        }
        let words = CharacterWords::default();
        for icon in std::iter::once(MORE_OPTIONS_ICON).chain(more_toggles(&words).map(|(_, icon, _)| icon)) {
            assert!(craft::ui::primitives::has_icon(&IconId::new(icon)), "{icon} is not in the icon set");
        }
    }

    /// `text_anchor` produces four corners for the active text layer.
    #[test]
    fn text_anchor_produces_four_corners() {
        let mut app = app_with_doc();
        let created = app
            .run(
                "type.create",
                json!({
                    "text": "PhotoCraft Text",
                    "size": 32,
                    "x": 100,
                    "y": 100,
                }),
            )
            .unwrap();
        let layer = created["layer"].as_u64().unwrap();
        app.sync_views();

        app.ui.tool = Tool::Type;
        app.ui.panels.context_task_bar = true;
        app.ui.text_edit = Some(crate::state::TextEdit {
            layer,
            caret: 0,
            anchor: 0,
            session: String::new(),
            created: false,
            mask: false,
            mask_start_mode: None,
            document: None,
        });

        let corners = text_anchor(&mut app, layer).expect("anchor rect exists");
        assert_eq!(corners.len(), 4);
    }

    /// Warp Text command is enabled while editing a text layer.
    #[test]
    fn warp_text_is_enabled_for_text_layer() {
        let mut app = app_with_doc();
        let created = app
            .run(
                "type.create",
                json!({
                    "text": "Warp Me",
                    "size": 32,
                    "x": 50,
                    "y": 50,
                }),
            )
            .unwrap();
        let layer = created["layer"].as_u64().unwrap();
        app.sync_views();
        app.ui.tool = Tool::Type;
        app.ui.text_edit = Some(crate::state::TextEdit {
            layer,
            caret: 0,
            anchor: 0,
            session: String::new(),
            created: false,
            mask: false,
            mask_start_mode: None,
            document: None,
        });
        assert!(crate::menus::is_enabled(&app, "type.warpText"));
    }

    /// `inspect` reports the Type task bar rectangle when eligible.
    #[test]
    fn inspect_reports_type_task_bar_when_eligible() {
        let mut app = app_with_doc();
        app.ui.tool = Tool::Type;
        app.ui.panels.context_task_bar = true;
        app.ui.text_edit = Some(crate::state::TextEdit {
            layer: 0,
            caret: 0,
            anchor: 0,
            session: String::new(),
            created: false,
            mask: false,
            mask_start_mode: None,
            document: None,
        });
        app.ui.task_bar_shown = Some([10.0, 20.0, 110.0, 50.0]);

        let ctx = egui::Context::default();
        let val = crate::control::inspect(&app, &ctx);
        assert_eq!(val["taskBar"]["enabled"], true);
        assert_eq!(val["taskBar"]["visible"], true);
        assert_eq!(val["taskBar"]["rect"], json!([10.0, 20.0, 110.0, 50.0]));
    }

    /// `type_unit` returns the correct factor and label for points, pixels, and millimeters.
    #[test]
    fn type_unit_conversion_factors() {
        let mut app = app_with_doc();

        // 1. Points (default)
        let (factor, label) = type_unit(&app);
        assert_eq!(factor, 1.0);
        assert_eq!(label, "pt");

        // 2. Pixels (default doc is 72 dpi so 72 / 72 = 1.0)
        app.run("prefs.set", json!({"path": "unitsAndRulers.typeUnits", "value": "pixels"})).unwrap();
        let (factor, label) = type_unit(&app);
        assert_eq!(label, "px");
        assert!((factor - 1.0).abs() < 1e-4);

        // 3. Millimeters: 72 pt must equal 25.4 mm
        app.run("prefs.set", json!({"path": "unitsAndRulers.typeUnits", "value": "mm"})).unwrap();
        let (factor, label) = type_unit(&app);
        assert_eq!(label, "mm");
        let mm_for_72pt = 72.0 * factor;
        assert!((mm_for_72pt - 25.4).abs() < 1e-4);
        let pt_for_25_4mm = 25.4 / factor;
        assert!((pt_for_25_4mm - 72.0).abs() < 1e-4);
    }

    /// Under Traditional points the ends the fields show are numbers they can take, and a number typed at one means
    /// the stored limit: the shown minimum, maximum and leading ends never clamp.
    #[test]
    fn traditional_point_range_ends_are_typable_and_map_to_the_stored_limits() {
        let unit = 72.27 / 72.0;
        let size = shown_range(TYPE_SIZE_MIN_PT, TYPE_SIZE_MAX_PT, unit, "pt");
        assert_eq!((*size.start(), *size.end()), (0.01, 1300.86));
        let limits = (TYPE_SIZE_MIN_PT, TYPE_SIZE_MAX_PT);
        assert_eq!(stored_points(0.01, &size, limits, unit), TYPE_SIZE_MIN_PT);
        assert_eq!(stored_points(1300.86, &size, limits, unit), TYPE_SIZE_MAX_PT);
        assert!((stored_points(24.0, &size, limits, unit) - 23.91).abs() < 0.01);
        // A number just above the shown minimum is not below the stored one; one outside the range is left as typed.
        assert!(stored_points(0.01002, &size, limits, unit) >= TYPE_SIZE_MIN_PT);
        assert!(stored_points(1300.8599, &size, limits, unit) <= TYPE_SIZE_MAX_PT);
        assert!(stored_points(0.005, &size, limits, unit) < TYPE_SIZE_MIN_PT);
        assert!(stored_points(1400.0, &size, limits, unit) > TYPE_SIZE_MAX_PT);

        let leading_limits = (f64::from(LEADING_MIN_PT), f64::from(LEADING_MAX_PT));
        let leading = shown_range(leading_limits.0, leading_limits.1, unit, "pt");
        assert_eq!((*leading.start(), *leading.end()), (0.01, 5018.75));
        assert_eq!(stored_points(5018.75, &leading, leading_limits, unit), leading_limits.1);

        // PostScript points and the other units keep the stored ends.
        assert_eq!(shown_range(TYPE_SIZE_MIN_PT, TYPE_SIZE_MAX_PT, 1.0, "pt"), 0.01..=1296.0);
        let mm = 25.4 / 72.0;
        assert_eq!(shown_range(TYPE_SIZE_MIN_PT, TYPE_SIZE_MAX_PT, mm, "mm"), TYPE_SIZE_MIN_PT * mm..=TYPE_SIZE_MAX_PT * mm);
    }
}

#[cfg(test)]
#[path = "task_bar_size_field_tests.rs"]
mod size_field_tests;

#[cfg(test)]
#[path = "task_bar_mask_swatch_tests.rs"]
mod mask_swatch_tests;

#[cfg(test)]
#[path = "task_bar_font_preview_tests.rs"]
mod font_preview_tests;
