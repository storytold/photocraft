//! Levels' Auto in the Properties panel on the low-contrast document #25741 measured in the reference application:
//! the composite row it sets and the pixels the layer then gives.
use craft::behavior::dock::Action;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::Adjustment;
use serde_json::json;

use super::{click, layer};
use crate::PhotocraftApp;

/// The app on a 340 x 60 RGB document of `depth` bits and 17 strips, strip i = (40+4i, 50+4i, 30+3i), under a
/// Levels layer.
fn low_contrast_harness(depth: u32) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut s = photocraft_engine::Session::new();
        s.edit_prefs(|p| p.general.automatically_check_updates = false);
        s.execute("file.new", json!({"width": 340, "height": 60, "mode": "rgb", "depth": depth})).unwrap();
        for i in 0..17 {
            s.execute("select.rect", json!({"x": 20 * i, "y": 0, "width": 20, "height": 60})).unwrap();
            s.execute("edit.fill", json!({"color": format!("#{:02x}{:02x}{:02x}", 40 + 4 * i, 50 + 4 * i, 30 + 3 * i)})).unwrap();
        }
        s.execute("select.deselect", json!({})).unwrap();
        s.execute("layer.newAdjustmentLayer.levels", json!({})).unwrap();
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default());
        crate::panel_docking::apply(&mut app, vec![Action::resize_group("properties".to_owned(), Some(560.0))]).unwrap();
        app
    });
    let ctx = h.ctx.clone();
    let (request, _) = crate::control::ControlRequest::new("ui.set", json!({"dock": {"collapsed": ["color"]}}));
    crate::control::handle(h.state_mut(), &ctx, &request);
    h.run_steps(8);
    h
}

/// The composite's 8-bit colour in the middle of strip `i`.
fn strip(h: &Harness<'_, Box<PhotocraftApp>>, i: i32) -> [i32; 3] {
    let st = h.state().session.active().unwrap();
    let px = photocraft_compose::render(&st.doc, st.doc.bounds()).get(20 * i + 10, 30);
    [0, 1, 2].map(|c| (px[c] * 255.0).round() as i32)
}

#[test]
fn auto_sets_the_measured_composite_row_and_pixels() {
    let mut h = low_contrast_harness(8);
    assert_eq!(strip(&h, 0), [40, 50, 30], "the document is the measured one");
    let auto = h.query_all_by_label("Auto").last().map(|n| n.rect().center()).expect("an Auto button");
    click(&mut h, auto);
    h.run_steps(4);

    let Adjustment::Levels { master, per_channel, .. } = layer(&h).1 else { panic!("a Levels layer") };
    let (black, white) = (master.in_black * 255.0, master.in_white * 255.0);
    assert!((black - 25.0).abs() <= 1.0, "composite black {black}");
    assert!((master.gamma - 1.34).abs() <= 0.02, "composite gamma {}", master.gamma);
    assert!((white - 229.0).abs() <= 1.0, "composite white {white}");
    assert_eq!((master.out_black, master.out_white), (0.0, 1.0), "the outputs stay");
    assert_eq!(per_channel, <[photocraft_doc::adjust::LevelsChannel; 3]>::default(), "the Red, Green and Blue rows stay");

    for (i, want) in [(0, [37, 53, 14]), (4, [63, 77, 40]), (8, [86, 98, 59]), (12, [106, 118, 77]), (16, [126, 137, 93])] {
        let got = strip(&h, i);
        assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 2), "strip {i}: {got:?} is not {want:?} +-2");
    }
}

/// 16-bit documents were not measured (#25741): Auto there keeps the panel's rule, which clips to the image's own
/// range and resets gamma.
#[test]
fn auto_in_a_16_bit_document_keeps_the_panels_rule() {
    let mut h = low_contrast_harness(16);
    let auto = h.query_all_by_label("Auto").last().map(|n| n.rect().center()).expect("an Auto button");
    click(&mut h, auto);
    h.run_steps(4);

    let Adjustment::Levels { master, .. } = layer(&h).1 else { panic!("a Levels layer") };
    assert_eq!(master.gamma, 1.0, "the panel's Auto resets gamma");
    assert!(master.in_black * 255.0 > 29.0, "the black input reaches the darkest strip, past the 25.5 cap: {}", master.in_black * 255.0);
    assert!(master.in_white * 255.0 < 200.0, "the white input reaches the brightest strip: {}", master.in_white * 255.0);
}

/// The Auto `Set` the editor emits says what the rows were before Auto, not the row Auto wrote.
#[test]
fn auto_event_keeps_the_rows_before_auto() {
    use craft::behavior::{EditEvent, EditEvents, Mixed};
    use craft::imaging::ui::adjust::Levels;

    let rows = vec![Levels::identity(0.0..=255.0); 4];
    let events = EditEvents::from(EditEvent::set(Mixed::Same(rows.clone()), rows.clone(), "Auto".into(), None));
    let out = super::super::levels_auto_events(events, 0, |mut row| {
        row.gamma = 1.34;
        row
    });
    let Some(EditEvent::Set { before, after, .. }) = out.last() else { panic!("a Set") };
    assert_eq!(*before, Mixed::Same(rows.clone()), "before is what the document held");
    assert_ne!(after[0], rows[0], "after carries the Auto row");
    assert_eq!(after[1..], rows[1..], "the channel rows stay");
}
