//! Per-document Print settings are optional in old native files (#14152).

use photocraft_doc::{ColorMode, Document, PrintSettings, SampleType};
use photocraft_format::{SaveOptions, load_from_bytes, save_to_bytes};
use photocraft_geom::Size;

#[test]
fn document_print_settings_native_roundtrip_at_all_depths() {
    for depth in SampleType::ALL {
        let mut doc = Document::new("Print settings", Size::new(6, 4), ColorMode::Rgb, depth);
        let settings = PrintSettings {
            center: false,
            top: -0.25,
            left: 1.125,
            scale: 137.25,
            scale_to_fit: true,
            corner_crop_marks: true,
            center_crop_marks: true,
            registration_marks: true,
            description: true,
            labels: true,
            emulsion_down: true,
            bleed: 0.03125,
        };
        doc.print_settings = Some(settings);
        let bytes = save_to_bytes(&doc, &SaveOptions::default()).unwrap();
        let restored = load_from_bytes(&bytes).unwrap();
        assert_eq!(restored.print_settings, Some(settings));
        assert_eq!(restored, doc);
        doc.print_settings = Some(PrintSettings::default());
        let reset = load_from_bytes(&save_to_bytes(&doc, &SaveOptions::default()).unwrap()).unwrap();
        assert_eq!(reset.print_settings, Some(PrintSettings::default()), "reset cannot revive an earlier saved value");
    }
}

#[test]
fn old_native_manifest_without_print_settings_uses_document_defaults() {
    let doc = Document::new("Old Print defaults", Size::new(6, 4), ColorMode::Rgb, SampleType::U8);
    let bytes = save_to_bytes(&doc, &SaveOptions::default()).unwrap();
    let zip = photocraft_format::zip::ZipReader::new(&bytes).unwrap();
    let manifest: serde_json::Value = serde_json::from_slice(&zip.read(zip.find("manifest.json").unwrap(), 1 << 20).unwrap()).unwrap();
    assert!(manifest["document"].get("print_settings").is_none(), "the old-file fixture actually omits the new optional field");
    let restored = load_from_bytes(&bytes).unwrap();
    assert_eq!(restored.print_settings, None);
    assert_eq!(restored.print_settings.unwrap_or_default(), PrintSettings::default());
}
