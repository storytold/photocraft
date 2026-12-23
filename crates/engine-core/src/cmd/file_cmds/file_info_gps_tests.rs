//! #13834: File Info's GPS Data rows, read from the EXIF GPS directory with the XMP properties as the fallback.

use serde_json::{Value, json};

use super::info_gps::{GPS_FIELDS, gps_data};

/// One GPS tag's value, as the TIFF types carry it.
enum V<'a> {
    Ascii(&'a str),
    Byte(&'a [u8]),
    Short(u16),
    Rational(&'a [(u32, u32)]),
    Undefined(&'a [u8]),
}

/// A little-endian EXIF block whose IFD0 points at a GPS directory holding `entries`.
fn exif_with_gps(entries: &[(u16, V<'_>)]) -> Vec<u8> {
    let count = entries.len();
    let gps_at = 8 + 2 + 12 + 4;
    let data_at = gps_at + 2 + 12 * count + 4;
    let mut out = b"II*\0\x08\0\0\0".to_vec();
    out.extend(1u16.to_le_bytes());
    for part in [0x8825u16.to_le_bytes().to_vec(), 4u16.to_le_bytes().to_vec(), 1u32.to_le_bytes().to_vec(), (gps_at as u32).to_le_bytes().to_vec()] {
        out.extend(part);
    }
    out.extend(0u32.to_le_bytes());
    out.extend((count as u16).to_le_bytes());
    let mut data = Vec::new();
    for (tag, value) in entries {
        let (kind, n, bytes): (u16, u32, Vec<u8>) = match value {
            V::Ascii(text) => (2, text.len() as u32 + 1, [text.as_bytes(), b"\0"].concat()),
            V::Byte(b) => (1, b.len() as u32, b.to_vec()),
            V::Short(v) => (3, 1, v.to_le_bytes().to_vec()),
            V::Rational(list) => (5, list.len() as u32, list.iter().flat_map(|(n, d)| [n.to_le_bytes(), d.to_le_bytes()].concat()).collect()),
            V::Undefined(b) => (7, b.len() as u32, b.to_vec()),
        };
        out.extend(tag.to_le_bytes());
        out.extend(kind.to_le_bytes());
        out.extend(n.to_le_bytes());
        if bytes.len() <= 4 {
            out.extend(&bytes);
            out.extend(std::iter::repeat_n(0, 4 - bytes.len()));
        } else {
            out.extend(((data_at + data.len()) as u32).to_le_bytes());
            data.extend(&bytes);
            if data.len() % 2 == 1 {
                data.push(0);
            }
        }
    }
    out.extend(0u32.to_le_bytes());
    out.extend(data);
    out
}

fn wrapped(entries: &[(u16, V<'_>)]) -> Value {
    gps_data(Some(&exif_with_gps(entries)), None)
}

fn full_directory() -> Vec<(u16, V<'static>)> {
    vec![
        (0x0000, V::Byte(&[2, 3, 0, 0])),
        (0x0001, V::Ascii("N")),
        (0x0002, V::Rational(&[(45, 1), (26, 1), (312, 100)])),
        (0x0003, V::Ascii("E")),
        (0x0004, V::Rational(&[(12, 1), (20, 1), (1968, 100)])),
        (0x0005, V::Byte(&[0])),
        (0x0006, V::Rational(&[(25, 2)])),
        (0x0007, V::Rational(&[(10, 1), (30, 1), (5, 1)])),
        (0x000c, V::Ascii("K")),
        (0x000d, V::Rational(&[(30, 1)])),
        (0x000e, V::Ascii("T")),
        (0x000f, V::Rational(&[(90, 1)])),
        (0x0010, V::Ascii("M")),
        (0x0011, V::Rational(&[(123, 1)])),
        (0x0012, V::Ascii("WGS-84")),
        (0x0013, V::Ascii("S")),
        (0x0014, V::Rational(&[(10, 1), (30, 1), (0, 1)])),
        (0x0015, V::Ascii("W")),
        (0x0016, V::Rational(&[(20, 1), (0, 1), (0, 1)])),
        (0x0017, V::Ascii("T")),
        (0x0018, V::Rational(&[(45, 1)])),
        (0x0019, V::Ascii("N")),
        (0x001a, V::Rational(&[(7, 2)])),
        (0x001b, V::Undefined(b"ASCII\0\0\0GPS")),
        (0x001c, V::Undefined(b"ASCII\0\0\0Venice")),
        (0x001d, V::Ascii("2024:05:01")),
        (0x001e, V::Short(1)),
    ]
}

#[test]
fn every_row_reads_from_the_exif_gps_directory() {
    let got = wrapped(&full_directory());
    let want = [
        ("position", "45° 26' 3.12\" N, 12° 20' 19.68\" E"),
        ("altitude", "12.5 m"),
        ("imageDirection", "123° (magnetic north)"),
        ("destination", "10° 30' 0\" S, 20° 0' 0\" W"),
        ("bearing", "45° (true north)"),
        ("distance", "3.5 nautical miles"),
        ("timeStamp", "2024-05-01 10:30:05"),
        ("receiverMovement", "30 km/h, heading 90° (true north)"),
        ("processingMethod", "GPS"),
        ("mapDatum", "WGS-84"),
        ("areaInformation", "Venice"),
        ("differentialCorrection", "Correction applied"),
        ("tagVersion", "2.3.0.0"),
    ];
    assert_eq!(want.map(|(key, _)| key), GPS_FIELDS.map(|(key, _)| key), "the rows are the page's rows, in its order");
    for (key, text) in want {
        assert_eq!(got[key], json!(text), "{key}");
    }
}

#[test]
fn southern_and_western_positions_and_below_sea_level_read_with_their_sign() {
    let got = wrapped(&[
        (0x0001, V::Ascii("S")),
        (0x0002, V::Rational(&[(33, 1), (0, 1), (0, 1)])),
        (0x0003, V::Ascii("W")),
        (0x0004, V::Rational(&[(70, 1), (30, 1), (0, 1)])),
        (0x0005, V::Byte(&[1])),
        (0x0006, V::Rational(&[(400, 1)])),
    ]);
    assert_eq!(got["position"], json!("33° 0' 0\" S, 70° 30' 0\" W"));
    assert_eq!(got["altitude"], json!("400 m below sea level"));
}

const PACKET: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:exif="http://ns.adobe.com/exif/1.0/" exif:GPSVersionID="2.3.0.0" exif:GPSLatitude="45,26.052N" exif:GPSLongitude="12,20.328E" exif:GPSAltitude="25/2" exif:GPSAltitudeRef="0" exif:GPSTimeStamp="2024-05-01T10:30:05Z" exif:GPSImgDirection="123/1" exif:GPSImgDirectionRef="T" exif:GPSMapDatum="WGS-84" exif:GPSSpeed="30/1" exif:GPSSpeedRef="M" exif:GPSDifferential="0"/></rdf:RDF></x:xmpmeta>"#;

#[test]
fn a_file_without_exif_reads_its_rows_from_the_xmp_properties() {
    let got = gps_data(None, Some(PACKET));
    assert_eq!(got["position"], json!("45° 26' 3.12\" N, 12° 20' 19.68\" E"));
    assert_eq!(got["altitude"], json!("12.5 m"));
    assert_eq!(got["imageDirection"], json!("123° (true north)"));
    assert_eq!(got["timeStamp"], json!("2024-05-01 10:30:05"));
    assert_eq!(got["receiverMovement"], json!("30 mph"));
    assert_eq!(got["mapDatum"], json!("WGS-84"));
    assert_eq!(got["differentialCorrection"], json!("No correction"));
    assert_eq!(got["tagVersion"], json!("2.3.0.0"));
    assert!(got.get("destination").is_none() && got.get("distance").is_none(), "absent data leaves its row out");
}

#[test]
fn the_exif_value_wins_over_the_xmp_copy_and_the_xmp_fills_the_rest() {
    let exif = exif_with_gps(&[(0x0012, V::Ascii("TOKYO"))]);
    let got = gps_data(Some(&exif), Some(PACKET));
    assert_eq!(got["mapDatum"], json!("TOKYO"));
    assert_eq!(got["altitude"], json!("12.5 m"));
}

#[test]
fn a_document_without_metadata_shows_every_row_empty() {
    assert_eq!(gps_data(None, None), json!({}));
    assert_eq!(gps_data(Some(&[]), Some("")), json!({}));
}

#[test]
fn hostile_values_are_bounded_or_left_empty() {
    // A zero denominator, a latitude past the pole, a missing hemisphere and a wrong count each leave their row empty.
    let got = wrapped(&[
        (0x0001, V::Ascii("N")),
        (0x0002, V::Rational(&[(10, 0), (0, 1), (0, 1)])),
        (0x0003, V::Ascii("E")),
        (0x0004, V::Rational(&[(10, 1), (0, 1), (0, 1)])),
        (0x0006, V::Rational(&[(1, 0)])),
        (0x0011, V::Rational(&[(720, 1)])),
        (0x0010, V::Ascii("T")),
        (0x0007, V::Rational(&[(25, 1), (61, 1), (0, 1)])),
        (0x0018, V::Rational(&[(1, 1), (2, 1)])),
        (0x001a, V::Rational(&[(5, 1)])),
        (0x001e, V::Short(7)),
        (0x0000, V::Byte(&[200, 1, 1, 1, 1])),
    ]);
    assert_eq!(got, json!({}), "{got}");
    let past_the_pole = wrapped(&[(0x0001, V::Ascii("N")), (0x0002, V::Rational(&[(91, 1)])), (0x0003, V::Ascii("E")), (0x0004, V::Rational(&[(10, 1)]))]);
    assert!(past_the_pole.get("position").is_none());
    let no_hemisphere = wrapped(&[(0x0002, V::Rational(&[(45, 1)])), (0x0003, V::Ascii("E")), (0x0004, V::Rational(&[(10, 1)]))]);
    assert!(no_hemisphere.get("position").is_none());
    // A time stamp with a fractional hour or minute, an hour of 24, or seconds that round up to 60 is left empty.
    for (hour, minute, second) in [
        ((109, 10), (30, 1), (5, 1)),
        ((10, 1), (305, 10), (5, 1)),
        ((10, 1), (30, 1), (599_996, 10_000)),
        ((24, 1), (0, 1), (0, 1)),
        ((10, 1), (30, 1), (61, 1)),
    ] {
        let stamp = wrapped(&[(0x0007, V::Rational(&[hour, minute, second]))]);
        assert!(stamp.get("timeStamp").is_none(), "{hour:?} {minute:?} {second:?}: {stamp}");
    }
    // Text is cut to a line and loses its control characters.
    let long = "x".repeat(100_000);
    let huge = wrapped(&[(0x0012, V::Ascii(&long))]);
    assert!(huge.get("mapDatum").and_then(Value::as_str).is_none_or(|text| text.chars().count() <= 200));
    let controls = gps_data(None, Some(r#"<r:Description xmlns:exif="x" exif:GPSMapDatum="WG&#10;S-84"/>"#));
    assert!(controls.get("mapDatum").is_none_or(|datum| !datum.as_str().unwrap().contains('\n')));
    // Garbage where a block should be reads as nothing.
    for bytes in [&b"II*\0\xff\xff\xff\xff"[..], b"nonsense", &[0u8; 3]] {
        assert_eq!(gps_data(Some(bytes), Some("<not xmp")), json!({}));
    }
    // Hostile XMP numbers are ignored too.
    let bad_xmp = r#"<r:Description xmlns:exif="x" exif:GPSLatitude="NaN,5N" exif:GPSLongitude="1,1E" exif:GPSAltitude="5/0" exif:GPSImgDirection="inf" exif:GPSTimeStamp="2024-13-45T99:99:99Z"/>"#;
    assert_eq!(gps_data(None, Some(bad_xmp)), json!({}));
}

#[test]
fn a_time_stamp_second_that_rounds_up_is_padded_by_its_rounded_value() {
    let stamp = |second: (u32, u32)| wrapped(&[(0x0007, V::Rational(&[(10, 1), (30, 1), second]))]);
    assert_eq!(stamp((99_999, 10_000))["timeStamp"], json!("10:30:10"));
    assert_eq!(stamp((5, 1))["timeStamp"], json!("10:30:05"));
    assert_eq!(stamp((125, 10))["timeStamp"], json!("10:30:12.5"));
}

#[test]
fn the_xmp_fills_a_missing_time_stamp_part_and_keeps_its_own_text() {
    let xmp = |attrs: &str| format!(r#"<r:Description xmlns:exif="x" {attrs}/>"#);
    let stamp = r#"exif:GPSTimeStamp="2024-05-01T10:30:05Z""#;
    // The EXIF date alone takes the time from the XMP; the EXIF time alone takes the date.
    let date_only = gps_data(Some(&exif_with_gps(&[(0x001d, V::Ascii("2023:01:02"))])), Some(&xmp(stamp)));
    assert_eq!(date_only["timeStamp"], json!("2023-01-02 10:30:05"));
    let time_only = gps_data(Some(&exif_with_gps(&[(0x0007, V::Rational(&[(1, 1), (2, 1), (3, 1)]))])), Some(&xmp(stamp)));
    assert_eq!(time_only["timeStamp"], json!("2024-05-01 01:02:03"));
    // XMP text is not an EXIF character-set header.
    let area = gps_data(None, Some(&xmp(r#"exif:GPSAreaInformation="JIS building""#)));
    assert_eq!(area["areaInformation"], json!("JIS building"));
}

#[test]
fn an_exif_altitude_reference_of_zero_wins_over_the_xmp_copy() {
    let xmp = r#"<r:Description xmlns:exif="x" exif:GPSAltitude="25/2" exif:GPSAltitudeRef="1"/>"#;
    let above = exif_with_gps(&[(0x0005, V::Byte(&[0])), (0x0006, V::Rational(&[(25, 2)]))]);
    assert_eq!(gps_data(Some(&above), Some(xmp))["altitude"], json!("12.5 m"));
    let without_reference = exif_with_gps(&[(0x0006, V::Rational(&[(25, 2)]))]);
    assert_eq!(gps_data(Some(&without_reference), Some(xmp))["altitude"], json!("12.5 m below sea level"));
}

#[test]
fn undefined_text_the_reader_cannot_print_leaves_the_row_to_the_xmp_or_empty() {
    let long = [b"ASCII\0\0\0".as_slice(), "n".repeat(70).as_bytes()].concat();
    let list = exif_with_gps(&[(0x001b, V::Undefined(b"JIS\0\0\0\0\x01")), (0x001c, V::Undefined(&long))]);
    assert_eq!(gps_data(Some(&list), None), json!({}));
    let xmp = r#"<r:Description xmlns:exif="x" exif:GPSAreaInformation="Venice" exif:GPSProcessingMethod="GPS"/>"#;
    let filled = gps_data(Some(&list), Some(xmp));
    assert_eq!(filled["areaInformation"], json!("Venice"));
    assert_eq!(filled["processingMethod"], json!("GPS"));
}

#[test]
fn the_character_set_prefix_is_stripped_only_from_the_undefined_text_rows() {
    let datum = wrapped(&[(0x0012, V::Ascii("JIS hall"))]);
    assert_eq!(datum["mapDatum"], json!("JIS hall"));
    // A row that is only the header falls back to the XMP text.
    let header_only = exif_with_gps(&[(0x001c, V::Undefined(b"ASCII\0\0\0"))]);
    let xmp = r#"<r:Description xmlns:exif="x" exif:GPSAreaInformation="Venice"/>"#;
    assert_eq!(gps_data(Some(&header_only), Some(xmp))["areaInformation"], json!("Venice"));
}

#[test]
fn an_xmp_time_stamp_shows_in_gmt_and_impossible_dates_are_refused() {
    let xmp = |stamp: &str| format!(r#"<r:Description xmlns:exif="x" exif:GPSTimeStamp="{stamp}"/>"#);
    assert_eq!(gps_data(None, Some(&xmp("2024-05-01T12:30:05+02:00")))["timeStamp"], json!("2024-05-01 10:30:05"));
    assert_eq!(gps_data(None, Some(&xmp("2024-05-01T23:30:05-02:00")))["timeStamp"], json!("2024-05-02 01:30:05"));
    assert_eq!(gps_data(None, Some(&xmp("2024-05-01T10:30:05")))["timeStamp"], json!("2024-05-01 10:30:05"));
    // XMP may leave out the seconds, or the whole time.
    assert_eq!(gps_data(None, Some(&xmp("2024-05-01T10:30Z")))["timeStamp"], json!("2024-05-01 10:30:00"));
    assert_eq!(gps_data(None, Some(&xmp("2024-05-01T12:30+02:00")))["timeStamp"], json!("2024-05-01 10:30:00"));
    assert_eq!(gps_data(None, Some(&xmp("2024-05-01T10:30")))["timeStamp"], json!("2024-05-01 10:30:00"));
    assert_eq!(gps_data(None, Some(&xmp("2024-05-01")))["timeStamp"], json!("2024-05-01"));
    assert!(gps_data(None, Some(&xmp("2024-02-31"))).get("timeStamp").is_none());
    assert!(gps_data(None, Some(&xmp("2024-02-31T10:30Z"))).get("timeStamp").is_none());
    assert!(gps_data(None, Some(&xmp("2024-02-31T10:30:05Z"))).get("timeStamp").is_none());
    assert!(wrapped(&[(0x001d, V::Ascii("2024:02:31"))]).get("timeStamp").is_none());
}

#[test]
fn file_info_returns_the_gps_values_of_the_document() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.edit("GPS fixture", |doc, _| {
        doc.metadata.exif = Some(exif_with_gps(&full_directory()).into());
        Ok(())
    })
    .unwrap();
    let info = s.execute("file.fileInfo", json!({})).unwrap();
    assert_eq!(info["gps"]["mapDatum"], json!("WGS-84"));
    assert_eq!(info["gps"]["tagVersion"], json!("2.3.0.0"));
    // Editing Basic fields leaves the read-only GPS values as they were.
    let edited = s.execute("file.fileInfo", json!({"title": "Revised"})).unwrap();
    assert_eq!(edited["gps"], info["gps"]);
}

/// #7435: Save a Copy with `removeLocation` writes no position and no city, keeps the date, and
/// leaves the open document as it was.
#[test]
fn save_a_copy_can_leave_the_location_out() {
    const XMP: &str = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
<rdf:Description xmlns:exif=\"http://ns.adobe.com/exif/1.0/\" xmlns:photoshop=\"http://ns.adobe.com/photoshop/1.0/\" exif:GPSLatitude=\"45,26.05N\" \
exif:GPSLongitude=\"12,20.32E\" exif:DateTimeOriginal=\"2024-05-01T10:30:00\" photoshop:City=\"Venezia\"/></rdf:RDF></x:xmpmeta>";
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 6})).unwrap();
    s.edit("metadata", |doc, _| {
        doc.metadata.xmp = Some(XMP.into());
        doc.metadata.exif = Some(std::sync::Arc::new(exif_with_gps(&[(1, V::Ascii("N")), (2, V::Rational(&[(45, 1), (26, 1), (3, 1)]))])));
        Ok(())
    })
    .unwrap();
    let steps = s.active().unwrap().history.past_len();
    let shown = s.execute("file.fileInfo", json!({})).unwrap();
    for file in ["copy.jpg", "copy.png", "copy.psd"] {
        for (remove, positioned) in [(json!(null), true), (json!(false), true), (json!(true), false)] {
            let path = dir.path().join(file).to_string_lossy().into_owned();
            s.execute("file.saveACopy", json!({"path": path, "removeLocation": remove})).unwrap();
            let copy = photocraft_io::import(file, &std::fs::read(&path).unwrap()).unwrap().document.metadata;
            let gps = gps_data(copy.exif.as_deref().map(Vec::as_slice), copy.xmp.as_deref());
            assert_eq!(gps.get("position").is_some(), positioned, "{file}, {remove}: {gps}");
            let xmp = copy.xmp.unwrap();
            assert_eq!(xmp.contains("Venezia"), positioned, "{file}, {remove}");
            assert!(xmp.contains("2024-05-01T10:30:00"), "{file}, {remove}: the date stays");
        }
    }
    assert_eq!(s.execute("file.fileInfo", json!({})).unwrap(), shown, "the open document keeps its location");
    assert_eq!(s.active().unwrap().history.past_len(), steps);
    let refused = dir.path().join("refused.jpg");
    let error = s.execute("file.saveACopy", json!({"path": refused.to_string_lossy(), "removeLocation": "yes"})).unwrap_err().to_string();
    assert!(error.contains("`removeLocation` must be true or false") && !refused.exists(), "{error}");
}
