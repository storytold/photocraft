//! #13935: `file.import.variableDataSets` takes an `encoding`, so Latin-1, Mac OS Roman and
//! UTF-16 files import with their accented letters, and a file the chosen encoding can't read is
//! refused with the document's data sets left as they were.

use super::*;
use photocraft_doc::{Layer, TextLayer};

const IMPORT: &str = "file.import.variableDataSets";
/// The measured value: `Müller ß é`.
const VALUE: &str = "M\u{fc}ller \u{df} \u{e9}";

/// A document with the text variable `Title`, holding one data set named `Kept`.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    let title = s
        .edit("setup", |doc, _| {
            let title = Layer::new("title", LayerContent::Text(TextLayer { text: "Old".into(), ..Default::default() }));
            let id = title.id;
            doc.layers.push(title);
            Ok(id)
        })
        .unwrap();
    s.execute("image.variables.define", json!({"defs": [{"name": "Title", "layer": title.0, "type": "textReplacement"}]})).unwrap();
    s.execute("image.variables.dataSets", json!({"dataSets": [{"name": "Kept", "values": []}]})).unwrap();
    s
}

/// Writes `bytes` to a file, imports it with `encoding` (none: the default) and returns the
/// command's result.
fn import(s: &mut Session, bytes: &[u8], encoding: Option<&str>) -> Result<Value> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sets.csv");
    std::fs::write(&path, bytes).unwrap();
    let mut params = json!({"path": path});
    if let Some(encoding) = encoding {
        params["encoding"] = json!(encoding);
    }
    s.execute(IMPORT, params)
}

/// The text the first data set gives `Title`.
fn title(s: &Session) -> Option<String> {
    let sets = &s.active().unwrap().doc.variables.data_sets;
    sets.first()?.values.iter().find(|v| v.variable == "Title").and_then(|v| match &v.value {
        VarValue::Text(t) => Some(t.clone()),
        _ => None,
    })
}

fn kept(s: &Session) -> bool {
    let sets = &s.active().unwrap().doc.variables.data_sets;
    sets.len() == 1 && sets[0].name == "Kept"
}

/// `Title\n<value>\n` with the value's letters as single bytes in an 8-bit code page.
fn single_byte(value: &[u8]) -> Vec<u8> {
    [b"Title\n".as_slice(), value, b"\n"].concat()
}

fn utf16le(text: &str, bom: bool) -> Vec<u8> {
    let mut bytes = if bom { vec![0xFF, 0xFE] } else { Vec::new() };
    bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    bytes
}

#[test]
fn a_latin1_file_imports_its_accented_letters_with_auto_and_latin1() {
    let latin1 = single_byte(b"M\xFCller \xDF \xE9");
    for encoding in [None, Some("auto"), Some("latin1")] {
        let mut s = session();
        import(&mut s, &latin1, encoding).unwrap();
        assert_eq!(title(&s).as_deref(), Some(VALUE), "{encoding:?}");
    }
}

#[test]
fn a_mac_roman_file_imports_its_accented_letters() {
    let mut s = session();
    import(&mut s, &single_byte(b"M\x9Fller \xA7 \x8E"), Some("macRoman")).unwrap();
    assert_eq!(title(&s).as_deref(), Some(VALUE));
}

#[test]
fn utf8_with_and_without_a_byte_order_mark_reads_the_same_under_auto_and_utf8() {
    let plain = format!("Title\n{VALUE}\n").into_bytes();
    let marked = [b"\xEF\xBB\xBF".as_slice(), &plain].concat();
    for encoding in [None, Some("utf8")] {
        for bytes in [&plain, &marked] {
            let mut s = session();
            import(&mut s, bytes, encoding).unwrap();
            assert_eq!(title(&s).as_deref(), Some(VALUE), "{encoding:?}");
        }
    }
}

#[test]
fn utf16_little_endian_reads_with_and_without_a_byte_order_mark() {
    for bom in [false, true] {
        let mut s = session();
        import(&mut s, &utf16le(&format!("Title\n{VALUE}\n"), bom), Some("utf16")).unwrap();
        assert_eq!(title(&s).as_deref(), Some(VALUE), "bom {bom}");
    }
}

/// A UTF-16 byte order mark is never valid UTF-8; `auto` must not read the file as Latin 1, which
/// gives a header that names no variable and replaces the data sets with empty ones.
#[test]
fn auto_reads_a_file_with_a_utf16_byte_order_mark_as_utf16() {
    for encoding in [None, Some("auto")] {
        let mut s = session();
        import(&mut s, &utf16le(&format!("Title\n{VALUE}\n"), true), encoding).unwrap();
        assert_eq!(title(&s).as_deref(), Some(VALUE), "{encoding:?}");
    }
}

#[test]
fn text_the_chosen_encoding_cannot_read_is_refused_and_keeps_the_data_sets() {
    let mut odd = utf16le("Title\nx\n", true);
    odd.push(b'y');
    let mut lone_surrogate = utf16le("Title\n", false);
    lone_surrogate.extend(0xD800u16.to_le_bytes());
    let cases: [(&[u8], &str); 3] = [(b"Title\nM\xFCller\n", "utf8"), (&odd, "utf16"), (&lone_surrogate, "utf16")];
    for (bytes, encoding) in cases {
        let mut s = session();
        assert!(import(&mut s, bytes, Some(encoding)).is_err(), "{encoding}");
        assert!(kept(&s), "{encoding}");
    }
}

#[test]
fn cjk_unknown_and_non_string_encodings_are_errors_that_keep_the_data_sets() {
    for encoding in [json!("cjk"), json!("ebcdic"), json!(7), json!(null)] {
        let mut s = session();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sets.csv");
        std::fs::write(&path, "Title\nplain\n").unwrap();
        assert!(s.execute(IMPORT, json!({"path": path, "encoding": encoding})).is_err(), "{encoding}");
        assert!(kept(&s), "{encoding}");
    }
}
