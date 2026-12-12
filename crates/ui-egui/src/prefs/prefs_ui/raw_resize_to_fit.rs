//! RAW Defaults › Image Sizing › Resize to Fit (#17775): the checkbox, the mode select, the mode's numbers with their
//! unit, and Don't Enlarge. Off shows the mode as Default Size, with the numbers, the unit and Don't Enlarge greyed.
//! The sizes are kept in pixels and shown in the unit picked, converted at RAW Defaults › Resolution; the modes share
//! their numbers. Every edit goes to the window's draft, so nothing is written before Apply or OK; automation sets
//! the same `rawDefaults.resize*` keys with `prefs.set`.

use craft::behavior::NumberCodec;
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _};
use craft::ui::display::Text;
use craft::ui::layout_components::Row;
use craft::ui::patterns::preferences::{PreferencesWords, SettingsDraft};
use craft::ui::pickers::Select;
use craft::ui::runtime::env::Env;
use craft::ui::text::{NumberField, TextWords};
use photocraft_engine::prefs::{RawDefaults, RawResize, RawResizeUnit};

use super::super::custom_rows::{RangeNotice, range_alert_id};

/// The row's key.
pub(in super::super) const RESIZE_TO_FIT: &str = "rawDefaults.resizeToFit";
/// The settings the row draws, which have no rows of their own.
pub(in super::super) const DRAWN_HERE: [&str; 7] = [
    "rawDefaults.resizeMode",
    "rawDefaults.resizeWidth",
    "rawDefaults.resizeHeight",
    "rawDefaults.resizeUnit",
    "rawDefaults.resizeMegapixels",
    "rawDefaults.resizePercent",
    "rawDefaults.dontEnlarge",
];

/// The pixels a size in `unit` stands for, at `resolution` pixels per inch.
fn pixels_per(unit: RawResizeUnit, resolution: f64) -> f64 {
    match unit {
        RawResizeUnit::Pixels => 1.0,
        RawResizeUnit::Inches => resolution,
        RawResizeUnit::Centimeters => resolution / 2.54,
    }
}

/// What a size field takes in `unit`, and its decimals: whole pixels from 1, or 0.001 of an inch or a centimetre up to
/// the largest pixel size at the resolution. At a low resolution 0.001 of a centimetre is less than the smallest pixel
/// size the setting keeps, so the lower end is never below that: a value the field takes is the value shown next.
fn size_range(unit: RawResizeUnit, resolution: f64) -> ((f64, f64), usize) {
    let (least, hi) = RawDefaults::RESIZE_PIXELS.into_inner();
    let per = pixels_per(unit, resolution);
    match unit {
        RawResizeUnit::Pixels => ((1.0, hi), 0),
        _ => ((0.001_f64.max(least / per), hi / per), 3),
    }
}

/// The pixels a size shown in a unit worth `per` pixels stands for, within what the setting keeps.
fn to_pixels(shown: f64, per: f64) -> f64 {
    let (lo, hi) = RawDefaults::RESIZE_PIXELS.into_inner();
    (shown * per).clamp(lo, hi)
}

pub(in super::super) fn row(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    let raw: RawDefaults = draft.get("rawDefaults").unwrap_or_default();
    let resolution = f64::from(raw.resolution.max(1));
    let mut on = raw.resize_to_fit;
    let mut mode = on.then_some(raw.resize_mode);
    let mut unit = raw.resize_unit;
    let mut dont_enlarge = raw.dont_enlarge;
    let modes: Vec<Entry<Option<RawResize>>> = if on {
        [
            (RawResize::WidthHeight, tl!("Width & Height")),
            (RawResize::Dimensions, tl!("Dimensions")),
            (RawResize::LongSide, tl!("Long Side")),
            (RawResize::ShortSide, tl!("Short Side")),
            (RawResize::Megapixels, tl!("Megapixels")),
            (RawResize::Percentage, tl!("Percentage")),
        ]
        .into_iter()
        .map(|(mode, label)| Entry::new(Some(mode), label.to_string()))
        .collect()
    } else {
        vec![Entry::new(None, tl!("Default Size").to_string())]
    };
    let units = [
        Entry::new(RawResizeUnit::Pixels, tl!("pixels").to_string()),
        Entry::new(RawResizeUnit::Inches, tl!("inches").to_string()),
        Entry::new(RawResizeUnit::Centimeters, tl!("cm").to_string()),
    ];
    let per = pixels_per(unit, resolution);
    let (range, decimals) = size_range(unit, resolution);
    let was_on = raw.resize_to_fit;
    let shown_size = |pixels: f64| was_on.then(|| pixels / per);
    let (mut width, mut height, mut megapixels, mut percent) = (None, None, None, None);
    Row::new().show(ui, |ui, _| {
        craft::ui::choice::Checkbox::new(Bind::bound(&mut on)).label(tl!("Resize to Fit")).show(ui);
        Select::new(tl!("Resize mode").to_string(), Bind::bound(&mut mode), &modes).enabled(raw.resize_to_fit).show(ui);
    });
    Row::new().show(ui, |ui, _| match raw.resize_mode {
        RawResize::WidthHeight | RawResize::Dimensions => {
            let dimensions = raw.resize_mode == RawResize::Dimensions;
            if !dimensions {
                Text::new(tl!("W:").to_string()).show(ui);
            }
            width = number(ui, tl!("Width"), shown_size(raw.resize_width), range, decimals, None, raw.resize_to_fit);
            Text::new(if dimensions { "x".to_owned() } else { tl!("H:").to_string() }).show(ui);
            height = number(ui, tl!("Height"), shown_size(raw.resize_height), range, decimals, None, raw.resize_to_fit);
            Select::new(tl!("Unit").to_string(), Bind::bound(&mut unit), &units).enabled(raw.resize_to_fit).show(ui);
        }
        RawResize::LongSide | RawResize::ShortSide => {
            height = number(ui, tl!("Size"), shown_size(raw.resize_height), range, decimals, None, raw.resize_to_fit);
            Select::new(tl!("Unit").to_string(), Bind::bound(&mut unit), &units).enabled(raw.resize_to_fit).show(ui);
        }
        RawResize::Megapixels => {
            let range = RawDefaults::RESIZE_MEGAPIXELS.into_inner();
            megapixels = number(ui, tl!("Megapixels"), was_on.then_some(raw.resize_megapixels), range, 1, Some("MP"), raw.resize_to_fit);
        }
        RawResize::Percentage => {
            let range = RawDefaults::RESIZE_PERCENT.into_inner();
            percent = number(ui, tl!("Percentage"), was_on.then_some(raw.resize_percent), range, 2, Some("%"), raw.resize_to_fit);
        }
    });
    craft::ui::choice::Checkbox::new(Bind::bound(&mut dont_enlarge)).label(tl!("Don't Enlarge")).enabled(raw.resize_to_fit).show(ui);

    if on != raw.resize_to_fit {
        draft.set(RESIZE_TO_FIT, &on);
    }
    if let Some(mode) = mode.filter(|mode| raw.resize_to_fit && *mode != raw.resize_mode) {
        draft.set("rawDefaults.resizeMode", &mode);
    }
    if unit != raw.resize_unit {
        draft.set("rawDefaults.resizeUnit", &unit);
    }
    if dont_enlarge != raw.dont_enlarge {
        draft.set("rawDefaults.dontEnlarge", &dont_enlarge);
    }
    if let Some(shown) = width {
        draft.set("rawDefaults.resizeWidth", &to_pixels(shown, per));
    }
    if let Some(shown) = height {
        draft.set("rawDefaults.resizeHeight", &to_pixels(shown, per));
    }
    if let Some(value) = megapixels {
        draft.set("rawDefaults.resizeMegapixels", &value);
    }
    if let Some(value) = percent {
        draft.set("rawDefaults.resizePercent", &value);
    }
}

/// A number field within `lo..=hi`; a typed value past it keeps the closest end and leaves the range alert. Returns
/// the value it landed on.
fn number(ui: &mut egui::Ui, name: &str, value: Option<f64>, (lo, hi): (f64, f64), decimals: usize, unit: Option<&'static str>, enabled: bool) -> Option<f64> {
    let env = Env::of(ui);
    let units = env.units();
    let mut field = NumberField::new(name.to_owned(), Bind::given(value))
        .range(lo..=hi)
        .step(1.0)
        .whole_only(decimals == 0)
        .codec(NumberCodec::new(units.reader(None), decimals))
        .enabled(enabled);
    if let Some(unit) = unit {
        field = field.unit(unit);
    }
    let shown = field.show(ui);
    if shown.out_of_range.is_some() {
        let (low, high) = (units.number_ungrouped(lo, 0..=decimals), units.number_ungrouped(hi, 0..=decimals));
        let message = env.words::<TextWords>().range_value.fill(&[("low", low.as_str()), ("high", high.as_str())]);
        let title = env.words::<PreferencesWords>().title.as_str().to_owned().into();
        ui.data_mut(|data| data.insert_temp(range_alert_id(), RangeNotice { title, message, error_icon: true }));
    }
    shown.edit.events.landed().cloned().flatten()
}

#[cfg(test)]
#[path = "raw_resize_to_fit_tests.rs"]
mod raw_resize_to_fit_tests;
