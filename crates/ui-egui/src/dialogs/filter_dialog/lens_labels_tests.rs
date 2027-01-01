//! #30729: Filter > Lens Correction names its rows as the reference does and lists Edge as Edge Extension, Transparency,
//! Black Color, White Color, opening on Transparency. The command's keys, values and defaults stay.

use super::*;

fn spec_rows(app: &mut PhotocraftApp) -> Vec<Param> {
    let command = photocraft_engine::lens_cmds::LENS;
    let spec = photocraft_engine::commands::find(command).unwrap();
    crate::i18n::with_language(crate::i18n::Lang::EN, || params(app, command, spec.params))
}

fn label<'a>(rows: &'a [Param], key: &str) -> &'a Param {
    rows.iter().find(|p| p.key == key).unwrap_or_else(|| panic!("a {key} row"))
}

#[test]
fn the_rows_have_the_measured_names() {
    let mut app = new_app();
    app.run("file.new", json!({"width": 16, "height": 12, "background": "white"})).unwrap();
    let rows = spec_rows(&mut app);
    for (key, want) in [
        ("correctDistortion", "Geometric Distortion"),
        ("correctCA", "Chromatic Aberration"),
        ("correctVignette", "Vignette"),
        ("autoScale", "Auto Scale Image"),
        ("edge", "Edge"),
        ("distortion", "Remove Distortion"),
        ("redCyan", "Fix Red/Cyan Fringe"),
        ("greenMagenta", "Fix Green/Magenta Fringe"),
        ("blueYellow", "Fix Blue/Yellow Fringe"),
        ("vignetteAmount", "Vignette Amount"),
        ("vignetteMidpoint", "Vignette Midpoint"),
        ("vertical", "Vertical Perspective"),
        ("horizontal", "Horizontal Perspective"),
        ("angle", "Angle"),
        ("scale", "Scale"),
    ] {
        assert_eq!(label(&rows, key).label.as_str(), want, "{key}");
    }
    // The vignette's fields are not named like its check box.
    assert_ne!(label(&rows, "vignetteAmount").label.as_str(), label(&rows, "correctVignette").label.as_str());
    assert_eq!(label(&rows, "scale").unit, Some(UnitKind::Percent), "Scale shows %");
    assert_eq!(label(&rows, "angle").unit, Some(UnitKind::Degrees), "Angle shows a degree sign");
    // Not measured: Profile and Focal Length keep their names.
    assert_eq!((label(&rows, "profile").label.as_str(), label(&rows, "focalLength").label.as_str()), ("Profile", "Focal Length"));
}

#[test]
fn edge_lists_its_choices_in_the_measured_order_and_opens_on_transparency() {
    let mut app = new_app();
    app.run("file.new", json!({"width": 16, "height": 12, "background": "white"})).unwrap();
    let rows = spec_rows(&mut app);
    let ParamKind::Choice { options, default, .. } = &label(&rows, "edge").kind else { panic!("Edge is a menu") };
    let options: Vec<(&str, &str)> = options.iter().map(|(id, l)| (id.as_str(), l.as_str())).collect();
    assert_eq!(options, [("edgeExtension", "Edge Extension"), ("transparency", "Transparency"), ("black", "Black Color"), ("white", "White Color")]);
    assert_eq!(default.as_deref(), Some("transparency"));
    let id = open(&mut app, photocraft_engine::lens_cmds::LENS).unwrap();
    assert_eq!(fields_of(&app, id).text("edge"), Some("transparency"), "the dialog opens on Transparency");
}

#[test]
fn a_smart_filter_opens_with_its_own_edge() {
    let mut app = new_app();
    app.run("file.new", json!({"width": 16, "height": 12, "background": "white"})).unwrap();
    let recorded = json!({"edge": "black", "scale": 100}).as_object().unwrap().clone();
    let id = open_smart_edit(&mut app, photocraft_engine::lens_cmds::LENS, &recorded, Value::Null).unwrap();
    let fields = fields_of(&app, id);
    assert_eq!(fields.text("edge"), Some("black"));
    let sent = command_params(photocraft_engine::lens_cmds::LENS, &fields);
    assert_eq!(sent["edge"], json!("black"), "the value stays the command's: {sent}");
}
