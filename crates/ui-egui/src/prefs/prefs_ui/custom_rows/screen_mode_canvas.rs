//! Preferences › Interface › Appearance: the Color / Border grid, one row per screen mode and one for documents with
//! artboards (#25948), edited in the open Preferences draft. Each row's colour, custom colour and border are its own.
use std::sync::Mutex;

use craft::behavior::{ColumnWidth, IconId};
use craft::theme::{Rgba, Srgba};
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _};
use craft::ui::display::{Icon, Text};
use craft::ui::layout::GridFit;
use craft::ui::layout_components::{Grid, Row};
use craft::ui::patterns::preferences::SettingsDraft;
use craft::ui::pickers::Select;
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::env::Label;
use craft::ui::runtime::requests::ColorRequest;
use photocraft_engine::prefs::{self, PasteboardSlot};

/// The colour entries of every row, in order (#25946); Select Custom Color… follows them.
const COLORS: [(&str, &str); 6] =
    [("default", "Default"), ("black", "Black"), ("darkGray", "Dark Gray"), ("mediumGray", "Medium Gray"), ("lightGray", "Light Gray"), ("custom", "Custom")];

/// The border entries of every row, in order.
const BORDERS: [(&str, &str); 3] = [("line", "Line"), ("dropShadow", "Drop Shadow"), ("none", "None")];

/// The row's label, the names of its colour and its border list, and the title of its Color Picker.
fn names(slot: PasteboardSlot) -> [&'static str; 4] {
    match slot {
        PasteboardSlot::Standard => ["Standard Screen Mode", "Standard Screen Mode color", "Standard Screen Mode border", "Standard Screen Mode Canvas Color"],
        PasteboardSlot::FullScreenWithMenus => {
            ["Full Screen with Menus", "Full Screen with Menus color", "Full Screen with Menus border", "Full Screen with Menus Canvas Color"]
        }
        PasteboardSlot::FullScreen => ["Full Screen", "Full Screen color", "Full Screen border", "Full Screen Canvas Color"],
        PasteboardSlot::Artboards => ["Artboards", "Artboards color", "Artboards border", "Artboards Canvas Color"],
    }
}

/// The slot whose custom colour the setting `key` holds.
pub(in super::super) fn slot_of_custom(key: &str) -> Option<PasteboardSlot> {
    PasteboardSlot::ALL.into_iter().find(|slot| slot.custom_color_key() == key)
}

/// The grid and the note under it.
pub(super) fn grid(ui: &mut egui::Ui, draft: &mut SettingsDraft, pending: &Mutex<Option<ColorRequest>>) {
    const COLUMNS: &[ColumnWidth] = &[ColumnWidth::Content, ColumnWidth::Content, ColumnWidth::Content];
    Grid::new(COLUMNS).fit(GridFit::Fixed).show(ui, |ui, _| {
        Text::new(Label::Empty).show(ui);
        Text::new(tl!("Color")).show(ui);
        Text::new(tl!("Border")).show(ui);
        for slot in PasteboardSlot::ALL {
            let [label, color, border, _] = names(slot);
            Text::new(tl!(label)).show(ui);
            color_select(ui, draft, slot, tl!(color), pending);
            border_select(ui, draft, slot, tl!(border));
        }
    });
    Row::new().show(ui, |ui, _| {
        Icon::new(IconSpec::svg(IconId::new("info"))).label(tl!("Note")).show(ui);
        Text::new(tl!("The Artboards settings take effect only with GPU drawing in RGB documents.")).show(ui);
    });
}

/// A row's colours: the entries, a separator and Select Custom Color…, which opens the window's Color Picker at the
/// row's remembered custom colour. Its OK sets the row to Custom with the picked colour (`dialogs::take`); Custom
/// applies the remembered colour without opening the picker.
fn color_select(ui: &mut egui::Ui, draft: &mut SettingsDraft, slot: PasteboardSlot, name: &str, pending: &Mutex<Option<ColorRequest>>) {
    let current: String = draft.get(slot.color_key()).unwrap_or_default();
    let selected = COLORS.iter().find(|(value, _)| *value == current).map(|(value, _)| *value);
    let mut entries: Vec<Entry<Option<&'static str>>> = COLORS.iter().map(|(value, label)| Entry::new(Some(*value), tl!(label))).collect();
    entries.push(Entry::separator());
    entries.push(Entry::new(None, tl!("Select Custom Color…")));
    let select = Select::new(name.to_string(), Bind::given(selected), &entries)
        .id_salt(slot.color_key())
        .tooltip(tl!("The colour this row gives the area around the document."));
    match select.show(ui).events.committed().cloned() {
        Some(Some(value)) => draft.set(slot.color_key(), &value),
        Some(None) => {
            let key = slot.custom_color_key();
            let [.., title] = names(slot);
            let hex: String = draft.get(key).unwrap_or_default();
            let [r, g, b] = prefs::parse_hex(&hex).unwrap_or([0x60, 0x90, 0xc0]);
            let request = ColorRequest::new(key, Srgba::from(Rgba::rgb(r, g, b))).title(tl!(title));
            *pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(request);
        }
        None => {}
    }
}

/// A row's border list.
fn border_select(ui: &mut egui::Ui, draft: &mut SettingsDraft, slot: PasteboardSlot, name: &str) {
    let current: String = draft.get(slot.border_key()).unwrap_or_default();
    let selected = BORDERS.iter().find(|(value, _)| *value == current).map_or("none", |(value, _)| *value);
    let entries: Vec<Entry<&'static str>> = BORDERS.iter().map(|(value, label)| Entry::new(*value, tl!(label))).collect();
    let select = Select::new(name.to_string(), Bind::given(selected), &entries)
        .id_salt(slot.border_key())
        .tooltip(tl!("How this row marks the edge of the document against the area around it."));
    if let Some(value) = select.show(ui).events.committed() {
        draft.set(slot.border_key(), value);
    }
}
