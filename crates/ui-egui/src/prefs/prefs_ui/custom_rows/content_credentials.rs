//! History & Content Credentials › Content Credentials (Beta): Document Settings (#16838): the three radios, the Ask
//! when opening row (greyed unless None is selected, keeping its value) and the page's Description box, which shows the
//! group's text while the pointer is on one of its controls or one of them has keyboard focus. Every control edits the
//! open Preferences draft.

use craft::ui::choice::{Checkbox, Radio, RadioGroup};
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft::ui::display::Text;
use craft::ui::layout_components::{Row, Stack};
use craft::ui::patterns::preferences::SettingsDraft;
use craft::ui::runtime::focus;
use craft::ui::sections::GroupBox;
use photocraft_engine::prefs::CredentialsDocuments;

/// The group's key: its rows draw the whole table.
pub(in super::super) const GROUP: &str = "historyLog.contentCredentials";
const DOCUMENT: &str = "historyLog.contentCredentials.document";
const ASK_WHEN_OPENING: &str = "historyLog.contentCredentials.askWhenOpening";

pub(in super::super) const TITLE: &str = "Content Credentials (Beta): Document Settings";
/// The tooltip of None and of the Ask when opening row.
const CHOOSE_TIP: &str = "Choose settings to save Content Credentials to documents";
pub(in super::super) const RADIOS: [(CredentialsDocuments, &str, &str); 3] = [
    (CredentialsDocuments::None, "None", CHOOSE_TIP),
    (
        CredentialsDocuments::Saved,
        "Enable for saved documents with Content Credentials",
        "Enable for those saved or shared documents that already have existing Content Credentials",
    ),
    (
        CredentialsDocuments::All,
        "Enable for new and saved documents with Content Credentials",
        "Enable for both new documents and saved or shared documents that already have existing Content Credentials",
    ),
];
pub(in super::super) const ASK_LABEL: &str = "Enable collecting attribution and history data:";
pub(in super::super) const ASK_CHECKBOX: &str = "Ask when opening";
pub(in super::super) const DESCRIPTION_TITLE: &str = "Description";
/// In PhotoCraft's own words: the reference's text also speaks of generative AI and of a Content Credentials panel,
/// and PhotoCraft has neither.
pub(in super::super) const DESCRIPTION: &str = "Content Credentials attach information about who made a document and how it \
was edited, so that others can see where it came from. Choose whether PhotoCraft saves them to no documents, only to saved documents that \
already have Content Credentials, or to those and to new documents too. PhotoCraft cannot attach them to saved files yet; saving \
a document that has them on tells you so.";

/// Draws the group and, under it, the Description box.
pub(in super::super) fn rows(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    let stored: CredentialsDocuments = draft.get(DOCUMENT).unwrap_or_default();
    let mut document = stored;
    let mut hovered = false;
    GroupBox::new(tl!(TITLE), None).fill(false).show(ui, |ui, _| {
        RadioGroup::new(tl!(TITLE), Bind::bound(&mut document)).show(ui, |ui, _| {
            Stack::new().show(ui, |ui, _| {
                for (value, label, tooltip) in RADIOS {
                    let radio = Radio::new(value).label(tl!(label)).tooltip(tl!(tooltip)).show(ui);
                    hovered |= radio.contains_pointer() || focus::is_focused(ui.ctx(), radio.id);
                }
            });
        });
        // Only None asks: under the other two the row is greyed and keeps the stored value.
        let enabled = document == CredentialsDocuments::None;
        let ask: bool = draft.get(ASK_WHEN_OPENING).unwrap_or(true);
        let mut checked = ask;
        Row::new().show(ui, |ui, _| {
            hovered |= Text::new(tl!(ASK_LABEL)).tooltip(tl!(CHOOSE_TIP)).enabled(enabled).show(ui).contains_pointer();
            let checkbox = Checkbox::new(Bind::bound(&mut checked)).label(tl!(ASK_CHECKBOX)).tooltip(tl!(CHOOSE_TIP)).enabled(enabled).show(ui).response;
            hovered |= checkbox.contains_pointer() || focus::is_focused(ui.ctx(), checkbox.id);
        });
        if enabled && checked != ask {
            draft.set(ASK_WHEN_OPENING, &checked);
        }
    });
    if document != stored {
        draft.set(DOCUMENT, &document);
    }
    GroupBox::new(tl!(DESCRIPTION_TITLE), None).fill(false).show(ui, |ui, _| {
        // Empty while the pointer is elsewhere and no control of the group has keyboard focus, as the reference's box is
        // for the History Log controls. The text keeps its room either way, so the box doesn't change size (and clip the
        // text) as the pointer moves.
        ui.scope(|ui| {
            if !hovered {
                ui.set_invisible();
            }
            Text::new(tl!(DESCRIPTION)).show(ui);
        });
    });
}
