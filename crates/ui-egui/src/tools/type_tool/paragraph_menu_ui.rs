//! The Paragraph panel's own panel menu (☰, #31470), in the reference application's order. The dock adds only Close
//! and Close Tab Group after these rows (the registry entry's `closing_rows_only`).
//!
//! Default, East Asian and Middle Eastern Features run Type › Language Options and share its check: one choice for
//! the whole app, not one per layer. The other rows have no command yet: they are greyed, and of each either-or pair the
//! one that PhotoCraft's text layout follows is checked. A row becomes live by leaving [`GREYED`] and getting its state and its run.

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandSet as _, CommandState};
use serde_json::json;

use super::PhotocraftApp;

/// The Paragraph panel menu's own commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft::ui::contract::CommandSet)]
#[command(prefix = "paragraphMenu")]
pub(crate) enum ParagraphMenuCommand {
    #[command(label = "Roman Hanging Punctuation")]
    RomanHangingPunctuation,
    #[command(label = "Top-to-Top Leading")]
    TopToTopLeading,
    #[command(label = "Bottom-to-Bottom Leading")]
    BottomToBottomLeading,
    #[command(label = "Justification...")]
    Justification,
    #[command(label = "Hyphenation...")]
    Hyphenation,
    #[command(label = "Latin and East Asian Layout")]
    LatinAndEastAsianLayout,
    #[command(label = "World-Ready Layout")]
    WorldReadyLayout,
    #[command(label = "Default Features")]
    DefaultFeatures,
    #[command(label = "East Asian Features")]
    EastAsianFeatures,
    #[command(label = "Middle Eastern Features")]
    MiddleEasternFeatures,
    #[command(label = "Single-line Composer")]
    SingleLineComposer,
    #[command(label = "Every-line Composer")]
    EveryLineComposer,
    #[command(label = "Reset Paragraph")]
    ResetParagraph,
}

use ParagraphMenuCommand as P;

/// The feature sets, with the Type › Language Options command each runs.
const FEATURES: [(P, &str); 3] = [
    (P::DefaultFeatures, "type.languageOptions.defaultFeatures"),
    (P::EastAsianFeatures, "type.languageOptions.eastAsianFeatures"),
    (P::MiddleEasternFeatures, "type.languageOptions.middleEasternFeatures"),
];

/// The rows without a command yet, with their check; the plain actions have none.
const GREYED: [(P, Option<bool>); 10] = [
    (P::RomanHangingPunctuation, Some(false)),
    (P::TopToTopLeading, Some(false)),
    (P::BottomToBottomLeading, Some(true)),
    (P::Justification, None),
    (P::Hyphenation, None),
    (P::LatinAndEastAsianLayout, Some(false)),
    (P::WorldReadyLayout, Some(true)),
    (P::SingleLineComposer, Some(true)),
    (P::EveryLineComposer, Some(false)),
    (P::ResetParagraph, None),
];

/// The rows of the Paragraph panel menu, before the dock's own rows.
pub(crate) fn panel_rows(_app: &PhotocraftApp) -> Vec<PanelRow> {
    let command = |c: P| PanelRow::Command(CommandRef::from(c));
    // Greyed with its arrow, opening nothing; the key names the row in Edit › Menus. A colour set there is stored but not
    // drawn, as for the Character menu's greyed submenus.
    let greyed_submenu = |key: &str, label: &str| PanelRow::keyed(key.to_string(), PanelRow::SubmenuEnabled(label.to_string().into(), false, Vec::new()));
    vec![
        greyed_submenu("paragraphMenu.burasagari", tl!("Burasagari")),
        greyed_submenu("paragraphMenu.kinsokuShoriType", tl!("Kinsoku Shori Type")),
        PanelRow::Separator,
        command(P::RomanHangingPunctuation),
        PanelRow::Separator,
        command(P::TopToTopLeading),
        command(P::BottomToBottomLeading),
        PanelRow::Separator,
        command(P::Justification),
        command(P::Hyphenation),
        PanelRow::Separator,
        command(P::LatinAndEastAsianLayout),
        command(P::WorldReadyLayout),
        PanelRow::Separator,
        command(P::DefaultFeatures),
        command(P::EastAsianFeatures),
        command(P::MiddleEasternFeatures),
        PanelRow::Separator,
        command(P::SingleLineComposer),
        command(P::EveryLineComposer),
        PanelRow::Separator,
        command(P::ResetParagraph),
    ]
}

/// The state of each command of the menu, derived from the feature set in use.
pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<crate::app::framework::SourceStates> {
    let features = FEATURES.map(|(_, id)| crate::view_cmds::checked(app, id).unwrap_or(false));
    crate::app::framework::derived_states(app, name, &features, || {
        let live = FEATURES.into_iter().zip(features).map(|((c, _), on)| (CommandRef::from(c), CommandState::new().checked(on)));
        let greyed = GREYED.into_iter().map(|(c, on)| {
            let state = CommandState::new().enabled(false);
            (CommandRef::from(c), if let Some(on) = on { state.checked(on) } else { state })
        });
        live.chain(greyed).collect()
    })
}

/// Runs a fired command of the Paragraph menu; false for another set's command and for a row without a command yet, so
/// that running one over automation is an error, not a success that did nothing.
pub(crate) fn run_fired(app: &mut PhotocraftApp, ctx: &egui::Context, command: &CommandRef) -> bool {
    let fired = P::from_ref(command);
    let Some((_, id)) = FEATURES.into_iter().find(|(c, _)| Some(*c) == fired) else { return false };
    if let Err(e) = crate::menus::invoke(app, ctx, id, json!({})) {
        app.ui.status = e;
        app.ui.status_error = true;
    }
    true
}

#[cfg(test)]
#[path = "paragraph_panel_menu_tests.rs"]
mod paragraph_panel_menu_tests;
