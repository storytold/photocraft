//! A clipping path with a name outside ASCII (#29188). All documents are generated here.

use crate::{ExportOptions, document_to_psd, export, import};
use craft_psd::PsdFile;
use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{ClippingPath, Document, NamedPath, Path, Size, Subpath};

const CLIPPING: u16 = 2999;

fn document(name: &str) -> Document {
    let mut doc = Document::with_background("Clip", Size::new(32, 32), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let path = Path::new(vec![Subpath::polyline(&[(2.0, 3.0), (20.0, 18.0), (24.0, 4.0)])]);
    doc.paths = vec![NamedPath { name: name.into(), path, ..Default::default() }];
    doc.clipping_path = Some(ClippingPath { name: name.into(), flatness: 2.0 });
    doc
}

fn resource(bytes: &[u8]) -> Option<Vec<u8>> {
    PsdFile::from_bytes(bytes).unwrap().resources.iter().find(|r| r.id == CLIPPING).map(|r| r.data.clone())
}

/// A saved file, with both short names holding `short` as a code page writer stores them.
fn with_short_name(doc: &Document, short: &[u8]) -> Vec<u8> {
    let mut file = document_to_psd(doc).unwrap();
    for r in &mut file.resources {
        if r.id == 2000 {
            r.name = short.to_vec();
        } else if r.id == CLIPPING {
            r.data = [&[short.len() as u8][..], short, &[0, 2, 0, 0, 0, 1]].concat();
        }
    }
    file.to_bytes().unwrap()
}

#[test]
fn non_ascii_clipping_path_keeps_its_name_and_bytes() {
    let cases: [(&str, &[u8]); 2] = [("Pf\u{e4}d", b"Pf\xe4d"), ("Pf\u{e4}d \u{65e5}\u{672c}", b"Pf\xe4d ??")];
    for (name, short) in cases {
        let ours = export(&document(name), "a.psd", &ExportOptions::default()).unwrap().bytes;
        for bytes in [ours, with_short_name(&document(name), short)] {
            let stored = resource(&bytes);
            let mut doc = import("a.psd", &bytes).unwrap().document;
            // Twice: the second file's path has a `?` short name beside the kept bytes.
            for _ in 0..2 {
                let clipping = doc.clipping_path.clone().unwrap();
                assert_eq!((clipping.name.as_str(), clipping.flatness), (name, 2.0));
                let saved = export(&doc, "b.psd", &ExportOptions::default()).unwrap().bytes;
                assert_eq!(resource(&saved), stored);
                doc = import("b.psd", &saved).unwrap().document;
            }
        }
    }
}

#[test]
fn renaming_or_clearing_the_clipping_path_replaces_the_resource() {
    let mut doc = import("a.psd", &with_short_name(&document("Pf\u{e4}d"), b"Pf\xe4d")).unwrap().document;
    // The same short name as before, so only the full name tells them apart.
    doc.paths[0].name = "Pf\u{f6}d".into();
    doc.clipping_path.as_mut().unwrap().name = "Pf\u{f6}d".into();
    let saved = export(&doc, "b.psd", &ExportOptions::default()).unwrap().bytes;
    // The clipping name is written in the same MacRoman as the saved path's header.
    assert!(resource(&saved).unwrap().starts_with(b"\x04Pf\x9ad"));
    assert_eq!(import("b.psd", &saved).unwrap().document.clipping_path.unwrap().name, "Pf\u{f6}d");

    doc.clipping_path = None;
    let saved = export(&doc, "c.psd", &ExportOptions::default()).unwrap().bytes;
    assert_eq!(resource(&saved), None);
}

#[test]
fn stored_byte_tells_two_similar_names_apart() {
    let mut doc = document("Pf\u{e4}d");
    doc.paths.push(NamedPath { name: "Pf\u{f6}d".into(), ..doc.paths[0].clone() });
    let bytes = with_short_name(&doc, b"Pf\xe4d");
    let opened = import("a.psd", &bytes).unwrap().document;
    assert_eq!(opened.clipping_path.as_ref().unwrap().name, "Pf\u{e4}d");
    let saved = export(&opened, "b.psd", &ExportOptions::default()).unwrap().bytes;
    assert_eq!(resource(&saved), resource(&bytes));
    assert_eq!(import("b.psd", &saved).unwrap().document.clipping_path.unwrap().name, "Pf\u{e4}d");
}

#[test]
fn two_byte_short_name_is_not_taken_for_another_path() {
    // `8a` is "\u{e4}" in the Mac's code page: no other name can be meant, so it is found.
    let opened = import("a.psd", &with_short_name(&document("Pf\u{e4}d"), b"Pf\x8ad")).unwrap().document;
    assert_eq!(opened.clipping_path.unwrap().name, "Pf\u{e4}d");

    // Shift-JIS `93 fa` is one character, but two bytes: as many as "ab\u{e7}\u{e9}" has left.
    let mut doc = document("ab\u{65e5}");
    doc.paths.push(NamedPath { name: "ab\u{e7}\u{e9}".into(), ..doc.paths[0].clone() });
    let bytes = with_short_name(&doc, b"ab\x93\xfa");
    let opened = import("a.psd", &bytes).unwrap().document;
    assert_ne!(opened.clipping_path.as_ref().unwrap().name, "ab\u{e7}\u{e9}");
    let saved = export(&opened, "b.psd", &ExportOptions::default()).unwrap().bytes;
    assert_eq!(resource(&saved), resource(&bytes));
    assert_ne!(import("b.psd", &saved).unwrap().document.clipping_path.unwrap().name, "ab\u{e7}\u{e9}");
}

#[test]
fn flatness_edit_keeps_the_other_bytes() {
    let mut doc = import("a.psd", &with_short_name(&document("Pf\u{e4}d"), b"Pf\xe4d")).unwrap().document;
    doc.clipping_path.as_mut().unwrap().flatness = 5.0;
    let saved = export(&doc, "b.psd", &ExportOptions::default()).unwrap().bytes;
    assert_eq!(resource(&saved).unwrap(), b"\x04Pf\xe4d\x00\x05\x00\x00\x00\x01");
}
