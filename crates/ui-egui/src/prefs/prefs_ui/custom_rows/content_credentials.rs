//! History & Content Credentials › Content Credentials (Beta): Document Settings (#16838): the three radios, the Ask
//! when opening row (greyed unless None is selected, keeping its value) and the page's Description box, which shows the
//! group's text while the pointer is on one of its controls. Every control edits the open Preferences draft.

use craft::ui::choice::{Checkbox, Radio, RadioGroup};
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft::ui::display::Text;
use craft::ui::layout_components::{Row, Stack};
use craft::ui::patterns::preferences::SettingsDraft;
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
pub(in super::super) const DESCRIPTION: &str = "Content Credentials can help you get credit for your work and share more information about how it was \
made. They allow you to apply information about yourself and your creative process to your content. You can choose to save Content Credentials to new \
documents by default, to saved documents that have existing Content Credentials, or both. Content Credentials will always be included with content made \
or edited with generative AI to promote transparency around its use, but information about yourself and your creative process will only be included \
when selected by you in Window > Content Credentials.";

/// Draws the group and, under it, the Description box.
pub(in super::super) fn rows(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    let stored: CredentialsDocuments = draft.get(DOCUMENT).unwrap_or_default();
    let mut document = stored;
    let mut hovered = false;
    GroupBox::new(tl!(TITLE), None).fill(false).show(ui, |ui, _| {
        RadioGroup::new(tl!(TITLE), Bind::bound(&mut document)).show(ui, |ui, _| {
            Stack::new().show(ui, |ui, _| {
                for (value, label, tooltip) in RADIOS {
                    hovered |= Radio::new(value).label(tl!(label)).tooltip(tl!(tooltip)).show(ui).contains_pointer();
                }
            });
        });
        // Only None asks: under the other two the row is greyed and keeps the stored value.
        let enabled = document == CredentialsDocuments::None;
        let ask: bool = draft.get(ASK_WHEN_OPENING).unwrap_or(true);
        let mut checked = ask;
        Row::new().show(ui, |ui, _| {
            hovered |= Text::new(tl!(ASK_LABEL)).tooltip(tl!(CHOOSE_TIP)).enabled(enabled).show(ui).contains_pointer();
            hovered |= Checkbox::new(Bind::bound(&mut checked))
                .label(tl!(ASK_CHECKBOX))
                .tooltip(tl!(CHOOSE_TIP))
                .enabled(enabled)
                .show(ui)
                .response
                .contains_pointer();
        });
        if enabled && checked != ask {
            draft.set(ASK_WHEN_OPENING, &checked);
        }
    });
    if document != stored {
        draft.set(DOCUMENT, &document);
    }
    GroupBox::new(tl!(DESCRIPTION_TITLE), None).fill(false).show(ui, |ui, _| {
        // Empty while the pointer is elsewhere, as the reference's box is for the History Log controls. The text keeps
        // its room either way, so the box doesn't change size (and clip the text) as the pointer moves.
        ui.scope(|ui| {
            if !hovered {
                ui.set_invisible();
            }
            Text::new(tl!(DESCRIPTION)).show(ui);
        });
    });
}
