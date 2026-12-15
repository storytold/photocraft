use super::*;
use photocraft_doc::{Color, ColorMode, Document, SampleType};
use photocraft_geom::Size;
use std::sync::Arc;

const FOREIGN: &str = r#"<?xpacket begin=""?><x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:foreign="urn:foreign:settings" xmlns:pcprint="urn:foreign:impostor"><!-- preserve exactly --><foreign:Data>  original &amp; opaque  </foreign:Data><pcprint:SettingsV1>not PhotoCraft data</pcprint:SettingsV1></rdf:Description></rdf:RDF></x:xmpmeta><?xpacket end="w"?>"#;
const FOREIGN_DATA: &str = "<foreign:Data>  original &amp; opaque  </foreign:Data>";
const IMPOSTOR: &str = "<pcprint:SettingsV1>not PhotoCraft data</pcprint:SettingsV1>";

fn choices() -> PrintSettings {
    PrintSettings { center: false, left: 1.125, top: -0.25, scale: 137.25, corner_crop_marks: true, emulsion_down: true, bleed: 0.01, ..Default::default() }
}

fn packet(record: &str) -> String {
    write_xmp_with(&Metadata::default(), &XmpWrite { toolkit: "PhotoCraft", namespace: Some(NS), properties: &[("SettingsV1", record)] })
}

#[test]
fn owned_property_merges_without_rewriting_foreign_properties_or_prefix_collisions() {
    assert_eq!(read(FOREIGN), None, "an impostor using our prefix is not our namespace");
    let written = write(Some(FOREIGN), Some(choices())).unwrap().unwrap();
    assert_eq!(read(&written), Some(choices()));
    assert!(written.contains(FOREIGN_DATA));
    assert!(written.contains(IMPOSTOR));
    assert!(written.contains("<!-- preserve exactly -->"));
    assert!(written.starts_with(r#"<?xpacket begin=""?>"#));
    assert!(written.ends_with(r#"<?xpacket end="w"?>"#));
    assert_eq!(write(Some(&written), Some(choices())).unwrap().unwrap(), written, "repeated saves do not accumulate settings");
}

#[test]
fn reset_and_explicit_removal_cannot_revive_previously_saved_print_settings() {
    let old = write(Some(FOREIGN), Some(choices())).unwrap().unwrap().into_owned();
    let reset = write(Some(&old), Some(PrintSettings::default())).unwrap().unwrap();
    assert_eq!(read(&reset), Some(PrintSettings::default()));
    assert!(reset.contains(FOREIGN_DATA));
    let removed = write(Some(&reset), None).unwrap().unwrap();
    assert_eq!(read(&removed), None);
    assert!(removed.contains(FOREIGN_DATA));
    assert!(removed.contains(IMPOSTOR));
}

#[test]
fn unsupported_versions_invalid_values_and_hostile_payloads_remain_opaque() {
    for record in [
        r#"{"version":2,"settings":{"scale":75}}"#.to_string(),
        r#"{"version":1,"settings":{"scale":-1}}"#.to_string(),
        r#"{"version":1,"settings":{"scale":1e400}}"#.to_string(),
        "not JSON".to_string(),
        "x".repeat(MAX_SETTINGS_BYTES + 1),
    ] {
        let source = packet(&record);
        assert_eq!(read(&source), None);
        let retained = write(Some(&source), None).unwrap().unwrap();
        assert!(matches!(retained, Cow::Borrowed(_)), "unrecognized settings are retained without rebuilding their packet");
        assert_eq!(retained, source);
    }
}

#[test]
fn absent_settings_leave_original_and_malformed_metadata_untouched() {
    for original in [FOREIGN, "not XML", ""] {
        let retained = write(Some(original), None).unwrap().unwrap();
        assert!(matches!(retained, Cow::Borrowed(_)));
        assert_eq!(retained, original);
    }
    assert!(write(None, None).unwrap().is_none());
}

#[test]
fn unsafe_xmp_merge_and_invalid_model_are_refused_instead_of_discarding_metadata() {
    assert!(write(Some("<broken"), Some(choices())).is_err());
    assert!(write(Some(FOREIGN), Some(PrintSettings { scale: f64::NAN, ..choices() })).is_err());
    let huge = " ".repeat(craft_crs::MAX_XMP_BYTES + 1);
    assert_eq!(read(&huge), None);
    assert!(write(Some(&huge), Some(choices())).is_err());
}

#[test]
fn psd_roundtrip_keeps_print_choices_foreign_xmp_and_unknown_resources_at_every_depth() {
    for depth in SampleType::ALL {
        let mut doc = Document::with_background("Print metadata", Size::new(6, 4), ColorMode::Rgb, depth, Color::rgb(0.25, 0.5, 0.75));
        doc.print_settings = Some(choices());
        doc.metadata.xmp = Some(FOREIGN.into());
        doc.metadata.psd_resources.push((4000, "Foreign payload".into(), Arc::new(vec![0, 255, 17, 128, 0])));
        let before = doc.clone();
        let file = crate::document_to_psd(&doc).unwrap();
        let bytes = file.to_bytes().unwrap();
        let file = craft_psd::PsdFile::from_bytes(&bytes).unwrap();
        let (restored, _) = crate::psd_to_document(&file);
        assert_eq!(doc, before, "export cannot change the live document");
        assert_eq!(restored.print_settings, Some(choices()));
        let xmp = restored.metadata.xmp.as_deref().unwrap();
        assert!(xmp.contains(FOREIGN_DATA));
        assert!(xmp.contains(IMPOSTOR));
        assert_eq!(restored.metadata.psd_resources.iter().find(|(id, _, _)| *id == 4000), doc.metadata.psd_resources.first());
        let again = crate::document_to_psd(&restored).unwrap();
        let (again, _) = crate::psd_to_document(&craft_psd::PsdFile::from_bytes(&again.to_bytes().unwrap()).unwrap());
        assert_eq!(again.print_settings, Some(choices()));
        assert!(again.metadata.xmp.as_deref().unwrap().contains(FOREIGN_DATA));
    }
}

#[test]
fn old_psd_without_owned_settings_uses_defaults_and_preserves_its_unknown_xmp() {
    let mut doc = Document::with_background("Old PSD", Size::new(2, 2), ColorMode::Rgb, SampleType::U8, Color::rgb(1.0, 1.0, 1.0));
    doc.metadata.xmp = Some(FOREIGN.into());
    let (restored, _) = crate::psd_to_document(&crate::document_to_psd(&doc).unwrap());
    assert_eq!(restored.print_settings, None);
    assert_eq!(restored.print_settings.unwrap_or_default(), PrintSettings::default());
    assert!(restored.metadata.xmp.as_deref().unwrap().contains(IMPOSTOR));
}
