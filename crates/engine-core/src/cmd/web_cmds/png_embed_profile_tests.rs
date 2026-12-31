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

/// A red document with a blue square on its own layer, so the palette has more than one entry.
fn document(mode: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 12, "mode": mode, "background": "#c81e1e"})).unwrap();
    s.edit("paint", |doc, active| {
        let fmt = doc.pixel_format();
        let mut layer = photocraft_doc::Layer::raster("Square", fmt);
        layer
            .surface_mut()
            .unwrap()
            .fill_rect(photocraft_geom::Rect::new(4, 2, 12, 10), &photocraft_raster::from_rgba(&fmt, [30.0 / 255.0, 100.0 / 255.0, 200.0 / 255.0, 1.0]));
        *active = Some(doc.insert_above(None, layer));
        Ok(())
    })
    .unwrap();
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

/// What the dialog's preview encodes for `params` of the active document: the document's web copy, the profile the
/// export would write into it, and the preview encode with that profile.
fn preview(s: &Session, params: serde_json::Value) -> super::Optimized {
    let st = super::WebSettings::from_params(&params, "preview").unwrap();
    let doc = &s.active().unwrap().doc;
    let working = crate::web_cmds::web_working_profile(s, doc, &st).unwrap();
    let mut source = (**doc).clone();
    if let Some(profile) = working {
        source.icc_profile = Some(profile);
    }
    let (wdoc, _, _) = super::web_document(&source, &json!({}), &st).unwrap();
    let icc = crate::web_cmds::web_file_profile(&source, &wdoc, &st);
    let buf = photocraft_compose::flatten(&wdoc);
    super::optimize(&buf.px, wdoc.size.width as usize, wdoc.bounds(), &st, icc.as_deref().map(|v| v.as_slice()), None, None, 72.0, true).unwrap()
}

#[test]
fn the_preview_counts_the_embedded_profile_once_for_png8_and_png24() {
    let dir = tmp("preview");
    let mut s = document("rgb");
    for format in ["png8", "png24"] {
        let on = json!({"format": format, "colors": 16, "embedIcc": true});
        let off = json!({"format": format, "colors": 16, "embedIcc": false});
        let (shown_on, shown_off) = (preview(&s, on.clone()), preview(&s, off.clone()));
        assert_eq!(shown_off.profile_bytes, 0, "{format}: no profile, no overhead");
        assert!(shown_on.profile_bytes > 0, "{format}: an untagged document previews its sRGB profile");
        assert!(shown_on.bytes.len() > shown_off.bytes.len(), "{format}: toggling the box changes the estimate");
        let file_on = save(&mut s, &dir, &format!("on-{format}.png"), on);
        let file_off = save(&mut s, &dir, &format!("off-{format}.png"), off);
        // The preview carries no XMP or resolution, so only the profile's share is compared with the files.
        let actual = file_on.len() - file_off.len();
        assert_eq!(shown_on.bytes.len() - shown_off.bytes.len(), actual, "{format}: toggling the box changes the estimate by the file's difference");
        assert_eq!(shown_on.profile_bytes, actual, "{format}: the overhead is that difference");
    }
}

#[test]
fn the_preview_of_a_cmyk_document_has_no_profile() {
    let s = document("cmyk");
    let shown = preview(&s, json!({"format": "png24", "embedIcc": true}));
    assert_eq!(shown.profile_bytes, 0);
}
