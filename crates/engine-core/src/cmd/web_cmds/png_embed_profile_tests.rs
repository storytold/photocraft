//! #26488: Save for Web's PNG-8 embeds the document's profile (sRGB for an untagged document) only with Embed Color
//! Profile on, with the same pixels and palette either way; a CMYK document writes no profile in any format.

use serde_json::json;

use crate::Session;

fn tmp(name: &str) -> String {
    let d = std::env::temp_dir().join(format!("photocraft-png-profile-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.to_string_lossy().into_owned()
}

/// A red document with a blue square, so the palette has more than one entry.
fn document(mode: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 12, "mode": mode, "background": "#c81e1e"})).unwrap();
    s.execute("select.rect", json!({"x": 4, "y": 2, "width": 8, "height": 8})).unwrap();
    s.execute("edit.fill", json!({"color": "#1e64c8"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s
}

/// The PNG's chunks, in order: type and data.
fn chunks(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    assert_eq!(bytes.get(..8), Some(b"\x89PNG\r\n\x1a\n".as_slice()), "a PNG");
    let mut out = Vec::new();
    let mut at = 8;
    while let Some(head) = bytes.get(at..at + 8) {
        let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let data = bytes.get(at + 8..at + 8 + len).unwrap_or(&[]).to_vec();
        out.push((String::from_utf8_lossy(&head[4..8]).into_owned(), data));
        at += 12 + len;
    }
    out
}

fn chunk(bytes: &[u8], kind: &str) -> Option<Vec<u8>> {
    chunks(bytes).into_iter().find(|(k, _)| k == kind).map(|(_, data)| data)
}

fn pixels(bytes: &[u8]) -> Vec<u8> {
    let img = photocraft_codecs::decode(bytes).unwrap();
    img.convert(photocraft_codecs::ChannelLayout::Rgba, photocraft_codecs::SampleType::U8).data().to_vec()
}

/// Saves the active document with `params` plus `path`, and returns the file.
fn save(s: &mut Session, dir: &str, name: &str, mut params: serde_json::Value) -> Vec<u8> {
    let path = format!("{dir}/{name}");
    params["path"] = json!(path);
    s.execute("file.export.saveForWebLegacy", params).unwrap();
    std::fs::read(&path).unwrap()
}

#[test]
fn save_for_web_png8_embeds_srgb_for_an_untagged_document_only_when_asked() {
    let dir = tmp("untagged");
    let mut s = document("rgb");
    assert!(s.active().unwrap().doc.icc_profile.is_none(), "the document is untagged");
    let on = save(&mut s, &dir, "on.png", json!({"format": "png8", "colors": 16, "embedIcc": true}));
    let off = save(&mut s, &dir, "off.png", json!({"format": "png8", "colors": 16, "embedIcc": false}));
    assert!(chunk(&on, "PLTE").is_some(), "a palette PNG");
    assert!(chunk(&on, "iCCP").is_some(), "Embed Color Profile on writes a profile");
    let srgb = craft_cms::Builtin::Srgb.profile().to_bytes().to_vec();
    assert_eq!(photocraft_codecs::decode(&on).unwrap().icc, Some(srgb), "an untagged document is written as sRGB");
    assert!(chunk(&off, "iCCP").is_none(), "Embed Color Profile off writes none");
    assert_eq!(chunk(&on, "PLTE"), chunk(&off, "PLTE"), "the palette is the same either way");
    assert_eq!(pixels(&on), pixels(&off), "the pixels are the same either way");
}

#[test]
fn save_for_web_png8_embeds_a_tagged_documents_own_profile() {
    let dir = tmp("tagged");
    let mut s = document("rgb");
    s.execute("edit.assignProfile", json!({"profile": "adobe-rgb-compat"})).unwrap();
    let own = s.active().unwrap().doc.icc_profile.as_deref().map(|v| v.to_vec());
    assert!(own.is_some(), "the document has a profile");
    let on = save(&mut s, &dir, "on.png", json!({"format": "png8", "colors": 16, "embedIcc": true, "convertToSrgb": false}));
    assert_eq!(photocraft_codecs::decode(&on).unwrap().icc, own, "the PNG-8 carries the document's profile");
}

#[test]
fn save_for_web_writes_no_profile_for_a_cmyk_document() {
    let dir = tmp("cmyk");
    let mut s = document("cmyk");
    for (format, name) in [("png8", "cmyk.png"), ("png24", "cmyk24.png"), ("jpeg", "cmyk.jpg")] {
        let bytes = save(&mut s, &dir, name, json!({"format": format, "embedIcc": true}));
        assert!(photocraft_codecs::decode(&bytes).unwrap().icc.is_none(), "{format}: a CMYK document writes no profile");
    }
}
