//! The type layer's contextual task bar (#16754): a compact floating bar left-aligned under the type layer's bounds,
//! while its text is edited and while the layer is selected with any tool but Crop.
//!
//! Left to right:
//! 1. the grip (the widget's);
//! 2. font family dropdown;
//! 3. font size field, held to the engine's type size range: an entry outside it commits clamped, with the range
//!    alert, as one change;
//! 4. text colour swatch, disabled while type mask text is edited;
//! 5. Left / Center / Right alignment toggles, the active one shown on;
//! 6. More type options: a popover with Leading (empty is Auto), Tracking, Faux Bold, Faux Italic and Underline;
//! 7. the ⋯ menu (the widget's Hide bar, Pin bar position and Reset bar position, then More Properties).
//!
//! Shown when Window → Contextual Task Bar is on, there is an active document and no dialog is open, and either
//! - a text-edit session is live and a Type-family tool is active: the bar is for the edited layer; or
//! - exactly one layer is selected, it is a type layer shown on the canvas, the tool is not Crop, and no transform,
//!   canvas gesture or Tab-hidden chrome is in the way, nor the Adjustment Brush's own bar: the bar is for that layer.
//!
//! The bar has no Commit or Cancel buttons, as in the reference application.

use craft::behavior::kurbo::Point;
use craft::behavior::overlay::{Align, Side};
use craft::behavior::{EditEvent, IconId};
use craft::keymap::CommandRef;
use craft::theme::Srgba;
use craft::ui::buttons::{IconButton, ToggleButton};
use craft::ui::canvas_controls::{TaskBar, TaskBarCx};
use craft::ui::choice::Swatch;
use craft::ui::contract::{Bind, Entry, LabelScheme, PopupKind, Props as _, Show as _, ShowContainer as _, clicked};
use craft::ui::display::Divider;
use craft::ui::form::{Field, FieldGroup};
use craft::ui::layout_components::Row;
use craft::ui::menu::PanelRow;
use craft::ui::pickers::Select;
use craft::ui::popover::Popover;
use craft::ui::primitives::MixedMark;
use craft::ui::runtime::env::Label;
use craft::ui::text::{NumberField, RangeAlert};
use photocraft_engine::type_cmds::{LEADING_MAX_PT, LEADING_MIN_PT, TRACKING_MAX, TRACKING_MIN, TYPE_SIZE_MAX_PT, TYPE_SIZE_MIN_PT};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::state::{TaskBarContext, Tool};

/// The More type options button's icon.
const MORE_OPTIONS_ICON: &str = "adjustments";

/// Whether the More type options popover is open, kept by the framework per viewer.
#[derive(Clone, Copy, Default)]
struct MoreOptionsOpen(bool);

/// The id of the type layer the bar is for, in the active document (see the module docs for the conditions).
fn target(app: &PhotocraftApp) -> Option<u64> {
    if !app.ui.panels.context_task_bar || app.dialog_open() {
        return None;
    }
    let st = app.session.active()?;
    // While text is edited the bar belongs to that edit, as before #16754.
    if let Some(ed) = &app.ui.text_edit {
        return app.ui.tool.is_type().then_some(ed.layer);
    }
    // The Crop tool and a transform have bars of their own; the Adjustment Brush's bar takes this one's place, so two
    // bars never show at once. A gesture on the canvas and Tab-hidden chrome take the bar down, as the shape bar's.
    if app.ui.tool == Tool::Crop
        || app.ui.transform.is_some()
        || app.transform_preview.is_some()
        || crate::canvas::tools::in_gesture(app)
        || crate::view_cmds::chrome_hiding(app)
        || crate::tools::adjustment_brush::task_bar_eligible(app)
    {
        return None;
    }
    let [id] = st.selected_layers() else { return None };
    super::text_layer(&st.doc, *id)?;
    // Hidden by itself or by a group around it: the text is not on the canvas.
    if !st.doc.shown_at(&st.doc.path_of(*id)?) {
        return None;
    }
    Some(id.0)
}

/// Returns true when the bar's conditions are met (guards `ui.inspect` too).
pub fn eligible(app: &PhotocraftApp) -> bool {
    target(app).is_some()
}

/// Screen rect that anchors the bar: type layer `layer`'s bounding box in document coordinates.
/// For box text, uses the box's four corners; for point text, unions all line extents.
fn text_anchor(app: &mut PhotocraftApp, layer: u64) -> Option<[Point; 4]> {
    use photocraft_doc::text::TextShape;

    let id = super::LayerId(layer);
    let (l, aff, _) = super::layout::layout(app, id)?;

    let to_doc = |x: f32, y: f32| -> Point {
        let p = aff.apply(photocraft_geom::Point::new(f64::from(x), f64::from(y)));
        Point::new(p.x, p.y)
    };

    let shape = app.session.active().and_then(|s| super::text_layer(&s.doc, id).map(|t| t.shape.clone()));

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
    let Some(layer) = target(app) else {
        // The bar's context ended: an entry left unfinished in its Size field ends with it.
        ui.ctx().data_mut(|d| d.remove::<SizeDraft>(size_draft_id()));
        return false;
    };
    let Some(corners) = text_anchor(app, layer) else { return false };
    // Another text layer or document is a new context: an unpinned bar goes back to automatic placement.
    if let Some(doc) = app.session.active().map(|d| d.doc.id.0) {
        app.ui.enter_task_bar_context(TaskBarContext::Text { doc, layer });
    }
    let mut place = app.ui.panels.task_bar;
    // The row shows the panel without toggling it, so its command carries `show`; a command with params has no
    // catalogue label of its own, so the row names itself as the reference application does.
    let more_properties = PanelRow::Labelled(label(tl!("More Properties")), CommandRef::with_params("window.panel.properties", json!({"show": true})));
    let output = TaskBar::new(label(tl!("Contextual Task Bar")), &corners, Bind::bound(&mut place))
        .side(Side::Below, Align::Start)
        .more_rows(vec![more_properties])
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

fn type_unit(app: &PhotocraftApp) -> (f32, &'static str) {
    match app.session.prefs().units_and_rulers.type_units {
        photocraft_engine::prefs::TypeUnit::Points => (1.0, "pt"),
        photocraft_engine::prefs::TypeUnit::Pixels => {
            let dpi = app.session.active().map_or(72.0, |d| d.doc.resolution_dpi.max(1.0));
            (dpi / 72.0, "px")
        }
        photocraft_engine::prefs::TypeUnit::Millimeters => (25.4 / 72.0, "mm"),
    }
}

/// The bar's contents for type layer `layer`, matching the reference application:
/// font family, size, colour, three alignments, More type options, ⋯ menu.
fn contents(app: &mut PhotocraftApp, ui: &mut egui::Ui, cx: &mut TaskBarCx<'_>, layer: u64) {
    use super::defaults::{applied, apply, shown_scale};
    use super::fonts::{families, selected_style, styles};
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

    // 1. Font family dropdown
    let font_families = families();
    let entries: Vec<Entry<String>> = font_families.iter().map(|f| Entry::new(f.clone(), f.clone())).collect();
    let pick = Select::new(label(tl!("Font")), Bind::bound(&mut fam), &entries).show(ui);
    if pick.events.committed().is_some() {
        app.ui.tool_options.type_font = fam.clone();
        let st = styles(&fam);
        if !st.contains(&style) {
            style = st.first().cloned().unwrap_or_else(|| "Regular".into());
            app.ui.tool_options.type_style = style.clone();
            apply(app, json!({"font": fam, "fontStyle": style}), None);
        } else {
            apply(app, json!({"font": fam}), None);
        }
    }

    // 2. Font size field. A typed size applies when it commits; until then the field shows its own draft, kept here
    // between passes: bound to the layer's size, the next pass would read as the host changing the value under the
    // edit and drop it (#22348). The draft belongs to the document, the layer, its text-edit session if any, and the
    // size shown when typing began: when the bar's context ends, or the size changes under it, the field reads the
    // layer's size again; another document or layer never shows it. The range is the engine's type size range in the
    // shown unit, times the layer's shown scale (#16754): an entry outside it commits clamped to the range, as one
    // change, and raises the range alert.
    let (unit, unit_label) = type_unit(app);
    let context = (app.session.active().map_or(0, |d| d.doc.id.0), layer, app.ui.text_edit.as_ref().map(|ed| ed.session.clone()));
    let base = Some(f64::from(size * unit));
    let draft_id = size_draft_id();
    // A draft typed for another layer, document or session, or over another size, is dropped, not only hidden: kept,
    // it would come back when the bar returns to where it was typed.
    let draft = match ui.ctx().data(|d| d.get_temp::<SizeDraft>(draft_id)) {
        Some(d) if d.context == context && d.base == base => Some(d.value),
        Some(_) => {
            ui.ctx().data_mut(|d| d.remove::<SizeDraft>(draft_id));
            None
        }
        None => None,
    };
    let mut display = draft.unwrap_or(base);
    // The field's edit target is the context: the widget's own unfinished text never carries over to another layer,
    // even one of the same size.
    let size_field = NumberField::new(label(tl!("Size")), Bind::bound(&mut display))
        .edit_target(context.clone())
        .range(TYPE_SIZE_MIN_PT * f64::from(scale) * f64::from(unit)..=TYPE_SIZE_MAX_PT * f64::from(scale) * f64::from(unit))
        .unit(unit_label)
        .show(ui);
    let mut next = draft;
    for event in size_field.edit.events.iter() {
        match event {
            EditEvent::Update { value, .. } => next = Some(*value),
            EditEvent::Begin { .. } => {}
            _ => next = None,
        }
    }
    if next != draft {
        ui.ctx().data_mut(|d| {
            if let Some(value) = next {
                d.insert_temp(draft_id, SizeDraft { context: context.clone(), base, value });
            } else {
                d.remove::<SizeDraft>(draft_id);
            }
        });
    }
    if size_field.edit.events.committed().is_some()
        && let Some(d) = display
    {
        let shown_pt = d / f64::from(unit);
        // Sent as the layer's own size, held to the engine's limits here: the engine checks them strictly, so a
        // shown value that rounds past one on its way back through the scale would be refused with no message.
        let stored = (shown_pt / f64::from(scale)).clamp(TYPE_SIZE_MIN_PT, TYPE_SIZE_MAX_PT);
        // The size to remember for new layers is the one shown, not the layer's own, and only once the layer took it
        // (a locked layer refuses it). New layers get it as their own size, so it is held to the engine's limits too
        // (a layer scaled 2x can show twice the maximum).
        if applied(app, json!({"size": stored}), None) {
            let remembered = (stored * f64::from(scale)).clamp(TYPE_SIZE_MIN_PT, TYPE_SIZE_MAX_PT) as f32;
            app.ui.tool_options.type_size = remembered;
            super::options_bar::remember_size_choice(app, remembered);
        }
    }
    let mut alert = size_field.out_of_range;

    Divider::vertical().show(ui);

    // 3. Text colour swatch — one rule with the options bar's well (#19548): the colour comes from every targeted
    // run. Where those differ the swatch shows the mixed well with a question mark, as the reference application
    // does, still reporting "Mixed", and `pick_color` opens Color Picker (Text Color) at white.
    let color = super::values::character_values(app).color;
    // Type mask text makes a selection, not pixels, so it has no colour: the swatch is greyed out.
    let mask = app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask);
    let swatch = Swatch::new(label(tl!("Set text color")), super::values::shown(color.map(Srgba::from)))
        .mixed_mark(MixedMark::Question)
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

    // 5. More type options: Leading, Tracking, Faux Bold, Faux Italic and Underline of the targeted text, each change
    // through `type.setStyle` as the Character panel's.
    let current = styles_at(app).map(|(c, _)| c);
    let values = MoreValues {
        leading: current.as_ref().and_then(|c| c.leading_pt).map(|pt| f64::from(pt * scale * unit)),
        tracking: current.as_ref().map(|c| f64::from(c.tracking)),
        toggles: current.as_ref().map_or([false; 3], |c| [c.faux_bold, c.faux_italic, c.underline]),
        unit,
        scale,
        unit_label,
        target: (context.0, layer),
    };
    let mut changes: Vec<Value> = Vec::new();
    Row::new().show(ui, |ui, row| {
        let open = &mut row.memory.shown::<MoreOptionsOpen>(row.id).0;
        let out_of_range = more_options(ui, &values, open, &mut changes);
        alert = out_of_range.or(alert.take());
    });
    for change in changes {
        apply(app, change, None);
    }

    // 6. ⋯ menu
    cx.more_menu(ui);

    if let Some(alert) = alert {
        crate::option_cells::range_alert(app, ui, &alert);
    }
}

/// The Size field's unfinished entry, kept between passes, with the context it was typed in.
#[derive(Clone)]
struct SizeDraft {
    /// The document, type layer and text-edit session (if any) the bar was for.
    context: (u64, u64, Option<String>),
    /// The size the field showed, in the shown unit, when typing began.
    base: Option<f64>,
    /// The entry so far; `None` while the field is empty.
    value: Option<f64>,
}

fn size_draft_id() -> egui::Id {
    egui::Id::unique("photocraft.type-task-bar.size-draft")
}

/// What the More type options popover shows, in its fields' units.
struct MoreValues {
    /// The shown leading in the type unit; `None` for Auto.
    leading: Option<f64>,
    /// The tracking in 1/1000 em; `None` with no text to read it from.
    tracking: Option<f64>,
    /// Faux Bold, Faux Italic and Underline.
    toggles: [bool; 3],
    /// How many shown units make one point.
    unit: f32,
    /// The layer's shown scale: the engine's limits apply to the stored size and leading, which the field shows times this.
    scale: f32,
    unit_label: &'static str,
    /// The document and type layer the fields edit: an entry left unfinished is dropped when it changes, never
    /// committed to another layer.
    target: (u64, u64),
}

/// The More type options button and its popover. Pushes the `type.setStyle` properties each committed change asks for
/// onto `changes` and returns an entry that was clamped to its field's range.
fn more_options(ui: &mut egui::Ui, v: &MoreValues, open: &mut bool, changes: &mut Vec<Value>) -> Option<RangeAlert> {
    let name = label(tl!("More type options"));
    let button = IconButton::new(IconId::new(MORE_OPTIONS_ICON)).label(name.clone()).popup(PopupKind::Dialog).expanded(*open).show(ui).response;
    if clicked(&button) {
        *open = !*open;
    }
    let unit = f64::from(v.unit);
    let scale = f64::from(v.scale);
    let mut alert = None;
    let _ = Popover::new(name.clone(), Bind::bound(open)).opened_by(&button).show(ui, |ui, _| {
        FieldGroup::new(name.clone()).labels(LabelScheme::Inspector).show(ui, |ui, _| {
            // Leading: an emptied field is Auto, as in the Character panel.
            let caption = label(tl!("Leading"));
            let leading = Field::new(caption.clone()).id_salt("type-task-bar-leading").show(ui, |ui, _| {
                NumberField::new(caption.clone(), Bind::given(v.leading))
                    .edit_target(v.target)
                    .automatic(true)
                    .commit_typed(true)
                    .range(f64::from(LEADING_MIN_PT) * scale * unit..=f64::from(LEADING_MAX_PT) * scale * unit)
                    .unit(v.unit_label)
                    .show(ui)
            });
            if let Some(out) = leading.inner {
                if let Some(value) = out.edit.events.committed() {
                    changes.push(match value {
                        // The layer's own leading, held to the engine's limits (see the Size field).
                        Some(shown) => json!({"leading": (shown / unit / scale).clamp(f64::from(LEADING_MIN_PT), f64::from(LEADING_MAX_PT))}),
                        None => json!({"leading": "auto"}),
                    });
                }
                alert = out.out_of_range.or(alert.take());
            }
            // Tracking, in 1/1000 em.
            let caption = label(tl!("Tracking"));
            let tracking = Field::new(caption.clone()).id_salt("type-task-bar-tracking").show(ui, |ui, _| {
                NumberField::new(caption.clone(), Bind::given(v.tracking)).edit_target(v.target).commit_typed(true).range(TRACKING_MIN..=TRACKING_MAX).show(ui)
            });
            if let Some(out) = tracking.inner {
                if let Some(Some(value)) = out.edit.events.committed() {
                    changes.push(json!({"tracking": value}));
                }
                alert = out.out_of_range.or(alert.take());
            }
            Row::new().show(ui, |ui, _| {
                for ((key, icon, caption), on) in more_toggles().into_iter().zip(v.toggles) {
                    if ToggleButton::new(label(caption), Bind::given(on)).icon(IconId::new(icon)).icon_only().show(ui).response.clicked() {
                        changes.push(json!({ (key): !on }));
                    }
                }
            });
        });
    });
    alert
}

/// The popover's toggles as (`type.setStyle` key, icon id, name): Faux Bold, Faux Italic, Underline.
fn more_toggles() -> [(&'static str, &'static str, &'static str); 3] {
    [("fauxBold", "text_bold", tl!("Faux Bold")), ("fauxItalic", "text_italic", tl!("Faux Italic")), ("underline", "text_underline", tl!("Underline"))]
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
    /// type layer selected, the Type tool shows no bar either.
    #[test]
    fn bar_needs_a_live_text_edit_or_a_selected_type_layer() {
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

    /// With no text edit, the bar is for the one selected type layer under any tool but Crop.
    #[test]
    fn bar_shows_for_a_selected_type_layer_under_any_tool_but_crop() {
        let mut app = app_with_doc();
        app.ui.panels.context_task_bar = true;
        app.ui.text_edit = None;
        let created = app.run("type.create", json!({"text": "Selected", "size": 32, "x": 50, "y": 50})).unwrap();
        let layer = created["layer"].as_u64().unwrap();
        app.run("layer.select", json!({"layer": layer})).unwrap();
        app.sync_views();
        for tool in [Tool::Type, Tool::Move, Tool::Brush] {
            app.ui.tool = tool;
            assert!(eligible(&app), "must show for the selected type layer with {tool:?}");
        }
        app.ui.tool = Tool::Crop;
        assert!(!eligible(&app));
    }

    /// An unknown icon id paints an empty button, so every alignment and More type options icon must be in the set.
    #[test]
    fn align_button_icons_resolve() {
        crate::icons::register();
        for vertical in [false, true] {
            for (_, icon, _) in align_buttons(vertical) {
                assert!(craft::ui::primitives::has_icon(&IconId::new(icon)), "{icon} is not in the icon set");
            }
        }
        for icon in std::iter::once(MORE_OPTIONS_ICON).chain(more_toggles().map(|(_, icon, _)| icon)) {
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
}

#[cfg(test)]
#[path = "task_bar_size_field_tests.rs"]
mod size_field_tests;

#[cfg(test)]
#[path = "task_bar_mask_swatch_tests.rs"]
mod mask_swatch_tests;

#[cfg(test)]
#[path = "../../task_bar_type_layer_tests.rs"]
mod task_bar_type_layer_tests;
