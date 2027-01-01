//! #31142: Mosaic's Cell Size field shows "square" after the number, through the translation
//! system. The row keeps the pixel unit kind (typed pixel units, whole numbers and the proxy
//! preview are unchanged) and the other filter dialogs keep their units.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};
use craft::ui::runtime::env::UnitKind;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

const MOSAIC: &str = "filter.pixelate.mosaic";
type H = Harness<'static, Box<PhotocraftApp>>;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app
}

/// The dialog `open` opens, hosted with its alerts, after a few passes.
fn dialog(open: fn(&mut PhotocraftApp) -> DialogId) -> H {
    let mut app = app();
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    open(&mut app);
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1000.0, 760.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    h.run_steps(4);
    h
}

fn mosaic(app: &mut PhotocraftApp) -> DialogId {
    crate::filter_dialog::open(app, MOSAIC).unwrap()
}

fn field<'a>(h: &'a H, label: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("the {label} field"))
}

fn shown(h: &H, label: &str) -> String {
    field(h, label).accesskit_node().value().unwrap_or_default()
}

fn fields_of(app: &PhotocraftApp, id: DialogId) -> DialogFields {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone()
}

fn alert(h: &H) -> Option<String> {
    let dialogs = h.state().framework.dialogs.open_dialogs();
    dialogs.iter().find(|d| d.key.as_deref() == Some("alert")).and_then(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string))
}

fn type_and_tab(h: &mut H, label: &str, text: &str) {
    let at = field(h, label).rect().center();
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
        h.run_steps(1);
    }
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
}

/// The dialog's current field values as the command receives them.
fn committed(h: &H, id: DialogId, key: &str) -> serde_json::Value {
    serde_json::to_value(fields_of(h.state(), id)).unwrap()[key].clone()
}

#[test]
fn the_field_shows_square_and_takes_whole_pixel_numbers() {
    let mut h = dialog(mosaic);
    let text = shown(&h, "Cell Size");
    assert!(text.contains("square"), "the field shows square after the number: {text:?}");
    assert!(!text.contains("px"), "it no longer shows px: {text:?}");
    let node = field(&h, "Cell Size").accesskit_node();
    assert_eq!(node.numeric_value(), Some(10.0), "the default is 10");
    assert_eq!((node.min_numeric_value(), node.max_numeric_value()), (Some(2.0), Some(200.0)));

    let id = h.state().framework.dialogs.stack().top().expect("a dialog");
    type_and_tab(&mut h, "Cell Size", "12");
    assert_eq!(committed(&h, id, "cellSize"), json!(12.0));
    // The row keeps the pixel unit kind: typed pixel units are read.
    // A different number than the committed 12, so a field that refused the suffix and kept 12 fails.
    type_and_tab(&mut h, "Cell Size", "20 px");
    assert_eq!(committed(&h, id, "cellSize"), json!(20.0), "20 px is 20 pixels");
    assert_eq!(alert(&h), None, "a typed pixel unit is not an input error");
    // The field still takes whole numbers only: a fraction rounds to the nearest whole one.
    type_and_tab(&mut h, "Cell Size", "12.5");
    assert_eq!(committed(&h, id, "cellSize"), json!(13.0), "a fraction rounds to a whole number");
}

#[test]
fn the_translation_catalog_carries_square_and_other_dialogs_keep_their_units() {
    // The word goes through the translation system: under a French catalog the Mosaic row itself,
    // built and drawn in that scope, shows carré after the number.
    let catalog: &'static str = "\tsquare\tcarré\n";
    let language = crate::i18n::fixture_lang("fr", catalog);
    let text = crate::i18n::with_language(language, || shown(&dialog(mosaic), "Cell Size"));
    assert!(text.contains("carré"), "the Mosaic row's own label is translated through tl!: {text:?}");
    assert!(!text.contains("square"), "the English word is gone under the French catalog: {text:?}");

    let mut app = app();
    for (command, key, unit) in [
        (MOSAIC, "cellSize", Some(UnitKind::Pixels)),
        ("filter.pixelate.crystallize", "cellSize", Some(UnitKind::Pixels)),
        ("filter.pixelate.pointillize", "cellSize", Some(UnitKind::Pixels)),
        ("filter.blur.boxBlur", "radius", Some(UnitKind::Pixels)),
        ("filter.sharpen.unsharpMask", "radius", None),
    ] {
        let spec = photocraft_engine::commands::find(command).expect("the command").params;
        let row = crate::filter_dialog::params(&mut app, command, spec).into_iter().find(|p| p.key == key).unwrap();
        assert_eq!(row.unit, unit, "{command}: {key} keeps its unit kind");
    }

    // Crystallize keeps showing px, not square.
    let h = dialog(|app| crate::filter_dialog::open(app, "filter.pixelate.crystallize").unwrap());
    let text = shown(&h, "Cell Size");
    assert!(text.contains("px"), "Crystallize keeps its pixel unit: {text:?}");
    assert!(!text.contains("square"), "Crystallize does not say square: {text:?}");
}

#[test]
fn the_out_of_range_size_clamps_to_the_nearest_whole_limit() {
    // The alert's wording and title belong to #31141 (the pinned craft-libs rev words a slider
    // row's limits with the row's label); this pins the clamping and that the alert names 2 and
    // 200 as the allowed ends.
    let mut h = dialog(mosaic);
    type_and_tab(&mut h, "Cell Size", "1");
    let message = alert(&h).expect("typed 1 raises the range alert");
    assert!(message.contains('2') && message.contains("200"), "the alert names 2 and 200: {message:?}");
    assert_eq!(field(&h, "Cell Size").accesskit_node().numeric_value(), Some(2.0), "clamped to the low end");
    assert!(shown(&h, "Cell Size").contains("square"), "the clamped field keeps its unit");
}

#[test]
fn the_proxy_preview_still_scales_mosaic_by_the_pixel_size() {
    // The issue leaves `is_pixel_param` unchanged because the proxy preview scales the size with
    // it: Mosaic at cell 10 with a proxy of 4 still previews at factor 2 (same cells as OK).
    assert_eq!(crate::filter_dialog::preview_factor(MOSAIC, &json!({"cellSize": 10.0}), 4), 2);
    assert_eq!(crate::filter_dialog::preview_factor(MOSAIC, &json!({"cellSize": 40.0}), 4), 4);
}
