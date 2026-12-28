//! #28734: the camera filter of RAW Develop's filmstrip shows a maker's name once.

use std::sync::Arc;

use photocraft_algo::exif::{CameraInfo, build};

use super::{camera_name, film_item};

#[test]
fn a_model_that_starts_with_its_maker_shows_the_maker_once() {
    for (make, model) in [
        ("Canon", "Canon EOS 5D Mark II"),
        ("CANON", "Canon EOS 5D Mark II"),
        ("NIKON CORPORATION", "NIKON D850"),
        ("EASTMAN KODAK COMPANY", "KODAK EASYSHARE Z980"),
        ("Acme", "ACME-One"),
        ("Ätna", "ÄTNA 1"),
        ("Acme", "Acme"),
    ] {
        assert_eq!(camera_name(Some(make), Some(model)), model, "{make} + {model}");
    }
}

#[test]
fn a_model_without_its_maker_keeps_both() {
    // "Eastman" is left out only before Kodak. The last ones only share letters with the maker: another word,
    // a longer maker, and a character whose lower case is longer than itself.
    for (make, model) in [("Acme", "One"), ("EASTMAN ACME", "ACME One"), ("Leica", "LeicaFoo"), ("Acme", "Ac"), ("İ", "i1")] {
        assert_eq!(camera_name(Some(make), Some(model)), format!("{make} {model}"));
    }
    assert_eq!(camera_name(Some("Acme"), None), "Acme");
    assert_eq!(camera_name(None, Some("One")), "One");
    assert_eq!(camera_name(None, None), "");
}

#[test]
fn photos_of_one_camera_share_one_filter_entry() {
    let (mut app, dng) = super::super::tests::raw_app();
    for (name, make) in [("one.dng", "Canon"), ("two.dng", "CANON")] {
        app.open_bytes(name, &dng).unwrap();
        let exif = build(&CameraInfo { make: Some(make.into()), model: Some("Canon EOS 5D Mark II".into()), ..Default::default() });
        let developed = app.raw_shelf.last_mut().unwrap().raw.developed.as_mut().unwrap();
        Arc::make_mut(developed).metadata.exif = Some(Arc::new(exif));
    }
    assert_eq!(crate::camera_raw_ui::reviewed_exif(&app).count(), 2, "Preferences offers the cameras of the raws under review");
    // The filter compares these names, so equal names are one entry.
    let cameras: Vec<_> = app.raw_shelf.iter().map(|held| film_item(&app, &held.raw).meta.camera).collect();
    assert_eq!(cameras, vec![Some("Canon EOS 5D Mark II".to_string()); 2]);
}
