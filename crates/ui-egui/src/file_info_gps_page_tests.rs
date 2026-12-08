//! #13834: File Info's GPS Data page lists the location rows of the document, read-only.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::file_info_categories_tests::{call, camera_value, dialog, harness, open};

const PACKET: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:exif="http://ns.adobe.com/exif/1.0/" exif:GPSLatitude="45,26.052N" exif:GPSLongitude="12,20.328E" exif:GPSAltitude="25/2" exif:GPSAltitudeRef="0" exif:GPSMapDatum="WGS-84"/></rdf:RDF></x:xmpmeta>"#;

const ROWS: [&str; 13] = [
    "Position",
    "Altitude",
    "Image Direction",
    "Destination",
    "Bearing",
    "Distance",
    "Time Stamp (GMT)",
    "Receiver Movement",
    "Processing Method",
    "Map Datum",
    "Area Information",
    "Differential correction",
    "Tag version",
];

#[test]
fn the_gps_page_lists_every_row_in_order_and_shows_the_values_the_document_has() {
    let mut h = harness(vec2(1200.0, 900.0), false);
    h.state_mut()
        .session
        .edit("GPS fixture", |doc, _| {
            doc.metadata.xmp = Some(PACKET.into());
            Ok(())
        })
        .unwrap();
    open(&mut h);
    h.get_by_role_and_label(Role::ListItem, "GPS Data").click();
    h.run_steps(5);
    assert_eq!(dialog(&mut h)["fields"]["category"], "gpsData");
    // A row's label and its value field both carry the label: its top is the highest of them.
    let tops: Vec<f32> = ROWS.iter().map(|label| h.query_all_by_label(label).map(|node| node.rect().top()).fold(f32::MAX, f32::min)).collect();
    assert!(tops.iter().all(|top| *top < f32::MAX), "every row is on the page: {tops:?}");
    assert!(tops.windows(2).all(|pair| pair[0] < pair[1]), "the rows follow one another down the page: {tops:?}");
    for heading in ["Camera Location", "Subject Location"] {
        assert!(h.query_all_by_label(heading).next().is_some(), "{heading}");
    }
    assert_eq!(camera_value(&h, "Altitude"), "12.5 m");
    assert_eq!(camera_value(&h, "Map Datum"), "WGS-84");
    assert!(camera_value(&h, "Position").starts_with("45°"));
    let fields = dialog(&mut h)["fields"].clone();
    assert_eq!(fields["gps"]["altitude"], "12.5 m");
}

#[test]
fn the_gps_rows_cannot_be_edited_and_cancel_leaves_the_document_alone() {
    let mut h = harness(vec2(1200.0, 900.0), false);
    let before = h.state().session.active().unwrap().doc.clone();
    open(&mut h);
    for field in ["gps", "gps/position"] {
        let rejected = call(&mut h, "ui.dialog.set", json!({"dialog": "top", "field": field, "value": "elsewhere"}));
        assert_eq!(rejected["ok"], false, "{field}: {rejected}");
    }
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(3);
    assert!(std::sync::Arc::ptr_eq(&before, &h.state().session.active().unwrap().doc));
}
