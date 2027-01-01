//! The Info panel's Color Sampler cells (#11735): two in a row, each with its number above the button that opens its
//! readout menu, and its colour in the mode and range picked there.

use craft::behavior::IconId;
use craft::ui::buttons::{IconButton, PopupMark};
use craft::ui::contract::{Entry, Gap, PopupKind, Props as _, Show as _, ShowContainer as _, Trigger};
use craft::ui::display::{Divider, Text};
use craft::ui::layout::{CellAlign, GridFit};
use craft::ui::layout_components::{Grid, Row, Stack};
use craft::ui::menu::Menu;
use craft::ui::runtime::env::{Env, Label};
use photocraft_engine::sampler_readout::{SamplerMode, SamplerRange};

use super::{HALVES, InfoCell, InfoWords, PhotocraftApp, Value, info_half, json, sampler_readouts};

/// One Color Sampler as the panel shows it.
pub(crate) struct SamplerCell {
    index: u64,
    number: u64,
    mode: SamplerMode,
    range: SamplerRange,
    /// What names the values: the colour space the engine read them in.
    space: String,
    values: Vec<Value>,
    /// A Multichannel document's Actual Color is its channel list: each extra channel's name and ink percent under the
    /// point, spot channels first, as the pointer's readout lists them.
    inks: Option<Vec<(String, i64)>>,
}

/// What a pick in a cell's menu changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pick {
    Mode(SamplerMode),
    Range(SamplerRange),
}

/// The cells of the active document's samplers; none while the panel menu's Color Samplers is off.
pub(crate) fn sampler_rows(app: &mut PhotocraftApp) -> Vec<SamplerCell> {
    if app.ui.analysis.hide_color_samplers {
        return Vec::new();
    }
    let multichannel = app.session.active().is_some_and(|st| st.doc.mode == photocraft_color::ColorMode::Multichannel);
    let cell = |point: &Value| {
        let mode: SamplerMode = serde_json::from_value(point["mode"].clone()).ok()?;
        let inks = (multichannel && mode == SamplerMode::Actual).then(|| {
            let channels = point["channels"].as_array().map(Vec::as_slice).unwrap_or_default();
            let ink = |spot: bool| {
                channels
                    .iter()
                    .filter(move |c| c["spot"].as_bool() == Some(spot))
                    .map(|c| (c["name"].as_str().unwrap_or_default().to_owned(), c["percent"].as_i64().unwrap_or(0)))
            };
            ink(true).chain(ink(false)).collect()
        });
        Some(SamplerCell {
            index: point["index"].as_u64()?,
            number: point["number"].as_u64()?,
            mode,
            range: SamplerRange::from_bits(point["range"].as_u64()?)?,
            space: point["readout"]["space"].as_str()?.to_owned(),
            values: point["readout"]["values"].as_array()?.clone(),
            inks,
        })
    };
    sampler_readouts(app).iter().filter_map(cell).collect()
}

fn mode_name(mode: SamplerMode) -> &'static str {
    match mode {
        SamplerMode::Actual => tl!("Actual Color"),
        SamplerMode::Proof => tl!("Proof Color"),
        SamplerMode::Gray => tl!("Grayscale"),
        SamplerMode::Rgb => tl!("RGB Color"),
        SamplerMode::Web => tl!("Web Color"),
        SamplerMode::Hsb => tl!("HSB Color"),
        SamplerMode::Hsl => tl!("HSL Color"),
        SamplerMode::Cmyk => tl!("CMYK Color"),
        SamplerMode::Lab => tl!("Lab Color"),
        SamplerMode::TotalInk => tl!("Total Ink"),
    }
}

fn range_name(range: SamplerRange) -> &'static str {
    match range {
        SamplerRange::Bits8 => tl!("8-bit (0-255)"),
        SamplerRange::Bits16 => tl!("16-bit (0-32768)"),
        SamplerRange::Bits32 => tl!("32-bit (0.0-1.0)"),
    }
}

/// The menu's rows, with the cell's mode and range checked.
fn menu(cell: &SamplerCell) -> Vec<Entry<Pick>> {
    let mut rows = Vec::new();
    for mode in SamplerMode::ALL {
        if matches!(mode, SamplerMode::Gray | SamplerMode::TotalInk) {
            rows.push(Entry::separator());
        }
        rows.push(Entry::new(Pick::Mode(mode), mode_name(mode)).checked(mode == cell.mode));
    }
    rows.push(Entry::separator());
    rows.extend(SamplerRange::ALL.map(|range| Entry::new(Pick::Range(range), range_name(range)).checked(range == cell.range)));
    rows
}

/// The cell's channel names and values.
fn channels(cell: &SamplerCell, words: &InfoWords, env: &Env) -> Vec<InfoCell> {
    if let Some(inks) = &cell.inks {
        return inks.iter().map(|(name, percent)| (Label::from(format!("{name}:")), Some(Label::from(format!("{percent}%"))))).collect();
    }
    let letters = |letters: &[&'static str]| letters.iter().map(|letter| Label::from(*letter)).collect::<Vec<_>>();
    // Each channel's name and unit.
    let (names, units): (Vec<Label>, &[&str]) = match cell.space.as_str() {
        "gray" => (vec![words.k.clone()], if cell.range == SamplerRange::Bits8 { &["%"] } else { &[""] }),
        "cmyk" => (vec![words.c.clone(), words.m.clone(), words.y.clone(), words.k.clone()], &["%"; 4]),
        "hsb" => (letters(&["H", "S", "B"]), &["°", "%", "%"]),
        "hsl" => (letters(&["H", "S", "L"]), &["°", "%", "%"]),
        "lab" => (letters(&["L", "a", "b"]), &[""; 3]),
        "totalInk" => (letters(&["Σ"]), &["%"]),
        _ => (vec![words.r.clone(), words.g.clone(), words.b.clone()], &[""; 3]),
    };
    let text = |value: &Value| match value {
        Value::String(text) => text.clone(),
        value => env.format().number_ungrouped(value.as_f64().unwrap_or(0.0), if value.is_f64() { 3 } else { 0 }),
    };
    names.into_iter().zip(units).zip(&cell.values).map(|((name, unit), value)| (name, Some(Label::from(format!("{}{unit}", text(value)))))).collect()
}

/// Draws the cells and applies a pick from one of their menus.
pub(super) fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui, cells: &[SamplerCell]) {
    let env = Env::of(ui);
    let words = env.words::<InfoWords>();
    let mut picked = None;
    for row in cells.chunks(HALVES.len()) {
        Divider::horizontal().show(ui);
        let _ = Grid::new(&HALVES).fit(GridFit::Fixed).cells(CellAlign::Top).show(ui, |ui, _| {
            for cell in row {
                if let Some(pick) = sampler_cell(ui, cell, &channels(cell, &words, &env)) {
                    picked = Some((cell.index, pick));
                }
            }
        });
    }
    let Some((index, pick)) = picked else { return };
    let params = match pick {
        Pick::Mode(mode) => json!({"index": index, "mode": mode}),
        Pick::Range(range) => json!({"index": index, "range": range.bits()}),
    };
    if let Err(error) = app.run("view.colorSamplers.setReadout", params) {
        app.ui.status = error;
        app.ui.status_error = true;
    }
}

fn sampler_cell(ui: &mut egui::Ui, cell: &SamplerCell, channels: &[InfoCell]) -> Option<Pick> {
    let label = crate::i18n::fmt(tl!("#{number} Color Readout"), &[("number", &cell.number.to_string())]);
    let opener = Row::new()
        .gap(Gap::Tight)
        .show(ui, |ui, _| {
            let opener = Stack::new().gap(Gap::Tight).show(ui, |ui, _| {
                Text::new(Label::from(format!("#{}", cell.number))).show(ui);
                IconButton::new(IconId::new("eyedropper"))
                    .label(label.clone())
                    .popup(PopupKind::Menu)
                    .popup_mark(PopupMark::Menu)
                    .choice(mode_name(cell.mode))
                    .show(ui)
                    .response
            });
            info_half(ui, channels);
            opener.inner
        })
        .inner??;
    Menu::new(label).values().opened_by(&opener, Trigger::Press).pick(ui, &menu(cell)).picked
}

#[cfg(test)]
#[path = "samplers_tests.rs"]
mod samplers_tests;
