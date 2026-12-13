//! The editable IPTC Core page. Shared fields use the same draft keys as Basic.

use craft::behavior::{Codec, NotAValue};
use craft::ui::contract::{Bind, Show as _};
use craft::ui::patterns::form_dialogs::{DialogFields, Param, ParamKind};
use craft::ui::text::TextField;
use photocraft_engine::file_cmds::normalize_date_created;
use serde_json::Value;

pub(super) const EXTRA_KEYS: &[&str] = &[
    "contactAddress",
    "contactCity",
    "contactState",
    "contactPostalCode",
    "contactCountry",
    "contactPhones",
    "contactEmails",
    "contactWebsites",
    "dateCreated",
    "intellectualGenre",
    "sceneCodes",
    "sublocation",
    "city",
    "state",
    "country",
    "countryCode",
    "headline",
    "altText",
    "extendedDescription",
    "subjectCodes",
    "descriptionWriter",
    "transmissionReference",
    "instructions",
    "creditLine",
    "source",
    "rightsUsageTerms",
];

#[derive(Clone, Copy)]
struct FileInfoDate;

impl Codec for FileInfoDate {
    type Value = String;

    fn format(&self, value: &String) -> String {
        if value.len() == 19 { value.replace('T', " ") } else { value.clone() }
    }

    fn parse(&self, draft: &str, _: &String) -> Result<String, NotAValue> {
        normalize_date_created(draft).ok_or(NotAValue)
    }
}

fn date_row() -> Param {
    Param::custom("dateCreated", tl!("Date Created"), |ui, fields, custom| {
        let mut date = fields.text("dateCreated").unwrap_or_default().to_owned();
        let edit = TextField::with_codec(tl!("Date Created"), Bind::bound(&mut date), FileInfoDate)
            .placeholder("YYYY/MM/DD HH:MM:SS")
            .unparsed(tl!("Enter a valid date or date and time"))
            .show(ui);
        custom.unparsed(edit.unparsed);
        fields.set("dateCreated", date);
        edit.response
    })
    .opens_with("")
    .on_set(|fields, _, value| {
        let date = value.as_str().and_then(normalize_date_created).ok_or_else(|| tl!("Enter a valid date or date and time").to_owned())?;
        fields.set("dateCreated", date);
        Ok(())
    })
}

pub(super) fn rows() -> Vec<Param> {
    let text = |key, title| Param::new(key, title, ParamKind::text(""));
    let memo = |key, title| text(key, title).multiline(3);
    vec![
        Param::content_line("iptcIntro", tl!("These fields use the IPTC Core photo metadata standard."))
            .help_link("https://iptc.org/standards/photo-metadata/iptc-standard/"),
        Param::section(tl!("IPTC Contact")),
        text("author", tl!("Creator")),
        text("authorTitle", tl!("Creator’s Job Title")),
        memo("contactAddress", tl!("Address")),
        text("contactCity", tl!("City (Contact)")),
        text("contactState", tl!("State/Province (Contact)")),
        text("contactPostalCode", tl!("Postal Code")),
        text("contactCountry", tl!("Country (Contact)")),
        memo("contactPhones", tl!("Phone(s)")),
        memo("contactEmails", tl!("E-mail(s)")),
        memo("contactWebsites", tl!("Website(s)")),
        Param::section(tl!("IPTC Image")),
        date_row(),
        text("intellectualGenre", tl!("Intellectual Genre")),
        memo("sceneCodes", tl!("IPTC Scene Code")),
        Param::content_line("sceneCodesNote", tl!("Use IPTC Scene codes. Separate multiple codes with commas or semicolons.")),
        text("sublocation", tl!("Sublocation")),
        text("city", tl!("City")),
        text("state", tl!("State/Province")),
        text("country", tl!("Country")),
        text("countryCode", tl!("ISO Country Code")),
        Param::content_line(
            "countryCodeNote",
            tl!("Use the IPTC Extension location fields to distinguish where the image was made from the place it depicts."),
        ),
        Param::section(tl!("IPTC Content")),
        memo("headline", tl!("Headline")),
        memo("description", tl!("Description")),
        memo("keywords", tl!("Keywords")),
        memo("altText", tl!("Alt Text")),
        Param::content_line("altTextNote", tl!("Summarize the image for readers who cannot see it.")),
        memo("extendedDescription", tl!("Extended Description")),
        Param::content_line("extendedDescriptionNote", tl!("Provide details that would make the alt text too long.")),
        memo("subjectCodes", tl!("IPTC Subject Code")),
        Param::content_line("subjectCodesNote", tl!("Use IPTC Subject codes. Separate multiple codes with commas or semicolons.")),
        text("descriptionWriter", tl!("Description Writer")),
        Param::section(tl!("IPTC Status")),
        text("title", tl!("Title")),
        text("transmissionReference", tl!("Job Identifier")),
        memo("instructions", tl!("Instructions")),
        text("creditLine", tl!("Credit Line")),
        text("source", tl!("Source")),
        memo("copyright", tl!("Copyright Notice")),
        memo("rightsUsageTerms", tl!("Rights Usage Terms")),
    ]
}
