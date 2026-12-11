//! History & Content Credentials › Content Credentials (Beta): Document Settings (#16838): the three radios, the Ask
//! when opening row (greyed unless None is selected, keeping its value) and the page's Description box, which shows the
//! group's text while the pointer is on one of its controls. Under it, Content Credentials (Beta): Export As Options
//! (#16840): None and Attach to file, always enabled, with the note that they apply to documents with Content
//! Credentials on. Every control edits the open Preferences draft.

use craft::behavior::IconId;
use craft::ui::choice::{Checkbox, Radio, RadioGroup};
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft::ui::display::{Icon, Text};
use craft::ui::layout_components::{Row, Stack};
use craft::ui::patterns::preferences::SettingsDraft;
use craft::ui::primitives::IconSpec;
use craft::ui::sections::GroupBox;
use photocraft_engine::prefs::{CredentialsDocuments, CredentialsExport};

/// The group's key: its rows draw the whole table.
pub(in super::super) const GROUP: &str = "historyLog.contentCredentials";
const DOCUMENT: &str = "historyLog.contentCredentials.document";
const ASK_WHEN_OPENING: &str = "historyLog.contentCredentials.askWhenOpening";
const EXPORT: &str = "historyLog.contentCredentials.export";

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

const EXPORT_TITLE: &str = "Content Credentials (Beta): Export As Options";
/// No "Publish to Content Credentials cloud" radio: PhotoCraft has no Content Credentials cloud (#16840).
const EXPORT_RADIOS: [(CredentialsExport, &str, &str); 2] = [
    (CredentialsExport::None, "None", "Choose publish settings when exporting Content Credentials"),
    (CredentialsExport::Attach, "Attach to file (JPG & PNG)", "Save Content Credentials only at the file level"),
];
const EXPORT_NOTE: &str = "Default Export As options are only available on documents with Content Credentials enabled.";
const EXPORT_DESCRIPTION: &str = "When exporting an image as a JPG or PNG using Export As, a Content Credential can be \
attached directly to the image or published to the public Content Credentials cloud. Attaching directly to images can keep your Content Credentials \
more private, but may increase file sizes. Publishing to the Content Credentials cloud makes your Content Credentials resilient and recoverable, and \
keeps file sizes smaller.";
const EXPORT_DESCRIPTION_AI: &str = "You may also choose to not apply Content Credentials to your content, except when it \
was made using generative AI. Content made with generative AI will have Content Credentials applied to it when saved or exported in any way.";

/// Draws the two groups and, under them, the Description box.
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
    let export_hovered = export_rows(ui, draft);
    GroupBox::new(tl!(DESCRIPTION_TITLE), None).fill(false).show(ui, |ui, _| {
        // Empty while the pointer is elsewhere, as the reference's box is for the History Log controls. The Export As
        // Options text, the longer one, keeps its room either way, and the Document Settings text is drawn over that
        // room, so the box doesn't change size (and clip the text) as the pointer moves.
        let room = ui.scope(|ui| {
            if !export_hovered {
                ui.set_invisible();
            }
            Text::new(tl!(EXPORT_DESCRIPTION)).show(ui);
            Text::new(tl!(EXPORT_DESCRIPTION_AI)).show(ui);
        });
        if hovered && !export_hovered {
            ui.scope_builder(egui::UiBuilder::new().max_rect(room.response.rect), |ui| {
                Text::new(tl!(DESCRIPTION)).show(ui);
            });
        }
    });
}

/// Content Credentials (Beta): Export As Options (#16840): the radios, always enabled whatever the Document Settings
/// choice, and the note right of them. Returns whether the pointer is on one of its controls.
fn export_rows(ui: &mut egui::Ui, draft: &mut SettingsDraft) -> bool {
    let stored: CredentialsExport = draft.get(EXPORT).unwrap_or_default();
    let mut export = stored;
    let mut hovered = false;
    GroupBox::new(tl!(EXPORT_TITLE), None).fill(false).show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            RadioGroup::new(tl!(EXPORT_TITLE), Bind::bound(&mut export)).show(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| {
                    for (value, label, tooltip) in EXPORT_RADIOS {
                        hovered |= Radio::new(value).label(tl!(label)).tooltip(tl!(tooltip)).show(ui).contains_pointer();
                    }
                });
            });
            Icon::new(IconSpec::svg(IconId::new("info"))).show(ui);
            Text::new(tl!(EXPORT_NOTE)).show(ui);
        });
    });
    if export != stored {
        draft.set(EXPORT, &export);
    }
    hovered
}
