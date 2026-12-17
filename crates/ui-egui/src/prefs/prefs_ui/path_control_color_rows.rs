//! Guides, Grid & Slices › Path and › Controls (#18995): the Path Options colour list, the width combo with its Other
//! entry and the preview of the line, and the Control Color list with its separator, which the shared rule API cannot
//! draw. They edit the open draft only; the path tools' gear follows the saved values
//! (`ToolOptions::sync_path_options`). Control Color is stored only: nothing draws with it yet.

use std::hash::{Hash, Hasher};

use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _};
use craft::ui::display::{Picture, PictureSize};
use craft::ui::form::Field;
use craft::ui::layout_components::{Row, Stack};
use craft::ui::patterns::preferences::SettingsDraft;
use craft::ui::pickers::{ComboBox, Select};
use craft::ui::runtime::env::Env;
use photocraft_engine::prefs::{self, ControlColor, PathOptionsColor};

pub(in super::super) const PATH_COLOR: &str = "guidesGridAndSlices.pathOptionsColor";
pub(in super::super) const PATH_WIDTH: &str = "guidesGridAndSlices.pathOptionsWidth";
pub(in super::super) const CONTROL_COLOR: &str = "guidesGridAndSlices.controlColor";

/// The preview's side in points.
const PREVIEW_SIDE: f32 = 32.0;

/// The Path Options entries in the reference's order, with their labels.
fn path_colors() -> [(PathOptionsColor, &'static str); 10] {
    use PathOptionsColor as C;
    [
        (C::Default, tl!("Default")),
        (C::LightBlue, tl!("Light Blue")),
        (C::LightRed, tl!("Light Red")),
        (C::Green, tl!("Green")),
        (C::MediumBlue, tl!("Medium Blue")),
        (C::Yellow, tl!("Yellow")),
        (C::Magenta, tl!("Magenta")),
        (C::Cyan, tl!("Cyan")),
        (C::LightGray, tl!("Light Gray")),
        (C::Black, tl!("Black")),
    ]
}

/// The Control Color entries in the reference's order; `None` is the separator after Default.
fn control_colors() -> [Option<(ControlColor, &'static str)>; 15] {
    use ControlColor as C;
    [
        Some((C::Classic, tl!("Classic"))),
        Some((C::Default, tl!("Default"))),
        None,
        Some((C::Green, tl!("Green"))),
        Some((C::Chartreuse, tl!("Chartreuse"))),
        Some((C::Yellow, tl!("Yellow"))),
        Some((C::Orange, tl!("Orange"))),
        Some((C::Red, tl!("Red"))),
        Some((C::Magenta, tl!("Magenta"))),
        Some((C::Purple, tl!("Purple"))),
        Some((C::Indigo, tl!("Indigo"))),
        Some((C::Fuchsia, tl!("Fuchsia"))),
        Some((C::Seafoam, tl!("Seafoam"))),
        Some((C::White, tl!("White"))),
        Some((C::Black, tl!("Black"))),
    ]
}

/// A width as the combo's text, "2 px".
fn width_text(width: f64) -> String {
    crate::i18n::fmt(tl!("{n} px"), &[("n", &prefs::fmt_decimals(width, 2))])
}

/// The width a typed text starts with ("2,5 px" is 2.5, "-2" is -2 and clamps later); `None` for a text with no number.
fn typed_width(text: &str) -> Option<f64> {
    let text = text.trim();
    let (sign, rest) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text.strip_prefix('+').unwrap_or(text)),
    };
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit() || matches!(c, '.' | ',')).collect();
    format!("{sign}{}", digits.replace(',', ".")).parse::<f64>().ok().filter(|w| w.is_finite())
}

/// Path: the Path Options list, the width combo under it and the preview beside them. `gear_color` is the path tools'
/// colour, which the list shows as its hex while no entry has it (`custom`); picking an entry replaces it.
pub(super) fn path_row(ui: &mut egui::Ui, draft: &mut SettingsDraft, gear_color: Option<[u8; 3]>) {
    let color: PathOptionsColor = draft.get(PATH_COLOR).unwrap_or_default();
    let width: f64 = draft.get(PATH_WIDTH).unwrap_or(1.0);
    let entries: Vec<Entry<PathOptionsColor>> = path_colors().into_iter().map(|(value, label)| Entry::new(value, label)).collect();
    let custom = gear_color.filter(|_| color == PathOptionsColor::Custom);
    Row::new().show(ui, |ui, _| {
        Stack::new().show(ui, |ui, _| {
            let label = tl!("Path Options");
            Field::new(label).id_salt(PATH_COLOR).show(ui, |ui, _| {
                let mut select =
                    Select::new(label, Bind::given(color), &entries).id_salt(PATH_COLOR).tooltip(tl!("Set the non-printing, on-screen display for paths"));
                if let Some([r, g, b]) = custom {
                    select = select.unlisted_label(format!("#{r:02x}{g:02x}{b:02x}"));
                }
                if let Some(picked) = select.show(ui).events.committed()
                    && *picked != color
                {
                    draft.set(PATH_COLOR, picked);
                }
            });
            width_field(ui, draft, width);
        });
        preview(ui, color.rgb().or(custom), width, entries.iter().find(|e| e.value() == Some(&color)).map(|e| e.label().clone()));
    });
}

/// The width combo: Other, a separator, then 1, 2 and 3 px; any width within the gear's Thickness range can be typed.
/// Other changes no value: it leaves the focus in the field for a typed width (the reference's Other is not measured).
fn width_field(ui: &mut egui::Ui, draft: &mut SettingsDraft, width: f64) {
    let (lo, hi) = prefs::range(PATH_WIDTH).unwrap_or((1.0, 1.0));
    let mut options = vec![Entry::new(String::new(), tl!("Other")), Entry::separator()];
    options.extend([1.0, 2.0, 3.0].map(|w| Entry::new(width_text(w), width_text(w))));
    let label = tl!("Width");
    Field::new(label).id_salt(PATH_WIDTH).show(ui, |ui, _| {
        let shown =
            ComboBox::new(label, Bind::given(width_text(width)), &options).id_salt(PATH_WIDTH).tooltip(tl!("Line thickness to use for Path display")).show(ui);
        let Some(typed) = shown.edit.events.committed() else { return };
        match typed_width(typed) {
            Some(next) => {
                let next = next.clamp(lo, hi);
                if next != width {
                    draft.set(PATH_WIDTH, &next);
                }
            }
            None if typed.trim().is_empty() => shown.edit.response.request_focus(),
            None => {}
        }
    });
}

/// The 32 × 32 preview: a horizontal line in the colour and width the path tools draw with, on the field well. The
/// Default colour is the theme's overlay line.
fn preview(ui: &mut egui::Ui, rgb: Option<[u8; 3]>, width: f64, name: Option<craft::ui::runtime::env::Label>) {
    let env = Env::of(ui);
    let tokens = env.tokens.tokens();
    let well = tokens.color.surface.sunken.0;
    let line = rgb.map_or(tokens.color.overlay.line.0, |[r, g, b]| [r, g, b, 255]);
    let scale = ui.ctx().pixels_per_point();
    let scale = if scale.is_finite() { scale.clamp(0.5, 8.0) } else { 1.0 };
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (well, line, width.to_bits(), scale.to_bits()).hash(&mut hash);
    let image = || preview_image(well, line, width as f32, scale);
    let color = name.map_or_else(|| tl!("Custom").to_string(), |label| label.as_str().to_string());
    let label = crate::i18n::fmt(tl!("Path preview: {color}, {width}"), &[("color", &color), ("width", &width_text(width))]);
    Picture::new(label, hash.finish(), &image).id_salt(PATH_WIDTH).extent(PictureSize::DevicePixels).checker(false).show(ui);
}

fn preview_image(well: [u8; 4], line: [u8; 4], width: f32, scale: f32) -> egui::ColorImage {
    let side = (PREVIEW_SIDE * scale).round() as usize;
    let [r, g, b, a] = well;
    let mut image = egui::ColorImage::filled([side, side], egui::Color32::from_rgba_unmultiplied(r, g, b, a));
    let ink = egui::Color32::from_rgba_unmultiplied(line[0], line[1], line[2], line[3]);
    let (margin, middle, half) = (4.0 * scale, side as f32 / 2.0, (width * scale).max(1.0) / 2.0);
    for (i, pixel) in image.pixels.iter_mut().enumerate() {
        let (x, y) = ((i % side) as f32 + 0.5, (i / side) as f32 + 0.5);
        if x < margin || x > side as f32 - margin {
            continue;
        }
        let cover = (half + 0.5 - (y - middle).abs()).clamp(0.0, 1.0);
        if cover > 0.0 {
            *pixel = pixel.blend(ink.gamma_multiply(cover));
        }
    }
    image
}

/// Controls: the Control Color list.
pub(super) fn control_row(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    let color: ControlColor = draft.get(CONTROL_COLOR).unwrap_or_default();
    let entries: Vec<Entry<ControlColor>> =
        control_colors().into_iter().map(|entry| entry.map_or_else(Entry::separator, |(value, label)| Entry::new(value, label))).collect();
    let label = tl!("Control Color");
    Field::new(label).id_salt(CONTROL_COLOR).show(ui, |ui, _| {
        let shown = Select::new(label, Bind::given(color), &entries).id_salt(CONTROL_COLOR).tooltip(tl!("Set control colors")).show(ui);
        if let Some(picked) = shown.events.committed()
            && *picked != color
        {
            draft.set(CONTROL_COLOR, picked);
        }
    });
}

#[cfg(test)]
#[path = "path_control_color_prefs_tests.rs"]
mod path_control_color_prefs_tests;
