//! The editable IPTC Core page. Shared fields use the same draft keys as Basic.

use craft::behavior::{Codec, NotAValue};
use craft::ui::contract::{Bind, Show as _};
use craft::ui::patterns::form_dialogs::{Param, ParamKind};
use craft::ui::text::TextField;
use photocraft_engine::file_cmds::normalize_date_created;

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
        Param::content_line("iptcIntro", tl!("This page edits photo metadata defined by IPTC Core."))
            .help_link("https://iptc.org/std/photometadata/specification/IPTC-PhotoMetadata"),
        Param::section(tl!("IPTC Contact")),
        text("author", tl!("Creator")),
        text("authorTitle", tl!("Creator’s Job Title")),
        memo("contactAddress", tl!("Address")),
        text("contactCity", tl!("City")),
        text("contactState", tl!("State/Province")),
        text("contactPostalCode", tl!("Postal Code")),
        text("contactCountry", tl!("Country")),
        memo("contactPhones", tl!("Phone(s)")),
        memo("contactEmails", tl!("E-Mail(s)")),
        memo("contactWebsites", tl!("Website(s)")),
        Param::section(tl!("IPTC Image")),
        date_row(),
        text("intellectualGenre", tl!("Intellectual Genre")),
        memo("sceneCodes", tl!("IPTC Scene Code")),
        Param::content_line("sceneCodesNote", tl!("Look up scene codes in the IPTC vocabulary. Put a comma or semicolon between codes."))
            .help_link("https://cv.iptc.org/newscodes/scene/"),
        text("sublocation", tl!("Sublocation")),
        text("city", tl!("City")),
        text("state", tl!("State/Province")),
        text("country", tl!("Country")),
        text("countryCode", tl!("ISO Country Code")),
        Param::content_line(
            "countryCodeNote",
            tl!("To distinguish where the photo was taken from what it depicts, use Location Created and Location Shown in the Image in IPTC Extension."),
        ),
        Param::section(tl!("IPTC Content")),
        memo("headline", tl!("Headline")),
        memo("description", tl!("Description")),
        memo("keywords", tl!("Keywords")),
        memo("altText", tl!("Alt Text")),
        Param::content_line("altTextNote", tl!("Give assistive technology users a short description of what the image conveys.")),
        memo("extendedDescription", tl!("Extended Description")),
        Param::content_line("extendedDescriptionNote", tl!("Add visual details or context that the short Alt Text leaves out.")),
        memo("subjectCodes", tl!("IPTC Subject Code")),
        Param::content_line("subjectCodesNote", tl!("Find subject codes in the IPTC vocabulary. Put a comma or semicolon between codes."))
            .help_link("https://cv.iptc.org/newscodes/subjectcode/"),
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
