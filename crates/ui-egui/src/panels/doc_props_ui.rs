//! Properties panel › Document: what Photoshop shows when nothing (or the Background layer) is
//! selected. Canvas size and orientation, resolution, colour mode, bit depth and the Background's fill, the
//! Rulers & Grids and Guides controls, and Quick Actions. Every edit dispatches an engine or view command, so the panel
//! stays thin.

use craft::behavior::{IconId, Mixed};
use craft::keymap::CommandRef;
use craft::theme::Srgba;
use craft::ui::buttons::{Button, IconButton, ToggleButton};
use craft::ui::choice::Swatch;
use craft::ui::contract::{Bind, Entry, Gap, GlyphLabel, LabelKind, LabelScheme, Props as _, Show, ShowContainer, SideLabel, Sizing};
use craft::ui::display::{Shade, Text};
use craft::ui::form::{Field, FieldGroup};
use craft::ui::layout_components::{Grid, Row, Stack};
use craft::ui::pickers::Select;
use craft::ui::primitives::ContentPainterCx;
use craft::ui::runtime::env::{LengthUnits, UnitKind};
use craft::ui::sections::Section;
use craft::ui::text::{LinkedFields, LinkedLayout, NumberField};
use photocraft_doc::{ColorMode, Document, Layer, LayerId, SampleType};
use serde_json::{Value, json};

use photocraft_engine::prefs::GuideLineStyle;

use super::layer_props_ui::{ONE_COLUMN, TWO_COLUMNS, TWO_COLUMNS_FROM};
use crate::PhotocraftApp;

/// The most a canvas side can be, in pixels.
const MAX_SIDE: f64 = 300_000.0;

/// Photoshop's Background layer: the locked, opaque raster layer at the bottom of the stack,
/// whatever its (localized) name ([`Document::background`]).
pub fn is_background(doc: &Document, l: &Layer) -> bool {
    doc.is_background(l.id)
}

/// Does the Properties panel show the Document view? (No layer selected, or the Background layer.)
pub fn shows_document(doc: &Document, active: Option<LayerId>) -> bool {
    match active.and_then(|id| doc.layer(id)) {
        None => true,
        Some(l) => is_background(doc, l),
    }
}

/// Image › Mode command id and label per colour mode, in Photoshop's dropdown order.
pub const MODES: &[(ColorMode, &str, &str)] = &[
    (ColorMode::Bitmap, "Bitmap", "image.mode.bitmap"),
    (ColorMode::Grayscale, "Grayscale", "image.mode.grayscale"),
    (ColorMode::Duotone, "Duotone", "image.mode.duotone"),
    (ColorMode::Indexed, "Indexed Color", "image.mode.indexedColor"),
    (ColorMode::Rgb, "RGB Color", "image.mode.rgb"),
    (ColorMode::Cmyk, "CMYK Color", "image.mode.cmyk"),
    (ColorMode::Lab, "Lab Color", "image.mode.lab"),
    (ColorMode::Multichannel, "Multichannel", "image.mode.multichannel"),
];

/// Image › Mode › bits per channel: sample type, label and command id.
pub const DEPTHS: &[(SampleType, &str, &str)] = &[
    (SampleType::U8, "8 Bits/Channel", "image.mode.bits8"),
    (SampleType::U16, "16 Bits/Channel", "image.mode.bits16"),
    (SampleType::F32, "32 Bits/Channel", "image.mode.bits32"),
];

/// Ruler units offered in the Rulers & Grids dropdown (`unitsAndRulers.rulers` values).
pub const UNITS: &[(&str, &str)] = &[
    ("pixels", "Pixels"),
    ("inches", "Inches"),
    ("cm", "Centimeters"),
    ("mm", "Millimeters"),
    ("points", "Points"),
    ("picas", "Picas"),
    ("percent", "Percent"),
];

/// The unit kind of a `unitsAndRulers.rulers` value.
fn ruler_kind(name: &str) -> UnitKind {
    match name {
        "inches" => UnitKind::Inches,
        "cm" => UnitKind::Centimetres,
        "mm" => UnitKind::Millimetres,
        "points" => UnitKind::Points,
        "picas" => UnitKind::Picas,
        "percent" => UnitKind::Percent,
        _ => UnitKind::Pixels,
    }
}

fn canvas_size(width: f64, height: f64) -> (String, Value) {
    ("image.canvasSize".to_string(), json!({"width": width, "height": height, "anchor": "center"}))
}

/// The Fill dropdown's entries, in the reference's order. `Custom` follows a separator.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
enum FillChoice {
    White,
    Black,
    Transparent,
    #[default]
    BackgroundColor,
    Custom,
}

impl FillChoice {
    /// The `fill` of `document.replaceBackground` this entry runs; `None` for Custom…, which asks for its colour first.
    fn param(self) -> Option<&'static str> {
        match self {
            FillChoice::White => Some("white"),
            FillChoice::Black => Some("black"),
            FillChoice::Transparent => Some("transparent"),
            FillChoice::BackgroundColor => Some("backgroundColor"),
            FillChoice::Custom => None,
        }
    }

    /// The entry the dropdown shows for a Background of `rgb`: White or Black for exactly those, else Custom….
    fn of(rgb: [f32; 3]) -> Self {
        match rgb {
            [1.0, 1.0, 1.0] => FillChoice::White,
            [0.0, 0.0, 0.0] => FillChoice::Black,
            _ => FillChoice::Custom,
        }
    }
}

/// What the Fill row shows.
#[derive(Clone, Copy, Debug, PartialEq)]
enum FillRow {
    /// A Background nobody painted on, of this colour: the swatch and the dropdown replace it (#30104).
    Unpainted([f32; 3]),
    /// A Background that was painted on: both greyed, reading Background Color. The swatch shows that colour.
    Painted([f32; 3]),
    /// A tile of the Background could not be read back: greyed like a painted one, and the tooltip says why.
    Unreadable([f32; 3]),
    /// What was not measured keeps the row it had: the one entry Background Color and no swatch. Greyed with a
    /// Background (a document that is not 8-bit RGB); without one it is enabled and runs nothing.
    Unmeasured { enabled: bool },
}

impl FillRow {
    fn of(app: &PhotocraftApp, doc: &Document) -> Self {
        let has_background = doc.background().is_some();
        if !has_background || doc.mode != ColorMode::Rgb || doc.depth != SampleType::U8 {
            return FillRow::Unmeasured { enabled: !has_background };
        }
        // The engine keeps its answer for the pixels it read, so this reads no pixel while they are unchanged.
        match photocraft_engine::background_cmds::background_fill(doc) {
            Some([r, g, b, _]) => FillRow::Unpainted([r, g, b]),
            None => {
                let [r, g, b, _] = app.session.tools.background;
                if photocraft_engine::background_cmds::background_unreadable(doc) { FillRow::Unreadable([r, g, b]) } else { FillRow::Painted([r, g, b]) }
            }
        }
    }
}

/// What the Fill row asks the page for after its sections are drawn: the colour picker, for Custom… or the swatch.
#[derive(Default)]
struct FillAsk {
    custom: bool,
}

/// The Fill row: the Background's colour as a swatch that opens the colour picker, and the fills to replace it with.
fn fill_row(ui: &mut egui::Ui, run: &mut Vec<(String, Value)>, ask: &mut FillAsk, row: FillRow) {
    let (shown, enabled, rgb) = match row {
        FillRow::Unmeasured { enabled } => {
            let fills = [Entry::new(0u8, tl!("Background Color"))];
            Field::new(tl!("Fill")).enabled(enabled).show(ui, |ui, _| {
                Select::new(tl!("Fill"), Bind::given(0u8), &fills)
                    .tooltip(tl!("Color of the document's Background layer").to_owned())
                    .enabled(enabled)
                    .show(ui);
            });
            return;
        }
        FillRow::Unpainted(rgb) => (FillChoice::of(rgb), true, rgb),
        FillRow::Painted(rgb) | FillRow::Unreadable(rgb) => (FillChoice::BackgroundColor, false, rgb),
    };
    let tip = match row {
        FillRow::Unreadable(_) => tl!("The Background could not be read back from the scratch disk; try again"),
        _ => tl!("Color of the document's Background layer"),
    };
    let fills = [
        Entry::new(FillChoice::White, tl!("White")),
        Entry::new(FillChoice::Black, tl!("Black")),
        Entry::new(FillChoice::Transparent, tl!("Transparent")),
        Entry::new(FillChoice::BackgroundColor, tl!("Background Color")),
        Entry::separator(),
        Entry::new(FillChoice::Custom, tl!("Custom…")),
    ];
    let picked = Field::new(tl!("Fill"))
        .enabled(enabled)
        .show(ui, |ui, _| {
            Row::new()
                .fill_width()
                .show(ui, |ui, _| {
                    let swatch = Swatch::new(tl!("Fill Color"), Srgba::from_rgb_array(rgb)).tooltip(tip).enabled(enabled).show(ui);
                    let picked = Select::new(tl!("Fill"), Bind::given(shown), &fills)
                        .tooltip(tip.to_owned())
                        .sizing(Sizing::FillWidth)
                        .enabled(enabled)
                        .show(ui)
                        .events
                        .committed()
                        .copied();
                    if swatch.clicked { Some(FillChoice::Custom) } else { picked }
                })
                .inner
                .flatten()
        })
        .inner
        .flatten();
    match picked.filter(|_| enabled) {
        Some(FillChoice::Custom) => ask.custom = true,
        Some(choice) => {
            if let Some(fill) = choice.param() {
                run.push((photocraft_engine::background_cmds::REPLACE.to_string(), json!({"fill": fill})));
            }
        }
        None => {}
    }
}

/// The Quick Actions of the Document page, in the reference's order: label, the command a click fires, and the id whose
/// menu rule says whether it can run. A tool command is asked about under its `tools.select.` id, the one the menu
/// rules know.
const QUICK_ACTIONS: [(&str, &str, &str); 4] = [
    ("Image Size", "image.imageSize", "image.imageSize"),
    ("Crop", "toolSelect.crop", "tools.select.crop"),
    ("Trim", "image.trim", "image.trim"),
    ("Rotate", "image.rotation.arbitrary", "image.rotation.arbitrary"),
];

/// The Quick Actions section: one command button per action, two columns when the panel is wide enough, as on the
/// layer pages. A click fires the command, which the menus and the tool rail run: the dialogs open, Crop selects the
/// Crop tool. `enabled` is each action's state, in order.
fn quick_actions_section(ui: &mut egui::Ui, enabled: [bool; 4]) {
    Section::new(tl!("Quick Actions")).show(ui, |ui, _| {
        let columns = if ui.available_width() >= TWO_COLUMNS_FROM { TWO_COLUMNS } else { ONE_COLUMN };
        Grid::new(columns).label(tl!("Quick Actions")).sizing(Sizing::FillWidth).show(ui, |ui, _| {
            for ((label, command, _), enabled) in QUICK_ACTIONS.into_iter().zip(enabled) {
                Button::command(CommandRef::new(command)).label(tl!(label)).tooltip(tl!(label)).sizing(Sizing::FillWidth).enabled(enabled).show(ui);
            }
        });
    });
}

/// What the Canvas section shows of the document.
struct Facts {
    width: u32,
    height: u32,
    mode: ColorMode,
    depth: SampleType,
    ppi: f64,
    dpi_text: String,
    fill: FillRow,
    has_artboards: bool,
    /// The modes that can be picked: all of them, except that an 8-bit RGB document greys Bitmap and Duotone when
    /// their Image › Mode commands are disabled. The current mode is always among them.
    modes_on: Vec<ColorMode>,
}

/// The Canvas section's body: size in the ruler unit, orientation, resolution, mode, depth and fill.
fn canvas_section(ui: &mut egui::Ui, run: &mut Vec<(String, Value)>, ask: &mut FillAsk, f: &Facts, kind: UnitKind) {
    let extent = [f64::from(f.width), f64::from(f.height)];
    // The fields keep pixels and show the ruler unit, so showing commits nothing (#5661).
    let lengths = LengthUnits::new(UnitKind::Pixels, kind, f.ppi);
    let shown = extent.map(|px| Mixed::Same(Some(px)));
    // W and H stacked with their link in the gutter before the captions, so the fields start in the control
    // column; the greyed X and Y in the second column, each half the row.
    Row::new().fill_width().show(ui, |ui, _| {
        let out = LinkedFields::new(tl!("Canvas Size"), Bind::given(shown), Bind::kept())
            .captions([tl!("W"), tl!("H")])
            .layout(LinkedLayout::Gutter)
            // A control keeps its measured width in a row unless it fills; this one takes its half.
            .sizing(Sizing::FillWidth)
            .lengths(lengths)
            .range(1.0..=MAX_SIDE)
            .show(ui);
        if let Some(parts) = out.edit.events.committed() {
            let pixels = |i: usize| match &parts[i] {
                Mixed::Same(Some(v)) => Some(v.round().clamp(1.0, MAX_SIDE)),
                _ => None,
            };
            if let (Some(w), Some(h)) = (pixels(0), pixels(1))
                && (w, h) != (extent[0], extent[1])
            {
                run.push(canvas_size(w, h));
            }
        }
        // Photoshop greys Canvas X/Y for documents without artboards (#30118). With artboards they are only read-only.
        Stack::new().fill_width().show(ui, |ui, _| {
            for label in [tl!("X"), tl!("Y")] {
                let side = SideLabel::new().kind(LabelKind::Glyph(GlyphLabel::text(label)));
                Field::new(label).side(side).enabled(f.has_artboards).show(ui, |ui, _| {
                    NumberField::length(label, Bind::given(Some(0.0)), lengths).read_only(true).enabled(f.has_artboards).show(ui);
                });
            }
        });
    });
    let portrait = f.height > f.width;
    let square = f.width == f.height;
    Row::new().show(ui, |ui, _| {
        let to_portrait = ToggleButton::new(tl!("Portrait"), Bind::given(portrait))
            .icon(IconId::new("orientation_portrait"))
            .icon_only()
            .tooltip(tl!("Change the canvas to portrait orientation"))
            .show(ui);
        if to_portrait.events.committed() == Some(&true) && !portrait && !square {
            run.push(canvas_size(extent[1], extent[0]));
        }
        let to_landscape = ToggleButton::new(tl!("Landscape"), Bind::given(!portrait))
            .icon(IconId::new("orientation_landscape"))
            .icon_only()
            .tooltip(tl!("Change the canvas to landscape orientation"))
            .show(ui);
        if to_landscape.events.committed() == Some(&true) && portrait {
            run.push(canvas_size(extent[1], extent[0]));
        }
    });
    // A fact, not a control: one muted line.
    let resolution = crate::i18n::fmt(tl!("Resolution: {dpi} pixels/inch"), &[("dpi", &f.dpi_text)]);
    Text::new(resolution).shade(Shade::Muted).show(ui);
    let modes: Vec<Entry<ColorMode>> = MODES.iter().map(|(m, label, _)| Entry::new(*m, crate::i18n::t(label)).enabled(f.modes_on.contains(m))).collect();
    // "Mode" shows in the label column; the name says which mode, so it doesn't repeat the options bar's blend Mode.
    let picked = Field::new(tl!("Color Mode"))
        .side(SideLabel::new().kind(LabelKind::Short(tl!("Mode").into())))
        .show(ui, |ui, _| Select::new(tl!("Color Mode"), Bind::given(f.mode), &modes).show(ui).events)
        .inner
        .unwrap_or_default();
    if let Some(m) = picked.committed().cloned()
        && let Some((_, _, id)) = MODES.iter().find(|(x, _, _)| *x == m)
    {
        run.push(((*id).to_string(), Value::Null));
    }
    let depths: Vec<Entry<SampleType>> = DEPTHS.iter().map(|(d, label, _)| Entry::new(*d, crate::i18n::t(label))).collect();
    // The depth continues the Mode row: no label of its own, but it keeps the control column.
    let picked = Field::new(tl!("Depth"))
        .side(SideLabel::new().kind(LabelKind::Hidden))
        .show(ui, |ui, _| Select::new(tl!("Depth"), Bind::given(f.depth), &depths).tooltip(tl!("Channel depth of the document").to_owned()).show(ui).events)
        .inner
        .unwrap_or_default();
    if let Some(d) = picked.committed().cloned()
        && let Some((_, _, id)) = DEPTHS.iter().find(|(x, _, _)| *x == d)
    {
        run.push(((*id).to_string(), Value::Null));
    }
    fill_row(ui, run, ask, f.fill);
}

/// The guide style dropdown's entries: Preferences' names (`Lines`, `Dashed Lines`) are what the entries are called, a
/// drawn line is what they show.
fn guide_styles() -> [Entry<GuideLineStyle>; 2] {
    [Entry::new(GuideLineStyle::Lines, tl!("Lines")), Entry::new(GuideLineStyle::Dashed, tl!("Dashed Lines"))]
}

/// The segments of one guide style as a short horizontal line in `rect`: one for solid, a run of dashes for dashed.
fn guide_style_segments(style: GuideLineStyle, rect: egui::Rect) -> Vec<[egui::Pos2; 2]> {
    if !rect.is_finite() || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return Vec::new();
    }
    let y = rect.center().y;
    let (x0, x1) = (rect.left() + 2.0, rect.right() - 2.0);
    match style {
        _ if x1 <= x0 => Vec::new(),
        GuideLineStyle::Lines => vec![[egui::pos2(x0, y), egui::pos2(x1, y)]],
        GuideLineStyle::Dashed => {
            const DASH: f32 = 4.0;
            let mut segments = Vec::new();
            let mut x = x0;
            while x < x1 {
                segments.push([egui::pos2(x, y), egui::pos2((x + DASH).min(x1), y)]);
                x += DASH * 2.0;
            }
            segments
        }
    }
}

/// One guide style as a short horizontal line, solid or dashed, in the panel ink.
fn paint_guide_style(style: GuideLineStyle, cx: &ContentPainterCx, rect: egui::Rect) {
    let stroke = egui::Stroke::new(1.5, cx.ink());
    for segment in guide_style_segments(style, rect) {
        cx.painter.line_segment(segment, stroke);
    }
}

/// One icon toggle for a view command: its id, icon, label, and the command's menu check, read from the app before the
/// panel draws. The toggles stay enabled as they were: View › Show › Guides is greyed while no guide shows, and this
/// panel's Guides toggle still runs the command then.
struct ViewToggle {
    id: &'static str,
    icon: &'static str,
    label: &'static str,
    on: bool,
}

impl ViewToggle {
    fn of(app: &PhotocraftApp, (id, icon, label): (&'static str, &'static str, &'static str)) -> Self {
        let on = crate::menus::checked(app, id).unwrap_or(false);
        ViewToggle { id, icon, label, on }
    }
}

/// A group of icon toggles for view commands. Each draws its command's menu check (the view commands publish no checked
/// state a command-bound toggle could read) and runs the command when clicked. An icon-only button's tooltip is the
/// caller's, so each one shows its menu label (`menu_catalog.rs`) on hover.
fn command_toggles(ui: &mut egui::Ui, run: &mut Vec<(String, Value)>, toggles: &[ViewToggle]) {
    for t in toggles {
        let clicked = ToggleButton::new(t.label, Bind::given(t.on)).icon(IconId::new(t.icon)).icon_only().tooltip(t.label).show(ui);
        if clicked.events.committed().is_some() {
            run.push((t.id.to_string(), Value::Null));
        }
    }
}

/// The Properties panel for the document itself (no layer selected): the Canvas section (size,
/// orientation, resolution, mode, depth, fill), then Rulers & Grids, Guides and Quick Actions. Edits run as engine
/// commands; the Fill's Custom… opens the colour picker, whose OK runs one.
pub fn properties(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let Some(st) = app.session.active() else { return };
    let current = st.doc.mode;
    // Measured only for an 8-bit RGB document (#30116): Bitmap and Duotone follow their commands there. Every other
    // document, and every other mode, keeps all entries pickable.
    let measured = current == ColorMode::Rgb && st.doc.depth == SampleType::U8;
    let asks_command = |m: &ColorMode| measured && matches!(m, ColorMode::Bitmap | ColorMode::Duotone);
    let modes_on: Vec<ColorMode> =
        MODES.iter().filter(|(m, _, id)| *m == current || !asks_command(m) || crate::menus::is_enabled(app, id)).map(|(m, _, _)| *m).collect();
    let Some(st) = app.session.active() else { return };
    let facts = Facts {
        width: st.doc.size.width,
        height: st.doc.size.height,
        mode: st.doc.mode,
        depth: st.doc.depth,
        ppi: f64::from(st.doc.resolution_dpi),
        dpi_text: st.doc.resolution_dpi.to_string(),
        fill: FillRow::of(app, &st.doc),
        has_artboards: st.doc.has_artboards(),
        modes_on,
    };
    let ruler = app.session.prefs().units_and_rulers.rulers.name().to_string();
    let kind = ruler_kind(&ruler);
    let guide_style = app.session.prefs().guides_grid_and_slices.guide_style;
    let rulers_and_grids =
        [("view.rulers", "ruler", tl!("Rulers")), ("view.show.grid", "grid", tl!("Grid")), ("view.show.pixelGrid", "grid_small", tl!("Pixel Grid"))]
            .map(|t| ViewToggle::of(app, t));
    let guides = [
        ("view.show.guides", "layout_grid", tl!("Guides")),
        ("view.lockGuides", "lock", tl!("Lock Guides")),
        ("view.show.smartGuides", "align_edge_hcenter", tl!("Smart Guides")),
    ]
    .map(|t| ViewToggle::of(app, t));
    let quick_actions = QUICK_ACTIONS.map(|(_, _, rule)| crate::menus::is_enabled(app, rule));
    let mut run: Vec<(String, Value)> = Vec::new();
    let mut ask = FillAsk::default();
    Section::new(tl!("Canvas")).show(ui, |ui, _| {
        FieldGroup::new(tl!("Canvas")).labels(LabelScheme::Inspector).gap(Gap::Item).show(ui, |ui, _| canvas_section(ui, &mut run, &mut ask, &facts, kind));
    });
    Section::new(tl!("Rulers & Grids")).show(ui, |ui, _| {
        let units: Vec<Entry<String>> = UNITS.iter().map(|(k, label)| Entry::new((*k).to_string(), crate::i18n::t(label))).collect();
        Row::new().fill_width().show(ui, |ui, _| {
            command_toggles(ui, &mut run, &rulers_and_grids);
            let picked = Select::new(tl!("Units"), Bind::given(ruler.clone()), &units).tooltip(tl!("Units the rulers use").to_owned()).show(ui);
            if let Some(unit) = picked.events.committed().cloned() {
                run.push(("prefs.set".into(), json!({"path": "unitsAndRulers.rulers", "value": unit})));
            }
        });
    });
    Section::new(tl!("Guides")).show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            command_toggles(ui, &mut run, &guides);
            let styles = guide_styles();
            let picked = Select::new(tl!("Guide Style"), Bind::given(guide_style), &styles)
                .tooltip(tl!("Style in which to draw guides").to_owned())
                .picture(|style: &GuideLineStyle, cx: &ContentPainterCx, rect: egui::Rect| paint_guide_style(*style, cx, rect))
                .picture_only()
                .picture_aspect(craft::ui::list::ThumbAspect::new(3, 1))
                .show(ui);
            if let Some(style) = picked.events.committed() {
                run.push(("prefs.set".into(), json!({"path": "guidesGridAndSlices.guideStyle", "value": style.name()})));
            }
            IconButton::command(IconId::new("plus"), CommandRef::new("view.newGuide")).label(tl!("New Guide…")).tooltip(tl!("New Guide…")).show(ui);
            IconButton::command(IconId::new("trash"), CommandRef::new("view.clearGuides")).label(tl!("Clear Guides")).tooltip(tl!("Clear Guides")).show(ui);
        });
    });
    quick_actions_section(ui, quick_actions);
    let ctx = ui.ctx().clone();
    for (id, params) in run {
        let params = if params.is_null() { json!({}) } else { params };
        if let Err(e) = crate::menus::invoke(app, &ctx, &id, params) {
            app.ui.status = e;
            app.ui.status_error = true;
        }
    }
    // Custom… and the swatch: the picker opens on the Background's colour, and its OK runs the command with the picked
    // one. Cancel runs nothing.
    if let (true, FillRow::Unpainted(rgb)) = (ask.custom, facts.fill) {
        let title = crate::color_picker_ui::title_for(tl!("Fill"));
        crate::color_picker_ui::open_for_command(app, &title, rgb, photocraft_engine::background_cmds::REPLACE, json!({"fill": "custom"}));
    }
}

#[cfg(test)]
#[path = "document_fill_tests.rs"]
mod document_fill_tests;

#[cfg(test)]
#[path = "document_mode_menu_tests.rs"]
mod document_mode_menu_tests;

#[cfg(test)]
#[path = "document_position_fields_tests.rs"]
mod document_position_fields_tests;

#[cfg(test)]
#[path = "document_quick_actions_tests.rs"]
mod document_quick_actions_tests;

#[cfg(test)]
#[path = "document_tooltips_tests.rs"]
mod document_tooltips_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use egui::vec2;
    use egui_kittest::kittest::{NodeT as _, Queryable as _};

    /// #5661: a 1 x 1 px document at 300 ppi is 0.0033 in wide. With the rulers in inches the
    /// Width/Height fields clamped that to 0.01 in (3 px) and resized the document unasked.
    #[test]
    fn tiny_document_in_inches_is_not_resized_by_showing_it() {
        use egui_kittest::Harness;
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 1, "height": 1, "resolution": 300, "background": "white"})).unwrap();
        app.session.prefs.edit(|p| p.units_and_rulers.rulers = photocraft_engine::prefs::Unit::Inches);
        let undo = app.session.active().unwrap().history.entries().len();
        let mut h = Harness::builder()
            .with_context(app.ctx().clone())
            .with_size(vec2(320.0, 600.0))
            .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| properties(app, ui), app);
        PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
        h.run_steps(3);
        let st = h.state().session.active().unwrap();
        assert_eq!((st.doc.size.width, st.doc.size.height), (1, 1));
        assert_eq!(st.history.entries().len(), undo, "no history step");
    }

    fn harness(width: f32) -> egui_kittest::Harness<'static, Box<PhotocraftApp>> {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 580, "height": 175, "resolution": 72, "background": "white"})).unwrap();
        let mut h = egui_kittest::Harness::builder()
            .with_context(app.ctx().clone())
            .with_size(vec2(width, 700.0))
            .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| properties(app, ui), app);
        PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
        h.run_steps(4);
        h
    }

    /// #20811: the Canvas rows share one control column and fill the row: Mode, the bit depth and
    /// Fill line up on both edges after the label column, the W and H fields start there too (#20808),
    /// and the second column (X, Y) ends where they end. Fill's row is its swatch, then its dropdown (#30104).
    #[test]
    fn canvas_rows_share_the_control_column_and_fill_the_row() {
        use egui::accesskit::Role;
        let h = harness(300.0);
        let mode = h.get_by_role_and_label(Role::ComboBox, "Color Mode").rect();
        let depth = h.get_by_role_and_label(Role::ComboBox, "Depth").rect();
        let fill = h.get_by_role_and_label(Role::ColorWell, "Fill Color").rect().union(h.get_by_role_and_label(Role::ComboBox, "Fill").rect());
        for (name, r) in [("Depth", depth), ("Fill", fill)] {
            assert!((r.left() - mode.left()).abs() < 0.5, "{name} starts at {} but Mode at {}", r.left(), mode.left());
            assert!((r.right() - mode.right()).abs() < 0.5, "{name} ends at {} but Mode at {}", r.right(), mode.right());
        }
        let fact = h.get_by_label("Resolution: 72 pixels/inch").rect();
        assert!(mode.left() > fact.left(), "Mode starts at the inset ({}), with no label column before it", mode.left());
        // #20808: W and H join the label column too, so their fields start where Mode does.
        for name in ["W", "H"] {
            let field = h.get_all_by_label(name).map(|n| n.rect()).max_by(|a, b| a.left().total_cmp(&b.left())).expect("the field");
            assert!((field.left() - mode.left()).abs() < 0.5, "{name} starts at {} but Mode at {}", field.left(), mode.left());
        }
        let y = h.get_all_by_label("Y").map(|n| n.rect()).max_by(|a, b| a.right().total_cmp(&b.right())).expect("the Y field");
        assert!((y.right() - mode.right()).abs() < 0.5, "Y ends at {} but Mode at {}", y.right(), mode.right());
        // A wider panel widens the rows instead of leaving room after them.
        let wide = harness(420.0).get_by_role_and_label(Role::ComboBox, "Color Mode").rect();
        assert!(wide.width() > mode.width(), "Mode stays {} wide in a wider panel", mode.width());
    }

    /// #20811: orientation, rulers, grids and guides are icon buttons, not text buttons whose width follows their words.
    /// The Quick Actions below them are text buttons (#30108).
    #[test]
    fn panel_buttons_are_icon_buttons() {
        use egui::accesskit::Role;
        let h = harness(300.0);
        let sections = ["Canvas", "Rulers & Grids", "Guides", "Quick Actions"];
        let quick_actions = QUICK_ACTIONS.map(|(label, _, _)| label);
        let buttons: Vec<_> = h
            .query_all_by_role(Role::Button)
            .filter(|n| {
                let name = n.accesskit_node().label().unwrap_or_default();
                !sections.contains(&name.as_str()) && !quick_actions.contains(&name.as_str())
            })
            .collect();
        assert!(buttons.len() >= 9, "{} buttons", buttons.len());
        for b in buttons {
            let r = b.rect();
            assert!(r.width() <= r.height() + 1.0, "{:?} is {} wide: a text button, not an icon", b.accesskit_node().label(), r.width());
        }
    }

    #[test]
    fn document_dropdowns_map_to_live_mode_commands() {
        for id in MODES.iter().map(|m| m.2).chain(DEPTHS.iter().map(|d| d.2)) {
            assert!(photocraft_engine::commands::find(id).is_some(), "{id} is not an engine command");
        }
    }

    #[test]
    fn document_dropdowns_show_localized_values() {
        use crate::i18n::{Lang, fixture_lang, with_language};
        use egui::accesskit::Role;

        let catalog = "\tRGB Color\tRGB 颜色\n\t8 Bits/Channel\t8 位/通道\n\tPixels\t像素\n";
        let zh = fixture_lang("zh-hans", catalog);
        for (lang, expected) in [(Lang::EN, ["RGB Color", "8 Bits/Channel", "Pixels"]), (zh, ["RGB 颜色", "8 位/通道", "像素"])] {
            with_language(lang, || {
                let h = harness(420.0);
                for (name, value) in ["Color Mode", "Depth", "Units"].into_iter().zip(expected) {
                    assert_eq!(h.get_by_role_and_label(Role::ComboBox, name).accesskit_node().value().as_deref(), Some(value), "{name}");
                }
            });
        }
    }
}

#[cfg(test)]
#[path = "document_guides_tests.rs"]
mod document_guides_tests;
