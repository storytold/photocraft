//! The Character panel's own panel menu (☰, #17956), in the reference application's order: Change Text Orientation,
//! the vertical-type rows, Character Alignment, the OpenType submenu, the character toggles (Faux Bold … Strikethrough),
//! Fractional Widths, System Layout, No Break, Middle Eastern Features and Reset Character. The dock adds only Close
//! and Close Tab Group after them (#20414: the registry entry's `closing_rows_only`).
//!
//! The toggles and the OpenType rows do what the panel's own buttons do: they set the selected characters while
//! typing, else every selected type layer, else the next type's style, and show their state as a check mark. Change
//! Text Orientation runs Type › Orientation on the selected layers. Standard Vertical Roman Alignment is checked while
//! vertical type's roman text runs turned 90° along the column, the standard roman alignment; new vertical text stands
//! upright, one character per em (#9470), and the row turns it (#16375). Tate-chu-yoko sets vertical type's characters
//! side by side across the column (#32333). Both are greyed for horizontal type, the first with its check, as the reference shows it. The rows PhotoCraft has no command for yet are greyed, Fractional Widths with a check
//! that follows the selected type layers' setting (#29630). Character Alignment and Middle Eastern Features are greyed submenu
//! rows: they show their submenu arrow, as the reference does, and open nothing, as PhotoCraft has no command for
//! their entries yet.

use craft::text::ui::character::{BaselinePosition, Caps};
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandSet as _, CommandState};
use serde_json::{Value, json};

use super::panel::{OPENTYPE_BUTTONS, toggle_opentype};
use super::{PhotocraftApp, values};

/// The Character panel menu's own commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft::ui::contract::CommandSet)]
#[command(prefix = "characterMenu")]
pub(crate) enum CharacterMenuCommand {
    #[command(label = "Change Text Orientation")]
    ChangeTextOrientation,
    #[command(label = "Standard Vertical Roman Alignment")]
    StandardVerticalRomanAlignment,
    #[command(label = "Tate-chu-yoko")]
    TateChuYoko,
    #[command(label = "Standard Ligatures")]
    StandardLigatures,
    #[command(label = "Contextual Alternates")]
    ContextualAlternates,
    #[command(label = "Discretionary Ligatures")]
    DiscretionaryLigatures,
    #[command(label = "Swash")]
    Swash,
    #[command(label = "Stylistic Alternates")]
    StylisticAlternates,
    #[command(label = "Titling Alternates")]
    TitlingAlternates,
    #[command(label = "Ordinals")]
    Ordinals,
    #[command(label = "Fractions")]
    Fractions,
    #[command(label = "Proportional Metrics")]
    ProportionalMetrics,
    #[command(label = "Kana")]
    Kana,
    #[command(label = "Roman Italics")]
    RomanItalics,
    #[command(label = "Faux Bold")]
    FauxBold,
    #[command(label = "Faux Italic")]
    FauxItalic,
    #[command(label = "All Caps")]
    AllCaps,
    #[command(label = "Small Caps")]
    SmallCaps,
    #[command(label = "Superscript")]
    Superscript,
    #[command(label = "Subscript")]
    Subscript,
    #[command(label = "Underline")]
    Underline,
    #[command(label = "Strikethrough")]
    Strikethrough,
    #[command(label = "Fractional Widths")]
    FractionalWidths,
    #[command(label = "System Layout")]
    SystemLayout,
    #[command(label = "No Break")]
    NoBreak,
    #[command(label = "Reset Character")]
    ResetCharacter,
}

use CharacterMenuCommand as C;

const RESET_CHARACTER: &str = "type.resetCharacter";

/// The ids Edit › Menus has always given the two submenu rows, from when they were command rows (#14447): they carry
/// them as their key, as they have no command now.
const CHARACTER_ALIGNMENT: &str = "characterMenu.characterAlignment";
const MIDDLE_EASTERN_FEATURES: &str = "characterMenu.middleEasternFeatures";

/// The OpenType submenu, in the order of the panel's OpenType buttons ([`OPENTYPE_BUTTONS`]).
const OPENTYPE: [C; 8] = [
    C::StandardLigatures,
    C::ContextualAlternates,
    C::DiscretionaryLigatures,
    C::Swash,
    C::StylisticAlternates,
    C::TitlingAlternates,
    C::Ordinals,
    C::Fractions,
];

/// The Japanese rows after [`OPENTYPE`], in Type › OpenType's order (#18312), with the command each mirrors. They
/// read their check and availability from that menu: Proportional Metrics greyed and checked, Kana and Roman Italics
/// only for Japanese text in a font that has the feature.
const JAPANESE: [(C, &str); 3] = [
    (C::ProportionalMetrics, photocraft_engine::type_extra_cmds::PROPORTIONAL_METRICS_COMMAND),
    (C::Kana, "type.openType.kana"),
    (C::RomanItalics, "type.openType.romanItalics"),
];

/// The character toggles, in menu order.
const TOGGLES: [C; 8] = [C::FauxBold, C::FauxItalic, C::AllCaps, C::SmallCaps, C::Superscript, C::Subscript, C::Underline, C::Strikethrough];

/// The command rows PhotoCraft has no command for yet: greyed, Fractional Widths with its check.
const GREYED: [C; 3] = [C::FractionalWidths, C::SystemLayout, C::NoBreak];

/// The Type › OpenType command the OpenType row `command` mirrors.
fn opentype_id(command: C) -> Option<&'static str> {
    if let Some(&(_, id)) = JAPANESE.iter().find(|(c, _)| *c == command) {
        return Some(id);
    }
    let at = OPENTYPE.iter().position(|c| *c == command)?;
    OPENTYPE_BUTTONS.get(at).map(|(_, id, _)| *id)
}

/// The rows of the Character panel menu, before the dock's own rows.
pub(crate) fn panel_rows(_app: &PhotocraftApp) -> Vec<PanelRow> {
    let command = |c: C| PanelRow::Command(CommandRef::from(c));
    // A submenu PhotoCraft has no entries for yet: greyed, with its arrow, opening nothing. Its key names it in Edit ›
    // Menus (`panel_item_id`), as the command row it was before, so a saved hidden setting still applies. A saved colour
    // is stored but not drawn: the pinned craft-libs gives submenu rows no tint.
    let greyed_submenu = |key: &str, label: &str| PanelRow::keyed(key.to_string(), PanelRow::SubmenuEnabled(label.to_string().into(), false, Vec::new()));
    let mut rows = vec![
        command(C::ChangeTextOrientation),
        command(C::StandardVerticalRomanAlignment),
        command(C::TateChuYoko),
        PanelRow::Separator,
        greyed_submenu(CHARACTER_ALIGNMENT, tl!("Character Alignment")),
        PanelRow::Separator,
        PanelRow::Submenu(tl!("OpenType").to_string().into(), OPENTYPE.into_iter().chain(JAPANESE.map(|(c, _)| c)).map(command).collect()),
    ];
    rows.extend(TOGGLES[..6].iter().copied().map(command));
    rows.extend([
        PanelRow::Separator,
        command(C::Underline),
        command(C::Strikethrough),
        PanelRow::Separator,
        command(C::FractionalWidths),
        command(C::SystemLayout),
        PanelRow::Separator,
        command(C::NoBreak),
        PanelRow::Separator,
        greyed_submenu(MIDDLE_EASTERN_FEATURES, tl!("Middle Eastern Features")),
        PanelRow::Separator,
        command(C::ResetCharacter),
    ]);
    rows
}

/// What the menu's marks read, as bits: a type target, its orientation, the roman alignment, each toggle's and each
/// OpenType row's check, Fractional Widths' check.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Shown(u32);

const TARGET: u32 = 1;
const CAN_RESET_CHARACTER: u32 = 1 << 1;
/// Standard Vertical Roman Alignment and Tate-chu-yoko are live: no type target (they set the next type's style), or vertical type among
/// the targeted layers, which alone take their change.
const ROMAN_LIVE: u32 = 1 << 2;
/// Its check: every described character turns its roman text along the column; greyed for horizontal type, checked.
const ROMAN_TURNED: u32 = 1 << 3;
const TOGGLE_AT: u32 = 4;
const OPENTYPE_AT: u32 = TOGGLE_AT + TOGGLES.len() as u32;
/// The Japanese rows' checks, then their availability.
const JAPANESE_AT: u32 = OPENTYPE_AT + OPENTYPE.len() as u32;
const JAPANESE_ENABLED_AT: u32 = JAPANESE_AT + JAPANESE.len() as u32;
const FRACTIONAL_WIDTHS: u32 = 1 << (JAPANESE_ENABLED_AT + JAPANESE.len() as u32);
/// Tate-chu-yoko's check: every described character of vertical type is set in it.
const TATE_CHU_YOKO: u32 = FRACTIONAL_WIDTHS << 1;

impl Shown {
    fn of(app: &PhotocraftApp) -> Shown {
        let (v, roman) = values::character_values_and_roman(app);
        let toggles = [
            v.faux_bold == Some(true),
            v.faux_italic == Some(true),
            values::layer_caps(app).map_or(v.caps == Some(Caps::AllCaps), |(caps, _)| caps == Caps::AllCaps),
            v.caps == Some(Caps::SmallCaps),
            v.position == Some(BaselinePosition::Superscript),
            v.position == Some(BaselinePosition::Subscript),
            v.underline == Some(true),
            v.strikethrough == Some(true),
        ];
        let mut bits = if super::target_text(app).is_some() { TARGET } else { 0 };
        if can_reset_character(app) {
            bits |= CAN_RESET_CHARACTER;
        }
        bits |= match roman {
            Some(marks) => ROMAN_LIVE | if marks.roman_turned { ROMAN_TURNED } else { 0 } | if marks.tate_chu_yoko { TATE_CHU_YOKO } else { 0 },
            None => ROMAN_TURNED,
        };
        for (i, on) in toggles.into_iter().enumerate() {
            bits |= u32::from(on) << (TOGGLE_AT as usize + i);
        }
        // Without a type layer the rows show the next type's features, which they set then.
        let defaults = (bits & TARGET == 0).then(|| super::defaults::default_styles_font_as_named(app).0);
        for (i, (tag, id, _)) in OPENTYPE_BUTTONS.iter().enumerate() {
            let on = match &defaults {
                Some(style) => photocraft_engine::type_extra_cmds::feature_on(style, tag),
                None => crate::view_cmds::checked(app, id).unwrap_or(false),
            };
            bits |= u32::from(on) << (OPENTYPE_AT as usize + i);
        }
        for (i, (_, id)) in JAPANESE.iter().enumerate() {
            bits |= u32::from(crate::view_cmds::checked(app, id).unwrap_or(false)) << (JAPANESE_AT as usize + i);
            bits |= u32::from(crate::menus::is_enabled(app, id)) << (JAPANESE_ENABLED_AT as usize + i);
        }
        // On in any of several layers, as Faux Bold and Underline show them; new type has it on.
        let targets = super::defaults::formatting_targets(app);
        if targets.is_empty() || targets.iter().any(|(t, _)| t.fractional_widths) {
            bits |= FRACTIONAL_WIDTHS;
        }
        Shown(bits)
    }

    /// Whether `command`'s row shows its check.
    fn checked(self, command: C) -> bool {
        let bit = |at: u32| self.0 & (1 << at) != 0;
        if command == C::StandardVerticalRomanAlignment {
            return self.0 & ROMAN_TURNED != 0;
        }
        if command == C::TateChuYoko {
            return self.0 & TATE_CHU_YOKO != 0;
        }
        if let Some(i) = TOGGLES.iter().position(|c| *c == command) {
            return bit(TOGGLE_AT + i as u32);
        }
        if let Some(i) = OPENTYPE.iter().position(|c| *c == command) {
            return bit(OPENTYPE_AT + i as u32);
        }
        if let Some(i) = JAPANESE.iter().position(|(c, _)| *c == command) {
            return bit(JAPANESE_AT + i as u32);
        }
        command == C::FractionalWidths && self.0 & FRACTIONAL_WIDTHS != 0
    }

    fn states(self) -> Vec<(CommandRef, CommandState)> {
        let mut states = vec![(CommandRef::from(C::ChangeTextOrientation), CommandState::new().enabled(self.0 & TARGET != 0))];
        states.push((CommandRef::from(C::ResetCharacter), CommandState::new().enabled(self.0 & CAN_RESET_CHARACTER != 0)));
        for vertical in [C::StandardVerticalRomanAlignment, C::TateChuYoko] {
            states.push((CommandRef::from(vertical), CommandState::new().enabled(self.0 & ROMAN_LIVE != 0).checked(self.checked(vertical))));
        }
        for command in OPENTYPE.into_iter().chain(TOGGLES) {
            states.push((CommandRef::from(command), CommandState::new().checked(self.checked(command))));
        }
        for (i, (command, _)) in JAPANESE.into_iter().enumerate() {
            let enabled = self.0 & (1 << (JAPANESE_ENABLED_AT + i as u32)) != 0;
            states.push((CommandRef::from(command), CommandState::new().enabled(enabled).checked(self.checked(command))));
        }
        for command in GREYED {
            states.push((CommandRef::from(command), CommandState::new().enabled(false).checked(self.checked(command))));
        }
        states
    }
}

/// The state of each command of the menu, derived from the marks they show.
pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<crate::app::framework::SourceStates> {
    let shown = Shown::of(app);
    crate::app::framework::derived_states(app, name, &shown.0, || shown.states())
}

/// The style a toggle sets: the opposite of its shown check. All and Small Caps, and Superscript and Subscript, exclude
/// each other, as one `caps` and one `baseline` value.
fn toggle_props(command: C, on: bool) -> Option<Value> {
    Some(match command {
        C::FauxBold => json!({"fauxBold": !on}),
        C::FauxItalic => json!({"fauxItalic": !on}),
        C::AllCaps => json!({"caps": if on { "normal" } else { "allCaps" }}),
        C::SmallCaps => json!({"caps": if on { "normal" } else { "smallCaps" }}),
        C::Superscript => json!({"baseline": if on { "normal" } else { "superscript" }}),
        C::Subscript => json!({"baseline": if on { "normal" } else { "subscript" }}),
        C::Underline => json!({"underline": !on}),
        C::Strikethrough => json!({"strikethrough": !on}),
        _ => return None,
    })
}

fn can_reset_character(app: &PhotocraftApp) -> bool {
    // The command resets whole layers. Leave the inline editor's character selection alone.
    app.ui.text_edit.is_none() && crate::menus::is_enabled(app, RESET_CHARACTER)
}

fn run(app: &mut PhotocraftApp, ctx: &egui::Context, command: C) -> Result<(), String> {
    if command == C::ResetCharacter {
        if can_reset_character(app) {
            let size = app.ui.tool_options.type_size;
            crate::menus::invoke(app, ctx, RESET_CHARACTER, json!({"size": size, "metricsAsShown": true}))?;
        }
        return Ok(());
    }
    let shown = Shown::of(app);
    if let Some(id) = opentype_id(command) {
        toggle_opentype(app, id, shown.checked(command));
        return Ok(());
    }
    if command == C::ChangeTextOrientation {
        let vertical = super::target_text(app).ok_or("No type layer is selected")?.orientation == photocraft_doc::text::Orientation::Vertical;
        let id = if vertical { "type.orientation.horizontal" } else { "type.orientation.vertical" };
        crate::menus::invoke(app, ctx, id, json!({}))?;
        return Ok(());
    }
    if matches!(command, C::StandardVerticalRomanAlignment | C::TateChuYoko) {
        // Checking turns the roman text along the column, or sets the characters side by side across it; unchecking
        // sets them upright again, one character per em.
        let key = if command == C::TateChuYoko { "tateChuYoko" } else { "rotateRoman" };
        if shown.0 & ROMAN_LIVE != 0 {
            let vertical = |t: &photocraft_doc::TextLayer| t.orientation == photocraft_doc::text::Orientation::Vertical;
            super::defaults::apply_to_layers(app, json!({key: !shown.checked(command)}), None, vertical);
        }
        return Ok(());
    }
    // A mixed layer selection always turns All Caps on, even when its
    // bottommost layer is already capped. The displayed check is independent.
    let on = if command == C::AllCaps && values::layer_caps(app).is_some_and(|(_, mixed)| mixed) { false } else { shown.checked(command) };
    if let Some(props) = toggle_props(command, on) {
        super::defaults::apply(app, props, None);
    }
    // The greyed rows have no command yet.
    Ok(())
}

#[cfg(test)]
#[path = "character_mixed_toggles_tests.rs"]
mod character_mixed_toggles_tests;

#[cfg(test)]
#[path = "character_bottom_layer_caps_antialias_tests.rs"]
mod character_bottom_layer_caps_antialias_tests;

/// Runs a fired command of the Character menu; false for another set's command.
pub(crate) fn run_fired(app: &mut PhotocraftApp, ctx: &egui::Context, command: &CommandRef) -> bool {
    let Some(command) = C::from_ref(command) else { return false };
    if let Err(e) = run(app, ctx, command) {
        app.ui.status = e;
        app.ui.status_error = true;
    }
    true
}

#[cfg(test)]
#[path = "character_panel_menu_tests.rs"]
mod character_panel_menu_tests;
