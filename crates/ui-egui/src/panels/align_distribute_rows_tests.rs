//! The Properties panel's Align and Distribute section (#31334): the six align buttons in a row of their own, a
//! foldable Distribute part below with the six edge and centre distributes and a Spacing group, and no More button.
use super::*;
use egui::vec2;
use egui_kittest::{
    Harness,
    kittest::{NodeT as _, Queryable},
};

const ALIGN: [&str; 6] =
    ["Align left edges", "Align horizontal centers", "Align right edges", "Align top edges", "Align vertical centers", "Align bottom edges"];
const DISTRIBUTE: [&str; 6] = [
    "Distribute top edges",
    "Distribute vertical centers",
    "Distribute bottom edges",
    "Distribute left edges",
    "Distribute horizontal centers",
    "Distribute right edges",
];
const SPACING: [&str; 2] = ["Distribute vertically", "Distribute horizontally"];

fn harness(mut app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    app.ui.tool = crate::state::Tool::Brush;
    let builder = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1200.0, 2400.0));
    let mut h = builder.with_max_steps(64).build_eframe(move |_cc| app);
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(true)).unwrap();
    h.run_steps(8);
    h
}

/// A new document with `n` pixel layers, all selected.
fn layers(n: usize) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 96, "height": 64})).unwrap();
    let mut ids = Vec::new();
    for i in 0..n {
        ids.push(app.run("layer.new.layer", json!({"name": format!("L{i}")})).unwrap()["layer"].as_u64().unwrap());
    }
    for id in &ids {
        app.run("layer.select", json!({"layer": id, "mode": "add"})).unwrap();
    }
    app
}

fn button<'a>(h: &'a Harness<'static, Box<PhotocraftApp>>, label: &'a str) -> egui_kittest::Node<'a> {
    h.query_by_role_and_label(egui::accesskit::Role::Button, label).unwrap_or_else(|| panic!("no {label} button"))
}

fn has(h: &Harness<'static, Box<PhotocraftApp>>, label: &str) -> bool {
    h.query_by_role_and_label(egui::accesskit::Role::Button, label).is_some()
}

#[test]
fn the_align_buttons_share_one_row_in_order_and_nothing_else_is_in_it() {
    let h = harness(layers(2));
    let rects: Vec<egui::Rect> = ALIGN.iter().map(|l| button(&h, l).rect()).collect();
    let y = rects[0].center().y;
    assert!(rects.iter().all(|r| (r.center().y - y).abs() < 1.0), "one row: {rects:?}");
    assert!(rects.windows(2).all(|w| w[0].right() <= w[1].left() + 0.5), "left to right in order: {rects:?}");
    for label in DISTRIBUTE.iter().chain(&SPACING) {
        assert!(button(&h, label).rect().top() > rects[0].bottom() - 0.5, "{label} is below the align row");
    }
}

#[test]
fn distribute_holds_six_buttons_then_the_two_spacing_buttons_below() {
    let h = harness(layers(3));
    let row: Vec<egui::Rect> = DISTRIBUTE.iter().map(|l| button(&h, l).rect()).collect();
    let y = row[0].center().y;
    assert!(row.iter().all(|r| (r.center().y - y).abs() < 1.0), "one row: {row:?}");
    assert!(row.windows(2).all(|w| w[0].right() <= w[1].left() + 0.5), "in order: {row:?}");
    let spacing: Vec<egui::Rect> = SPACING.iter().map(|l| button(&h, l).rect()).collect();
    assert!(spacing.iter().all(|r| r.top() > row[0].bottom() - 0.5), "spacing is below the distribute row");
    assert!(spacing[0].right() <= spacing[1].left() + 0.5 || spacing[0].bottom() <= spacing[1].top() + 0.5, "vertical before horizontal");
    assert!(h.query_by_role_and_label(egui::accesskit::Role::Heading, "Spacing").is_some(), "a Spacing group header");
}

#[test]
fn there_is_no_more_button_and_all_fourteen_commands_are_one_click_away() {
    let h = harness(layers(3));
    assert!(!has(&h, "More") && !has(&h, "..."), "no More button");
    for label in ALIGN.iter().chain(&DISTRIBUTE).chain(&SPACING) {
        assert!(has(&h, label), "{label}");
    }
}

#[test]
fn buttons_are_enabled_as_their_commands_are() {
    for (n, distribute) in [(2, false), (3, true)] {
        let app = layers(n);
        let want: Vec<(&str, bool)> = ALIGN.iter().map(|l| (*l, true)).chain(DISTRIBUTE.iter().chain(&SPACING).map(|l| (*l, distribute))).collect();
        let h = harness(app);
        for (label, on) in want {
            assert_eq!(!button(&h, label).accesskit_node().is_disabled(), on, "{label} with {n} layers");
        }
    }
}

#[test]
fn a_button_runs_its_command() {
    // 10 and 20 px wide, at x 10 and 40: the left edges, the centres and the right edges each align differently.
    let mut app = layers(2);
    let ids: Vec<u64> = app.session.active().unwrap().selected_layers().iter().map(|l| l.0).collect();
    for (i, id) in ids.iter().enumerate() {
        app.run("layer.select", json!({"layer": id})).unwrap();
        app.run("select.rect", json!({"x": 10 + 30 * i, "y": 10, "width": 10 + 10 * i, "height": 10})).unwrap();
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
    }
    app.run("layer.select", json!({"layer": ids[0], "mode": "add"})).unwrap();
    let mut h = harness(app);
    button(&h, "Align left edges").click();
    h.run_steps(8);
    let st = h.state().session.active().unwrap();
    let xs: Vec<[i32; 2]> =
        ids.iter().map(|&id| st.doc.layer(photocraft_doc::LayerId(id)).and_then(|l| l.surface()).unwrap().content_bounds()).map(|r| [r.x0, r.x1]).collect();
    assert_eq!(xs, [[10, 20], [10, 30]], "both left edges at the selection's left edge, widths kept");
}

#[test]
fn folding_distribute_keeps_the_section_open_and_its_state_survives_folding_the_section() {
    let mut h = harness(layers(3));
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Distribute").click();
    h.run_steps(8);
    assert!(has(&h, ALIGN[0]), "the align row stays");
    assert!(!has(&h, DISTRIBUTE[0]) && !has(&h, SPACING[0]), "Distribute is folded");
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Align and Distribute").click();
    h.run_steps(8);
    assert!(!has(&h, ALIGN[0]), "the section is folded");
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Align and Distribute").click();
    h.run_steps(8);
    assert!(has(&h, ALIGN[0]));
    assert!(!has(&h, DISTRIBUTE[0]), "Distribute is still folded");
    // Another active layer is another Properties target: Distribute stays folded, and so stays open once opened.
    let before = h.state().session.active().unwrap().active_layer;
    let ids: Vec<u64> = h.state().session.active().unwrap().selected_layers().iter().map(|l| l.0).collect();
    h.state_mut().run("layer.select", json!({"layer": ids[0]})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": ids[1], "mode": "add"})).unwrap();
    h.run_steps(8);
    assert_ne!(h.state().session.active().unwrap().active_layer, before, "the active layer changed");
    assert!(has(&h, ALIGN[0]));
    assert!(!has(&h, DISTRIBUTE[0]), "Distribute stays folded for another active layer");
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Distribute").click();
    h.run_steps(8);
    assert!(has(&h, DISTRIBUTE[0]) && has(&h, SPACING[1]), "Distribute opens again");
}

#[test]
fn the_move_tools_options_bar_is_unchanged() {
    let mut app = layers(3);
    app.ui.tool = crate::state::Tool::Move;
    let builder = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1200.0, 900.0));
    let mut h = builder.with_max_steps(64).build_eframe(move |_cc| app);
    // Properties hidden, so the bar's buttons are the only ones.
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(false)).unwrap();
    h.run_steps(8);
    assert!(has(&h, "Align left edges"), "the bar's own buttons");
    assert!(has(&h, "More"), "the bar keeps its More button");
    assert!(!has(&h, "Distribute top edges"), "the edge distributes stay in its panel");
}
