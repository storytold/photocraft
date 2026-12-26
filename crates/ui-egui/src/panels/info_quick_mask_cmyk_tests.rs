//! #28223: in Quick Mask on an RGB 32-bit document the Info panel's CMYK cell shows C, M, Y 0 % and
//! K = 100 x (1 - mask) %. The cases not measured (8- and 16-bit, other colour modes, a mask value outside 0..=1)
//! and the readout out of Quick Mask keep their values. Values are compared as numbers, so the tests do not
//! depend on the locale's decimal separator.

use serde_json::json;

use super::readings;
use crate::PhotocraftApp;

fn app(depth: u32, mode: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 32, "background": "#c81e1e", "mode": mode, "depth": depth})).unwrap();
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert!(app.session.active().unwrap().doc.quick_mask.is_some());
    app
}

fn set_mask(app: &mut PhotocraftApp, value: f32) {
    app.session
        .edit("paint quick mask", |doc, _| {
            doc.quick_mask.as_mut().expect("Quick Mask").surface.fill_rect(photocraft_geom::Rect::new(8, 8, 24, 24), &[value]);
            Ok(())
        })
        .unwrap();
}

/// The CMYK cell with the pointer over the painted patch.
fn cmyk(app: &mut PhotocraftApp) -> [u8; 4] {
    app.hover_doc = Some([16.5, 16.5]);
    readings(app, &[]).color.unwrap().cmyk
}

#[test]
fn rgb32_quick_mask_cmyk_is_k_from_the_mask() {
    for (mask, k) in [(0.317647, 68), (0.590, 41), (0.300, 70), (0.5, 50), (0.0, 100), (1.0, 0)] {
        let mut app = app(32, "rgb");
        set_mask(&mut app, mask);
        assert_eq!(cmyk(&mut app), [0, 0, 0, k], "mask {mask}");
    }
}

#[test]
fn the_cell_follows_the_mask_not_the_image_under_it() {
    // The red image under the mask would read C 0, M ~90, Y ~90 or so; the cell ignores it.
    let mut app = app(32, "rgb");
    set_mask(&mut app, 0.25);
    assert_eq!(cmyk(&mut app), [0, 0, 0, 75]);
    // Outside the painted patch the mask is white (1): K 0, whatever the image shows.
    app.hover_doc = Some([2.5, 2.5]);
    assert_eq!(readings(&mut app, &[]).color.unwrap().cmyk, [0, 0, 0, 0]);
}

/// The cell of the same document with Quick Mask left again: the image's own inks, which is also what the
/// not measured cases show in Quick Mask today.
fn image_cmyk(depth: u32, mode: &str) -> [u8; 4] {
    let mut plain = app(depth, mode);
    plain.run("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    cmyk(&mut plain)
}

#[test]
fn not_measured_cases_keep_the_composite_cmyk() {
    // 8- and 16-bit RGB, other colour modes and a mask value outside 0..=1 keep today's value: the cell of the
    // image under the mask, whatever the mask holds.
    for (depth, mode, mask) in [(8, "rgb", 0.5), (16, "rgb", 0.5), (8, "rgb", 0.2), (32, "rgb", -0.5), (32, "rgb", 1.5), (32, "grayscale", 0.2)] {
        let mut app = app(depth, mode);
        set_mask(&mut app, mask);
        assert_eq!(cmyk(&mut app), image_cmyk(depth, mode), "{mode} {depth}-bit, mask {mask}");
    }
}

#[test]
fn out_of_quick_mask_the_cell_is_the_images_as_today() {
    // The reference: the same document, never in Quick Mask.
    let mut plain = app(32, "rgb");
    plain.run("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    let image = cmyk(&mut plain);
    assert_ne!(image, [0, 0, 0, 0], "the red image has inks");

    let mut app = app(32, "rgb");
    set_mask(&mut app, 0.25);
    app.run("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert_eq!(cmyk(&mut app), image);
}
