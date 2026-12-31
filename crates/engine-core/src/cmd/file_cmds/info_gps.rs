//! File Info's read-only GPS Data (#13834): the photo's camera and subject location, read from the EXIF
//! GPS directory, with the `exif:GPS*` XMP properties filling each row the EXIF block lacks.
//!
//! The result is an object of display strings, present keys only; the keys are those of [`GPS_FIELDS`].
//! Everything read from a file is bounded: text is cut to a line, numbers must be finite and in their
//! tag's range, and a value that does not fit its tag (a zero denominator, a wrong count, a letter
//! where a number belongs) leaves its row empty.

use super::info::{xmp_number, xmp_value};
use super::{Value, json};

/// The rows of the GPS Data page as (JSON key, label), in the order the page shows them.
pub const GPS_FIELDS: [(&str, &str); 13] = [
    ("position", "Position"),
    ("altitude", "Altitude"),
    ("imageDirection", "Image Direction"),
    ("destination", "Destination"),
    ("bearing", "Bearing"),
    ("distance", "Distance"),
    ("timeStamp", "Time Stamp (GMT)"),
    ("receiverMovement", "Receiver Movement"),
    ("processingMethod", "Processing Method"),
    ("mapDatum", "Map Datum"),
    ("areaInformation", "Area Information"),
    ("differentialCorrection", "Differential correction"),
    ("tagVersion", "Tag version"),
];

/// The longest text a row keeps; a hostile file can carry megabytes in a string tag.
const MAX_TEXT: usize = 200;

/// EXIF GPS tag numbers (CIPA DC-008, 2.32).
mod tag {
    pub const VERSION: u16 = 0x0000;
    pub const LATITUDE_REF: u16 = 0x0001;
    pub const LATITUDE: u16 = 0x0002;
    pub const LONGITUDE_REF: u16 = 0x0003;
    pub const LONGITUDE: u16 = 0x0004;
    pub const ALTITUDE_REF: u16 = 0x0005;
    pub const ALTITUDE: u16 = 0x0006;
    pub const TIME_STAMP: u16 = 0x0007;
    pub const SPEED_REF: u16 = 0x000c;
    pub const SPEED: u16 = 0x000d;
    pub const TRACK_REF: u16 = 0x000e;
    pub const TRACK: u16 = 0x000f;
    pub const IMG_DIRECTION_REF: u16 = 0x0010;
    pub const IMG_DIRECTION: u16 = 0x0011;
    pub const MAP_DATUM: u16 = 0x0012;
    pub const DEST_LATITUDE_REF: u16 = 0x0013;
    pub const DEST_LATITUDE: u16 = 0x0014;
    pub const DEST_LONGITUDE_REF: u16 = 0x0015;
    pub const DEST_LONGITUDE: u16 = 0x0016;
    pub const DEST_BEARING_REF: u16 = 0x0017;
    pub const DEST_BEARING: u16 = 0x0018;
    pub const DEST_DISTANCE_REF: u16 = 0x0019;
    pub const DEST_DISTANCE: u16 = 0x001a;
    pub const PROCESSING_METHOD: u16 = 0x001b;
    pub const AREA_INFORMATION: u16 = 0x001c;
    pub const DATE_STAMP: u16 = 0x001d;
    pub const DIFFERENTIAL: u16 = 0x001e;
}

/// The photo's GPS values for File Info (keys of [`GPS_FIELDS`], present ones only), formatted for
/// display. `exif` is the document's EXIF block, `xmp` its packet.
pub fn gps_data(exif: Option<&[u8]>, xmp: Option<&str>) -> Value {
    let rows: Vec<(u16, String)> = exif
        .map(|bytes| photocraft_algo::exif::file_tag_rows(bytes.strip_prefix(b"Exif\0\0").unwrap_or(bytes)))
        .unwrap_or_default()
        .into_iter()
        .filter(|row| row.group == "GPS")
        .map(|row| (row.tag, row.value))
        .collect();
    let src = Source { rows, xmp: xmp.unwrap_or("") };
    let values = [
        src.location(tag::LATITUDE, tag::LATITUDE_REF, tag::LONGITUDE, tag::LONGITUDE_REF, ["GPSLatitude", "GPSLongitude"]),
        src.altitude(),
        src.direction(tag::IMG_DIRECTION, tag::IMG_DIRECTION_REF, "GPSImgDirection"),
        src.location(tag::DEST_LATITUDE, tag::DEST_LATITUDE_REF, tag::DEST_LONGITUDE, tag::DEST_LONGITUDE_REF, ["GPSDestLatitude", "GPSDestLongitude"]),
        src.direction(tag::DEST_BEARING, tag::DEST_BEARING_REF, "GPSDestBearing"),
        src.distance(),
        src.time_stamp(),
        src.receiver_movement(),
        src.text(tag::PROCESSING_METHOD, "GPSProcessingMethod"),
        src.text(tag::MAP_DATUM, "GPSMapDatum"),
        src.text(tag::AREA_INFORMATION, "GPSAreaInformation"),
        src.differential(),
        src.version(),
    ];
    let mut out = serde_json::Map::new();
    for ((key, _), value) in GPS_FIELDS.into_iter().zip(values) {
        if let Some(value) = value.map(|v| clean(&v)).filter(|v| !v.is_empty()) {
            out.insert(key.into(), json!(value));
        }
    }
    Value::Object(out)
}

/// One line of at most [`MAX_TEXT`] characters: control characters are dropped.
fn clean(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(MAX_TEXT).collect::<String>().trim().to_owned()
}

/// A short decimal: at most `decimals` places, no trailing zeros.
fn short(v: f64, decimals: usize) -> String {
    let text = format!("{v:.decimals$}");
    let text = if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.') } else { &text };
    if text == "-0" { "0".to_owned() } else { text.to_owned() }
}

/// The numbers of a row the shared tag reader printed as `a, b, c`; none when any item is not a plain
/// finite number (it prints a zero denominator as a dash and cuts a long list with an ellipsis).
fn numbers(text: &str) -> Option<Vec<f64>> {
    let list: Option<Vec<f64>> = text.split(',').map(|part| part.trim().parse::<f64>().ok().filter(|n| n.is_finite())).collect();
    list.filter(|list| !list.is_empty())
}

/// Whether a row is what the shared tag reader prints for an undefined-type value it cannot show as
/// text: `(N bytes)`, or the byte values as a bare number list.
fn is_reader_summary(row: &str) -> bool {
    (row.starts_with('(') && row.ends_with(" bytes)")) || numbers(row).is_some()
}

/// Where the values come from: the GPS rows of the EXIF block and the XMP packet.
struct Source<'a> {
    rows: Vec<(u16, String)>,
    xmp: &'a str,
}

impl Source<'_> {
    /// The EXIF row of `tag`, trimmed, when it has text.
    fn row(&self, tag: u16) -> Option<&str> {
        self.rows.iter().find(|(t, _)| *t == tag).map(|(_, v)| v.trim()).filter(|v| !v.is_empty())
    }

    /// The XMP property `exif:<name>`.
    fn prop(&self, name: &str) -> Option<String> {
        xmp_value(self.xmp, &format!("exif:{name}"))
    }

    /// One number: the EXIF row, else the XMP property (a decimal or a `n/d` rational).
    fn number(&self, tag: u16, name: &str) -> Option<f64> {
        match self.row(tag).and_then(numbers) {
            Some(list) if list.len() == 1 => list.first().copied(),
            Some(_) => None,
            None => xmp_number(self.xmp, &format!("exif:{name}")),
        }
    }

    /// A one-letter reference (`N`, `T`, `K`): the EXIF row, else the XMP property; upper case.
    fn reference(&self, tag: u16, name: &str) -> Option<char> {
        let text = self.row(tag).map(str::to_owned).or_else(|| self.prop(name))?;
        let mut chars = text.trim().chars();
        let letter = chars.next()?.to_ascii_uppercase();
        (chars.next().is_none() && letter.is_ascii_alphabetic()).then_some(letter)
    }

    /// Free text. The EXIF rows of the undefined-type strings (processing method, area information) lose
    /// their character-set prefix, and a row that is only the shared reader's summary of a value it could
    /// not print (`(72 bytes)` or a list of byte values) counts as absent. A row left without text falls
    /// back to the XMP property; XMP text is kept as it is.
    fn text(&self, tag: u16, name: &str) -> Option<String> {
        let undefined = matches!(tag, tag::PROCESSING_METHOD | tag::AREA_INFORMATION);
        let row = self.row(tag).filter(|row| !(undefined && is_reader_summary(row)));
        if let Some(row) = row {
            let text: String = row.chars().filter(|c| *c != '\0').collect();
            let text = if undefined { ["ASCII", "UNICODE", "JIS"].into_iter().find_map(|charset| text.strip_prefix(charset)).unwrap_or(&text) } else { &text };
            let text = text.trim();
            if !text.is_empty() {
                return Some(text.to_owned());
            }
        }
        let text = self.prop(name)?;
        Some(text.chars().filter(|c| *c != '\0').collect::<String>().trim().to_owned())
    }

    /// A latitude or longitude as signed degrees: EXIF degrees, minutes and seconds with its
    /// reference letter, else the XMP form `45,26.052N`.
    fn degrees(&self, value: u16, reference: u16, name: &str, [positive, negative]: [char; 2], limit: f64) -> Option<f64> {
        let from_exif = || {
            let list = numbers(self.row(value)?)?;
            let letter = self.row(reference)?.chars().next()?.to_ascii_uppercase();
            let sign = if letter == positive {
                1.0
            } else if letter == negative {
                -1.0
            } else {
                return None;
            };
            Some(sign * to_degrees(&list)?)
        };
        let from_xmp = || {
            let text = self.prop(name)?;
            let text = text.trim();
            let letter = text.chars().last()?.to_ascii_uppercase();
            let sign = if letter == positive {
                1.0
            } else if letter == negative {
                -1.0
            } else {
                return None;
            };
            let parts = text.get(..text.len() - letter.len_utf8())?.split(',').map(|part| part.trim().parse::<f64>().ok().filter(|n| n.is_finite()));
            let list: Option<Vec<f64>> = parts.collect();
            Some(sign * to_degrees(&list?)?)
        };
        from_exif().or_else(from_xmp).filter(|degrees| degrees.abs() <= limit)
    }

    /// `45° 26' 3.12" N, 12° 20' 19.68" E` for a latitude and a longitude, from either tag pair.
    fn location(&self, lat: u16, lat_ref: u16, lon: u16, lon_ref: u16, [lat_name, lon_name]: [&str; 2]) -> Option<String> {
        let lat = self.degrees(lat, lat_ref, lat_name, ['N', 'S'], 90.0)?;
        let lon = self.degrees(lon, lon_ref, lon_name, ['E', 'W'], 180.0)?;
        Some(format!("{}, {}", dms(lat, 'N', 'S'), dms(lon, 'E', 'W')))
    }

    /// Metres above or below sea level.
    fn altitude(&self) -> Option<String> {
        let metres = self.number(tag::ALTITUDE, "GPSAltitude").filter(|m| (0.0..1e9).contains(m))?;
        // The shared reader prints a reference byte of 0 as an empty row, so a row that is present decides
        // (empty means above sea level) and the XMP copy is read only when the EXIF block lacks the tag.
        let below = match self.rows.iter().find(|(t, _)| *t == tag::ALTITUDE_REF) {
            Some((_, text)) => numbers(text.trim()).is_some_and(|list| list == [1.0]),
            None => self.number(tag::ALTITUDE_REF, "GPSAltitudeRef").is_some_and(|reference| reference == 1.0),
        };
        Some(format!("{} m{}", short(metres, 2), if below { " below sea level" } else { "" }))
    }

    /// A compass direction in degrees, with the north it is measured from.
    fn direction(&self, value: u16, reference: u16, name: &str) -> Option<String> {
        let degrees = self.number(value, name).filter(|d| (0.0..=360.0).contains(d))?;
        let north = match self.reference(reference, &format!("{name}Ref")) {
            Some('T') => " (true north)",
            Some('M') => " (magnetic north)",
            _ => "",
        };
        Some(format!("{}°{north}", short(degrees, 2)))
    }

    /// The distance to the subject in the unit its reference names.
    fn distance(&self) -> Option<String> {
        let amount = self.number(tag::DEST_DISTANCE, "GPSDestDistance").filter(|d| (0.0..1e12).contains(d))?;
        let unit = match self.reference(tag::DEST_DISTANCE_REF, "GPSDestDistanceRef")? {
            'K' => "km",
            'M' => "miles",
            'N' => "nautical miles",
            _ => return None,
        };
        Some(format!("{} {unit}", short(amount, 3)))
    }

    /// The receiver's speed and heading; either one alone is shown when only it is present.
    fn receiver_movement(&self) -> Option<String> {
        let speed = self.number(tag::SPEED, "GPSSpeed").filter(|s| (0.0..1e9).contains(s)).and_then(|speed| {
            let unit = match self.reference(tag::SPEED_REF, "GPSSpeedRef")? {
                'K' => "km/h",
                'M' => "mph",
                'N' => "knots",
                _ => return None,
            };
            Some(format!("{} {unit}", short(speed, 2)))
        });
        let track = self.direction(tag::TRACK, tag::TRACK_REF, "GPSTrack").map(|heading| format!("heading {heading}"));
        match (speed, track) {
            (Some(speed), Some(track)) => Some(format!("{speed}, {track}")),
            (speed, track) => speed.or(track),
        }
    }

    /// The GPS date and time, `2024-05-01 10:30:00`.
    fn time_stamp(&self) -> Option<String> {
        let date = self.row(tag::DATE_STAMP).and_then(date_of);
        let time = self.row(tag::TIME_STAMP).and_then(numbers).and_then(|list| match list.as_slice() {
            &[h, m, s] => clock(h, m, s),
            _ => None,
        });
        if date.is_some() && time.is_some() {
            return Some(format!("{} {}", date?, time?));
        }
        // The XMP form is one ISO date and time, as `2024-05-01T10:30:00Z`; it fills what the EXIF lacks.
        let xmp = self.prop("GPSTimeStamp").and_then(|stamp| iso_stamp(&stamp));
        let (xmp_date, xmp_time) = match xmp.as_deref().map(|stamp| stamp.split_once(' ')) {
            Some(Some((d, t))) => (Some(d.to_owned()), Some(t.to_owned())),
            // A date alone, with no time.
            Some(None) => (xmp.clone(), None),
            None => (None, None),
        };
        match (date.or(xmp_date), time.or(xmp_time)) {
            (Some(date), Some(time)) => Some(format!("{date} {time}")),
            (date, time) => date.or(time),
        }
    }

    /// Whether the position was differentially corrected.
    fn differential(&self) -> Option<String> {
        match self.number(tag::DIFFERENTIAL, "GPSDifferential")? {
            0.0 => Some("No correction".to_owned()),
            1.0 => Some("Correction applied".to_owned()),
            _ => None,
        }
    }

    /// The version of the GPS tag set, `2.3.0.0`.
    fn version(&self) -> Option<String> {
        if let Some(list) = self.row(tag::VERSION).and_then(numbers) {
            let digits: Option<Vec<String>> = list.iter().map(|n| (n.fract() == 0.0 && (0.0..=99.0).contains(n)).then(|| format!("{}", *n as u8))).collect();
            return digits.filter(|d| d.len() <= 4).map(|d| d.join("."));
        }
        let text = self.prop("GPSVersionID")?;
        let valid = text.len() <= 16 && text.split('.').all(|part| !part.is_empty() && part.len() <= 2 && part.bytes().all(|b| b.is_ascii_digit()));
        valid.then_some(text)
    }
}

/// `10:30:05.5` from the GPS time stamp's hour, minute and second; none unless the hour and minute are
/// whole numbers in range and the second, rounded to the thousandth as shown, is still below 60 (below 61
/// when it is written as a leap second), so a malformed stamp is left empty and never shown as another time.
fn clock(hour: f64, minute: f64, second: f64) -> Option<String> {
    let whole = |n: f64, below: f64| n.fract() == 0.0 && (0.0..below).contains(&n);
    let rounded = (second * 1000.0).round() / 1000.0;
    let limit = if second >= 60.0 { 61.0 } else { 60.0 };
    if !(whole(hour, 24.0) && whole(minute, 60.0) && (0.0..limit).contains(&second) && rounded < limit) {
        return None;
    }
    Some(format!("{:02}:{:02}:{}{}", hour as u32, minute as u32, if rounded < 10.0 { "0" } else { "" }, short(rounded, 3)))
}

/// Degrees from `[degrees]`, `[degrees, minutes]` or `[degrees, minutes, seconds]`; none for a negative
/// part, for minutes or seconds of 60 or more, or for a longer list.
fn to_degrees(list: &[f64]) -> Option<f64> {
    let [degrees, rest @ ..] = list else { return None };
    let mut total = *degrees;
    for (part, scale) in rest.iter().zip([60.0, 3600.0]) {
        if !(0.0..60.0).contains(part) {
            return None;
        }
        total += part / scale;
    }
    (rest.len() <= 2 && *degrees >= 0.0).then_some(total)
}

/// Signed degrees as `45° 26' 3.12" N`; `positive` and `negative` are the hemisphere letters.
fn dms(value: f64, positive: char, negative: char) -> String {
    let abs = value.abs();
    let mut degrees = abs.floor();
    let mut minutes = ((abs - degrees) * 60.0).floor();
    let mut seconds = ((abs - degrees) * 60.0 - minutes) * 60.0;
    // Rounding the seconds to the hundredth can carry into the minutes, and those into the degrees.
    if (seconds * 100.0).round() >= 6000.0 {
        seconds = 0.0;
        minutes += 1.0;
    }
    if minutes >= 60.0 {
        minutes = 0.0;
        degrees += 1.0;
    }
    format!("{}° {}' {}\" {}", degrees as u32, minutes as u32, short(seconds, 2), if value < 0.0 { negative } else { positive })
}

/// `2024-05-01` from EXIF's `2024:05:01` (or an already dashed date); none for anything else.
fn date_of(text: &str) -> Option<String> {
    let text = text.trim();
    let b = text.as_bytes();
    if b.len() != 10 || !b[..4].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let format = match b[4] {
        b':' => "%Y:%m:%d",
        b'-' => "%Y-%m-%d",
        _ => return None,
    };
    chrono::NaiveDate::parse_from_str(text, format).ok().map(|date| date.format("%Y-%m-%d").to_string())
}

/// XMP's `2024-05-01T12:30:05+02:00` as `2024-05-01 10:30:05`: a stamp with a zone is converted to UTC, one
/// without is taken as UTC already; the fraction is dropped.
fn iso_stamp(text: &str) -> Option<String> {
    const SHOWN: &str = "%Y-%m-%d %H:%M:%S";
    let text = text.trim();
    let text = if text.contains('T') { text.to_owned() } else { text.replacen(' ', "T", 1) };
    if let Ok(stamp) = chrono::DateTime::parse_from_rfc3339(&text) {
        return Some(stamp.with_timezone(&chrono::Utc).format(SHOWN).to_string());
    }
    if let Ok(stamp) = chrono::NaiveDateTime::parse_from_str(&text, "%Y-%m-%dT%H:%M:%S%.f") {
        return Some(stamp.format(SHOWN).to_string());
    }
    // XMP may leave out the seconds (`2024-05-01T10:30Z`) or the whole time (`2024-05-01`).
    if let Ok(stamp) = chrono::DateTime::parse_from_str(&text, "%Y-%m-%dT%H:%M%#z") {
        return Some(stamp.with_timezone(&chrono::Utc).format(SHOWN).to_string());
    }
    if let Ok(stamp) = chrono::NaiveDateTime::parse_from_str(&text, "%Y-%m-%dT%H:%M") {
        return Some(stamp.format(SHOWN).to_string());
    }
    chrono::NaiveDate::parse_from_str(&text, "%Y-%m-%d").ok().map(|date| date.format("%Y-%m-%d").to_string())
}
