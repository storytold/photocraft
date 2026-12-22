//! History & Content Credentials › Content Credentials (Beta): Document Settings (#16838): the three radios, the Ask
//! when opening row (greyed unless None is selected, keeping its value) and the page's Description box, which shows the
//! group's text while the pointer is on one of its controls or one of them has keyboard focus. Under it, Content
//! Credentials (Beta): Export As Options (#16840): None and Attach to file, always enabled, with the note that they apply
//! to documents with Content Credentials on. Every control edits the open Preferences draft.

use craft::behavior::IconId;
use craft::ui::choice::{Checkbox, Radio, RadioGroup};
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft::ui::display::{Icon, Text};
use craft::ui::layout_components::{Row, Stack};
use craft::ui::patterns::preferences::SettingsDraft;
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::focus;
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
/// In PhotoCraft's own words: the reference's text also speaks of generative AI and of a Content Credentials panel,
/// and PhotoCraft has neither.
pub(in super::super) const DESCRIPTION: &str = "Content Credentials attach information about who made a document and how it \
was edited, so that others can see where it came from. Choose whether PhotoCraft saves them to no documents, only to saved documents that \
already have Content Credentials, or to those and to new documents too. PhotoCraft cannot attach them to saved files yet; saving \
a document that has them on tells you so.";

pub(in super::super) const EXPORT_TITLE: &str = "Content Credentials (Beta): Export As Options";
/// No "Publish to Content Credentials cloud" radio: PhotoCraft has no Content Credentials cloud (#16840).
pub(in super::super) const EXPORT_RADIOS: [(CredentialsExport, &str, &str); 2] = [
    (CredentialsExport::None, "None", "Choose publish settings when exporting Content Credentials"),
    (CredentialsExport::Attach, "Attach to file (JPG & PNG)", "Save Content Credentials only at the file level"),
];
pub(in super::super) const EXPORT_NOTE: &str = "Default Export As options are only available on documents with Content Credentials enabled.";
/// PhotoCraft's own text, not the reference's: it has no Content Credentials cloud and no C2PA writer yet (#1050), so
/// Attach to file only warns.
pub(in super::super) const EXPORT_DESCRIPTION: &str = "When exporting an image as a JPG or PNG using Export As, Attach to file asks for Content \
Credentials to be attached directly to the image. PhotoCraft cannot write Content Credentials yet, so such an export is written without them and a \
warning says so.";
pub(in super::super) const EXPORT_DESCRIPTION_NONE: &str = "With None, Export As writes no Content Credentials and gives no warning about them.";

/// Draws the two groups and, under them, the Description box.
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
    let export_hovered = export_rows(ui, draft);
    GroupBox::new(tl!(DESCRIPTION_TITLE), None).fill(false).show(ui, |ui, _| {
        // Empty while the pointer is elsewhere and no control has keyboard focus, as the reference's box is for the
        // History Log controls. Both texts are laid out at the same place every frame, the one not shown invisibly, and
        // the box takes the room of the taller as laid out (which one that is depends on the language and the width), so
        // it doesn't change size, or clip a text, as the pointer or the focus moves.
        let room = ui.available_rect_before_wrap();
        let document = ui.scope_builder(egui::UiBuilder::new().max_rect(room), |ui| {
            if !hovered || export_hovered {
                ui.set_invisible();
            }
            Text::new(tl!(DESCRIPTION)).show(ui);
        });
        let export = ui.scope_builder(egui::UiBuilder::new().max_rect(room), |ui| {
            if !export_hovered {
                ui.set_invisible();
            }
            Text::new(tl!(EXPORT_DESCRIPTION)).show(ui);
            Text::new(tl!(EXPORT_DESCRIPTION_NONE)).show(ui);
        });
        ui.advance_cursor_after_rect(document.response.rect.union(export.response.rect));
    });
}

/// Content Credentials (Beta): Export As Options (#16840): the radios, always enabled whatever the Document Settings
/// choice, and the note right of them. Returns whether the pointer or the keyboard focus is on one of its radios.
fn export_rows(ui: &mut egui::Ui, draft: &mut SettingsDraft) -> bool {
    let stored: CredentialsExport = draft.get(EXPORT).unwrap_or_default();
    let mut export = stored;
    let mut hovered = false;
    GroupBox::new(tl!(EXPORT_TITLE), None).fill(false).show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            RadioGroup::new(tl!(EXPORT_TITLE), Bind::bound(&mut export)).show(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| {
                    for (value, label, tooltip) in EXPORT_RADIOS {
                        let radio = Radio::new(value).label(tl!(label)).tooltip(tl!(tooltip)).show(ui);
                        hovered |= radio.contains_pointer() || focus::is_focused(ui.ctx(), radio.id);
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
