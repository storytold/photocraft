//! #14109: File › Place Embedded of a PDF with two or more pages asks which page to place; OK
//! places that page alone in Free Transform, Cancel places nothing, and a one-page PDF places as
//! before.

use super::*;
use craft::host::{Picked, ScriptedFiles};
use egui::Key;
use egui::accesskit::Toggled;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

type H = Harness<'static, Box<PhotocraftApp>>;

/// A PDF with one page per `(width, height)` in points, each painted black all over.
fn pdf(pages: &[(u32, u32)]) -> Vec<u8> {
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    let mut object = |out: &mut Vec<u8>, n: usize, body: String| {
        offsets.push((n, out.len()));
        out.extend_from_slice(format!("{n} 0 obj\n{body}\nendobj\n").as_bytes());
    };
    let n = pages.len();
    object(&mut out, 1, "<< /Type /Catalog /Pages 2 0 R >>".into());
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 3 + i)).collect();
    object(&mut out, 2, format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.join(" ")));
    for (i, (w, h)) in pages.iter().enumerate() {
        object(&mut out, 3 + i, format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Resources << >> /Contents {} 0 R >>", 3 + n + i));
    }
    for (i, (w, h)) in pages.iter().enumerate() {
        let paint = format!("0 0 0 rg 0 0 {w} {h} re f");
        object(&mut out, 3 + n + i, format!("<< /Length {} >>\nstream\n{paint}\nendstream", paint.len()));
    }
    offsets.sort();
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes());
    for (_, at) in &offsets {
        out.extend_from_slice(format!("{at:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", offsets.len() + 1).as_bytes());
    out
}

/// Three pages: wide, square and tall, so the placed box tells which page came in.
const DECK: [(u32, u32); 3] = [(100, 60), (80, 80), (60, 100)];

/// An app with one document whose File › Place Embedded dialog picks `file` (name, bytes), under a
/// harness whose passes run the dialog host. Places run in the foreground, so OK lands at once.
fn harness(file: (&str, Vec<u8>)) -> H {
    let files = std::sync::Arc::new(ScriptedFiles::answering([Picked::Contents(vec![(file.0.into(), file.1)])]));
    let services = crate::Services { files: Some(files), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.background_jobs = false;
    app.run("file.new", json!({"width": 400, "height": 400})).unwrap();
    Harness::<'static, Box<PhotocraftApp>>::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1800.0, 900.0))
        .build_ui_state(|ui: &mut egui::Ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app)
}

/// File › Place Embedded from the menu, its file dialog answered.
fn place_embedded(h: &mut H) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.placeEmbedded", json!({})).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(3);
}

/// The open page dialog, if any.
fn dialog(h: &H) -> Option<DialogId> {
    h.state().framework.dialogs.open_dialogs().iter().find(|d| d.key.as_deref() == Some(KEY)).map(|d| d.id)
}

/// The page the open dialog has chosen.
fn chosen(h: &H) -> Value {
    let open = h.state().framework.dialogs.open_dialogs();
    let fields = open.iter().find(|d| d.key.as_deref() == Some(KEY)).and_then(|d| d.fields.clone()).expect("the page dialog is open");
    fields[PAGE].clone()
}

/// Whether the thumbnail named label is the chosen page.
fn chosen_thumbnail(h: &H, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().toggled() == Some(Toggled::True)
}

fn layers(h: &H) -> usize {
    h.state().session.active().unwrap().doc.layers.len()
}

fn history(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

/// Width over height of the open Free Transform box of the placed layer.
fn placed_aspect(h: &H) -> f64 {
    let t = h.state().ui.transform.as_ref().expect("the placed page is in Free Transform");
    let quad = t.session.quad();
    let (xs, ys) = (quad.map(|c| c.x), quad.map(|c| c.y));
    let span = |v: [f64; 4]| v.iter().copied().fold(f64::MIN, f64::max) - v.iter().copied().fold(f64::MAX, f64::min);
    span(xs) / span(ys)
}

#[test]
fn a_multi_page_pdf_asks_for_a_page_and_ok_places_that_page_alone() {
    let mut h = harness(("deck.pdf", pdf(&DECK)));
    let (before, steps) = (layers(&h), history(&h));
    place_embedded(&mut h);
    assert!(dialog(&h).is_some(), "{}", h.state().ui.status);
    assert_eq!((layers(&h), history(&h)), (before, steps), "nothing is placed before OK");
    assert_eq!(chosen(&h), json!(1), "page 1 starts chosen");
    assert!(chosen_thumbnail(&h, "1 of 3"));
    // A click on the third thumbnail chooses it.
    h.get_by_label("3 of 3").click();
    h.run_steps(3);
    assert_eq!(chosen(&h), json!(3));
    assert!(chosen_thumbnail(&h, "3 of 3"));
    assert!(!chosen_thumbnail(&h, "1 of 3"));
    // Options the importer can't honour are shown greyed, not offered.
    assert!(h.get_by_label_contains("Crop To").accesskit_node().is_disabled());
    let id = dialog(&h).unwrap();
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);
    assert!(dialog(&h).is_none());
    assert_eq!(layers(&h), before + 1, "one layer: the chosen page, {}", h.state().ui.status);
    assert!(placed_aspect(&h) < 1.0, "the tall third page came in, not the wide first one");
    assert!(h.state().pdf_page_place.is_none());
}

#[test]
fn a_page_is_chosen_from_the_keyboard() {
    let mut h = harness(("deck.pdf", pdf(&DECK)));
    place_embedded(&mut h);
    h.get_by_label("2 of 3").focus();
    h.run_steps(2);
    h.key_press(Key::Space);
    h.run_steps(3);
    assert_eq!(chosen(&h), json!(2));
}

#[test]
fn cancel_places_nothing() {
    let mut h = harness(("deck.pdf", pdf(&DECK)));
    let (before, steps) = (layers(&h), history(&h));
    place_embedded(&mut h);
    let id = dialog(&h).expect("the page dialog is open");
    crate::dialogs::testing::cancel(h.state_mut(), id).unwrap();
    h.run_steps(3);
    assert!(dialog(&h).is_none());
    assert_eq!((layers(&h), history(&h)), (before, steps));
    assert!(h.state().ui.transform.is_none());
    assert!(h.state().pdf_page_place.is_none());
}

#[test]
fn a_one_page_pdf_places_without_asking() {
    let mut h = harness(("page.pdf", pdf(&DECK[2..])));
    let before = layers(&h);
    place_embedded(&mut h);
    assert!(dialog(&h).is_none());
    assert_eq!(layers(&h), before + 1, "{}", h.state().ui.status);
    assert!(placed_aspect(&h) < 1.0);
}

#[test]
fn automation_chooses_only_a_page_the_pdf_has() {
    let mut h = harness(("deck.pdf", pdf(&DECK)));
    place_embedded(&mut h);
    let (id, ctx) = (dialog(&h).expect("the page dialog is open"), h.ctx.clone());
    for wrong in [json!(0), json!(4), json!(1.5), json!("2")] {
        assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, id, PAGE, wrong.clone()).is_err(), "page {wrong}");
    }
    assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, id, PAGES, json!(9)).is_err(), "the page count is the PDF's");
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, PAGE, json!(2)).unwrap();
    h.run_steps(3);
    assert_eq!(chosen(&h), json!(2));
}

/// In a wide window the dialog keeps about the measured dialog's width (578): the thumbnail grid
/// does not stretch it across the window.
#[test]
fn the_dialog_keeps_its_width_in_a_wide_window() {
    let mut h = harness(("deck.pdf", pdf(&DECK)));
    place_embedded(&mut h);
    let width = h.get_by_label("Cancel").rect().right() - h.get_by_label("Page").rect().left();
    assert!(width < 700.0, "the dialog's content spans {width} points of an 1800-point window");
}
