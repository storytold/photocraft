//! #26491: Save for Web's Metadata list has All Except Camera Info between Copyright and Contact Info and All, as
//! the reference application does. Picking it runs the export with `"metadata": "allExceptCameraInfo"` (all the
//! XMP, none of the photo's EXIF), and a remembered `allExceptCameraInfo` opens the dialog with it selected. The
//! list's entries and their order are the shared dialog's (tested in craft-libs); these tests cover the app's
//! mapping between the dialog's choice and the engine's name.

use std::sync::Arc;

use craft::ui::patterns::form_dialogs::{HostedSaveForWeb, SAVE_PATH_KEY, SaveForWebOptions, WebFormat, WebMetadata};

use super::tests::{app, pass, set_option};
use super::*;

/// The bodies of the JPEG's APP1 segments (EXIF and XMP), up to the image data.
fn app1_segments(bytes: &[u8]) -> Vec<&[u8]> {
    let mut segments = Vec::new();
    let mut i = 2;
    while i + 4 <= bytes.len() && bytes[i] == 0xFF && bytes[i + 1] != 0xDA {
        let len = usize::from(u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]));
        let Some(body) = bytes.get(i + 4..i + 2 + len) else { break };
        if bytes[i + 1] == 0xE1 {
            segments.push(body);
        }
        i += 2 + len;
    }
    segments
}

/// A little-endian EXIF block with one IFD0 entry: the camera make "Cam".
fn camera_exif() -> Vec<u8> {
    let mut v = b"II*\0".to_vec();
    v.extend_from_slice(&8u32.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&0x010Fu16.to_le_bytes());
    v.extend_from_slice(&2u16.to_le_bytes());
    v.extend_from_slice(&4u32.to_le_bytes());
    v.extend_from_slice(b"Cam\0");
    v.extend_from_slice(&0u32.to_le_bytes());
    v
}

/// Exports the document as a JPEG through the dialog with `metadata` picked. Returns the file's bytes and the
/// params the export ran with.
fn export_jpeg(app: &mut PhotocraftApp, dir: &std::path::Path, metadata: WebMetadata) -> (Vec<u8>, Value) {
    let id = open_web(app).expect("an open document");
    set_option(app, id, "format", json!(WebFormat::Jpeg));
    set_option(app, id, "metadata", json!(metadata));
    let target = dir.join(format!("{}.jpg", serde_json::to_value(metadata).unwrap().as_str().unwrap()));
    app.framework.dialogs.get_mut_by_id::<HostedSaveForWeb>(id).expect("Save for Web is open").answer_path(SAVE_PATH_KEY, target.clone());
    pass(app);
    let ctx = app.ctx().clone();
    if app.framework.dialogs.get_by_id::<HostedSaveForWeb>(id).is_some() {
        crate::dialogs::confirm(app, &ctx, id).expect("OK needs the path answered");
    }
    take(app, &ctx);
    let (command, params) = app.session.journal.last().cloned().expect("the export ran");
    assert_eq!(command, WEB_COMMAND);
    (std::fs::read(&target).expect("the JPEG was written"), params)
}

#[test]
fn picking_all_except_camera_info_exports_the_xmp_without_the_camera_exif() {
    let dir = std::env::temp_dir().join(format!("pc-webui-metadata-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut app = app();
    // A new document carries starting XMP; give it the photo's EXIF too.
    app.session
        .edit("exif", |doc, _| {
            doc.metadata.exif = Some(Arc::new(camera_exif()));
            Ok(())
        })
        .unwrap();
    let is_exif = |body: &&[u8]| body.starts_with(b"Exif\0\0");
    let is_xmp = |body: &&[u8]| body.windows(9).any(|w| w == b"x:xmpmeta");

    let (all, params) = export_jpeg(&mut app, &dir, WebMetadata::All);
    assert_eq!(params["metadata"], "all", "{params}");
    assert!(app1_segments(&all).iter().any(is_exif), "All writes the camera EXIF, so leaving it out below is a choice");

    let (bytes, params) = export_jpeg(&mut app, &dir, WebMetadata::AllExceptCameraInfo);
    assert_eq!(params["metadata"], "allExceptCameraInfo", "{params}");
    let segments = app1_segments(&bytes);
    assert!(!segments.iter().any(is_exif), "no camera EXIF");
    assert!(segments.iter().any(is_xmp), "the XMP is kept");

    // The next dialog opens with the choice the export remembered.
    let id = open_web(&mut app).expect("an open document");
    let shown = app.framework.dialogs.get_by_id::<HostedSaveForWeb>(id).expect("Save for Web is open").current().metadata;
    assert_eq!(shown, WebMetadata::AllExceptCameraInfo);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_remembered_all_except_camera_info_opens_selected() {
    for (remembered, expected) in [("allExceptCameraInfo", WebMetadata::AllExceptCameraInfo), ("all", WebMetadata::All)] {
        let mut app = app();
        app.session.prefs.edit(|p| {
            p.dialogs.insert(WEB_COMMAND.into(), json!({"metadata": remembered}));
        });
        let id = open_web(&mut app).expect("an open document");
        let shown = app.framework.dialogs.get_by_id::<HostedSaveForWeb>(id).expect("Save for Web is open").current().metadata;
        assert_eq!(shown, expected, "{remembered}");
    }
}

/// Every Metadata choice reaches the engine under its own name and comes back as the same choice.
#[test]
fn each_metadata_choice_round_trips_through_the_engine_params() {
    let choices = [WebMetadata::None, WebMetadata::Copyright, WebMetadata::CopyrightAndContact, WebMetadata::AllExceptCameraInfo, WebMetadata::All];
    let mut names = Vec::new();
    for metadata in choices {
        let mut o = SaveForWebOptions::default();
        o.metadata = metadata;
        let params = web_params(&o, false).unwrap();
        assert_eq!(options_of(&params).metadata, metadata, "{params}");
        names.push(params["metadata"].clone());
    }
    names.sort_by_key(ToString::to_string);
    names.dedup();
    assert_eq!(names.len(), choices.len(), "each choice has its own engine name: {names:?}");
}
