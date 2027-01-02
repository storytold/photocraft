//! Save as PDF on Save As and Save a Copy: a plain PDF or PDF/X with its output condition and
//! bleed, the conditions a standard can't take, and scripted saves that never ask.
use super::jpeg_tests::parked;
use super::*;
use crate::FormatChoices;
use crate::pdf_options_ui::PdfOptionsDialog;
use craft::host::{Picked, ScriptedFiles};
use craft::ui::dialog::StackDialog as _;
use egui_kittest::kittest::Queryable;
use photocraft_engine::color_cmds::ColorExt as _;
use std::{cell::RefCell, rc::Rc, sync::Arc};

/// What one export was asked for: `None` for a plain PDF, else the standard id, the bleed (pt),
/// whether the document's colour is read through its own profile and whether it is converted.
type Asked = Option<(String, f64, bool, bool)>;
/// Each write: the path and what its export was asked for.
type Writes = Rc<RefCell<Vec<(String, Asked)>>>;

/// One 8×8 RGB document at 1 ppi (an 8 × 8 inch page, room for any bleed) whose exports record
/// their PDF options, in a harness running the dialogs and answering a save dialog with `to`.
fn pdf_app(to: &str) -> (Prompted, Writes) {
    pdf_app_with(to, |_| {})
}

fn pdf_app_with(to: &str, prepare: impl FnOnce(&mut PhotocraftApp)) -> (Prompted, Writes) {
    let mut app = app_with_docs_over(1, Some(Arc::new(ScriptedFiles::answering([Picked::Paths(vec![to.into()])]))));
    resolution(&mut app, 1.0);
    prepare(&mut app);
    let writes: Writes = Rc::default();
    let written = writes.clone();
    app.services.export = Some(Box::new(|_, _, settings| {
        let asked: Asked = settings.pdf.x.as_ref().map(|x| (x.standard.id().to_string(), x.bleed_pt, x.source.is_some(), x.convert));
        Ok((serde_json::to_vec(&asked).unwrap(), Vec::new()))
    }));
    app.services.write = Some(Box::new(move |path, bytes| {
        written.borrow_mut().push((path.to_string(), serde_json::from_slice(bytes).unwrap()));
        Ok(())
    }));
    let builder = egui_kittest::Harness::builder().with_size(egui::vec2(900.0, 700.0)).with_context(app.ctx().clone());
    let builder = if std::env::var_os("PHOTOCRAFT_PDF_SNAPSHOTS").is_some() { builder.wgpu() } else { builder };
    let h = builder.build_ui_state(
        |ui, app| {
            crate::dialogs::run(app, ui);
            app.poll_file_dialog();
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    craft::ui::testing::windows::set_os(&h.ctx, craft::host::target::Os::Windows);
    (h, writes)
}

fn resolution(app: &mut PhotocraftApp, dpi: f32) {
    app.session
        .edit("resolution", |doc, _| {
            doc.resolution_dpi = dpi;
            Ok(())
        })
        .unwrap();
}

/// Saves what the harness shows when `PHOTOCRAFT_PDF_SNAPSHOTS` names a folder (for reviews).
fn capture(h: &mut Prompted, name: &str) {
    if let Some(dir) = std::env::var_os("PHOTOCRAFT_PDF_SNAPSHOTS") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        h.render().unwrap().save(dir.join(format!("{name}.png"))).unwrap();
    }
}

/// An ICC v2 CMYK profile file (the built-in profile relabelled v2.1; no v2 profile ships), as an
/// installed printer profile would be, set as the working CMYK space.
fn v2_working_cmyk(app: &mut PhotocraftApp, dir: &std::path::Path) {
    let mut bytes = craft::cms::Builtin::CoatedCmyk.profile().to_bytes().to_vec();
    bytes[8] = 2;
    bytes[9] = 0x10;
    let path = dir.join("printer.icc");
    std::fs::write(&path, bytes).unwrap();
    app.run("edit.colorSettings", json!({"workingCmyk": path.to_string_lossy()})).unwrap();
    assert_eq!(app.session.color().working(photocraft_doc::ColorMode::Cmyk).version.0, 2, "the printer profile is the working CMYK");
}

/// A printer profile of another name than the built-in one, set as the working CMYK space.
fn another_working_cmyk(app: &mut PhotocraftApp, dir: &std::path::Path) {
    let mut profile = craft::cms::Builtin::CoatedCmyk.profile().clone();
    profile.description = "Another press".into();
    let path = dir.join("another.icc");
    std::fs::write(&path, profile.with_encoded_bytes().to_bytes().as_slice()).unwrap();
    app.run("edit.colorSettings", json!({"workingCmyk": path.to_string_lossy()})).unwrap();
    assert_eq!(app.session.color().working(photocraft_doc::ColorMode::Cmyk).description, "Another press");
}

fn ask(h: &mut Prompted) {
    h.state_mut().save_as(None).unwrap();
    h.run_steps(3);
    // A document with a profile is asked Save As's ICC Profile question first (#26063): OK leaves the box ticked.
    let host = &h.state().framework.dialogs;
    let question = host.stack().ids().find(|id| {
        host.get_by_id::<craft::ui::patterns::form_dialogs::HostedParamDialog>(*id).and_then(craft::ui::dialog::StackDialog::key)
            == Some(crate::save_as_icc_ui::KIND)
    });
    if let Some(id) = question {
        crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
        h.run_steps(3);
    }
    assert!(open(h), "Save as PDF asks");
}

fn open(h: &Prompted) -> bool {
    h.state().framework.dialogs.is_open::<PdfOptionsDialog>()
}

fn fields(h: &Prompted) -> Value {
    h.state().framework.dialogs.get::<PdfOptionsDialog>().and_then(|d| d.json_fields()).expect("Save as PDF is open")
}

fn try_set(h: &mut Prompted, field: &str, value: Value) -> Result<(), String> {
    let ctx = h.ctx.clone();
    let id = h.state().framework.dialogs.get::<PdfOptionsDialog>().expect("Save as PDF is open").id();
    let set = h.state_mut().framework.dialogs.set_json_field(&ctx, id, field, value);
    h.run_steps(2);
    set
}

fn set(h: &mut Prompted, field: &str, value: Value) {
    try_set(h, field, value).unwrap();
}

fn press(h: &mut Prompted, key: Key) {
    h.key_press(key);
    h.run_steps(3);
}

/// Save As to a PDF picked in the dialog asks first, and writes a plain PDF when the standard
/// stays None.
#[test]
fn save_as_to_a_pdf_asks_and_writes_plain_by_default() {
    let (mut h, writes) = pdf_app("t.pdf");
    ask(&mut h);
    assert_eq!((fields(&h)["pdfStandard"].as_str(), parked(&h).map(|p| p.1)), (Some("none"), Some(false)));
    capture(&mut h, "01-plain");
    assert!(writes.borrow().is_empty(), "nothing is written before the answer");
    assert!(h.state_mut().save_as(Some("other.dds".into())).is_err(), "one save at a time");
    press(&mut h, Key::Enter);
    assert_eq!(writes.borrow().as_slice(), &[("t.pdf".to_string(), None)]);
    assert!(!open(&h) && h.state().parked_save.is_none());
}

/// PDF/X-3 writes the chosen condition and bleed, converting an RGB document to it. The answer is
/// recorded, a script passes the same params without being asked, and the next save opens on it.
#[test]
fn pdf_x3_is_written_recorded_scripted_and_remembered() {
    let dir = tempfile::tempdir().unwrap();
    let (mut h, writes) = pdf_app_with("x.pdf", |app| v2_working_cmyk(app, dir.path()));
    ask(&mut h);
    set(&mut h, "pdfOutputProfile", json!("working-cmyk"));
    set(&mut h, "pdfStandard", json!("x3-2002"));
    set(&mut h, "pdfConvert", json!(true));
    set(&mut h, "pdfBleedMm", json!(3.0));
    for section in ["general", "compression", "output", "summary"] {
        set(&mut h, "section", json!(section));
        capture(&mut h, &format!("02-x3-{section}"));
    }
    assert_eq!(fields(&h)["problem"], Value::Null);
    h.get_by_label("Save PDF").click();
    h.run_steps(3);
    let (id, step) = h.state().session.journal.last().cloned().expect("a recorded step");
    assert_eq!(id, "file.saveAs");
    assert_eq!(step, json!({"path": "x.pdf", "pdfStandard": "x3-2002", "pdfOutputProfile": "working-cmyk", "pdfBleedMm": 3.0, "pdfConvert": true}));

    let ctx = h.ctx.clone();
    let mut scripted = step.clone();
    scripted["path"] = "s.pdf".into();
    crate::menus::invoke(h.state_mut(), &ctx, "file.saveAs", scripted).unwrap();
    crate::menus::invoke(h.state_mut(), &ctx, "file.saveAs", json!({"path": "p.pdf"})).unwrap();
    assert!(!open(&h), "scripts are never asked");
    for bad in [
        json!({"path": "b.pdf", "pdfStandard": "x5"}),
        json!({"path": "b.pdf", "pdfBleedMm": 3}),
        json!({"path": "b.pdf", "pdfStandard": "x3-2002", "pdfBleedMm": -1}),
    ] {
        assert!(crate::menus::invoke(h.state_mut(), &ctx, "file.saveAs", bad.clone()).is_err(), "{bad}");
    }
    let w = writes.borrow().clone();
    assert_eq!(w.iter().map(|w| w.0.as_str()).collect::<Vec<_>>(), ["x.pdf", "s.pdf", "p.pdf"], "bad params write nothing");
    for (path, asked) in &w[..2] {
        let (standard, bleed, source, convert) = asked.clone().expect("PDF/X");
        assert_eq!((standard.as_str(), source, convert), ("x3-2002", true, true), "{path}");
        assert!((bleed - 3.0 * 72.0 / 25.4).abs() < 1e-9, "3 mm in points: {bleed}");
    }
    assert_eq!(w[2].1, None, "a script that names no standard gets a plain PDF");

    crate::pdf_options_ui::park(h.state_mut(), "again.pdf".into(), "file.saveAs", Default::default()).unwrap();
    h.run_steps(2);
    let f = fields(&h);
    assert_eq!((f["pdfStandard"].as_str(), f["pdfBleedMm"].as_f64()), (Some("x3-2002"), Some(3.0)));
}

/// An ICC v4 condition (the built-in CMYK) can't go into PDF/X-1a or PDF/X-3: the dialog says so
/// and stays. PDF/X-4 takes it and can keep the document's colour.
#[test]
fn a_version_4_condition_fits_only_pdf_x4() {
    let (mut h, writes) = pdf_app("v4.pdf");
    ask(&mut h);
    set(&mut h, "pdfOutputProfile", json!("working-cmyk"));
    for standard in ["x1a2001", "x3-2002"] {
        set(&mut h, "pdfStandard", json!(standard));
        assert!(fields(&h)["problem"].is_string(), "{standard}");
        press(&mut h, Key::Enter);
        assert!(open(&h) && writes.borrow().is_empty(), "{standard}: still asking, nothing written");
    }
    capture(&mut h, "03-v4-refused");
    set(&mut h, "pdfStandard", json!("x4-2008"));
    set(&mut h, "pdfConvert", json!(false));
    press(&mut h, Key::Enter);
    assert_eq!(writes.borrow().as_slice(), &[("v4.pdf".to_string(), Some(("x4-2010".to_string(), 0.0, true, false)))]);
    assert_eq!(h.state().session.journal.last().unwrap().1["pdfConvert"], false);
}

/// PDF/X-3 can't keep the colour of a document whose profile is ICC v4 (the built-in sRGB), and
/// PDF/X-1a never keeps it.
#[test]
fn keeping_the_colour_needs_a_standard_and_a_profile_that_allow_it() {
    let dir = tempfile::tempdir().unwrap();
    let (mut h, writes) = pdf_app_with("k.pdf", |app| v2_working_cmyk(app, dir.path()));
    ask(&mut h);
    set(&mut h, "pdfOutputProfile", json!("working-cmyk"));
    set(&mut h, "pdfStandard", json!("x1a2001"));
    assert!(try_set(&mut h, "pdfConvert", json!(false)).is_err());
    set(&mut h, "pdfStandard", json!("x3-2002"));
    set(&mut h, "pdfConvert", json!(false));
    press(&mut h, Key::Enter);
    assert!(open(&h) && writes.borrow().is_empty(), "refused, still asking");
    set(&mut h, "pdfConvert", json!(true));
    press(&mut h, Key::Enter);
    assert_eq!(writes.borrow().len(), 1);
}

/// #31999: every standard is on offer, and another one starts without a colour conversion where it
/// allows that, also from a standard whose colour was converted.
#[test]
fn another_standard_starts_without_a_conversion_where_it_can() {
    let (mut h, _writes) = pdf_app("s.pdf");
    ask(&mut h);
    let converts = |h: &Prompted| fields(h)["pdfConvert"].as_bool().unwrap();
    for (standard, converted) in [("x1a2001", true), ("x3-2002", false), ("x4-2010", false), ("x1a2003", true), ("x3-2003", false)] {
        set(&mut h, "pdfStandard", json!(standard));
        assert_eq!((fields(&h)["pdfStandard"].as_str(), converts(&h)), (Some(standard), converted));
    }
    set(&mut h, "pdfConvert", json!(true));
    set(&mut h, "pdfStandard", json!("x3-2003"));
    assert!(converts(&h), "the same standard again keeps the choice");
    set(&mut h, "pdfStandard", json!("x4-2010"));
    assert!(!converts(&h));
}

/// #31999: the output condition's names are typed on the Output page, reach the file and the
/// recorded step, and come back for the same profile. A registry needs the identifier it lists.
#[test]
fn the_output_conditions_names_are_typed_written_and_remembered() {
    let (mut h, _writes) = pdf_app("n.pdf");
    let seen: Rc<RefCell<Vec<photocraft_io::PdfXCondition>>> = Rc::default();
    let exported = seen.clone();
    h.state_mut().services.export = Some(Box::new(move |_, _, settings| {
        exported.borrow_mut().push(settings.pdf.x.as_ref().unwrap().condition.clone());
        Ok((b"null".to_vec(), Vec::new()))
    }));
    ask(&mut h);
    set(&mut h, "pdfOutputProfile", json!("working-cmyk"));
    set(&mut h, "pdfStandard", json!("x4-2010"));
    set(&mut h, "section", json!("output"));
    let mut type_into = |name: &str, text: &str| {
        h.get_by_role_and_label(egui::accesskit::Role::TextInput, name).focus();
        h.run_steps(2);
        h.event(egui::Event::Text(text.into()));
        h.run_steps(2);
    };
    type_into("Registry Name", "http://www.color.org");
    type_into("Output Condition", " Sheetfed, matt ");
    capture(&mut h, "04-condition");
    assert!(fields(&h)["problem"].as_str().is_some_and(|p| p.contains("identifier")), "{}", fields(&h));
    set(&mut h, "pdfOutputConditionIdentifier", json!("Custom"));
    assert!(fields(&h)["problem"].as_str().is_some_and(|p| p.contains("Custom")), "no registry lists it: {}", fields(&h));
    set(&mut h, "pdfOutputConditionIdentifier", json!("FOGRA39"));
    assert_eq!(fields(&h)["problem"], Value::Null);
    assert!(try_set(&mut h, "pdfOutputCondition", json!("two\nlines")).is_err());
    h.get_by_label("Save PDF").click();
    h.run_steps(3);
    let given = |s: &str| Some(s.to_string());
    let names = photocraft_io::PdfXCondition { text: given("Sheetfed, matt"), identifier: given("FOGRA39"), registry: given("http://www.color.org") };
    assert_eq!(seen.borrow().as_slice(), [names]);
    let step = h.state().session.journal.last().cloned().unwrap().1;
    assert_eq!((&step["pdfOutputCondition"], &step["pdfOutputConditionIdentifier"]), (&json!("Sheetfed, matt"), &json!("FOGRA39")));

    let again = |h: &mut Prompted| {
        crate::pdf_options_ui::park(h.state_mut(), "again.pdf".into(), "file.saveAs", Default::default()).unwrap();
        h.run_steps(2);
        let shown = fields(h)["pdfOutputConditionIdentifier"].clone();
        press(h, Key::Escape);
        shown
    };
    assert_eq!(again(&mut h), json!("FOGRA39"), "the same profile");
    let dir = tempfile::tempdir().unwrap();
    v2_working_cmyk(h.state_mut(), dir.path());
    let working = h.state().session.color().working(photocraft_doc::ColorMode::Cmyk);
    assert_eq!(working.description, craft::cms::Builtin::CoatedCmyk.profile().description, "told apart by its data alone");
    assert_eq!(again(&mut h), json!(""), "the working CMYK is another profile now, which FOGRA39 doesn't name");
}

/// A name pasted with a tab in it (a spreadsheet cell) is saved on one line, as the save commands take it: the
/// recorded step plays back.
#[test]
fn a_condition_name_pasted_with_a_tab_records_a_step_that_plays_back() {
    let (mut h, _writes) = pdf_app("t.pdf");
    ask(&mut h);
    set(&mut h, "pdfOutputProfile", json!("working-cmyk"));
    set(&mut h, "pdfStandard", json!("x4-2010"));
    set(&mut h, "section", json!("output"));
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Output Condition").focus();
    h.run_steps(2);
    h.event(egui::Event::Paste("Press\tA".into()));
    h.run_steps(2);
    h.get_by_label("Save PDF").click();
    h.run_steps(3);
    let step = h.state().session.journal.last().cloned().unwrap().1;
    let played = photocraft_engine::file_cmds::pdf_params(&step, "file.saveAs").expect("the step is valid").expect("it has the PDF choices");
    assert_eq!(played.condition.text.as_deref(), Some("Press A"), "{step}");
}

/// #31999: the names belong to a profile, so picking another one clears them.
#[test]
fn another_output_profile_drops_the_conditions_names() {
    let dir = tempfile::tempdir().unwrap();
    let (mut h, _writes) = pdf_app_with("p.pdf", |app| {
        app.run("image.mode.cmyk", json!({"profile": "coated-cmyk"})).unwrap();
        another_working_cmyk(app, dir.path());
    });
    ask(&mut h);
    set(&mut h, "pdfStandard", json!("x4-2010"));
    set(&mut h, "pdfOutputProfile", json!("document"));
    set(&mut h, "pdfOutputConditionIdentifier", json!("FOGRA39"));
    set(&mut h, "pdfOutputProfile", json!("document"));
    assert_eq!(fields(&h)["pdfOutputConditionIdentifier"], json!("FOGRA39"), "the same profile again");
    set(&mut h, "pdfOutputProfile", json!("working-cmyk"));
    assert_eq!(fields(&h)["pdfOutputConditionIdentifier"], json!(""));
}

/// A bleed that leaves no trim on the page is refused, and Cancel writes nothing.
#[test]
fn a_bleed_too_wide_is_refused_and_cancel_drops_the_save() {
    let (mut h, writes) = pdf_app_with("b.pdf", |app| resolution(app, 72.0));
    ask(&mut h);
    set(&mut h, "pdfOutputProfile", json!("working-cmyk"));
    set(&mut h, "pdfStandard", json!("x4-2008"));
    set(&mut h, "pdfBleedMm", json!(3.0)); // the 8 px page at 72 ppi is 2.8 mm wide
    press(&mut h, Key::Enter);
    assert!(open(&h), "refused, still asking");
    press(&mut h, Key::Escape);
    assert!(!open(&h) && h.state().parked_save.is_none() && writes.borrow().is_empty());
}

/// The dialog refuses exactly the bleeds the writer refuses: the trim box counts as it is written,
/// to 0.01 pt. The 8 px page at 72 ppi is 8 pt wide, 1.41 mm is 3.997 pt.
#[test]
fn the_bleed_is_checked_as_the_file_writes_it() {
    let (mut h, _writes) = pdf_app_with("t.pdf", |app| resolution(app, 72.0));
    ask(&mut h);
    set(&mut h, "pdfOutputProfile", json!("working-cmyk"));
    set(&mut h, "pdfStandard", json!("x4-2008"));
    set(&mut h, "pdfBleedMm", json!(1.40));
    assert_eq!(fields(&h)["problem"], Value::Null, "0.06 pt of trim is left");
    set(&mut h, "pdfBleedMm", json!(1.41));
    assert!(fields(&h)["problem"].is_string(), "both edges are written as 4.00 pt");
}

/// Only a printer (output) profile is offered as the destination: the writer takes no other.
#[test]
fn a_cmyk_profile_that_is_no_printer_profile_is_not_offered() {
    let dir = tempfile::tempdir().unwrap();
    let mut bytes = craft::cms::Builtin::CoatedCmyk.profile().to_bytes().to_vec();
    bytes[12..16].copy_from_slice(b"spac");
    let path = dir.path().join("space.icc");
    std::fs::write(&path, bytes).unwrap();
    let (mut h, _writes) = pdf_app_with("s.pdf", |app| {
        app.run("edit.colorSettings", json!({"workingCmyk": path.to_string_lossy()})).unwrap();
        assert_eq!(app.session.color().working(photocraft_doc::ColorMode::Cmyk).class, craft::cms::ProfileClass::ColorSpace);
    });
    ask(&mut h);
    let offered = fields(&h)["profiles"].clone();
    assert!(offered.as_array().unwrap().iter().all(|p| p != "working-cmyk"), "{offered}");
}

/// A mode no PDF holds is said in the dialog, for a plain PDF too, and nothing is written.
#[test]
fn a_mode_no_pdf_holds_is_refused_in_the_dialog() {
    let (mut h, writes) = pdf_app_with("lab.pdf", |app| {
        app.run("image.mode.lab", json!({})).unwrap();
    });
    crate::pdf_options_ui::park(h.state_mut(), "lab.pdf".into(), "file.saveAs", Default::default()).unwrap();
    h.run_steps(2);
    for standard in ["none", "x4-2008"] {
        set(&mut h, "pdfStandard", json!(standard));
        assert!(fields(&h)["problem"].as_str().is_some_and(|p| p.contains("color mode")), "{standard}");
        press(&mut h, Key::Enter);
        assert!(open(&h) && writes.borrow().is_empty(), "{standard}: still asking, nothing written");
    }
}

/// PDF/X has no plate for a spot ink: the dialog says so before the save, and a plain PDF, which
/// keeps the plates, doesn't.
#[test]
fn pdf_x_says_it_leaves_spot_channels_out() {
    let (mut h, _writes) = pdf_app_with("spot.pdf", |app| {
        app.run("channel.newSpot", json!({"name": "Varnish"})).unwrap();
    });
    ask(&mut h);
    let said = |h: &Prompted| h.query_by_label_contains("Varnish").is_some();
    assert!(!said(&h), "a plain PDF");
    set(&mut h, "pdfOutputProfile", json!("working-cmyk"));
    set(&mut h, "pdfStandard", json!("x4-2008"));
    assert!(said(&h), "PDF/X");
}

/// Save a Copy to a PDF asks too, and the copy leaves the document's path alone.
#[test]
fn save_a_copy_to_a_pdf_asks_and_keeps_the_document() {
    let (mut h, writes) = pdf_app("copy.pdf");
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.saveACopy", json!({})).unwrap();
    h.run_steps(3);
    assert_eq!(parked(&h), Some(("copy.pdf".to_string(), true)));
    press(&mut h, Key::Enter);
    assert_eq!(writes.borrow().as_slice(), &[("copy.pdf".to_string(), None)]);
    assert_eq!(h.state().session.active().unwrap().path, None);
}

/// The copy holds the document as it was when asked, also when it changes while the dialog is open.
#[test]
fn save_a_copy_to_a_pdf_writes_the_document_as_it_was_when_asked() {
    let (mut h, _writes) = pdf_app("copy.pdf");
    let seen: Rc<RefCell<Vec<f32>>> = Rc::default();
    let exported = seen.clone();
    h.state_mut().services.export = Some(Box::new(move |doc, _, _| {
        exported.borrow_mut().push(doc.resolution_dpi);
        Ok((b"null".to_vec(), Vec::new()))
    }));
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.saveACopy", json!({})).unwrap();
    h.run_steps(3);
    resolution(h.state_mut(), 2.0);
    press(&mut h, Key::Enter);
    assert_eq!(seen.borrow().as_slice(), [1.0]);
    assert_eq!(h.state().session.journal.last().unwrap().0, "file.saveACopy");
}

/// A copy waits for a save still writing the same file, which could land after it and replace it.
#[test]
fn a_copy_is_refused_while_a_save_writes_the_same_file() {
    let (mut h, writes) = pdf_app("busy.pdf");
    let (release, held) = std::sync::mpsc::channel::<()>();
    let held = std::sync::Mutex::new(held);
    h.state_mut().services.save_file = Some(Arc::new(move |_: &photocraft_doc::Document, _: &str, _: &crate::ExportSettings, _: &crate::jobs_ui::SaveCtl| {
        let _ = held.lock().unwrap().recv();
        Ok(Vec::new())
    }));
    h.state_mut().background_jobs = true;
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.saveAs", json!({"path": "busy.pdf", "pdfStandard": "none"})).unwrap();
    assert!(h.state().saving());
    crate::menus::invoke(h.state_mut(), &ctx, "file.saveACopy", json!({})).unwrap();
    h.run_steps(3);
    set(&mut h, "pdfOutputProfile", json!("working-cmyk"));
    set(&mut h, "pdfStandard", json!("x4-2008"));
    press(&mut h, Key::Enter);
    let refused = h.state().ui.status_error;
    drop(release);
    assert!(writes.borrow().is_empty() && refused, "nothing written, and the status says why");
    // The refused choices are what the next dialog opens on.
    crate::pdf_options_ui::park(h.state_mut(), "again.pdf".into(), "file.saveAs", Default::default()).unwrap();
    h.run_steps(2);
    assert_eq!(fields(&h)["pdfStandard"], json!("x4-2010"));
}

/// A control client can't open the dialog, which works with the user's files, not the client's.
#[test]
fn a_control_client_does_not_open_the_dialog() {
    let (mut h, _writes) = pdf_app("unused.pdf");
    let ctx = h.ctx.clone();
    let e = crate::format_prompts::open(h.state_mut(), &ctx, &json!({"format": "pdf", "path": "a.pdf"})).unwrap_err();
    assert!(e.contains("app.save") && h.state().parked_save.is_none(), "{e}");
}

/// A recorded File › Save writes the file of the document it is played on: a print standard in it is
/// refused for a file of another format, not dropped, as it is in a script's or a control client's save
/// without a path.
#[test]
fn a_print_standard_is_not_dropped_for_the_documents_own_file() {
    let (mut h, writes) = pdf_app("unused.pdf");
    let ctx = h.ctx.clone();
    let app = h.state_mut();
    let step = json!({"pdfStandard": "x4-2008", "pdfOutputProfile": "working-cmyk"});
    for own in ["own.jpg", "own.psd"] {
        app.session.active_mut().unwrap().path = Some(own.into());
        let scripted = crate::menus::invoke(app, &ctx, "file.save", step.clone()).unwrap_err();
        assert!(scripted.contains("PDF/X-4") && app.parked_save.is_none(), "{own}: {scripted}");
    }
    let played = app.replay_save("file.save", &step).unwrap_err();
    let asked = app.save_automation_with(None, FormatChoices::from_params(&step, "app.save").unwrap()).unwrap_err();
    assert!(played.contains("PDF/X-4") && asked.contains("PDF/X-4"), "{played} / {asked}");
    assert!(writes.borrow().is_empty());
    app.replay_save("file.save", &json!({"pdfStandard": "none"})).unwrap();
    assert_eq!(writes.borrow().len(), 1, "a step without a standard saves the PSD");
}

/// File › Save that asked for a name and got the document's own PDF is recorded as Save, without
/// the path, though the write waits for the dialog: a replay writes the file it is played on.
#[test]
fn a_save_over_the_documents_own_pdf_is_recorded_without_its_path() {
    let (mut h, writes) = pdf_app("own.pdf");
    h.state_mut().session.active_mut().unwrap().path = Some("own.pdf".into());
    h.state_mut().save_dialog_flow(None, FormatChoices::default(), true, true).unwrap();
    h.run_steps(3);
    assert!(open(&h) && writes.borrow().is_empty());
    set(&mut h, "pdfOutputProfile", json!("working-cmyk"));
    set(&mut h, "pdfStandard", json!("x4-2008"));
    h.get_by_label("Save PDF").click();
    h.run_steps(3);
    assert_eq!(writes.borrow().len(), 1);
    let last = h.state().session.journal.last().cloned().unwrap();
    assert_eq!(last, ("file.save".to_string(), json!({"pdfStandard": "x4-2010", "pdfOutputProfile": "working-cmyk", "pdfConvert": false})));
}

/// Save As writes the document as it is at Save PDF: a page that changed under the dialog would get
/// another trim than the one approved, so the save asks again. A copy holds the document as asked.
#[test]
fn a_page_changed_under_the_dialog_is_not_saved_unseen() {
    for (command, exported) in [("file.saveAs", None), ("file.saveACopy", Some(1.0))] {
        let (mut h, writes) = pdf_app("page.pdf");
        let dpi = Rc::new(std::cell::Cell::new(None));
        let seen = dpi.clone();
        h.state_mut().services.export = Some(Box::new(move |doc, _, _| {
            seen.set(Some(doc.resolution_dpi));
            Ok((b"null".to_vec(), Vec::new()))
        }));
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
        h.run_steps(3);
        set(&mut h, "pdfOutputProfile", json!("working-cmyk"));
        set(&mut h, "pdfStandard", json!("x4-2008"));
        resolution(h.state_mut(), 2.0);
        press(&mut h, Key::Enter);
        assert_eq!((dpi.get(), writes.borrow().len()), (exported, usize::from(exported.is_some())), "{command}");
        assert_eq!(h.state().ui.status_error, exported.is_none(), "{command}: {}", h.state().ui.status);
    }
}

/// The person who picked the file answers the dialog: a control client neither changes nor confirms
/// it, by request or by injected keys.
#[test]
fn only_the_editor_confirms_the_dialog() {
    use crate::lifecycle_tests::{answered, app_harness};
    use egui::accesskit::Role;
    let writes = Rc::new(RefCell::new(0));
    let written = writes.clone();
    let services = crate::Services {
        export: Some(Box::new(|_, _, _| Ok((Vec::new(), Vec::new())))),
        write: Some(Box::new(move |_, _| {
            *written.borrow_mut() += 1;
            Ok(())
        })),
        ..Default::default()
    };
    let (mut h, transport) = app_harness(services, 1);
    crate::pdf_options_ui::park(h.state_mut(), "picked.pdf".into(), "file.saveAs", Default::default()).unwrap();
    h.run_steps(3);
    for (method, params) in [("ui.dialog.set", json!({"dialog": "top", "field": "pdfBleedMm", "value": 5.0})), ("ui.dialog.confirm", json!({"dialog": "top"}))]
    {
        let reply = answered(&mut h, &transport, method, params);
        assert_eq!(reply["ok"], false, "{method}: {reply}");
    }
    assert_eq!(answered(&mut h, &transport, "ui.key", json!({"key": "Enter"}))["ok"], true);
    h.run_steps(3);
    assert!(h.state().parked_save.is_some() && *writes.borrow() == 0, "the save still waits");
    let picks = [(Role::ComboBox, "Standard"), (Role::ListBoxOption, "PDF/X-4:2010")];
    for (role, label) in picks {
        let at = h.get_by_role_and_label(role, label).rect().center();
        assert_eq!(answered(&mut h, &transport, "ui.click", json!({"x": at.x, "y": at.y}))["ok"], true);
        h.run_steps(5);
    }
    assert_eq!(fields(&h)["pdfStandard"], "none", "injected clicks don't choose the standard");
    for (role, label) in picks {
        h.get_by_role_and_label(role, label).click();
        h.run_steps(5);
    }
    assert_eq!(fields(&h)["pdfStandard"], "x4-2010", "the person's do");
    h.get_by_label("Save PDF").click();
    h.run_steps(3);
    assert!(h.state().parked_save.is_none() && *writes.borrow() == 1, "the person saves");
}

/// A spot plate choice given with Save As outlives the dialog, in the file and in the step.
#[test]
fn the_spot_plate_choice_waits_with_the_save() {
    let (mut h, _writes) = pdf_app("plates.pdf");
    let seen: Rc<RefCell<Vec<bool>>> = Rc::default();
    let exported = seen.clone();
    h.state_mut().services.export = Some(Box::new(move |_, _, settings| {
        exported.borrow_mut().push(settings.pdf_spot_plates);
        Ok((b"null".to_vec(), Vec::new()))
    }));
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.saveAs", json!({"pdfSpotPlates": false})).unwrap();
    h.run_steps(3);
    press(&mut h, Key::Enter);
    assert_eq!(seen.borrow().as_slice(), [false]);
    assert_eq!(h.state().session.journal.last().unwrap().1["pdfSpotPlates"], json!(false));
}

/// A Multichannel PDF is its spot plates: with them left out, the dialog says so before Save PDF.
#[test]
fn a_multichannel_document_needs_its_plates() {
    for (plates, saves) in [(json!(false), false), (json!(null), true)] {
        let (mut h, writes) = pdf_app_with("plates.pdf", |app| {
            app.run("image.mode.multichannel", json!({})).unwrap();
        });
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, "file.saveAs", json!({"pdfSpotPlates": plates})).unwrap();
        h.run_steps(3);
        assert_eq!(fields(&h)["problem"].is_null(), saves, "{plates}");
        press(&mut h, Key::Enter);
        assert_eq!((open(&h), writes.borrow().len()), (!saves, usize::from(saves)), "{plates}");
    }
}

/// The summary names the pages the file gets: one for each artboard in a plain PDF, the canvas in a
/// PDF/X.
#[test]
fn the_summary_shows_the_artboards_pages() {
    let (mut h, _writes) = pdf_app_with("boards.pdf", |app| {
        app.run("layer.new.artboard", json!({"x": 0, "y": 0, "width": 2, "height": 4})).unwrap();
    });
    ask(&mut h);
    set(&mut h, "section", json!("summary"));
    let shows = |h: &Prompted, text: &str| h.query_all_by_label_contains(text).count() + h.query_all_by_value(text).count() > 0;
    let (board, canvas) = ("50.8 × 101.6 mm", "203.2 × 203.2 mm");
    assert_eq!((shows(&h, board), shows(&h, canvas)), (true, false));
    set(&mut h, "pdfOutputProfile", json!("working-cmyk"));
    set(&mut h, "pdfStandard", json!("x4-2008"));
    assert_eq!((shows(&h, board), shows(&h, canvas)), (false, true));
}

/// A device link describes no colour of its own: the dialog refuses a PDF/X of a document that
/// carries one, before Save PDF.
#[test]
fn a_device_link_document_is_refused_in_the_dialog() {
    let (mut h, writes) = pdf_app_with("link.pdf", |app| {
        let mut link = craft::cms::Builtin::Srgb.profile().to_bytes().to_vec();
        link[12..16].copy_from_slice(b"link");
        app.session
            .edit("profile", |doc, _| {
                doc.icc_profile = Some(Arc::new(link));
                Ok(())
            })
            .unwrap();
    });
    ask(&mut h);
    assert_eq!(fields(&h)["problem"], Value::Null, "a plain PDF");
    set(&mut h, "pdfOutputProfile", json!("working-cmyk"));
    set(&mut h, "pdfStandard", json!("x4-2008"));
    assert!(fields(&h)["problem"].as_str().is_some_and(|p| p.contains("Assign Profile")));
    press(&mut h, Key::Enter);
    assert!(open(&h) && writes.borrow().is_empty(), "still asking, nothing written");
}

/// Plates asked for by name aren't dropped for PDF/X: the dialog refuses the standard, as a save
/// that names both does.
#[test]
fn plates_asked_for_rule_out_pdf_x() {
    let (mut h, writes) = pdf_app("plates.pdf");
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.saveAs", json!({"pdfSpotPlates": true})).unwrap();
    h.run_steps(3);
    set(&mut h, "pdfOutputProfile", json!("working-cmyk"));
    set(&mut h, "pdfStandard", json!("x4-2008"));
    assert!(fields(&h)["problem"].as_str().is_some_and(|p| p.contains("spot plates")));
    press(&mut h, Key::Enter);
    assert!(open(&h) && writes.borrow().is_empty(), "still asking, nothing written");
    set(&mut h, "pdfStandard", json!("none"));
    press(&mut h, Key::Enter);
    assert_eq!(writes.borrow().as_slice(), &[("plates.pdf".to_string(), None)]);
    assert_eq!(h.state().session.journal.last().unwrap().1["pdfSpotPlates"], json!(true));
}

/// The file gets the output profile and the Color Settings the dialog opened on, also when they
/// have changed by the time of Save PDF.
#[test]
fn the_profile_shown_is_the_one_written() {
    for command in ["file.saveAs", "file.saveACopy"] {
        let dir = tempfile::tempdir().unwrap();
        let (mut h, _writes) = pdf_app_with("shown.pdf", |app| v2_working_cmyk(app, dir.path()));
        let working = |mode| h.state().session.color().working(mode).to_bytes();
        let (shown, rgb) = (working(photocraft_doc::ColorMode::Cmyk), working(photocraft_doc::ColorMode::Rgb));
        let settings = &h.state().session.color().settings;
        let how = (settings.intent(), settings.bpc);
        let seen: Rc<RefCell<Vec<(bool, bool)>>> = Rc::default();
        let exported = seen.clone();
        h.state_mut().services.export = Some(Box::new(move |_, _, settings| {
            let x = settings.pdf.x.as_ref().unwrap();
            exported.borrow_mut().push((x.profile == shown && x.source.as_ref() == Some(&rgb), (x.intent, x.bpc) == how));
            Ok((b"null".to_vec(), Vec::new()))
        }));
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
        h.run_steps(3);
        set(&mut h, "pdfOutputProfile", json!("working-cmyk"));
        set(&mut h, "pdfStandard", json!("x4-2008"));
        h.state_mut()
            .run("edit.colorSettings", json!({"workingCmyk": "coated-cmyk", "workingRgb": "adobe-rgb-compat", "intent": "perceptual", "bpc": !how.1}))
            .unwrap();
        press(&mut h, Key::Enter);
        assert_eq!(seen.borrow().as_slice(), [(true, true)], "{command}: the profiles, the intent and black point");
    }
}

/// A document that got a layered file while the dialog was open keeps it: the PDF is a copy then.
#[test]
fn a_layered_file_saved_meanwhile_stays_the_documents_own() {
    let (mut h, writes) = pdf_app("flat.pdf");
    ask(&mut h);
    assert_eq!(parked(&h).map(|p| p.1), Some(false));
    h.state_mut().session.active_mut().unwrap().path = Some("own.psd".into());
    press(&mut h, Key::Enter);
    assert_eq!(writes.borrow().len(), 1);
    assert_eq!(h.state().session.active().unwrap().path.as_deref(), Some("own.psd"));
}

/// A replayed PDF/X Save a Copy step and an automation save with PDF/X params write PDF/X. An
/// automation save can't name its profile by file, which would read outside the granted paths; a
/// save to another format ignores the PDF choices.
#[test]
fn replayed_copies_and_automation_saves_write_pdf_x() {
    let (mut h, writes) = pdf_app("unused.pdf");
    let x4 = json!({"pdfStandard": "x4-2008", "pdfOutputProfile": "working-cmyk"});
    let mut copy = x4.clone();
    copy["path"] = "copy.pdf".into();
    h.state_mut().replay_save("file.saveACopy", &copy).unwrap();
    let automated = writes.clone();
    h.state_mut().services.automation_write = Some(Box::new(move |path: &str, bytes: &[u8]| {
        automated.borrow_mut().push((path.to_string(), serde_json::from_slice(bytes).unwrap()));
        Ok(())
    }));
    let mut save = |path: &str, params: &Value| {
        let choices = FormatChoices::from_params(params, "app.save").unwrap();
        h.state_mut().save_automation_with(Some(path.into()), choices)
    };
    save("auto.pdf", &x4).unwrap();
    let file = json!({"pdfStandard": "x4-2008", "pdfOutputProfile": "C:/secret/printer.icc"});
    assert!(save("refused.pdf", &file).unwrap_err().contains("profile file"));
    save("a.png", &file).unwrap();
    // The exporter writes a PDF to a file named just `pdf` too.
    save("print/pdf", &x4).unwrap();
    let written: Vec<(String, bool)> = writes.borrow().iter().map(|(path, asked)| (path.clone(), asked.is_some())).collect();
    assert_eq!(written, [("copy.pdf".to_string(), true), ("auto.pdf".to_string(), true), ("a.png".to_string(), false), ("print/pdf".to_string(), true)]);
    // Nor through Color Settings, whose working space can be a file of the user's.
    let dir = tempfile::tempdir().unwrap();
    v2_working_cmyk(h.state_mut(), dir.path());
    for params in [x4, json!({"pdfStandard": "x4-2008"})] {
        let choices = FormatChoices::from_params(&params, "app.save").unwrap();
        assert!(h.state_mut().save_automation_with(Some("working.pdf".into()), choices).unwrap_err().contains("profile file"), "{params}");
    }
}

/// The sections are reached by keyboard: arrows in the section list move between them.
#[test]
fn the_section_list_is_worked_by_keyboard() {
    let (mut h, _writes) = pdf_app("keys.pdf");
    ask(&mut h);
    h.get_by_role_and_label(egui::accesskit::Role::ListItem, "General").focus();
    h.run_steps(2);
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::ArrowDown);
    assert_eq!(fields(&h)["section"], "output");
}
