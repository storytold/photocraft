//! Match Color's image statistics files (#25768): saved from a source, they stand in for it after it is closed.

use photocraft_doc::{Color, ColorMode, Rect, SampleType, Size};
use serde_json::{Value, json};

use super::Document;
use crate::Session;

const CMD: &str = "image.adjustments.matchColor";

/// A source whose left half is orange and right half blue, so the whole layer and a selection of one half differ.
fn source_document() -> Document {
    let mut doc = Document::with_background("Source", Size::new(8, 4), ColorMode::Rgb, SampleType::U8, Color::rgb(0.9, 0.5, 0.1));
    let blue = photocraft_raster::from_rgba(&doc.pixel_format(), [0.1, 0.2, 0.8, 1.0]);
    let right = Rect::new(4, 0, 8, 4);
    doc.layers[0].surface_mut().unwrap().write_region(right, &blue.repeat(16));
    doc
}

/// A target with some contrast, so both the mean and the spread of the match show in its pixels.
fn target_document() -> Document {
    let mut doc = Document::with_background("Target", Size::new(8, 4), ColorMode::Rgb, SampleType::U8, Color::rgb(0.5, 0.5, 0.5));
    let dark = photocraft_raster::from_rgba(&doc.pixel_format(), [0.2, 0.3, 0.25, 1.0]);
    doc.layers[0].surface_mut().unwrap().write_region(Rect::new(0, 0, 8, 2), &dark.repeat(16));
    doc
}

/// A session with the source (document 0, the blue half selected when `selected`) and the target active.
fn live_session(selected: bool) -> Session {
    let mut session = crate::session();
    session.add_document(source_document(), None);
    if selected {
        session.execute("select.rect", json!({"x": 4, "y": 0, "width": 4, "height": 4})).unwrap();
    }
    session.add_document(target_document(), None);
    session
}

/// A session where the source document is closed: only the target is open.
fn target_only() -> Session {
    let mut session = crate::session();
    session.add_document(target_document(), None);
    session
}

fn pixels(session: &Session) -> Vec<[f32; 4]> {
    photocraft_compose::flatten(&session.active().unwrap().doc).into_px()
}

fn matched(mut session: Session, params: Value) -> Vec<[f32; 4]> {
    session.execute(CMD, params).unwrap();
    pixels(&session)
}

/// The statistics file of the live source, as base64.
fn saved(selected: bool) -> String {
    let mut session = live_session(selected);
    let before = pixels(&session);
    let out = session.execute(CMD, json!({"source": 0, "saveStatistics": true})).unwrap();
    assert_eq!(pixels(&session), before, "saving statistics edits nothing");
    assert_eq!(out["selection"], json!(selected));
    out["data"].as_str().unwrap().to_owned()
}

fn bytes_of(data: &str) -> Vec<u8> {
    photocraft_paint::tile::b64_decode(data).unwrap()
}

#[test]
fn a_saved_file_matches_as_the_live_source_does_after_the_source_is_closed() {
    let data = saved(true);
    let whole = matched(live_session(true), json!({"source": 0}));
    let selection = matched(live_session(true), json!({"source": 0, "useSelectionInSource": true}));
    assert_ne!(whole, selection, "the two statistics sets differ for this source");
    assert_ne!(whole, pixels(&target_only()), "the match changes the target");
    assert_eq!(matched(target_only(), json!({"statisticsData": data})), whole);
    assert_eq!(matched(target_only(), json!({"statisticsData": data, "useSelectionInSource": true})), selection);
}

#[test]
fn a_file_saved_to_a_path_is_read_back_through_the_source_parameter() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("look.sta");
    let path = path.to_str().unwrap();
    let mut session = live_session(true);
    let out = session.execute(CMD, json!({"source": 0, "saveStatistics": path})).unwrap();
    assert_eq!(out["path"], json!(path));
    assert_eq!(std::fs::read(path).unwrap(), bytes_of(&saved(true)), "the path and the data answer hold the same file");
    let live = matched(live_session(true), json!({"source": 0, "useSelectionInSource": true}));
    assert_eq!(matched(target_only(), json!({"source": path, "useSelectionInSource": true})), live);
}

#[test]
fn a_source_without_a_selection_stores_no_second_set_and_matches_as_live() {
    let data = saved(false);
    let live = matched(live_session(false), json!({"source": 0, "useSelectionInSource": true}));
    assert_eq!(matched(target_only(), json!({"statisticsData": data, "useSelectionInSource": true})), live);
    let bytes = bytes_of(&data);
    assert!(bytes[30..54].chunks(4).all(|v| f32::from_be_bytes([v[0], v[1], v[2], v[3]]).is_nan()));
}

#[test]
fn source_none_saves_the_target_layer() {
    let mut session = target_only();
    let own = session.execute(CMD, json!({"saveStatistics": true})).unwrap();
    let mut other = crate::session();
    other.add_document(target_document(), None);
    other.add_document(source_document(), None);
    let as_source = other.execute(CMD, json!({"source": 0, "saveStatistics": true})).unwrap();
    assert_eq!(own["data"], as_source["data"]);
}

#[test]
fn the_file_follows_the_known_layout() {
    let bytes = bytes_of(&saved(true));
    assert_eq!(bytes[..6], [0, 1, 0, 2, 0, 3]);
    let values: Vec<f32> = bytes[6..54].chunks(4).map(|v| f32::from_be_bytes([v[0], v[1], v[2], v[3]])).collect();
    assert!(values.iter().all(|v| v.is_finite()), "both sets are stored for a source with a selection: {values:?}");
    // The selection is one flat colour, the whole layer two: only the whole layer has a spread.
    assert!(values[3] > 1.0, "whole-layer lightness spread: {values:?}");
    assert!(values[9..].iter().all(|v| v.abs() < 1e-3), "flat selection: {values:?}");
    // Blue is darker than the orange and blue together, and on the negative side of b.
    assert!(values[6] < values[0] && values[8] < 0.0 && values[8] < values[2], "{values:?}");
    assert_eq!(bytes[54..58], *b"TIFF");
    let length = u32::from_be_bytes([bytes[58], bytes[59], bytes[60], bytes[61]]) as usize;
    // The thumbnail is followed by the extra block: its tag, the flags of an 8-bit RGB source, and the
    // cone-opponent statistics of both sets.
    let extra = 62 + length;
    assert_eq!(bytes.len(), extra + 53);
    assert_eq!(bytes[extra..extra + 4], *b"COPP");
    assert_eq!(bytes[extra + 4], 3, "8-bit and 8-bit RGB");
    let opponent: Vec<f32> = bytes[extra + 5..].chunks(4).map(|v| f32::from_be_bytes([v[0], v[1], v[2], v[3]])).collect();
    assert!(opponent.iter().all(|v| v.is_finite()), "both sets are stored: {opponent:?}");
    assert!(opponent[3..6].iter().any(|v| *v > 0.01), "the whole layer's spread: {opponent:?}");
    assert!(opponent[9..].iter().all(|v| v.abs() < 1e-3), "flat selection: {opponent:?}");
    assert_eq!(bytes[62..66], *b"II\x2a\0", "a little-endian TIFF");
    let thumbnail = photocraft_io::import("thumbnail.tif", &bytes[62..extra]).unwrap().document;
    assert_eq!((thumbnail.size.width, thumbnail.size.height), (128, 64));
    let px = photocraft_compose::flatten(&thumbnail).into_px();
    assert!(px.iter().all(|p| *p == px[0]), "the thumbnail is one flat colour");
}

#[test]
fn a_missing_or_damaged_file_is_an_error_and_changes_nothing() {
    let good = bytes_of(&saved(true));
    let b64 = |bytes: &[u8]| json!(photocraft_paint::tile::b64_encode(bytes));
    let mut not_a_number = good.clone();
    not_a_number[6..10].copy_from_slice(&f32::NAN.to_be_bytes());
    let mut wrong_header = good.clone();
    wrong_header[0] = 9;
    let length = u32::from_be_bytes([good[58], good[59], good[60], good[61]]) as usize;
    let short_thumbnail = good[..62 + length - 1].to_vec();
    // The extra block is all or nothing: cut in it, or disagreeing with the statistics before it.
    let cut_extra = good[..good.len() - 1].to_vec();
    let mut unknown_flag = good.clone();
    unknown_flag[62 + length + 4] = 0x80;
    let mut no_selection_set = good.clone();
    no_selection_set[62 + length + 5 + 24..].fill(0xff);
    // A file in the layout another application writes: its statistics are not decoded, so it is refused.
    let mut foreign = good[..54].to_vec();
    foreign.extend_from_slice(b"TIFF\0\0\0\x08II\x2a\0\x08\0\0\0");
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing.sta");
    let cases = [
        ("missing file", json!({"source": missing.to_str().unwrap()})),
        ("a folder", json!({"source": dir.path().to_str().unwrap()})),
        ("empty", json!({"statisticsData": ""})),
        ("not base64", json!({"statisticsData": "***"})),
        ("not text", json!({"statisticsData": 7})),
        ("cut in the statistics", json!({"statisticsData": b64(&good[..40])})),
        ("cut before the thumbnail", json!({"statisticsData": b64(&good[..54])})),
        ("cut in the thumbnail", json!({"statisticsData": b64(&short_thumbnail)})),
        ("cut in the extra block", json!({"statisticsData": b64(&cut_extra)})),
        ("an unknown flag in the extra block", json!({"statisticsData": b64(&unknown_flag)})),
        ("a selection set missing from the extra block", json!({"statisticsData": b64(&no_selection_set)})),
        ("NaN statistics", json!({"statisticsData": b64(&not_a_number)})),
        ("wrong header", json!({"statisticsData": b64(&wrong_header)})),
        ("another application's file", json!({"statisticsData": b64(&foreign)})),
    ];
    for (case, params) in cases {
        let mut session = target_only();
        let before = (session.active().unwrap().doc.clone(), session.active().unwrap().revision);
        assert!(session.execute(CMD, params).is_err(), "{case} is refused");
        assert_eq!((session.active().unwrap().doc.clone(), session.active().unwrap().revision), before, "{case} changes nothing");
    }
    assert_ne!(matched(target_only(), json!({"statisticsData": b64(&good)})), pixels(&target_only()), "the undamaged file applies");
}

#[test]
fn a_file_without_the_extra_block_still_reads_and_matches_with_the_lab_transfer() {
    let good = bytes_of(&saved(true));
    let length = u32::from_be_bytes([good[58], good[59], good[60], good[61]]) as usize;
    let old = photocraft_paint::tile::b64_encode(&good[..62 + length]);
    let live = matched(target_only(), json!({"statisticsData": saved(true)}));
    let lab = matched(target_only(), json!({"statisticsData": old}));
    assert_ne!(lab, pixels(&target_only()), "the match changes the target");
    assert_ne!(lab, live, "without the block the opponent-space transfer is not available");
}

/// A session whose one document is the source with its blue half cut out and moved two pixels left, still floating.
fn floating_session() -> Session {
    let mut session = crate::session();
    session.add_document(source_document(), None);
    session.execute("select.rect", json!({"x": 4, "y": 0, "width": 4, "height": 4})).unwrap();
    session.execute("select.float", json!({"dx": -2})).unwrap();
    session
}

fn is_floating(session: &Session) -> bool {
    crate::float_cmds::floating(session.active().unwrap()).is_some()
}

#[test]
fn saving_leaves_a_floating_selection_floating_and_reads_the_document_as_shown() {
    let mut session = floating_session();
    let before = (session.active().unwrap().doc.clone(), session.active().unwrap().revision);
    let saved_floating = session.execute(CMD, json!({"saveStatistics": true})).unwrap();
    assert!(is_floating(&session), "the piece still floats");
    assert_eq!((session.active().unwrap().doc.clone(), session.active().unwrap().revision), before, "the save changes nothing");

    let mut dropped = floating_session();
    dropped.execute("select.drop", json!({})).unwrap();
    assert_eq!(saved_floating, dropped.execute(CMD, json!({"saveStatistics": true})).unwrap(), "the moved piece is measured where it is shown");
    let mut unmoved = crate::session();
    unmoved.add_document(source_document(), None);
    unmoved.execute("select.rect", json!({"x": 4, "y": 0, "width": 4, "height": 4})).unwrap();
    assert_ne!(saved_floating["data"], unmoved.execute(CMD, json!({"saveStatistics": true})).unwrap()["data"], "the move shows in the statistics");
}

/// A piece nudged away and back takes its outline as the selection when it drops: half-transparent pixels then
/// weigh less in the selection's statistics than under the selection that cut them.
#[test]
fn a_piece_moved_away_and_back_is_measured_with_the_selection_its_drop_leaves() {
    let cut = || {
        let mut doc = source_document();
        let mut layer = photocraft_doc::Layer::raster("Piece", doc.pixel_format());
        for (x, rgba) in [(0, [0.9, 0.1, 0.1, 1.0]), (4, [0.1, 0.2, 0.8, 0.5])] {
            let px = photocraft_raster::from_rgba(&doc.pixel_format(), rgba);
            layer.surface_mut().unwrap().write_region(Rect::new(x, 0, x + 4, 4), &px.repeat(16));
        }
        let id = layer.id;
        doc.layers.push(layer);
        let mut session = crate::session();
        session.add_document(doc, None);
        session.execute("layer.select", json!({"layer": id.0})).unwrap();
        session.execute("select.all", json!({})).unwrap();
        session
    };
    let mut session = cut();
    session.execute("select.float", json!({"dx": 1})).unwrap();
    session.execute("select.float", json!({"dx": -1})).unwrap();
    let saved_floating = session.execute(CMD, json!({"saveStatistics": true})).unwrap();
    assert!(is_floating(&session), "the piece still floats");
    session.execute("select.drop", json!({})).unwrap();
    assert_eq!(saved_floating, session.execute(CMD, json!({"saveStatistics": true})).unwrap(), "as the dropped document measures");
    assert_ne!(saved_floating["data"], cut().execute(CMD, json!({"saveStatistics": true})).unwrap()["data"], "the outline is not the selection that cut it");
}

#[test]
fn an_unreadable_file_is_refused_before_a_floating_selection_drops() {
    let mut session = floating_session();
    let before = (session.active().unwrap().doc.clone(), session.active().unwrap().revision);
    assert!(session.execute(CMD, json!({"statisticsData": "***"})).is_err());
    assert!(is_floating(&session), "the piece still floats");
    assert_eq!((session.active().unwrap().doc.clone(), session.active().unwrap().revision), before);
    session.execute(CMD, json!({"statisticsData": saved(true)})).unwrap();
    assert!(!is_floating(&session), "a match that runs drops the piece, as every edit does");
}

#[test]
fn answering_the_statistics_is_no_step_of_a_recorded_action_while_a_match_is() {
    let mut session = live_session(true);
    let steps = session.journal.len();
    session.execute(CMD, json!({"source": 0, "saveStatistics": true})).unwrap();
    assert_eq!(session.journal.len(), steps, "the dialog's save is not journaled");
    session.execute(CMD, json!({"source": 0})).unwrap();
    assert!(session.journal.len() > steps, "the match is");
}

#[test]
fn a_selection_over_no_opaque_pixels_stores_no_second_set() {
    let mut doc = source_document();
    let clear = photocraft_raster::from_rgba(&doc.pixel_format(), [0.0, 0.0, 0.0, 0.0]);
    doc.layers[0].surface_mut().unwrap().write_region(Rect::new(4, 0, 8, 4), &clear.repeat(16));
    let mut session = crate::session();
    session.add_document(doc, None);
    let whole = session.execute(CMD, json!({"saveStatistics": true})).unwrap();
    session.execute("select.rect", json!({"x": 4, "y": 0, "width": 4, "height": 4})).unwrap();
    let selected = session.execute(CMD, json!({"saveStatistics": true})).unwrap();
    assert_eq!(selected["selection"], json!(false));
    assert_eq!(selected["data"], whole["data"], "the file is the one the source gives without a selection");
}

#[test]
fn a_statistics_file_as_the_source_is_not_saved_again() {
    let data = saved(true);
    let mut session = target_only();
    assert!(session.execute(CMD, json!({"statisticsData": data, "saveStatistics": true})).is_err(), "not the target's statistics under the file's name");
    session.execute(CMD, json!({"statisticsData": null, "saveStatistics": true})).unwrap();
}

#[test]
fn statistics_data_longer_than_a_statistics_file_is_refused_by_its_length() {
    let good = saved(true);
    // Padding after the thumbnail block makes a file that is wrong either way; only the length check names the size.
    let error = |data: String| target_only().execute(CMD, json!({"statisticsData": data})).unwrap_err().to_string();
    let over = error(format!("{good}{}", "A".repeat(2 << 20)));
    let under = error(format!("{good}AAAA"));
    assert_ne!(over, under, "an oversized text is refused for its size: {over}");
    assert!(over.contains("larger"), "{over}");
}

#[test]
fn another_documents_statistics_save_while_the_target_layer_holds_no_pixels() {
    let mut session = live_session(true);
    session.execute("layer.new.group", json!({})).unwrap();
    assert!(session.execute(CMD, json!({"source": 0})).is_err(), "a match still needs a pixel layer to change");
    assert!(session.execute(CMD, json!({"saveStatistics": true})).is_err(), "and so does measuring the target layer");
    let out = session.execute(CMD, json!({"source": 0, "saveStatistics": true})).unwrap();
    assert_eq!(out["data"], json!(saved(true)));
}
