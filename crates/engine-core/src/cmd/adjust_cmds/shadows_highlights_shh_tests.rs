//! #26568: Shadows/Highlights settings files (.SHH): the 56-byte big-endian layout the reference application writes,
//! read back into the ten settings, through `shadowsHighlights.presets.save` and `shadowsHighlights.presets.load`.

use serde_json::{Value, json};

use super::shadows_highlights_shh::{SIZE, from_bytes, to_bytes};

const SAVE: &str = "shadowsHighlights.presets.save";
const LOAD: &str = "shadowsHighlights.presets.load";

/// The measured sample: Shadows 40 / 60 / 45, Highlights 25 / 35 / 70, Color +30, Midtone +10, clips 0.5 / 1.25.
fn sample() -> Value {
    json!({
        "shadowAmount": 40, "shadowTone": 60, "shadowRadius": 45,
        "highlightAmount": 25, "highlightTone": 35, "highlightRadius": 70,
        "color": 30, "midtone": 10, "blackClip": 0.5, "whiteClip": 1.25,
    })
}

/// The sample's file, written out field by field from the reference layout.
fn sample_file() -> Vec<u8> {
    let mut b = vec![0x00, 0x0a, 0x01];
    for v in [40i32, 50, 60, 45, 25, 50, 35, 70] {
        b.extend_from_slice(&v.to_be_bytes());
    }
    b.extend_from_slice(&0.5f32.to_be_bytes());
    b.extend_from_slice(&1.25f32.to_be_bytes());
    b.extend_from_slice(&10i32.to_be_bytes());
    b.extend_from_slice(&30i32.to_be_bytes());
    b.extend_from_slice(&[0; 5]);
    b
}

fn b64(bytes: &[u8]) -> String {
    photocraft_paint::tile::b64_encode(bytes)
}

fn session() -> crate::Session {
    crate::session()
}

#[test]
fn the_measured_sample_round_trips_byte_for_byte() {
    let written = to_bytes(&sample()).unwrap();
    assert_eq!(written.len(), SIZE);
    assert_eq!(written, sample_file(), "the reference layout");
    let read = from_bytes(&written).unwrap();
    for (key, want) in sample().as_object().unwrap() {
        assert_eq!(read[key].as_f64(), want.as_f64(), "{key}");
    }
    assert_eq!(to_bytes(&read).unwrap(), written, "write, read, write gives the same bytes");
}

#[test]
fn the_commands_save_and_load_by_data_and_by_path() {
    let mut s = session();
    let saved = s.execute(SAVE, sample()).unwrap();
    let data = saved["data"].as_str().expect("base64 bytes without a path");
    assert_eq!(data, b64(&sample_file()));
    let loaded = s.execute(LOAD, json!({"data": data})).unwrap();
    for (key, want) in sample().as_object().unwrap() {
        assert_eq!(loaded[key].as_f64(), want.as_f64(), "{key}");
    }
    // What `load` answers is what Shadows/Highlights takes.
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("image.adjustments.shadowsHighlights", loaded).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Untitled.SHH");
    let path = path.to_str().unwrap();
    let mut asked = sample();
    asked["path"] = json!(path);
    assert_eq!(s.execute(SAVE, asked).unwrap()["path"], json!(path));
    assert_eq!(std::fs::read(path).unwrap(), sample_file());
    let loaded = s.execute(LOAD, json!({"path": path})).unwrap();
    assert_eq!(loaded["highlightRadius"].as_f64(), Some(70.0));
}

/// Neither command edits a document, so a moved selection stays floating: no Move step, no redo states lost.
#[test]
fn the_commands_leave_a_floating_selection_floating() {
    let mut s = session();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 3})).unwrap();
    let history = s.active().unwrap().history.past_len();
    let revision = s.active().unwrap().revision;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Untitled.SHH");
    let path = path.to_str().unwrap();
    let mut asked = sample();
    asked["path"] = json!(path);
    for (id, params) in [(SAVE, sample()), (SAVE, asked), (LOAD, json!({"path": path})), (LOAD, json!({"data": b64(&sample_file())}))] {
        s.execute(id, params).unwrap();
        let st = s.active().unwrap();
        assert!(crate::float_cmds::floating(st).is_some(), "{id}: the piece still floats");
        assert_eq!(st.history.past_len(), history, "{id}: no Move step");
        assert_eq!(st.revision, revision, "{id}: the document is untouched");
    }
}

#[test]
fn a_file_with_other_header_and_tail_bytes_still_loads() {
    let mut file = sample_file();
    file[0] = 0x7f;
    file[2] = 9;
    file[7..11].copy_from_slice(&12i32.to_be_bytes());
    file[51..].copy_from_slice(&[1, 2, 3, 4, 5]);
    let read = from_bytes(&file).unwrap();
    assert_eq!(read["shadowTone"].as_f64(), Some(60.0));
}

#[test]
fn broken_files_and_values_are_errors_not_panics() {
    let mut s = session();
    let mut out_of_range = sample_file();
    out_of_range[3..7].copy_from_slice(&101i32.to_be_bytes());
    let mut nan_clip = sample_file();
    nan_clip[35..39].copy_from_slice(&f32::NAN.to_be_bytes());
    let mut negative_radius = sample_file();
    negative_radius[15..19].copy_from_slice(&(-1i32).to_be_bytes());
    let mut huge_color = sample_file();
    huge_color[47..51].copy_from_slice(&i32::MAX.to_be_bytes());
    let short = sample_file()[..SIZE - 1].to_vec();
    let mut long = sample_file();
    long.push(0);
    let big = vec![0u8; 4096];
    for (case, bytes) in [
        ("empty", Vec::new()),
        ("short", short),
        ("one byte long", long),
        ("4 KiB", big),
        ("Shadows Amount 101", out_of_range),
        ("NaN Black Clip", nan_clip),
        ("Radius -1", negative_radius),
        ("Color i32::MAX", huge_color),
    ] {
        assert!(from_bytes(&bytes).is_err(), "{case}");
        assert!(s.execute(LOAD, json!({"data": b64(&bytes)})).is_err(), "{case} through the command");
    }
    for bad in [json!({"shadowAmount": 101}), json!({"blackClip": -1}), json!({"color": "x"}), json!({"path": 3})] {
        assert!(s.execute(SAVE, bad.clone()).is_err(), "{bad}");
    }
    assert!(s.execute(LOAD, json!({})).is_err(), "neither path nor data");
}
