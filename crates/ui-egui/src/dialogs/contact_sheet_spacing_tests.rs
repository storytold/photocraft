//! #13689: Contact Sheet II's Vertical and Horizontal rows: after Use Auto-Spacing, greyed while it is on, shown in
//! Units counted at 72 px/in, and with Auto-Spacing off they set the gaps between thumbnails.

use craft::ui::dialog::DialogId;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::contact_sheet_layout_tests::{H, field, opened, set};
use craft::ui::patterns::form_dialogs::HostedParamDialog;

fn num(h: &H, id: DialogId, key: &str) -> f64 {
    field(h, id, key).as_f64().unwrap_or(f64::NAN)
}

fn greyed(h: &H, label: &str) -> bool {
    h.get_all_by_role_and_label(Role::SpinButton, label).next().unwrap_or_else(|| panic!("no {label}")).accesskit_node().is_disabled()
}

fn params(h: &H, id: DialogId) -> Value {
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().clone();
    crate::filter_dialog::command_params(super::COMMAND, &fields)
}

#[test]
fn the_spacing_rows_follow_auto_spacing_and_greyed_while_it_is_on() {
    crate::i18n::with_language(crate::i18n::Lang::EN, || {
        let (mut h, id) = opened();
        let top = |h: &H, label: &str| h.query_all_by_label(label).map(|n| n.rect().top()).reduce(f32::min).unwrap_or_else(|| panic!("no {label}"));
        for pair in ["Use Auto-Spacing", "Vertical", "Horizontal", "Use Filename as Caption"].windows(2) {
            assert!(top(&h, pair[0]) < top(&h, pair[1]), "order: {pair:?}");
        }
        assert!(greyed(&h, "Vertical") && greyed(&h, "Horizontal"), "greyed while Use Auto-Spacing is on");
        set(&mut h, id, "autoSpacing", json!(false));
        assert!(!greyed(&h, "Vertical") && !greyed(&h, "Horizontal"), "editable once it is off");
    });
}

#[test]
fn switching_units_converts_the_spacing_at_72_px_per_inch() {
    crate::i18n::with_language(crate::i18n::Lang::EN, || {
        let (mut h, id) = opened();
        set(&mut h, id, "autoSpacing", json!(false));
        set(&mut h, id, "resolution", json!(600.0));
        let inches = num(&h, id, "vertical");
        set(&mut h, id, "units", json!("pixels"));
        // One pixel at 72 px/in, whatever the sheet's resolution.
        assert_eq!(num(&h, id, "vertical"), (inches * 72.0).round(), "the default reads one pixel");
        set(&mut h, id, "vertical", json!(8.0));
        set(&mut h, id, "units", json!("cm"));
        let cm = num(&h, id, "vertical");
        assert!((cm - 8.0 * 2.54 / 72.0).abs() < 1e-9, "8 px read in cm at 72 px/in: {cm}");
        set(&mut h, id, "units", json!("pixels"));
        assert_eq!(num(&h, id, "vertical"), 8.0, "and back");
    });
}

#[test]
fn ok_sends_the_spacing_in_units_at_the_sheet_resolution_in_whole_pixels() {
    crate::i18n::with_language(crate::i18n::Lang::EN, || {
        let (mut h, id) = opened();
        set(&mut h, id, "autoSpacing", json!(false));
        // 0.111 in counts 8 px at 72 px/in; the command reads inches at the sheet's 300 px/in.
        set(&mut h, id, "vertical", json!(0.111));
        set(&mut h, id, "horizontal", json!(1000.0));
        let p = params(&h, id);
        let px = |key: &str| p[key].as_f64().unwrap() * 300.0;
        assert!((px("vertical") - 8.0).abs() < 1e-9, "{p}");
        assert!(px("horizontal") <= 29_000.0 + 1e-9 && px("horizontal") > px("vertical"), "kept within the largest gap: {p}");
    });
}

#[test]
fn load_shows_the_file_spacing_in_the_rows() {
    crate::i18n::with_language(crate::i18n::Lang::EN, || {
        let (mut h, id) = opened();
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<ContactSheetIISettings>
  <source imageSource="Folder" path="" includeSubfolders="true" groupImages="false"/>
  <document units="pixels" width="2400" height="3000" resolution="300" resUnits="pixels/inch" mode="RGB Color" bitDepth="8-bit" colorProfile="sRGB IEC61966-2.1" flattenLayers="true"/>
  <thumbnail place="across first" cols="5" rows="6" bestFit="false" useAutospacing="true" horz="0.028 in" vert="0.111 in"/>
  <caption enabled="true">
    <font name="" size="12"/>
  </caption>
</ContactSheetIISettings>
"#;
        let ctx = h.ctx.clone();
        super::load(h.state_mut(), &ctx, id, "s.xml", xml.as_bytes());
        h.run_steps(3);
        assert_eq!((num(&h, id, "vertical"), num(&h, id, "horizontal")), (8.0, 2.0), "the file's pixels at 72 px/in, also while the rows are greyed");
        let p = params(&h, id);
        assert_eq!((p["vertical"].as_f64(), p["horizontal"].as_f64()), (Some(8.0), Some(2.0)), "and OK sends them as pixels: {p}");
    });
}

/// A settings file without spacing keeps the rows' pixels, also when it changes the resolution they were counted at.
#[test]
fn load_keeps_the_spacing_pixels_a_file_leaves_out() {
    crate::i18n::with_language(crate::i18n::Lang::EN, || {
        let (mut h, id) = opened();
        set(&mut h, id, "autoSpacing", json!(false));
        set(&mut h, id, "resolution", json!(300.0));
        // 8 px at 72 px/in.
        set(&mut h, id, "vertical", json!(8.0 / 72.0));
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<ContactSheetIISettings>
  <document units="inches" width="8" height="10" resolution="600" resUnits="pixels/inch" mode="RGB Color" bitDepth="8-bit" flattenLayers="true"/>
  <thumbnail place="across first" cols="5" rows="6" bestFit="false" useAutospacing="false"/>
</ContactSheetIISettings>
"#;
        let ctx = h.ctx.clone();
        super::load(h.state_mut(), &ctx, id, "s.xml", xml.as_bytes());
        h.run_steps(3);
        assert_eq!(field(&h, id, "resolution").as_f64(), Some(600.0), "the file's resolution is in");
        assert_eq!((num(&h, id, "vertical") * 72.0).round(), 8.0, "still 8 px");
        let p = params(&h, id);
        assert!((p["vertical"].as_f64().unwrap() * 600.0 - 8.0).abs() < 1e-9, "and OK sends 8 px at the new resolution: {p}");
    });
}

/// Playback and Record Again open the editor on a recorded step: OK gives back the recorded gaps (inches at 300 ppi),
/// not those numbers read again at 72 px/in.
#[test]
fn a_recorded_step_keeps_its_spacing_through_the_editor() {
    crate::i18n::with_language(crate::i18n::Lang::EN, || {
        let app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let mut h = super::contact_sheet_layout_tests::harness(app);
        h.run_steps(2);
        let recorded = json!({"units": "inches", "resolution": 300.0, "autoSpacing": false, "vertical": 0.5, "horizontal": 1.0});
        let id = crate::actions::open_recorded_editor(h.state_mut(), super::COMMAND, &recorded).unwrap();
        h.run_steps(3);
        let p = params(&h, id);
        let gap = |key: &str| p[key].as_f64().unwrap_or(f64::NAN);
        assert!((gap("vertical") - 0.5).abs() < 1e-9 && (gap("horizontal") - 1.0).abs() < 1e-9, "{p}");
    });
}

/// Record Again opens Contact Sheet II's own form on a recorded step, and OK without an edit records the step's values
/// again: the spacing (in Units at the sheet's resolution) is not read as the rows' 72 px/in and converted twice.
#[test]
fn record_again_keeps_a_recorded_spacing_without_an_edit() {
    use craft::automation::actions::{Action, ActionStep};
    use craft::automation::ui::actions::{ActionSelection, ActionsPanelCommands};
    use craft::ui::runtime::commands::CommandRef;
    use photocraft_engine::actions_cmds::ActionsExt;
    crate::i18n::with_language(crate::i18n::Lang::EN, || {
        let dir = super::contact_sheet_layout_tests::image_folder();
        let input = dir.path().to_string_lossy().into_owned();
        // 300 px and 150 px at 300 ppi, across 3 columns placed down first.
        let stored = json!({"input": input, "units": "inches", "width": 4.0, "height": 5.0, "resolution": 300.0, "columns": 3, "rows": 2,
            "placeAcrossFirst": false, "autoSpacing": false, "horizontal": 1.0, "vertical": 0.5});
        let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        let list = &mut app.session.actions_mut().list;
        list.push(Action::new("Sheet", vec![ActionStep::new(super::COMMAND, stored.clone())])).unwrap();
        let action = list.actions().len() - 1;
        app.ui.actions.panel.selected = Some(ActionSelection::Step(action, 0));
        let mut h = super::contact_sheet_layout_tests::harness(app);
        let ctx = h.ctx.clone();
        assert!(crate::actions::menu::run_fired(h.state_mut(), &ctx, &CommandRef::from(ActionsPanelCommands::RecordAgain)));
        h.run_steps(4);
        let id = h.state().framework.dialogs.stack().top().expect("the Record Again editor");
        crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
        h.run_steps(4);
        assert!(!h.state().framework.dialogs.stack().contains(id), "OK took the answer");
        assert!(!h.state().session.documents().is_empty(), "and made the sheet");
        let recorded = h.state().session.actions().list.action(action).unwrap().steps[0].params.clone();
        for key in ["horizontal", "vertical", "width", "resolution", "columns"] {
            let (now, was) = (recorded[key].as_f64(), stored[key].as_f64());
            assert!(now.zip(was).is_some_and(|(a, b)| (a - b).abs() < 1e-9), "{key} kept: {recorded}");
        }
        for key in ["input", "units", "placeAcrossFirst", "autoSpacing"] {
            assert_eq!(recorded[key], stored[key], "{key} kept: {recorded}");
        }
    });
}

/// A settings file with a resolution the dialog does not take keeps the current one, and the rows' pixels with it,
/// also when the file changes Units.
#[test]
fn load_with_a_broken_resolution_keeps_the_spacing_pixels() {
    crate::i18n::with_language(crate::i18n::Lang::EN, || {
        let (mut h, id) = opened();
        set(&mut h, id, "autoSpacing", json!(false));
        set(&mut h, id, "resolution", json!(300.0));
        set(&mut h, id, "vertical", json!(8.0 / 72.0));
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<ContactSheetIISettings>
  <document units="pixels" width="2400" height="3000" resolution="0"/>
</ContactSheetIISettings>
"#;
        let ctx = h.ctx.clone();
        super::load(h.state_mut(), &ctx, id, "s.xml", xml.as_bytes());
        h.run_steps(3);
        assert_eq!(field(&h, id, "resolution").as_f64(), Some(300.0), "the current resolution stays");
        assert_eq!(field(&h, id, "units"), json!("pixels"), "the file's units are in");
        assert_eq!(num(&h, id, "vertical"), 8.0, "still 8 px");
        // Counted at the dialog's own resolution, not a stock one.
        set(&mut h, id, "units", json!("inches"));
        set(&mut h, id, "resolution", json!(600.0));
        let xml = r#"<ContactSheetIISettings><document units="inches" width="8" height="10" resolution="0"/></ContactSheetIISettings>"#;
        super::load(h.state_mut(), &ctx, id, "s.xml", xml.as_bytes());
        h.run_steps(3);
        assert_eq!(field(&h, id, "resolution").as_f64(), Some(600.0), "the current resolution stays");
        assert_eq!((num(&h, id, "vertical") * 72.0).round(), 8.0, "still 8 px in inches");
    });
}

/// The recorded editor shows a step's values whose rows its own switches grey: captions off keep the stored size.
#[test]
fn a_recorded_step_keeps_values_of_rows_its_switches_grey() {
    crate::i18n::with_language(crate::i18n::Lang::EN, || {
        let app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let mut h = super::contact_sheet_layout_tests::harness(app);
        h.run_steps(2);
        let recorded = json!({"caption": false, "fontSize": 24.0, "includeSubfolders": false, "groupByFolder": true});
        let id = crate::actions::open_recorded_editor(h.state_mut(), super::COMMAND, &recorded).unwrap();
        h.run_steps(3);
        let p = params(&h, id);
        for key in ["caption", "fontSize", "includeSubfolders", "groupByFolder"] {
            assert_eq!(p[key].as_f64().map(Value::from).unwrap_or_else(|| p[key].clone()), recorded[key], "{key} kept: {p}");
        }
    });
}

/// A step in millimetres, which the command takes and the form's Units do not list, keeps its sizes and gaps.
#[test]
fn a_recorded_step_in_millimetres_keeps_its_sizes() {
    crate::i18n::with_language(crate::i18n::Lang::EN, || {
        let app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let mut h = super::contact_sheet_layout_tests::harness(app);
        h.run_steps(2);
        let recorded = json!({"units": "mm", "width": 200.0, "height": 250.0, "resolution": 300.0, "autoSpacing": false, "vertical": 2.54});
        let id = crate::actions::open_recorded_editor(h.state_mut(), super::COMMAND, &recorded).unwrap();
        h.run_steps(3);
        let p = params(&h, id);
        let per_inch = match p["units"].as_str() {
            Some("cm") => 2.54,
            Some("mm") => 25.4,
            Some("inches") => 1.0,
            _ => f64::NAN,
        };
        let inches = |key: &str| p[key].as_f64().unwrap_or(f64::NAN) / per_inch;
        for (key, mm) in [("width", 200.0), ("height", 250.0), ("vertical", 2.54)] {
            assert!((inches(key) - mm / 25.4).abs() < 1e-6, "{key} is the same length: {p}");
        }
    });
}
