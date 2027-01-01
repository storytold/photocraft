//! The Info panel's readouts: which rows the First and Second Color Readout modes show, for the
//! pointer and the Color Sampler points.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use serde_json::json;

use super::*;
use crate::info_panel_options::{InfoPanelState, Readout};

/// A white 80×60 sRGB document with RGB(200, 100, 50) in its left half.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 60, "background": "white"})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 40, "height": 60})).unwrap();
    app.run("edit.fill", json!({"color": "#c86432"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app
}

/// Render the Info panel at its normal dock width with the shared Pro theme and settled layout.
fn harness(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(vec2(340.0, 600.0)).build_ui_state(|ui, app: &mut Box<PhotocraftApp>| info_panel(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(3);
    h
}

/// How many labels read exactly `text`: the rows' keys and values, not the groups that the cells name after them.
fn count(h: &Harness<'static, Box<PhotocraftApp>>, text: &str) -> usize {
    h.query_all_by_role_and_label(Role::Label, text).count()
}

fn readouts(first: Readout, second: Readout) -> InfoPanelState {
    InfoPanelState { first, second }
}

/// The defaults are Photoshop's (Actual Color, CMYK): an RGB document reads RGB on the left and
/// CMYK on the right, in the shared panel, whose keys have no colon.
#[test]
fn default_readouts_are_actual_color_and_cmyk() {
    let mut app = app();
    app.hover_doc = Some([10.0, 10.0]);
    let h = harness(app);
    for key in ["R", "G", "B", "C", "M", "K"] {
        assert_eq!(count(&h, key), 1, "{key} row");
    }
    assert_eq!(count(&h, "Y"), 2, "CMYK's Y and the position's Y");
    assert_eq!(count(&h, "200"), 1, "R 200");
    let key = |text: &str| h.query_all_by_role_and_label(Role::Label, text).next().unwrap().rect();
    assert!(key("R").max.x < key("C").min.x, "first readout left, second right");
}

/// Total Ink reads `Σ:` and Opacity `Op:`, as in the reference application: RGB(200, 100, 50)
/// adds up its CMYK plates, and an opaque pixel reads 100 %.
#[test]
fn total_ink_and_opacity_rows_use_the_reference_keys() {
    let mut app = app();
    app.ui.info_panel = readouts(Readout::TotalInk, Readout::Opacity);
    app.hover_doc = Some([10.0, 10.0]);
    let h = harness(app);
    let cmyk =
        h.state().session.active().map(|s| photocraft_engine::sampler_cmds::readouts(&s.doc, [200.0 / 255.0, 100.0 / 255.0, 50.0 / 255.0, 1.0])).unwrap().cmyk;
    let total = format!("{}%", cmyk.iter().sum::<i32>());
    assert_eq!(count(&h, "Σ:"), 1);
    assert_eq!(count(&h, &total), 1, "Σ {total}");
    assert_eq!(count(&h, "Op:"), 1);
    assert_eq!(count(&h, "100%"), 1, "Op 100%");
    for gone in ["CMYK:", "Composite opacity:", "Spot:"] {
        assert_eq!(count(&h, gone), 0, "{gone}");
    }
}

/// Proof Color reads the sample in View › Proof Setup's profile: C/M/Y/K for the default Working
/// CMYK proof, R/G/B for an sRGB proof. Off the canvas the rows stay, with dashes.
#[test]
fn proof_color_reads_the_proof_setup() {
    let mut app = app();
    app.ui.info_panel = readouts(Readout::ProofColor, Readout::Cmyk);
    app.hover_doc = Some([10.0, 10.0]);
    let mut h = harness(app);
    for key in ["C:", "M:", "K:"] {
        assert_eq!(count(&h, key), 2, "{key} in Proof Color and CMYK");
    }
    let rgb = [200.0 / 255.0, 100.0 / 255.0, 50.0 / 255.0];
    let proof = h.state().session.active().and_then(|s| photocraft_engine::sampler_cmds::proof_readout(h.state().session.color(), &s.doc, rgb)).unwrap();
    for v in &proof.values {
        assert!(count(&h, &format!("{v}%")) >= 1, "proof plate {v}% shown");
    }
    h.state_mut().run("view.proofSetup", json!({"profile": "srgb"})).unwrap();
    h.run_steps(2);
    assert_eq!(count(&h, "R:"), 1, "an sRGB proof reads R, G, B");
    assert_eq!(count(&h, "200"), 1);
    assert_eq!(count(&h, "C:"), 1, "only the CMYK readout");
    h.state_mut().hover_doc = None;
    h.run_steps(2);
    assert_eq!(count(&h, "R:"), 1, "the row stays");
    assert!(count(&h, "–") >= 3, "dashes");
}

/// Grayscale reads K % as Photoshop does (`100 − luma`), and a readout off the canvas keeps its
/// rows with dashes.
#[test]
fn grayscale_reads_the_pointer() {
    let mut app = app();
    app.ui.info_panel = readouts(Readout::Grayscale, Readout::Opacity);
    app.run("select.all", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.hover_doc = Some([10.0, 10.0]);
    let mut h = harness(app);
    assert_eq!(count(&h, "R:"), 0, "RGB is off");
    assert_eq!(count(&h, "70%"), 1, "K 70 % for red");
    h.state_mut().hover_doc = None;
    h.run_steps(2);
    assert_eq!(count(&h, "K:"), 1, "the row stays");
    assert_eq!(count(&h, "–"), 4, "K and Op dashed, as are X and Y");
}

/// Actual Color follows the document's mode: K for a grayscale document, every channel of a
/// Multichannel one.
#[test]
fn actual_color_follows_the_document_mode() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 20, "height": 20, "mode": "grayscale", "background": "white"})).unwrap();
    app.ui.info_panel = readouts(Readout::ActualColor, Readout::Opacity);
    app.hover_doc = Some([5.0, 5.0]);
    let h = harness(app);
    assert!(count(&h, "K:") > 0 && count(&h, "R:") == 0, "gray reads K");
    assert!(count(&h, "0%") > 0, "white = K 0 %");
}

/// A Multichannel document's Actual Color is a channel list: the pointer and a Color Sampler point
/// each list every channel on its own row.
#[test]
fn multichannel_actual_color_samplers_list_one_channel_per_line() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 20, "height": 20, "background": "white"})).unwrap();
    app.run("select.all", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("image.mode.multichannel", json!({})).unwrap();
    app.run("view.colorSamplers.add", json!({"x": 5, "y": 5})).unwrap();
    app.ui.info_panel = readouts(Readout::ActualColor, Readout::Opacity);
    app.hover_doc = Some([5.0, 5.0]);
    let h = harness(app);
    for key in ["Cyan:", "Magenta:", "Yellow:"] {
        assert_eq!(count(&h, key), 2, "{key}: a pointer row and one for point 1");
    }
    // Red read as CMY inks: no cyan, solid magenta and yellow, on the pointer and on the point.
    assert!(count(&h, "0%") >= 2, "no cyan on the pointer and on the point");
    assert!(count(&h, "100%") >= 4, "solid magenta and yellow on the pointer and on the point");
}

/// Every mode renders rows for an RGB sample on the pointer; a Color Sampler point reads in the mode
/// its own menu picks, with the same numbers.
#[test]
fn every_readout_and_the_samplers() {
    let mut app = app();
    app.run("select.all", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("view.colorSamplers.add", json!({"x": 10, "y": 10})).unwrap();
    let (red, proof) = {
        let s = app.session.active().unwrap();
        let red = photocraft_engine::sampler_cmds::readouts(&s.doc, [1.0, 0.0, 0.0, 1.0]);
        (red, photocraft_engine::sampler_cmds::proof_readout(app.session.color(), &s.doc, [1.0, 0.0, 0.0]).unwrap())
    };
    let plates = |v: &[i32]| v.iter().map(|v| format!("{v}%")).collect::<Vec<_>>();
    let expected = [
        (Readout::ActualColor, vec!["R:", "G:", "B:"], vec!["255".to_owned(), "0".into(), "0".into()]),
        (Readout::ProofColor, vec!["C:", "M:", "Y:", "K:"], plates(&proof.values)),
        (Readout::Grayscale, vec!["K:"], vec!["70%".to_owned()]),
        (Readout::Rgb, vec!["R:", "G:", "B:"], vec!["255".to_owned(), "0".into(), "0".into()]),
        (Readout::Web, vec!["R:", "G:", "B:"], vec!["ff".to_owned(), "00".into(), "00".into()]),
        (Readout::Hsb, vec!["H:", "S:", "B:"], vec!["0°".to_owned(), "100%".into(), "100%".into()]),
        (Readout::Hsl, vec!["H:", "S:", "L:"], vec!["0°".to_owned(), "100%".into(), "50%".into()]),
        (Readout::Cmyk, vec!["C:", "M:", "Y:", "K:"], plates(&red.cmyk)),
        (Readout::Lab, vec!["L:", "a:", "b:"], red.lab.map(|v| v.to_string()).to_vec()),
        (Readout::TotalInk, vec!["Σ:"], vec![format!("{}%", red.total_ink)]),
        (Readout::Opacity, vec!["Op:"], vec!["100%".to_owned()]),
    ];
    assert_eq!(expected.len(), Readout::ALL.len(), "every mode");
    let mut h = harness(app);
    for (mode, keys, values) in expected {
        h.state_mut().ui.info_panel = readouts(mode, mode);
        h.state_mut().hover_doc = Some([10.0, 10.0]);
        h.run_steps(2);
        for key in keys {
            assert!(count(&h, key) >= 2, "{mode:?}: {key} in both readouts");
        }
        for value in values {
            assert!(count(&h, &value) >= 2, "{mode:?}: {value} in both readouts");
        }
    }
}

/// Channel lists take the full panel width: a long channel name is cut with an ellipsis at the
/// panel's edge, and its value stays inside the panel, clear of the name.
#[test]
fn long_channel_names_never_run_under_their_value() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 60, "background": "white"})).unwrap();
    app.run("image.mode.multichannel", json!({})).unwrap();
    app.run("select.all", json!({})).unwrap();
    let long = "PANTONE 2995 C a very long spot channel name indeed";
    app.run("channel.newSpot", json!({"name": long, "color": "#00a0ff"})).unwrap();
    // The spot channel took the selection into its ink, so there may be nothing left to deselect.
    let _ = app.run("select.deselect", json!({}));
    app.ui.info_panel = readouts(Readout::ActualColor, Readout::Opacity);
    app.hover_doc = Some([10.0, 10.0]);
    let width = 260.0;
    let mut h = Harness::builder().with_size(vec2(width, 400.0)).build_ui_state(|ui, app: &mut Box<PhotocraftApp>| info_panel(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(3);
    let panel = h.ctx.input(|i| i.viewport_rect());
    let name = h.query_all_by_label_contains("PANTONE 2995").find(|n| n.accesskit_node().role() == Role::Label).unwrap().rect();
    let value = h.query_all_by_role_and_label(Role::Label, "100%").find(|n| n.rect().min.y >= name.min.y).map(|n| n.rect()).unwrap();
    assert!(value.max.x <= panel.max.x + 0.5, "the ink value is inside the panel: {value:?} in {panel:?}");
    assert!(name.max.x <= panel.max.x + 0.5, "the name is cut at the panel's edge: {name:?} in {panel:?}");
    assert!(name.max.y <= value.min.y + 0.5 || name.max.x <= value.min.x + 0.5, "the name is clear of the value: {name:?} vs {value:?}");
    assert!(name.min.x < panel.min.x + 20.0, "the name starts at the panel's left edge, not in a column: {name:?}");
    assert!(name.min.y > h.query_all_by_role_and_label(Role::Label, "Op:").next().unwrap().rect().min.y, "the channel rows sit below the column rows");
}
