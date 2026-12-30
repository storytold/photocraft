//! #10142: type whose family is installed without the face the file stored (an imported
//! "FaceGapProbe-Black" run where only Face Gap Probe Regular is installed) is drawn in another
//! face of the family. It is a missing font like an uninstalled family: reported by its family
//! and face, replaceable, and its file pixels are kept instead of being redrawn in that other face.

use photocraft_doc::text::{CharStyle, TextRun};
use photocraft_doc::{Layer, LayerContent, TextLayer};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::json;

use super::tests::renamed_face;
use super::{missing_font_name, style_font_missing};

const FAMILY: &str = "Face Gap Probe";
const REGULAR: &str = "FaceGapProbe-Regular";
const BLACK: &str = "FaceGapProbe-Black";

fn style(ps: Option<&str>, weight: u16) -> CharStyle {
    CharStyle { font_family: FAMILY.into(), postscript_name: ps.map(str::to_string), weight, size_pt: 26.0, ..Default::default() }
}

/// Registers the family with its Regular face only in the shared engine the commands use.
fn install_regular_only() {
    let mut engine = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
    if !engine.has_family(FAMILY) {
        engine.register_font_data(renamed_face(&photocraft_text::fonts::INTER_REGULAR, FAMILY, REGULAR));
    }
    assert!(engine.has_family(FAMILY), "the test face is registered");
}

#[test]
fn an_installed_family_without_the_stored_face_is_missing() {
    let mut fonts = photocraft_text::FontDb::new();
    fonts.register_font_data(renamed_face(&photocraft_text::fonts::INTER_REGULAR, FAMILY, REGULAR));
    assert!(fonts.has_family(FAMILY));

    let black = style(Some(BLACK), 900);
    assert!(style_font_missing(&mut fonts, &black), "only Regular is installed: the Black face is missing");
    assert_eq!(missing_font_name(&mut fonts, &black).as_deref(), Some("Face Gap Probe Black"), "reported by family and face");

    // Each of these is drawn in a face the family has, so none is missing.
    for (case, s) in [
        ("the stored face itself", style(Some(REGULAR), 400)),
        ("another name at an installed weight and slant", style(Some("FaceGapProbe-Book"), 400)),
        ("a weight set without a PostScript name", style(None, 900)),
        ("a PostScript name of another family", style(Some("SomeOtherFamily-Black"), 900)),
    ] {
        assert!(!style_font_missing(&mut fonts, &s), "{case} is not missing");
    }
}

/// The style label is informational (a PDF import labels every heavy weight "Bold"), so it must
/// not name the missing face.
#[test]
fn a_missing_face_is_not_named_by_its_style_label() {
    let mut fonts = photocraft_text::FontDb::new();
    fonts.register_font_data(renamed_face(&photocraft_text::fonts::INTER_REGULAR, FAMILY, REGULAR));
    let labelled = CharStyle { font_style: "Bold".into(), ..style(Some(BLACK), 900) };
    let name = missing_font_name(&mut fonts, &labelled).unwrap();
    assert!(name.contains("Black") && !name.contains("Bold"), "{name}");
}

#[test]
fn a_family_named_with_a_vendor_tag_can_miss_a_face() {
    let family = "Face Gap Probe MT";
    let mut fonts = photocraft_text::FontDb::new();
    fonts.register_font_data(renamed_face(&photocraft_text::fonts::INTER_REGULAR, family, "FaceGapProbeMT"));
    assert!(fonts.has_family(family));
    let run = |ps, weight| CharStyle { font_family: family.into(), ..style(Some(ps), weight) };
    assert!(style_font_missing(&mut fonts, &run("FaceGapProbeMT-Bold", 700)));
    assert!(!style_font_missing(&mut fonts, &run("FaceGapProbeMT", 400)));
    assert!(!style_font_missing(&mut fonts, &run("FaceGapProbe-Bold", 700)), "the name of the family without the tag");
}

#[test]
fn the_type_commands_report_and_replace_a_missing_face() {
    install_regular_only();
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 120})).unwrap();
    let created =
        s.execute("type.create", json!({"x": 20, "y": 70, "text": "Ab", "size": 36, "font": FAMILY, "weight": 900, "postscriptName": BLACK})).unwrap();
    let layer = created["layer"].clone();
    assert!(created["warnings"][0].as_str().is_some_and(|w| w.contains("Face Gap Probe Black")), "{created}");
    assert_eq!(s.execute("type.resolveMissingFonts", json!({})).unwrap()["missing"], json!(["Face Gap Probe Black"]));

    let out = s.execute("type.resolveMissingFonts", json!({"map": {"Face Gap Probe Black": FAMILY}})).unwrap();
    assert_eq!(out["replaced"], 1, "{out}");
    let info = s.execute("type.info", json!({"layer": layer})).unwrap();
    assert_eq!(info["runs"][0]["style"]["postscript_name"], REGULAR, "the replacement is the family's installed face");
    assert!(info["warnings"].is_null(), "{info}");
    assert_eq!(s.execute("type.resolveMissingFonts", json!({})).unwrap()["missing"], json!([]));
}

/// Image Size re-renders type. Imported type in a face that isn't installed keeps the file's
/// pixels (resampled), as type in a missing family does (#8860); in the installed face it is redrawn.
#[test]
fn image_size_keeps_the_file_pixels_of_type_in_a_missing_face() {
    install_regular_only();
    for (ps, weight, kept) in [(BLACK, 900, true), (REGULAR, 400, false)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
        s.edit("type", |doc, active| {
            let text = "Hello!".to_string();
            let runs = vec![TextRun { len: text.len(), style: style(Some(ps), weight) }];
            let mut t = TextLayer { text, font_family: FAMILY.into(), size_pt: 26.0, runs, ..Default::default() };
            t.transform = photocraft_geom::Affine::translate(10.0, 60.0);
            let fmt = doc.pixel_format();
            let mut cache = Surface::new(fmt);
            cache.fill_rect(Rect::new(10, 20, 90, 60), &photocraft_raster::from_rgba(&fmt, [0.4, 0.2, 0.6, 1.0]));
            t.cache = Some(cache);
            t.cache_from_file = Some(true);
            *active = Some(doc.insert_above(None, Layer::new("Hello!", LayerContent::Text(t))));
            Ok(())
        })
        .unwrap();
        s.execute("image.imageSize", json!({"width": 50, "height": 50, "resample": "bilinear"})).unwrap();
        let LayerContent::Text(t) = &s.active().unwrap().doc.layers.last().unwrap().content else { panic!("type layer") };
        assert_eq!(t.cache_from_file == Some(true), kept, "{ps}: the file's pixels are kept only for the missing face");
    }
}

/// #35372: creating type in an installed Regular-only family with an unavailable weight and slant
/// (leaving `postscript_name: None` in memory) must export the real installed face's PostScript
/// name and reopen from PSD with no missing-font warning.
#[test]
fn psd_round_trip_of_installed_family_with_unavailable_style_has_no_missing_font() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 120})).unwrap();
    let created = s
        .execute(
            "type.create",
            json!({
                "x": 20,
                "y": 70,
                "text": "Hello",
                "size": 36,
                "font": photocraft_text::fonts::MONO_FAMILY,
                "weight": 700,
                "italic": true,
                "fauxBold": true,
                "fauxItalic": true
            }),
        )
        .unwrap();
    assert!(created["warnings"].is_null(), "in-memory creation has no warning: {created}");
    let doc = &s.active().unwrap().doc;
    let LayerContent::Text(in_mem) = &doc.layers.last().unwrap().content else { panic!("type layer") };
    assert_eq!(in_mem.char_runs()[0].style.postscript_name, None, "no exact BoldItalic face is installed");
    assert!(super::missing_fonts(doc).is_empty());

    let saved = photocraft_io::export(doc, "roundtrip.psd", &photocraft_io::ExportOptions::default()).unwrap();
    let reopened = photocraft_io::import("roundtrip.psd", &saved.bytes).unwrap().document;
    let LayerContent::Text(after) = &reopened.layers.last().unwrap().content else { panic!("type layer") };
    let run = &after.char_runs()[0].style;
    assert_eq!(run.postscript_name.as_deref(), Some("JetBrainsMono-Regular"));
    assert!(run.faux_bold && run.faux_italic, "faux flags survive PSD round-trip");
    assert_eq!(super::missing_fonts(&reopened), Vec::<String>::new(), "reopened PSD must not report a missing font");
}

/// #35372: `canvas_geom::retag_text` (invoked on resolution / canvas geometry changes for layers
/// with `psd_raw.is_some()`) must not deadlock when `postscript_for` resolves a run whose
/// `postscript_name` is `None`.
#[test]
fn resolution_change_does_not_deadlock_on_nameless_type_layer() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 120})).unwrap();
    s.execute(
        "type.create",
        json!({
            "x": 20,
            "y": 70,
            "text": "Hello",
            "size": 36,
            "font": photocraft_text::fonts::MONO_FAMILY,
            "weight": 700,
            "italic": true,
            "fauxBold": true,
            "fauxItalic": true
        }),
    )
    .unwrap();
    let LayerContent::Text(before) = &s.active().unwrap().doc.layers.last().unwrap().content else { panic!("type layer") };
    assert!(before.psd_raw.is_some(), "created type layer carries psd_raw");
    assert_eq!(before.char_runs()[0].style.postscript_name, None);

    // Changing resolution without resampling exercises `canvas_geom::set_resolution` -> `retag_text`.
    s.execute("image.imageSize", json!({"resolution": 144.0, "resample": false})).unwrap();
    let LayerContent::Text(after) = &s.active().unwrap().doc.layers.last().unwrap().content else { panic!("type layer") };
    let tysh = after.psd_raw.as_ref().expect("psd_raw rebuilt");
    let decoded = photocraft_text::psd::text_layer_from_tysh(tysh, 144.0).unwrap();
    assert_eq!(decoded.char_runs()[0].style.postscript_name.as_deref(), Some("JetBrainsMono-Regular"));
}
