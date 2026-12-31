use craft::behavior::{Codec, EditEvent, NotAValue};
use craft::ui::contract::{Bind, Show as _};
use craft::ui::dialog::FieldRefusal;
use craft::ui::patterns::form_dialogs::{Param, ParamKind};
use craft::ui::runtime::env::Label;
use craft::ui::text::TextField;
use photocraft_engine::file_cmds::normalize_media_date;
use serde_json::Value;

pub(super) const EDITABLE: [&str; 18] = [
    "artist",
    "album",
    "genre",
    "composer",
    "engineer",
    "releaseDate",
    "comments",
    "numberOfBeats",
    "tempo",
    "rootNote",
    "instrument",
    "tapeName",
    "scene",
    "shotTake",
    "shotDate",
    "logComment",
    "alternateTapeName",
    "alternateTimecode",
];
pub(super) const READ_ONLY: [&str; 19] = [
    "trackNumber",
    "creationDate",
    "creatorTool",
    "sampleRate",
    "sampleType",
    "channels",
    "durationValue",
    "durationScale",
    "audioFormat",
    "loop",
    "stretchMode",
    "frameRate",
    "compressor",
    "fieldOrder",
    "alphaMode",
    "frameWidth",
    "frameHeight",
    "pixelAspectRatio",
    "startTimecode",
];

pub(super) const DATE_REJECTIONS: [(&str, &str); 2] = [("releaseDate", "__rejectedReleaseDate"), ("shotDate", "__rejectedShotDate")];

pub(super) fn date_key(key: &str) -> bool {
    matches!(key, "releaseDate" | "shotDate")
}

/// The text shown for a stored date: a date File Info accepts shows a space between day and time.
/// Any other stored text is shown as it is.
pub(super) fn date_display(value: &str) -> String {
    if normalize_media_date(value).is_some() { value.replacen('T', " ", 1) } else { value.to_owned() }
}

/// `None` is a rejected entry: shown empty, but different from the empty date a user types to clear it.
#[derive(Clone, Copy)]
struct MediaDate;

impl Codec for MediaDate {
    type Value = Option<String>;

    fn format(&self, value: &Option<String>) -> String {
        value.as_deref().map(date_display).unwrap_or_default()
    }

    fn parse(&self, text: &str, _: &Option<String>) -> Result<Option<String>, NotAValue> {
        normalize_media_date(text).map(|date| Some(date_display(&date))).ok_or(NotAValue)
    }
}

fn date(key: &'static str, rejected: &'static str, label: impl Into<Label>) -> Param {
    let label = label.into();
    Param::custom(key, label.clone(), move |ui, fields, cx| {
        let value = if fields.contains(rejected) { None } else { Some(fields.text(key).unwrap_or_default().to_owned()) };
        let shown = TextField::with_codec(label.clone(), Bind::given(value), MediaDate)
            .limit(40)
            .unparsed(tl!("Enter a valid date, such as 2024, 2024-05 or 2024-05-06."))
            .show(ui);
        if shown.rejected && shown.text_lost_focus && !shown.escaped {
            // Clear only the presented text. A failed edit must not delete the stored date or a prior valid draft.
            fields.set(rejected, true);
            ui.ctx().request_repaint();
        } else {
            for event in shown.events.iter() {
                if let EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } = event {
                    fields.set(key, after.clone().unwrap_or_default());
                    fields.remove(rejected);
                }
            }
        }
        cx.gesture(&shown.events);
        shown.response
    })
    .beside()
    .on_set(|fields, key, value| {
        let date = value.as_str().and_then(normalize_media_date).ok_or_else(|| FieldRefusal::Rejects(&value).message(key))?;
        fields.set(key, date_display(&date));
        if let Some((_, rejected)) = DATE_REJECTIONS.iter().find(|(field, _)| *field == key) {
            fields.remove(rejected);
        }
        Ok(())
    })
}

fn text(key: &str, label: impl Into<Label>) -> Param {
    Param::new(key, label, ParamKind::text(""))
}

fn ro(info: &Value, key: &str, label: impl Into<Label>) -> Param {
    Param::read_only_text(key, label, info[key].as_str().unwrap_or_default().to_owned())
}

pub(super) fn audio_rows(info: &Value) -> Vec<Param> {
    vec![
        text("title", tl!("Title")),
        text("artist", tl!("Artist")),
        text("album", tl!("Album")),
        ro(info, "trackNumber", tl!("Track Number")),
        text("genre", tl!("Genre")),
        text("composer", tl!("Composer")),
        text("engineer", tl!("Engineer")),
        date(DATE_REJECTIONS[0].0, DATE_REJECTIONS[0].1, tl!("Release Date")),
        ro(info, "creationDate", tl!("Creation Date")),
        text("copyright", tl!("Copyright Notice")).multiline(3),
        ro(info, "creatorTool", tl!("Creator Tool")),
        text("comments", tl!("Comments")).multiline(3),
        Param::separator("audio-format"),
        ro(info, "sampleRate", tl!("Sample Rate")),
        ro(info, "sampleType", tl!("Sample Type")),
        ro(info, "channels", tl!("Channels")),
        Param::framed(tl!("Duration")),
        ro(info, "durationValue", tl!("Value")),
        ro(info, "durationScale", tl!("Scale")),
        Param::section_end("duration-end"),
        ro(info, "audioFormat", tl!("Format")),
        Param::new("loop", tl!("Loop"), ParamKind::bool(false)).disabled(),
        text("numberOfBeats", tl!("Number of Beats")),
        text("tempo", tl!("Tempo")),
        text("rootNote", tl!("Root Note")),
        ro(info, "stretchMode", tl!("Stretch Mode")),
        text("instrument", tl!("Instrument")),
    ]
}

pub(super) fn video_rows(info: &Value) -> Vec<Param> {
    vec![
        ro(info, "frameRate", tl!("Frame Rate")),
        ro(info, "compressor", tl!("Compressor")),
        ro(info, "fieldOrder", tl!("Field Order")),
        ro(info, "alphaMode", tl!("Alpha Mode")),
        ro(info, "frameWidth", tl!("Video Frame Width")),
        ro(info, "frameHeight", tl!("Video Frame Height")),
        ro(info, "pixelAspectRatio", tl!("Pixel Aspect Ratio")),
        Param::separator("video-shot"),
        text("tapeName", tl!("Tape Name")),
        text("scene", tl!("Scene")),
        text("shotTake", tl!("Shot/Take")),
        date(DATE_REJECTIONS[1].0, DATE_REJECTIONS[1].1, tl!("Shot Date")),
        text("logComment", tl!("Log Comment")).multiline(3),
        Param::separator("video-timecode"),
        text("alternateTapeName", tl!("Alternate Tape Name")),
        ro(info, "startTimecode", tl!("Start Timecode")),
        text("alternateTimecode", tl!("Alternate Timecode")),
    ]
}
