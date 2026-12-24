//! The Guides, Grid & Slices colour rows: a named colour, a line style where the row has one and a swatch that opens
//! the colour picker, edited in the open Preferences draft. The artboard rows share the checkbox that gates the
//! inactive one.
use std::sync::Mutex;

use craft::theme::{Rgba, Srgba};
use craft::ui::choice::{Checkbox, Swatch};
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _};
use craft::ui::form::Field;
use craft::ui::layout_components::Row;
use craft::ui::patterns::preferences::SettingsDraft;
use craft::ui::pickers::Select;
use craft::ui::runtime::requests::ColorRequest;
use photocraft_engine::prefs;

pub(in super::super) const GUIDE_COLOR: &str = "guidesGridAndSlices.guideColor";
pub(in super::super) const GUIDE_STYLE: &str = "guidesGridAndSlices.guideStyle";
pub(in super::super) const SHOW_INACTIVE: &str = "guidesGridAndSlices.showInactiveArtboardGuides";
pub(in super::super) const ACTIVE_COLOR: &str = "guidesGridAndSlices.artboardGuideColor";
pub(in super::super) const ACTIVE_STYLE: &str = "guidesGridAndSlices.artboardGuideStyle";
pub(in super::super) const INACTIVE_COLOR: &str = "guidesGridAndSlices.inactiveArtboardGuideColor";
pub(in super::super) const INACTIVE_STYLE: &str = "guidesGridAndSlices.inactiveArtboardGuideStyle";
pub(in super::super) const SMART_GUIDE_COLOR: &str = "guidesGridAndSlices.smartGuideColor";
pub(in super::super) const GRID_COLOR: &str = "guidesGridAndSlices.gridColor";
pub(in super::super) const GRID_STYLE: &str = "guidesGridAndSlices.gridStyle";
pub(in super::super) const SLICE_COLOR: &str = "guidesGridAndSlices.sliceColor";

/// The named colours, in list order, as the canvas draws them.
const COLORS: [(&str, &str); 9] = [
    ("Light Blue", "#4a84ff"),
    ("Light Red", "#ff4a4a"),
    ("Green", "#4aff4a"),
    ("Medium Blue", "#4a4aff"),
    ("Yellow", "#ffff4a"),
    ("Magenta", "#ff4aff"),
    ("Cyan", "#4affff"),
    ("Light Gray", "#e6e6e6"),
    ("Black", "#000000"),
];

pub(super) fn rows(ui: &mut egui::Ui, draft: &mut SettingsDraft, pending: &Mutex<Option<ColorRequest>>) {
    color_row(ui, draft, &ACTIVE, true, pending);
    let shown: bool = draft.get(SHOW_INACTIVE).unwrap_or_default();
    let mut next = shown;
    Checkbox::new(Bind::bound(&mut next)).label(tl!("Show Inactive Artboard Guides")).tooltip(tl!("Whether to show inactive Artboard guides")).show(ui);
    if next != shown {
        draft.set(SHOW_INACTIVE, &next);
    }
    color_row(ui, draft, &INACTIVE, next, pending);
}

/// The colour row of `key`: the canvas guides, smart guides, grid or slices.
pub(super) fn color_rows(ui: &mut egui::Ui, key: &str, draft: &mut SettingsDraft, pending: &Mutex<Option<ColorRequest>>) {
    let row = match key {
        GUIDE_COLOR => &CANVAS,
        SMART_GUIDE_COLOR => &SMART,
        GRID_COLOR => &GRID,
        SLICE_COLOR => &SLICES,
        _ => return,
    };
    color_row(ui, draft, row, true, pending);
}

/// One colour row. With `custom`, its list starts with Custom… and a separator and a swatch follows; without, a stored
/// colour that is none of the named ones shows as its hex and stays as it is.
struct ColorRow {
    label: &'static str,
    color: &'static str,
    style: Option<&'static str>,
    custom: bool,
    color_label: &'static str,
    style_label: &'static str,
    swatch_label: &'static str,
}

const CANVAS: ColorRow = ColorRow {
    label: "Canvas",
    color: GUIDE_COLOR,
    style: Some(GUIDE_STYLE),
    custom: true,
    color_label: "Canvas guide color",
    style_label: "Canvas guide style",
    swatch_label: "Choose canvas guide color",
};
const ACTIVE: ColorRow = ColorRow {
    label: "Artboard",
    color: ACTIVE_COLOR,
    style: Some(ACTIVE_STYLE),
    custom: true,
    color_label: "Artboard guide color",
    style_label: "Artboard guide style",
    swatch_label: "Choose artboard guide color",
};
const INACTIVE: ColorRow = ColorRow {
    label: "Inactive Artboard",
    color: INACTIVE_COLOR,
    style: Some(INACTIVE_STYLE),
    custom: true,
    color_label: "Inactive artboard guide color",
    style_label: "Inactive artboard guide style",
    swatch_label: "Choose inactive artboard guide color",
};
const SMART: ColorRow = ColorRow {
    label: "Smart Guides",
    color: SMART_GUIDE_COLOR,
    style: None,
    custom: true,
    color_label: "Smart guide color",
    style_label: "",
    swatch_label: "Choose smart guide color",
};
const GRID: ColorRow = ColorRow {
    label: "Color",
    color: GRID_COLOR,
    style: Some(GRID_STYLE),
    custom: true,
    color_label: "Grid color",
    style_label: "Grid style",
    swatch_label: "Choose grid color",
};
const SLICES: ColorRow =
    ColorRow { label: "Line Color", color: SLICE_COLOR, style: None, custom: false, color_label: "Slice line color", style_label: "", swatch_label: "" };

/// The English label of a stored line style.
fn style_label(id: &str) -> &'static str {
    match id {
        "dashedLines" => tl!("Dashed Lines"),
        "dots" => tl!("Dots"),
        _ => tl!("Lines"),
    }
}

fn swatch_color([r, g, b]: [u8; 3]) -> Srgba {
    Srgba::from(Rgba::rgb(r, g, b))
}

fn color_row(ui: &mut egui::Ui, draft: &mut SettingsDraft, row: &ColorRow, enabled: bool, pending: &Mutex<Option<ColorRequest>>) {
    let hex: String = draft.get(row.color).unwrap_or_default();
    let rgb = prefs::parse_hex(&hex);
    let selected = COLORS.iter().find(|(_, color)| prefs::parse_hex(color) == rgb).map(|(_, color)| *color);
    let mut colors = if row.custom { vec![Entry::new(None, tl!("Custom…")), Entry::separator()] } else { Vec::new() };
    colors.extend(COLORS.iter().map(|(label, hex)| {
        let entry = Entry::new(Some(*hex), tl!(label));
        match prefs::parse_hex(hex) {
            Some(rgb) => entry.swatch(swatch_color(rgb)),
            None => entry,
        }
    }));
    let style_names = row.style.and_then(prefs::choices).unwrap_or_default();
    let styles: Vec<Entry<&'static str>> = style_names.iter().map(|id| Entry::new(*id, style_label(id))).collect();
    let style: Option<String> = row.style.and_then(|key| draft.get(key));
    let style = style_names.iter().copied().find(|id| Some(*id) == style.as_deref()).or(style_names.first().copied());
    Field::new(tl!(row.label)).id_salt(row.color).enabled(enabled).show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            let mut select = Select::new(tl!(row.color_label), Bind::given(selected), &colors).id_salt(row.color);
            if !row.custom {
                select = select.unlisted_label(hex.clone());
            }
            let color = select.show(ui);
            let choice = color.events.committed();
            if let Some(Some(hex)) = choice {
                draft.set(row.color, hex);
            }
            if let (Some(key), Some(style)) = (row.style, style) {
                let style = Select::new(tl!(row.style_label), Bind::given(style), &styles).id_salt(key).show(ui);
                if let Some(picked) = style.events.committed() {
                    draft.set(key, picked);
                }
            }
            if let (true, Some(rgb)) = (row.custom, rgb) {
                let rgb = swatch_color(rgb);
                let swatch = Swatch::new(tl!(row.swatch_label), rgb).picker(row.color).show(ui);
                let request = swatch.pick_color.or_else(|| (choice == Some(&None)).then(|| ColorRequest::new(row.color, rgb)));
                if let Some(request) = request {
                    *pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(request);
                }
            }
        });
    });
}
