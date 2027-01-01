//! Image › Trim: the reference application's Trim dialog (#26682). A "Based on" group of three radios (Transparent
//! pixels, Top left pixel color, Bottom right pixel color), a "Trim away" group with the four sides in two rows (Top
//! and Left, Bottom and Right), and OK and Cancel in a column at the top right.
//!
//! The dialog has no text field, so its letters work without Alt: a, o and m pick a radio; t, l, b and r toggle a
//! side. Alt with the letter does the same, and the sides underline theirs while Alt is held.
//!
//! It stays the command's schema dialog (`filter_dialog::open`), so the remembered values, the greyed Transparent
//! pixels (#26687), Enter / Escape and `ui.dialog.*` work as for every other command dialog; only its rows and its
//! button place differ. The command and its params stay as they are.

use craft::behavior::ColumnWidth;
use craft::keymap::{Chord, Key, Mods};
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft::ui::layout_components::Grid;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamKind};
use craft::ui::runtime::access::{Politeness, announce};
use craft::ui::runtime::env::Label;

pub const COMMAND: &str = "image.trim";
/// The value the radios hold.
pub const BASED_ON: &str = "basedOn";
/// The row that shows the sides and takes the letters. Keys under `__` are not command params.
const GRID: &str = "__sides";
const COLUMNS: &[ColumnWidth] = &[ColumnWidth::Content, ColumnWidth::Content];

/// The radios in the reference application's order: the command's id, the label and the letter that picks it.
pub const BASES: [(&str, &str, char); 3] = [
    ("transparent", tl_en!("Transparent pixels"), 'A'),
    ("topLeft", tl_en!("Top left pixel color"), 'O'),
    ("bottomRight", tl_en!("Bottom right pixel color"), 'M'),
];
/// The sides row by row over two columns: the command's key, the label and the letter that toggles it.
pub const SIDES: [(&str, &str, char); 4] =
    [("top", tl_en!("Top"), 'T'), ("left", tl_en!("Left"), 'L'), ("bottom", tl_en!("Bottom"), 'B'), ("right", tl_en!("Right"), 'R')];

/// The dialog's rows, in place of the schema's drop-down and column of boxes. `schema` is the command's rows as
/// the schema dialog built them: the radios keep the default and the greyed options of its `basedOn` row. The sides'
/// own rows stay, unseen, so their values are remembered and set as before; the grid row shows and edits them.
pub(crate) fn rows(schema: Vec<Param>) -> Vec<Param> {
    let based = schema.iter().find(|p| p.key == BASED_ON);
    let default = match based.map(|p| &p.kind) {
        Some(ParamKind::Choice { default, .. } | ParamKind::Radio { default, .. }) => default.clone(),
        _ => None,
    };
    let greyed: Vec<&str> = BASES.iter().map(|(id, ..)| *id).filter(|id| based.is_some_and(|p| !p.option_enabled(id))).collect();
    let pickable: Vec<&'static str> = BASES.iter().map(|(id, ..)| *id).filter(|id| !greyed.contains(id)).collect();
    let options = BASES.iter().map(|(id, label, _)| ((*id).to_owned(), Label::from(crate::i18n::t(label).to_string()))).collect();
    let mut list = vec![Param::new(BASED_ON, tl!("Based on"), ParamKind::radio(options, default)).disabled_options(greyed)];
    list.push(Param::section(tl!("Trim away")));
    // Ahead of the sides' unseen rows, so a value set from outside (`ui.dialog.set`) reaches the grid row: a row
    // that is not shown takes none.
    let grid = Param::custom(GRID, Label::Empty, move |ui, fields, _| sides(ui, fields, &pickable));
    list.push(grid.companions(SIDES.map(|(key, ..)| key)).on_set(set_side).full_width());
    list.extend(schema.into_iter().filter(|p| SIDES.iter().any(|(key, ..)| p.key == *key)).map(|p| p.shown(false)));
    list
}

/// A side set from outside the dialog: a boolean, kept as the side's own row keeps it. The grid row's own key is
/// not a side and takes no value.
fn set_side(fields: &mut DialogFields, key: &str, value: serde_json::Value) -> Result<(), String> {
    if !SIDES.iter().any(|(side, ..)| *side == key) {
        return Err(format!("{key} is not a side"));
    }
    let on = value.as_bool().ok_or_else(|| format!("{key} requires a boolean"))?;
    fields.set(key, FieldValue::Bool(on));
    Ok(())
}

/// The four sides in two rows, one sweep group: a drag from one box sets each it crosses. Then the letters.
fn sides(ui: &mut egui::Ui, fields: &mut DialogFields, pickable: &[&str]) -> egui::Response {
    let grid = Grid::new(COLUMNS).toggle_sweep().show(ui, |ui, _| {
        for (key, label, letter) in SIDES {
            let on = fields.bool(key).unwrap_or(true);
            let shown = Checkbox::new(Bind::given(on)).label(crate::i18n::t(label).to_string()).id_salt(key).access_key(letter).show(ui);
            if let Some(next) = shown.value().copied() {
                fields.set(key, FieldValue::Bool(next));
            }
        }
    });
    letters(ui, fields, pickable);
    grid.output
}

/// What a screen reader hears when a letter toggles a side away from the focus.
fn toggled(side: &str, on: bool) -> &'static str {
    match (side, on) {
        ("top", true) => tl!("Top on"),
        ("top", false) => tl!("Top off"),
        ("left", true) => tl!("Left on"),
        ("left", false) => tl!("Left off"),
        ("bottom", true) => tl!("Bottom on"),
        ("bottom", false) => tl!("Bottom off"),
        (_, true) => tl!("Right on"),
        (_, false) => tl!("Right off"),
    }
}

/// Takes this pass's presses of the dialog's letters, alone or with Alt (never Alt on macOS, whose Option types
/// characters), while the dialog is the top modal: a radio's letter picks it unless it is greyed, a side's letter
/// toggles it. A press counts once however long the key is held.
fn letters(ui: &egui::Ui, fields: &mut DialogFields, pickable: &[&str]) {
    let ctx = ui.ctx().clone();
    if ui.is_sizing_pass() || !craft::ui::runtime::overlay::drawing_top_modal(&ctx) {
        return;
    }
    let owner = egui::Id::unique("photocraft-trim-letters");
    let alt = !craft::ui::runtime::windows::os_of(&ctx).is_mac();
    let chords_of = |letter: char| -> Vec<Chord> {
        let key = Key::from_char(letter);
        key.into_iter().flat_map(|key| [Some(Chord::plain(key)), alt.then(|| Chord::new(Mods::ALT, key))]).flatten().collect()
    };
    let radios: Vec<Chord> = BASES.iter().flat_map(|(_, _, letter)| chords_of(*letter)).collect();
    let toggles: Vec<Chord> = SIDES.iter().flat_map(|(_, _, letter)| chords_of(*letter)).collect();
    for &chord in radios.iter().chain(&toggles) {
        craft::ui::runtime::keys::capture(&ctx, owner, chord);
    }
    while let Some((pressed, place)) = craft::ui::runtime::keys::take_first_claimed_placed(&ctx, owner, &radios) {
        // A held letter repeats: only its press picks, or a repeat would take back a radio clicked meanwhile.
        if place.is_some_and(|place| craft::ui::runtime::keys::key_repeat_at(&ctx, place) == Some(true)) {
            continue;
        }
        let picked = BASES.iter().find(|(_, _, letter)| Key::from_char(*letter) == Some(pressed.key));
        if let Some((id, label, _)) = picked
            && pickable.contains(id)
            && fields.text(BASED_ON) != Some(id)
        {
            fields.set(BASED_ON, FieldValue::Text((*id).to_owned()));
            announce(&ctx, crate::i18n::t(label).to_string(), Politeness::Polite);
        }
    }
    for (key, _, letter) in SIDES {
        // A held letter repeats: only its presses toggle, or the box would flicker and each flip be announced. Each
        // take reads one press, so two presses that arrive in one pass count as two.
        let taken = |chord: Chord| std::iter::from_fn(|| craft::ui::runtime::keys::take_claimed_press(&ctx, owner, chord).then_some(())).count();
        let presses: usize = chords_of(letter).into_iter().map(taken).sum();
        if presses % 2 == 1 {
            let on = !fields.bool(key).unwrap_or(true);
            fields.set(key, FieldValue::Bool(on));
            announce(&ctx, toggled(key, on).to_string(), Politeness::Polite);
        }
    }
}
