//! The Paragraph panel's own panel menu (☰, #31470), in the reference application's order. The dock adds only Close
//! and Close Tab Group after these rows (the registry entry's `closing_rows_only`).
//!
//! Default, East Asian and Middle Eastern Features are the commands of Type › Language Options, with its check: one
//! choice for the whole app, not one per layer. Single-line and Every-line Composer set every paragraph of the selected
//! type layers and show theirs (#31541); during a text edit, for a locked layer and without a type layer they are greyed.
//! The other rows have no command yet: they are greyed, and of each either-or pair the one that PhotoCraft's text layout
//! follows is checked. A row becomes live by leaving [`GREYED`] and getting its state and its case in [`invoke`].

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandSet as _, CommandState};
use serde_json::Value;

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
    #[command(label = "Single-line Composer")]
    SingleLineComposer,
    #[command(label = "Every-line Composer")]
    EveryLineComposer,
    #[command(label = "Reset Paragraph")]
    ResetParagraph,
}

use ParagraphMenuCommand as P;

/// The feature sets: the rows are the commands of Type › Language Options themselves.
const FEATURES: [&str; 3] = ["type.languageOptions.defaultFeatures", "type.languageOptions.eastAsianFeatures", "type.languageOptions.middleEasternFeatures"];

/// The rows without a command yet, with their check; the plain actions have none.
const GREYED: [(P, Option<bool>); 8] = [
    (P::RomanHangingPunctuation, Some(false)),
    (P::TopToTopLeading, Some(false)),
    (P::BottomToBottomLeading, Some(true)),
    (P::Justification, None),
    (P::Hyphenation, None),
    (P::LatinAndEastAsianLayout, Some(false)),
    (P::WorldReadyLayout, Some(true)),
    (P::ResetParagraph, None),
];

/// The rows of the Paragraph panel menu, before the dock's own rows.
pub(crate) fn panel_rows(_app: &PhotocraftApp) -> Vec<PanelRow> {
    let command = |c: P| PanelRow::Command(CommandRef::from(c));
    let features = |at: usize| PanelRow::Command(CommandRef::new(FEATURES[at]));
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
        features(0),
        features(1),
        features(2),
        PanelRow::Separator,
        command(P::SingleLineComposer),
        command(P::EveryLineComposer),
        PanelRow::Separator,
        command(P::ResetParagraph),
    ]
}

/// The two composer rows: whether they can be chosen, and the composer that every paragraph of the targeted layers has
/// (`None` when they differ, which checks neither row). New type is single-line.
fn composer(app: &PhotocraftApp) -> (bool, Option<bool>) {
    let targets = super::defaults::formatting_targets(app);
    let mut every = targets.iter().flat_map(|(t, _)| t.paragraph_runs()).map(|run| run.style.every_line_composer);
    let first = every.next().unwrap_or(false);
    let shown = every.all(|on| on == first).then_some(first);
    // Which paragraphs the choice reaches during a text edit is not measured in the reference application. One locked
    // layer refuses the change for the whole selection.
    let enabled = app.ui.text_edit.is_none()
        && app.session.active().is_some_and(|st| {
            let mut layers = st.selected_layers().iter().filter(|id| super::text_layer(&st.doc, **id).is_some()).peekable();
            layers.peek().is_some() && layers.all(|id| !st.doc.effective_locks(*id).all)
        });
    (enabled, shown)
}

/// Runs a fired composer row; false for the rows without a command and for another set's command.
pub(crate) fn run_fired(app: &mut PhotocraftApp, _ctx: &egui::Context, command: &CommandRef) -> bool {
    let Some(result) = invoke(app, command.id.as_str(), &command.params) else { return false };
    if let Err(message) = result {
        app.ui.status = message;
        app.ui.status_error = true;
    }
    true
}

/// Runs the composer row `id`, clicked or by `ui.menu.invoke`; an error while the rows are greyed and for parameters, which
/// `type.setStyle` takes. `None` for every other id.
pub(crate) fn invoke(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    let every = match P::from_ref(&CommandRef::new(id)) {
        Some(P::SingleLineComposer) => false,
        Some(P::EveryLineComposer) => true,
        _ => return None,
    };
    if !params.is_null() && params.as_object().is_none_or(|given| !given.is_empty()) {
        return Some(Err(tl!("This menu entry takes no parameters: it sets the selected type layers. Use type.setStyle for a layer or a range.").to_owned()));
    }
    let (enabled, shown) = composer(app);
    if !enabled {
        return Some(Err(tl!("Select type layers that are not locked, and end the text edit first.").to_owned()));
    }
    // The checked row again changes nothing, so it adds no history state.
    if shown != Some(every) {
        return Some(super::defaults::apply_to_target(app, serde_json::json!({ "everyLineComposer": every })).map(|()| Value::Null));
    }
    // It succeeds like any other command, so an error shown before it goes.
    if app.ui.status_error {
        app.ui.status.clear();
        app.ui.status_error = false;
    }
    Some(Ok(Value::Null))
}

/// The state of each command of the menu, derived from the feature set in use and the targeted paragraphs' composer.
pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<crate::app::framework::SourceStates> {
    let features = FEATURES.map(|id| crate::view_cmds::checked(app, id).unwrap_or(false));
    let composer = composer(app);
    crate::app::framework::derived_states(app, name, &(features, composer), || {
        let live = FEATURES.into_iter().zip(features).map(|(id, on)| (CommandRef::new(id), CommandState::new().checked(on)));
        let greyed = GREYED.into_iter().map(|(c, on)| {
            let state = CommandState::new().enabled(false);
            (CommandRef::from(c), if let Some(on) = on { state.checked(on) } else { state })
        });
        let (enabled, shown) = composer;
        let composers = [(P::SingleLineComposer, false), (P::EveryLineComposer, true)]
            .map(|(c, every)| (CommandRef::from(c), CommandState::new().enabled(enabled).checked(shown == Some(every))));
        live.chain(greyed).chain(composers).collect()
    })
}

#[cfg(test)]
#[path = "paragraph_panel_menu_tests.rs"]
mod paragraph_panel_menu_tests;
